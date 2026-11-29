//! The MCP server. It only talks to the backend traits in `computer-use-core`, so
//! any capture/input implementation (command, mock, future HID) can be plugged in.
//!
//! Failures of an operation (unknown monitor, unreachable monitor, backend error) are
//! returned as tool results with `isError` set, so the model sees them and can react.

use std::sync::{Arc, Mutex};

use base64::Engine;
use computer_use_core::{
    fit_long_edge, image_rect_to_source, image_to_desktop, CaptureBackend, Error, InputBackend,
    KeyCombo, MouseButton, Point, Rect, ScreenshotMeta, Size,
};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, ContentBlock, ElicitRequestParams, ElicitationAction, ElicitationSchema,
        Implementation, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool, tool_handler, tool_router, RoleServer, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;

pub mod config;
pub mod foreground;
pub mod ime;
mod no_input;
mod resize;
pub mod safety;

pub use no_input::NoInput;

/// Long edge, in pixels, that returned screenshots are downscaled to. Measured on a
/// 4K monitor: about 1 MB as lossless PNG and well under a second end to end.
pub const DEFAULT_MAX_LONG_EDGE: u32 = 1568;

#[derive(Clone)]
pub struct ComputerUse {
    capture: Arc<dyn CaptureBackend>,
    input: Arc<dyn InputBackend>,
    /// Other input backends, chosen with the `via` argument.
    alternatives: Arc<std::collections::BTreeMap<String, Arc<dyn InputBackend>>>,
    max_long_edge: u32,
    last_screenshot: Arc<Mutex<Option<ScreenshotMeta>>>,
    /// Key combinations that run only after a person confirms them (see `confirm_key`).
    confirm_keys: Arc<Vec<KeyCombo>>,
    /// Key combinations that are always refused. The backend wrapper (`SafeInput`) refuses
    /// them too; the server needs the list as well, so that nobody is asked about a key
    /// that would be refused anyway.
    blocked_keys: Arc<Vec<KeyCombo>>,
    /// Where `ime_state` reads the focused window's IME state from, when there is a way to.
    ime: Option<Arc<dyn ime::ImeSource>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenshotParams {
    /// Monitor index from `list_monitors`. Defaults to the primary monitor.
    pub monitor: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ZoomParams {
    /// Left edge of the region, in pixels of the latest screenshot.
    pub x: i32,
    /// Top edge of the region, in pixels of the latest screenshot.
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WaitParams {
    /// How long to wait, in seconds (at most 30).
    pub seconds: f64,
}

/// What to do after an action, so the model can see its effect without a separate call.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct After {
    /// Wait this many milliseconds after the action (at most 10000), e.g. for a window to
    /// open. Defaults to 0.
    pub settle_ms: Option<u32>,
    /// Also return a fresh screenshot of the same monitor, taken after `settle_ms`. Click
    /// coordinates then refer to it. Defaults to false.
    pub return_screenshot: Option<bool>,
    /// Which input backend to use, when the server was configured with alternatives (see the
    /// `input_alternatives` of the profile). Leave it out for the default. `default` names the
    /// default explicitly. The server never switches by itself.
    pub via: Option<String>,
}

/// How long a person has to answer a confirmation before it counts as a refusal.
pub const CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The most wheel notches one `scroll` call may ask for in each direction. Real scrolling
/// is a few notches; a larger number is almost certainly a slip of a few digits, and a
/// device must not spend minutes carrying it out. The call is refused rather than shortened,
/// so the model is never told it scrolled further than it did.
pub const MAX_SCROLL_NOTCHES: i32 = 200;

/// The longest `settle_ms` accepted.
pub const MAX_SETTLE_MS: u32 = 10_000;

impl After {
    fn validate(&self) -> Result<(), Error> {
        match self.settle_ms {
            Some(ms) if ms > MAX_SETTLE_MS => Err(Error::InvalidArgument(format!(
                "settle_ms must be at most {MAX_SETTLE_MS}"
            ))),
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveParams {
    /// Horizontal position in pixels of the latest screenshot.
    pub x: i32,
    /// Vertical position in pixels of the latest screenshot.
    pub y: i32,
    #[serde(flatten)]
    pub after: After,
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
    #[serde(flatten)]
    pub after: After,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DragParams {
    pub from_x: i32,
    pub from_y: i32,
    pub to_x: i32,
    pub to_y: i32,
    #[serde(flatten)]
    pub after: After,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScrollParams {
    /// Scroll at this position (latest screenshot pixels). Give both x and y, or
    /// neither to scroll where the pointer already is.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// Wheel steps; positive scrolls right. At most 200 in either direction per call.
    pub dx: Option<i32>,
    /// Wheel steps; positive scrolls down. At most 200 in either direction per call.
    pub dy: Option<i32>,
    #[serde(flatten)]
    pub after: After,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TypeTextParams {
    /// The text to type, as is.
    pub text: String,
    #[serde(flatten)]
    pub after: After,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyParams {
    /// A key or combination such as `enter`, `ctrl+c`, `alt+f4`, `ctrl+shift+t`, `meta+d`.
    pub combo: String,
    #[serde(flatten)]
    pub after: After,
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

/// The longest wait the `wait` tool accepts.
pub const MAX_WAIT_SECS: f64 = 30.0;

/// The image and the text metadata block a screenshot-like result consists of. The metadata
/// has the integer `source` and `image` sizes as the authority and `derived` for reference.
fn picture(png: Vec<u8>, meta: &ScreenshotMeta) -> Vec<ContentBlock> {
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
            alternatives: Arc::default(),
            max_long_edge: DEFAULT_MAX_LONG_EDGE,
            last_screenshot: Arc::default(),
            confirm_keys: Arc::default(),
            blocked_keys: Arc::default(),
            ime: None,
        }
    }

    /// Gives `ime_state` a way to read the IME state of the focused window (on the target machine).
    pub fn with_ime_source(mut self, source: Arc<dyn ime::ImeSource>) -> Self {
        self.ime = Some(source);
        self
    }

    /// Adds an input backend that a call can choose with `via = name`. `default` is reserved
    /// for the backend given to [`Self::new`].
    pub fn with_alternative(mut self, name: &str, input: Arc<dyn InputBackend>) -> Self {
        let mut all = (*self.alternatives).clone();
        all.insert(name.to_string(), input);
        self.alternatives = Arc::new(all);
        self
    }

    /// The input backend a call asked for: the default unless `via` names another. An unknown
    /// name is an error that lists the choices; there is never a silent fallback, because a
    /// different backend can act differently (what it reaches, what a click does).
    fn backend(&self, after: &After) -> Result<Arc<dyn InputBackend>, Error> {
        match after.via.as_deref() {
            None | Some("default") => Ok(self.input.clone()),
            Some(name) => self.alternatives.get(name).cloned().ok_or_else(|| {
                let mut names = vec!["default".to_string()];
                names.extend(self.alternatives.keys().cloned());
                Error::InvalidArgument(format!(
                    "no input backend called {name:?}; choose one of: {}",
                    names.join(", ")
                ))
            }),
        }
    }

    /// The combinations the backend wrapper refuses outright. A blocked combination is never
    /// put to a person, even if it is also on the confirmation list.
    pub fn with_blocked_keys(mut self, keys: Vec<KeyCombo>) -> Self {
        self.blocked_keys = Arc::new(keys);
        self
    }

    /// Key combinations that need a person's confirmation before they are pressed. The
    /// confirmation is asked through the MCP client (elicitation); a client that cannot be
    /// asked, a refusal, a cancellation and a timeout all mean the key is not pressed.
    pub fn with_confirm_keys(mut self, keys: Vec<KeyCombo>) -> Self {
        self.confirm_keys = Arc::new(keys);
        self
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
    fn locate(&self, input: &dyn InputBackend, p: Point) -> Result<Point, Error> {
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
        input.capabilities().ensure_reach(&monitor)?;
        Ok(image_to_desktop(&meta, p))
    }

    /// Captures a monitor (`None` = the primary one), downscales it, and makes it the latest
    /// screenshot. Returns the image and metadata blocks.
    fn grab(&self, monitor: Option<usize>) -> Result<Vec<ContentBlock>, Error> {
        let index = match monitor {
            Some(i) => i,
            None => self
                .capture
                .monitors()?
                .iter()
                .find(|m| m.primary)
                .map_or(0, |m| m.index),
        };
        let shot = self.capture.capture(index)?;
        let image = fit_long_edge(shot.size, self.max_long_edge);
        let png = resize::crop_and_resize_png(&shot.png, shot.size, None, image)?;
        let meta = ScreenshotMeta {
            monitor: shot.monitor.index,
            source: shot.monitor.rect,
            image,
        };
        *self.last_screenshot.lock().unwrap() = Some(meta);
        Ok(picture(png, &meta))
    }

    /// Finishes an action: waits `settle_ms` and, if asked, appends a fresh screenshot of
    /// the monitor the model was looking at.
    fn report(
        &self,
        after: &After,
        mut content: Vec<ContentBlock>,
    ) -> Result<Vec<ContentBlock>, Error> {
        if let Some(ms) = after.settle_ms.filter(|ms| *ms > 0) {
            std::thread::sleep(std::time::Duration::from_millis(ms as u64));
        }
        if after.return_screenshot == Some(true) {
            let monitor = self.last_screenshot().map(|m| m.monitor);
            content.extend(self.grab(monitor)?);
        }
        Ok(content)
    }

    /// Asks a person whether `combo` may be pressed. `Ok(())` only for a clear yes.
    async fn confirm_key(
        &self,
        ctx: &RequestContext<RoleServer>,
        combo: &KeyCombo,
    ) -> Result<(), Error> {
        let can_ask = ctx
            .client_capabilities()
            .is_some_and(|c| c.elicitation.is_some());
        if !can_ask {
            return Err(Error::Blocked(format!(
                "{combo} needs a person's confirmation, but this MCP client cannot be asked \
                 (it does not support elicitation). Remove it from confirm_keys in the \
                 profile's safety settings to allow it without asking, or add it to blocked_keys \
                 to refuse it."
            )));
        }
        let schema = ElicitationSchema::builder()
            .required_bool_property("approve", |b| {
                b.description("Tick to let the model press this key combination")
            })
            .build()
            .map_err(|e| Error::Backend(format!("cannot build the confirmation form: {e}")))?;
        let request = ElicitRequestParams::FormElicitationParams {
            meta: None,
            message: format!(
                "The model wants to press {combo}, which is on the confirmation list. Allow it?"
            ),
            requested_schema: schema,
        };
        let answer = ctx
            .peer
            .create_elicitation_with_timeout(request, Some(CONFIRM_TIMEOUT))
            .await;
        match answer {
            Ok(result)
                if result.action == ElicitationAction::Accept
                    && result
                        .content
                        .as_ref()
                        .and_then(|c| c.get("approve"))
                        .and_then(serde_json::Value::as_bool)
                        == Some(true) =>
            {
                Ok(())
            }
            Ok(_) => Err(Error::Blocked(format!(
                "{combo} was not confirmed by the person, so it was not pressed"
            ))),
            Err(e) => Err(Error::Blocked(format!(
                "{combo} could not be confirmed ({e}), so it was not pressed"
            ))),
        }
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

    /// Whether the input method (IME) of the window that has the keyboard focus is on, as JSON:
    /// `{"ime":"on"|"off"|"unknown","conversion":n}`. Look before typing Japanese: the
    /// `zenkakuhankaku` key only toggles the IME, so what it does depends on the state it finds.
    /// `unknown` means it could not be read (a window without an IME, an app that keeps its own
    /// state); `conversion` is the system's raw conversion mode when it gives one. An error means
    /// this setup has no way to read it. For a window that takes its input through the newer
    /// interface only (the text box of the new Windows Notepad) the state is read from the taskbar's
    /// input indicator (`A` or `あ`), which has to be showing on the primary taskbar, and there is no
    /// `conversion`; if the indicator cannot be read the answer is `unknown` with a hint. An app of
    /// that kind that is not recognised can still read as `off` while the IME is on, so when it
    /// matters, type a letter and look (`zoom`): a Japanese IME turns `ka` into か.
    #[tool(annotations(read_only_hint = true))]
    async fn ime_state(&self) -> CallToolResult {
        let Some(source) = self.ime.clone() else {
            return finish(Err(Error::Backend(
                "this setup cannot read the IME state (the profile has no ime_command, and its input is not the sendinput helper)".into(),
            )));
        };
        finish(blocking(move || Ok(text(source.state()?.to_json().to_string()))).await)
    }

    /// Take a screenshot of one monitor. Returns the image and its metadata. Click
    /// coordinates refer to the pixels of the most recent screenshot.
    #[tool(annotations(read_only_hint = true))]
    async fn screenshot(&self, Parameters(params): Parameters<ScreenshotParams>) -> CallToolResult {
        let this = self.clone();
        finish(blocking(move || this.grab(params.monitor)).await)
    }

    /// Look closely at a region of the latest screenshot: it is captured again and cropped at
    /// full resolution. Returns the image and its metadata; click coordinates then refer to
    /// this zoomed image, like after any screenshot.
    #[tool(annotations(read_only_hint = true))]
    async fn zoom(&self, Parameters(p): Parameters<ZoomParams>) -> CallToolResult {
        let this = self.clone();
        let zoomed = blocking(move || {
            let latest = this.last_screenshot().ok_or_else(|| {
                Error::InvalidArgument("take a screenshot first: zoom works on its pixels".into())
            })?;
            let region = Rect {
                x: p.x,
                y: p.y,
                width: p.width,
                height: p.height,
            };
            let source = image_rect_to_source(&latest, region).ok_or_else(|| {
                Error::InvalidArgument(format!(
                    "the region is outside the latest screenshot ({}x{} pixels)",
                    latest.image.width, latest.image.height
                ))
            })?;
            let shot = this.capture.capture(latest.monitor)?;
            if shot.size != latest.source_size() {
                return Err(Error::Backend(format!(
                    "monitor {} changed size since the screenshot ({}x{} -> {}x{}); take a new screenshot",
                    latest.monitor,
                    latest.source.width,
                    latest.source.height,
                    shot.size.width,
                    shot.size.height
                )));
            }
            // The capture is the whole monitor; the crop is relative to its top-left.
            let crop = Rect {
                x: source.x - latest.source.x,
                y: source.y - latest.source.y,
                width: source.width,
                height: source.height,
            };
            let image = fit_long_edge(
                Size {
                    width: crop.width,
                    height: crop.height,
                },
                this.max_long_edge,
            );
            let png = resize::crop_and_resize_png(&shot.png, shot.size, Some(crop), image)?;
            let meta = ScreenshotMeta {
                monitor: latest.monitor,
                source,
                image,
            };
            *this.last_screenshot.lock().unwrap() = Some(meta);
            Ok(picture(png, &meta))
        })
        .await;
        finish(zoomed)
    }

    /// Wait for the screen to settle (up to 30 seconds), e.g. after opening something.
    #[tool(annotations(read_only_hint = true))]
    async fn wait(&self, Parameters(p): Parameters<WaitParams>) -> CallToolResult {
        if !(p.seconds.is_finite() && (0.0..=MAX_WAIT_SECS).contains(&p.seconds)) {
            return finish(Err(Error::InvalidArgument(format!(
                "seconds must be between 0 and {MAX_WAIT_SECS}"
            ))));
        }
        tokio::time::sleep(std::time::Duration::from_secs_f64(p.seconds)).await;
        finish(Ok(text(format!("waited {} seconds", p.seconds))))
    }

    /// Move the mouse pointer to a position in the latest screenshot.
    #[tool]
    async fn mouse_move(&self, Parameters(p): Parameters<MoveParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                p.after.validate()?;
                let input = this.backend(&p.after)?;
                let to = this.locate(&*input, Point { x: p.x, y: p.y })?;
                input.mouse_move(to)?;
                this.report(
                    &p.after,
                    text(format!("moved to desktop ({}, {})", to.x, to.y)),
                )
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
                p.after.validate()?;
                let input = this.backend(&p.after)?;
                let count = p.count.unwrap_or(1);
                if !(1..=3).contains(&count) {
                    return Err(Error::InvalidArgument("count must be 1, 2 or 3".into()));
                }
                let button: MouseButton = p.button.unwrap_or(Button::Left).into();
                let at = optional_point(p.x, p.y)?;
                let mut message = format!("clicked {button:?} x{count}");
                if let Some(at) = at {
                    let to = this.locate(&*input, at)?;
                    input.mouse_move(to)?;
                    message.push_str(&format!(" at desktop ({}, {})", to.x, to.y));
                }
                input.mouse_click(button, count)?;
                this.report(&p.after, text(message))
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
                p.after.validate()?;
                let input = this.backend(&p.after)?;
                // Resolve both ends first so a bad target cannot leave a button held down.
                let from = this.locate(
                    &*input,
                    Point {
                        x: p.from_x,
                        y: p.from_y,
                    },
                )?;
                let to = this.locate(
                    &*input,
                    Point {
                        x: p.to_x,
                        y: p.to_y,
                    },
                )?;
                input.mouse_move(from)?;
                input.mouse_button(MouseButton::Left, true)?;
                let moved = input.mouse_move(to);
                let released = input.mouse_button(MouseButton::Left, false);
                moved.and(released)?;
                this.report(
                    &p.after,
                    text(format!(
                        "dragged from desktop ({}, {}) to ({}, {})",
                        from.x, from.y, to.x, to.y
                    )),
                )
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
                p.after.validate()?;
                let input = this.backend(&p.after)?;
                let (dx, dy) = (p.dx.unwrap_or(0), p.dy.unwrap_or(0));
                if dx == 0 && dy == 0 {
                    return Err(Error::InvalidArgument("give dx and/or dy".into()));
                }
                if dx.unsigned_abs() > MAX_SCROLL_NOTCHES as u32
                    || dy.unsigned_abs() > MAX_SCROLL_NOTCHES as u32
                {
                    return Err(Error::InvalidArgument(format!(
                        "scroll at most {MAX_SCROLL_NOTCHES} notches per call in each direction \
                         (got dx={dx}, dy={dy}); call scroll again for more"
                    )));
                }
                if let Some(at) = optional_point(p.x, p.y)? {
                    input.mouse_move(this.locate(&*input, at)?)?;
                }
                input.scroll(dx, dy)?;
                this.report(&p.after, text(format!("scrolled by ({dx}, {dy})")))
            })
            .await,
        )
    }

    /// Type text into whatever has keyboard focus.
    #[tool]
    async fn type_text(&self, Parameters(p): Parameters<TypeTextParams>) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                p.after.validate()?;
                let input = this.backend(&p.after)?;
                input.type_text(&p.text)?;
                this.report(
                    &p.after,
                    text(format!("typed {} characters", p.text.chars().count())),
                )
            })
            .await,
        )
    }

    /// Press a key or key combination, e.g. `enter`, `ctrl+c`, `alt+f4`, `meta+d`.
    #[tool]
    async fn key(
        &self,
        Parameters(p): Parameters<KeyParams>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        // Parse and validate first, so a bad request never bothers a person.
        let combo = match p
            .after
            .validate()
            .and_then(|()| Ok(p.combo.parse::<KeyCombo>()?))
        {
            Ok(combo) => combo,
            Err(e) => return finish(Err(e)),
        };
        let input = match self.backend(&p.after) {
            Ok(input) => input,
            Err(e) => return finish(Err(e)),
        };
        // Blocked wins: the backend refuses it, and asking first would be a pointless question.
        if self.confirm_keys.contains(&combo) && !self.blocked_keys.contains(&combo) {
            if let Err(e) = self.confirm_key(&ctx, &combo).await {
                return finish(Err(e));
            }
        }
        let this = self.clone();
        finish(
            blocking(move || {
                input.key(&combo)?;
                this.report(&p.after, text(format!("pressed {combo}")))
            })
            .await,
        )
    }
}

impl ComputerUse {
    #[doc(hidden)]
    pub fn instructions_for_tests(&self) -> String {
        self.instructions()
    }

    fn instructions(&self) -> String {
        let mut text =
            "Take a `screenshot` first (`list_monitors` shows the monitors); `zoom` looks \
                        closer at a region. Mouse coordinates are pixels of the latest screenshot \
                        or zoom."
                .to_string();
        if !self.alternatives.is_empty() {
            let names: Vec<&str> = self.alternatives.keys().map(String::as_str).collect();
            text.push_str(&format!(
                " Input tools use the default input backend; the optional `via` argument picks \
                 another one ({}). A backend reaches different things (a software one cannot \
                 reach the UAC prompt or the sign-in screen); nothing switches by itself.",
                names.join(", ")
            ));
        }
        if self.ime.is_some() {
            text.push_str(
                " To type Japanese, press the IME keys (`zenkakuhankaku` toggles the IME, \
                 `eisu` and `henkan` may set it, depending on the person's IME settings) and \
                 check with `ime_state` rather than assuming what a key did.",
            );
        }
        text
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
            .with_instructions(self.instructions())
    }
}

#[cfg(test)]
mod tests;
