//! The MCP server. It only talks to the backend traits in `computer-use-core`, so
//! any capture/input implementation (command, mock, future HID) can be plugged in.
//!
//! Failures of an operation (unknown monitor, unreachable monitor, backend error) are
//! returned as tool results with `isError` set, so the model sees them and can react.

use std::sync::{Arc, Mutex};

use base64::Engine;
use computer_use_core::{
    fit_long_edge, image_to_desktop, CaptureBackend, Error, InputBackend, KeyCombo, MouseButton,
    Point, ScreenshotMeta,
};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;

pub mod config;
mod no_input;
mod resize;

pub use no_input::NoInput;

/// Long edge, in pixels, that returned screenshots are downscaled to. Measured on a
/// 4K monitor: about 1 MB as lossless PNG and well under a second end to end.
pub const DEFAULT_MAX_LONG_EDGE: u32 = 1568;

#[derive(Clone)]
pub struct ComputerUse {
    capture: Arc<dyn CaptureBackend>,
    input: Arc<dyn InputBackend>,
    max_long_edge: u32,
    last_screenshot: Arc<Mutex<Option<ScreenshotMeta>>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenshotParams {
    /// Monitor index from `list_monitors`. Defaults to the primary monitor.
    pub monitor: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveParams {
    /// Horizontal position in pixels of the latest screenshot.
    pub x: i32,
    /// Vertical position in pixels of the latest screenshot.
    pub y: i32,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl From<Button> for MouseButton {
    fn from(b: Button) -> Self {
        match b {
            Button::Left => MouseButton::Left,
            Button::Right => MouseButton::Right,
            Button::Middle => MouseButton::Middle,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClickParams {
    /// Horizontal position in pixels of the latest screenshot. Give both x and y, or
    /// neither to click where the pointer already is.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Defaults to left.
    pub button: Option<Button>,
    /// 1 for a click, 2 for a double click, 3 for a triple click. Defaults to 1.
    pub count: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DragParams {
    pub from_x: i32,
    pub from_y: i32,
    pub to_x: i32,
    pub to_y: i32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScrollParams {
    /// Scroll at this position (latest screenshot pixels). Give both x and y, or
    /// neither to scroll where the pointer already is.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Wheel steps; positive scrolls right.
    pub dx: Option<i32>,
    /// Wheel steps; positive scrolls down.
    pub dy: Option<i32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeTextParams {
    /// The text to type, as is.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyParams {
    /// A key or combination such as `enter`, `ctrl+c`, `alt+f4`, `ctrl+shift+t`, `meta+d`.
    pub combo: String,
}

fn text(s: impl Into<String>) -> Vec<ContentBlock> {
    vec![ContentBlock::text(s)]
}

/// Turns an operation's outcome into the tool result the model sees.
fn finish(outcome: Result<Vec<ContentBlock>, Error>) -> CallToolResult {
    match outcome {
        Ok(content) => CallToolResult::success(content),
        Err(e) => CallToolResult::error(text(e.to_string())),
    }
}

/// Runs a blocking backend call off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Backend(format!("backend task failed: {e}")))?
}

/// Both coordinates or neither.
fn optional_point(x: Option<i32>, y: Option<i32>) -> Result<Option<Point>, Error> {
    match (x, y) {
        (Some(x), Some(y)) => Ok(Some(Point { x, y })),
        (None, None) => Ok(None),
        _ => Err(Error::InvalidArgument(
            "give both x and y, or neither".into(),
        )),
    }
}

#[tool_router]
impl ComputerUse {
    pub fn new(capture: Arc<dyn CaptureBackend>, input: Arc<dyn InputBackend>) -> Self {
        Self {
            capture,
            input,
            max_long_edge: DEFAULT_MAX_LONG_EDGE,
            last_screenshot: Arc::default(),
        }
    }

    /// Changes the longest side of returned screenshots (they are never enlarged).
    pub fn with_max_long_edge(mut self, max_long_edge: u32) -> Self {
        self.max_long_edge = max_long_edge;
        self
    }

    /// Geometry of the most recent screenshot: what click coordinates refer to.
    pub fn last_screenshot(&self) -> Option<ScreenshotMeta> {
        *self.last_screenshot.lock().unwrap()
    }

    /// Maps a position in the latest screenshot to desktop pixels, after checking that
    /// the input backend can reach that monitor (never send input somewhere else).
    fn locate(&self, p: Point) -> Result<Point, Error> {
        let meta = self.last_screenshot().ok_or_else(|| {
            Error::InvalidArgument(
                "take a screenshot first: coordinates refer to the latest screenshot".into(),
            )
        })?;
        let monitor = self
            .capture
            .monitors()?
            .into_iter()
            .find(|m| m.index == meta.monitor)
            .ok_or(Error::MonitorNotFound(meta.monitor))?;
        self.input.capabilities().ensure_reach(&monitor)?;
        Ok(image_to_desktop(&meta, p))
    }

    /// List the monitors: index, name, position and size in desktop pixels, scale factor, primary flag.
    #[tool(annotations(read_only_hint = true))]
    async fn list_monitors(&self) -> CallToolResult {
        let capture = self.capture.clone();
        finish(
            blocking(move || {
                let json = serde_json::to_string(&capture.monitors()?)
                    .map_err(|e| Error::Backend(e.to_string()))?;
                Ok(text(json))
            })
            .await,
        )
    }

    /// Take a screenshot of one monitor. Returns the image and its metadata. Click
    /// coordinates refer to the pixels of the most recent screenshot.
    #[tool(annotations(read_only_hint = true))]
    async fn screenshot(&self, Parameters(params): Parameters<ScreenshotParams>) -> CallToolResult {
        let capture = self.capture.clone();
        let max_long_edge = self.max_long_edge;
        let shot = blocking(move || {
            let index = match params.monitor {
                Some(i) => i,
                None => capture
                    .monitors()?
                    .iter()
                    .find(|m| m.primary)
                    .map_or(0, |m| m.index),
            };
            let shot = capture.capture(index)?;
            let image = fit_long_edge(shot.size, max_long_edge);
            let png = resize::resize_png(&shot.png, shot.size, image)?;
            let meta = ScreenshotMeta {
                monitor: shot.monitor.index,
                source: shot.monitor.rect,
                image,
            };
            Ok((png, meta))
        })
        .await;
        finish(shot.map(|(png, meta)| {
            *self.last_screenshot.lock().unwrap() = Some(meta);
            let (scale_x, scale_y) = meta.derived_scale();
            let meta_json = serde_json::json!({
                "monitor": meta.monitor,
                "source": meta.source,
                "image": meta.image,
                "derived": {"scale": {"x": scale_x, "y": scale_y}},
            });
            vec![
                ContentBlock::image(
                    base64::engine::general_purpose::STANDARD.encode(png),
                    "image/png",
                ),
                ContentBlock::text(meta_json.to_string()),
            ]
        }))
    }

    /// Move the mouse pointer to a position in the latest screenshot.
    #[tool]
    async fn mouse_move(&self, Parameters(p): Parameters<MoveParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                let to = this.locate(Point { x: p.x, y: p.y })?;
                this.input.mouse_move(to)?;
                Ok(text(format!("moved to desktop ({}, {})", to.x, to.y)))
            })
            .await,
        )
    }

    /// Click (or double/triple click) at a position in the latest screenshot, or at the
    /// current pointer position when no position is given.
    #[tool]
    async fn click(&self, Parameters(p): Parameters<ClickParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                let count = p.count.unwrap_or(1);
                if !(1..=3).contains(&count) {
                    return Err(Error::InvalidArgument("count must be 1, 2 or 3".into()));
                }
                let button: MouseButton = p.button.unwrap_or(Button::Left).into();
                let at = optional_point(p.x, p.y)?;
                let mut message = format!("clicked {button:?} x{count}");
                if let Some(at) = at {
                    let to = this.locate(at)?;
                    this.input.mouse_move(to)?;
                    message.push_str(&format!(" at desktop ({}, {})", to.x, to.y));
                }
                this.input.mouse_click(button, count)?;
                Ok(text(message))
            })
            .await,
        )
    }

    /// Press at one position of the latest screenshot, move, and release at another.
    #[tool]
    async fn drag(&self, Parameters(p): Parameters<DragParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                // Resolve both ends first so a bad target cannot leave a button held down.
                let from = this.locate(Point {
                    x: p.from_x,
                    y: p.from_y,
                })?;
                let to = this.locate(Point {
                    x: p.to_x,
                    y: p.to_y,
                })?;
                this.input.mouse_move(from)?;
                this.input.mouse_button(MouseButton::Left, true)?;
                let moved = this.input.mouse_move(to);
                let released = this.input.mouse_button(MouseButton::Left, false);
                moved.and(released)?;
                Ok(text(format!(
                    "dragged from desktop ({}, {}) to ({}, {})",
                    from.x, from.y, to.x, to.y
                )))
            })
            .await,
        )
    }

    /// Scroll the mouse wheel, optionally after moving to a position in the latest screenshot.
    #[tool]
    async fn scroll(&self, Parameters(p): Parameters<ScrollParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                let (dx, dy) = (p.dx.unwrap_or(0), p.dy.unwrap_or(0));
                if dx == 0 && dy == 0 {
                    return Err(Error::InvalidArgument("give dx and/or dy".into()));
                }
                if let Some(at) = optional_point(p.x, p.y)? {
                    this.input.mouse_move(this.locate(at)?)?;
                }
                this.input.scroll(dx, dy)?;
                Ok(text(format!("scrolled by ({dx}, {dy})")))
            })
            .await,
        )
    }

    /// Type text into whatever has keyboard focus.
    #[tool]
    async fn type_text(&self, Parameters(p): Parameters<TypeTextParams>) -> CallToolResult {
        let input = self.input.clone();
        finish(
            blocking(move || {
                input.type_text(&p.text)?;
                Ok(text(format!("typed {} characters", p.text.chars().count())))
            })
            .await,
        )
    }

    /// Press a key or key combination, e.g. `enter`, `ctrl+c`, `alt+f4`, `meta+d`.
    #[tool]
    async fn key(&self, Parameters(p): Parameters<KeyParams>) -> CallToolResult {
        let input = self.input.clone();
        finish(
            blocking(move || {
                let combo: KeyCombo = p.combo.parse()?;
                input.key(&combo)?;
                Ok(text(format!("pressed {combo}")))
            })
            .await,
        )
    }
}

#[tool_handler]
impl ServerHandler for ComputerUse {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "hid-computer-use-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Take a `screenshot` first (`list_monitors` shows the monitors). Mouse \
                 coordinates are pixels of the latest screenshot of that monitor.",
            )
    }
}

#[cfg(test)]
mod tests;
