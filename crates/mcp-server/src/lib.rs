//! The MCP server. It only talks to the backend traits in `computer-use-core`, so
//! any capture/input implementation (command, mock, future HID) can be plugged in.
//!
//! Failures of an operation (unknown monitor, unreachable monitor, backend error) are
//! returned as tool results with `isError` set, so the model sees them and can react.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use computer_use_core::{
    fit_long_edge, image_rect_to_source, image_to_desktop, AccessibilityBackend, CaptureBackend,
    Error, InputBackend, KeyCombo, MouseButton, Point, Rect, ScreenshotMeta, Size, UiNode,
    UiRequest, UiTree,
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

pub mod accessibility;
pub mod batch;
pub mod config;
mod doctor;
pub mod foreground;
pub mod ime;
mod no_input;
mod resize;
pub mod safety;
pub mod shared;
pub mod window_list;

pub use no_input::NoInput;

/// Long edge, in pixels, that returned screenshots are downscaled to. Measured on a
/// 4K monitor: about 1 MB as lossless PNG and well under a second end to end.
pub const DEFAULT_MAX_LONG_EDGE: u32 = 1568;

/// How long an action waits for another client's action to end before it fails (see `ComputerUse::session`).
pub const DEFAULT_LEASE_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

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
    /// Where `ui_tree` reads the UI tree from, when there is a way to.
    accessibility: Option<Arc<dyn AccessibilityBackend>>,
    /// The latest UI tree and its id: what `element_index` refers to.
    ui_snapshot: Arc<Mutex<Option<(u64, UiTree)>>>,
    /// Where `list_windows` reads the windows from, when there is a way to.
    windows: Option<Arc<dyn window_list::WindowLister>>,
    next_snapshot_id: Arc<AtomicU64>,
    /// Held for the whole of an action (a click, a drag, a batch, ...): with several clients on one server, one of
    /// them at a time drives the input, so that a drag is not cut in two by another client's click.
    input_gate: Arc<tokio::sync::Mutex<()>>,
    /// How long a client waits for the gate before it is told that another client has the input.
    lease_wait: std::time::Duration,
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
    /// open. Defaults to 0, or to 100 with `include_tree`: an application has not updated its
    /// UI tree the instant after it has changed its window (measured: a tree read at once still
    /// showed the old window, and 50 ms was enough for one that updates at once), and one that
    /// changes after a delay needs a `settle_ms` longer than the delay. Pass 0 to read at once.
    pub settle_ms: Option<u32>,
    /// Also return a fresh screenshot of the same monitor, taken after `settle_ms`. Click
    /// coordinates then refer to it. Defaults to false.
    pub return_screenshot: Option<bool>,
    /// Also return the UI tree read after the action (what `ui_tree` returns, for the focused
    /// application), and make it the latest snapshot: `element_index` values then come from it.
    /// Refused before anything is sent when this setup cannot read the UI tree. If only reading
    /// the tree fails, the action still happened and the error comes back in place of the tree.
    /// Defaults to false.
    pub include_tree: Option<bool>,
    /// With `include_tree`: read at most this many nodes (default 300, at most 2000).
    pub tree_max_nodes: Option<usize>,
    /// Which input backend to use, when the server was configured with alternatives (see the
    /// `input_alternatives` of the profile). Leave it out for the default. `default` names the
    /// default explicitly. The server never switches by itself.
    pub via: Option<String>,
}

/// What a person said to a question put through the MCP client.
pub(crate) enum Asked {
    Yes,
    /// A refusal, a cancellation, or the box left unticked.
    No,
    /// The client does not support elicitation.
    CannotAsk,
    /// The question could not be put or answered (a timeout, a broken connection).
    Failed(String),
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

/// The wait after an action when the UI tree is asked for (`include_tree`) and no `settle_ms` was given.
pub const DEFAULT_TREE_SETTLE_MS: u32 = 100;

/// Checks that the input backend reaches a monitor. A backend that cannot be used at all (a helper whose permission
/// dialog was declined) gives that reason: "cannot reach monitor" would send the model looking at its monitors.
fn reach(input: &dyn InputBackend, monitor: &computer_use_core::Monitor) -> Result<(), Error> {
    input
        .capabilities()
        .ensure_reach(monitor)
        .map_err(|e| match input.unavailable() {
            Some(why) => Error::Backend(why),
            None => e,
        })
}

impl After {
    /// How long to wait after the action: `settle_ms` when given, else [`DEFAULT_TREE_SETTLE_MS`] if the UI tree is
    /// asked for, else nothing.
    pub fn settle(&self) -> u32 {
        match (self.settle_ms, self.include_tree) {
            (Some(ms), _) => ms,
            (None, Some(true)) => DEFAULT_TREE_SETTLE_MS,
            (None, _) => 0,
        }
    }

    fn validate(&self) -> Result<(), Error> {
        match self.settle_ms {
            Some(ms) if ms > MAX_SETTLE_MS => Err(Error::InvalidArgument(format!(
                "settle_ms must be at most {MAX_SETTLE_MS}"
            ))),
            _ if self
                .tree_max_nodes
                .is_some_and(|n| !(1..=MAX_UI_NODES).contains(&n)) =>
            {
                Err(Error::InvalidArgument(format!(
                    "tree_max_nodes must be between 1 and {MAX_UI_NODES}"
                )))
            }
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
    /// Click the centre of this element of the latest `ui_tree` instead of a position. Not
    /// together with x and y.
    pub element_index: Option<u32>,
    /// The `snapshot_id` the `element_index` came from. If a later `ui_tree` replaced that
    /// snapshot the click is refused, because the index could name another element by now.
    pub snapshot_id: Option<u64>,
    /// Defaults to left.
    pub button: Option<Button>,
    /// 1 for a click, 2 for a double click, 3 for a triple click. Defaults to 1.
    pub count: Option<u8>,
    #[serde(flatten)]
    pub after: After,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListWindowsParams {
    /// Only windows whose title, executable file name or window class contains this
    /// (case-insensitive).
    pub query: Option<String>,
    /// Only the window that has the keyboard focus. Defaults to false.
    pub focused_only: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UiTreeParams {
    /// Only the application or window whose name contains this (case-insensitive). Defaults
    /// to the application that has the focus.
    pub app: Option<String>,
    /// Only elements whose name, description or value contains this (case-insensitive).
    pub query: Option<String>,
    /// Only elements whose role contains this (case-insensitive), e.g. `button`.
    pub role: Option<String>,
    /// Read at most this many nodes (default 300, at most 2000).
    pub max_nodes: Option<usize>,
}

/// The default and the largest `max_nodes` of `ui_tree`.
pub const DEFAULT_UI_NODES: usize = 300;
pub const MAX_UI_NODES: usize = 2000;

fn contains_ci(haystack: Option<&str>, needle: &str) -> bool {
    haystack.is_some_and(|h| h.to_lowercase().contains(&needle.to_lowercase()))
}

fn ui_node_json(node: &UiNode) -> serde_json::Value {
    let mut json = serde_json::json!({"index": node.index, "role": node.role});
    if let Some(parent) = node.parent {
        json["parent"] = parent.into();
    }
    if let Some(name) = &node.name {
        json["name"] = name.as_str().into();
    }
    if let Some(value) = &node.value {
        json["value"] = value.as_str().into();
    }
    if !node.states.is_empty() {
        json["states"] = node.states.clone().into();
    }
    if !node.actions.is_empty() {
        json["actions"] = node.actions.clone().into();
    }
    if let Some(bounds) = node.bounds {
        json["bounds"] = serde_json::json!(bounds);
    }
    json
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
            accessibility: None,
            ui_snapshot: Arc::default(),
            windows: None,
            next_snapshot_id: Arc::new(AtomicU64::new(1)),
            input_gate: Arc::default(),
            lease_wait: DEFAULT_LEASE_WAIT,
        }
    }

    /// A copy for one more client of a server that several clients share: the backends, the safeguards (rate limits,
    /// the stop file, confirm and blocked keys) and the input gate are the same, and what a client has seen is its own
    /// (its latest screenshot, which coordinates refer to, and its UI snapshot, which `element_index` refers to).
    pub fn session(&self) -> Self {
        let mut session = self.clone();
        session.last_screenshot = Arc::default();
        session.ui_snapshot = Arc::default();
        session
    }

    /// How long an action waits for another client's action before it fails.
    pub fn with_lease_wait(mut self, wait: std::time::Duration) -> Self {
        self.lease_wait = wait;
        self
    }

    /// The input, for the length of one action. With one client this never waits. With several, the others wait their
    /// turn, and a client that waits longer than the lease wait is told so instead of being kept for ever.
    pub(crate) async fn lease(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, Error> {
        match tokio::time::timeout(self.lease_wait, self.input_gate.clone().lock_owned()).await {
            Ok(guard) => Ok(guard),
            Err(_) => Err(Error::Backend(format!(
                "another client is using the input (waited {} s); try again",
                self.lease_wait.as_secs_f64()
            ))),
        }
    }

    /// Gives `list_windows` a way to read the windows of the target machine.
    pub fn with_window_lister(mut self, lister: Arc<dyn window_list::WindowLister>) -> Self {
        self.windows = Some(lister);
        self
    }

    /// Gives `ui_tree` (and `click` by `element_index`) a way to read the UI tree of the target.
    pub fn with_accessibility(mut self, backend: Arc<dyn AccessibilityBackend>) -> Self {
        self.accessibility = Some(backend);
        self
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
        // Every input tool asks for its backend before it sends anything, so this is where a
        // request for the tree that cannot be met is refused instead of failing after the action.
        if after.include_tree == Some(true) && self.accessibility.is_none() {
            return Err(Error::InvalidArgument(
                "include_tree needs the UI tree, which this setup cannot read (the profile has no accessibility_command)"
                    .into(),
            ));
        }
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
        reach(input, &monitor)?;
        Ok(image_to_desktop(&meta, p))
    }

    /// Checks that a desktop position is on a monitor the input backend can reach.
    fn reach_desktop(&self, input: &dyn InputBackend, p: Point) -> Result<(), Error> {
        let monitor = self
            .capture
            .monitors()?
            .into_iter()
            .find(|m| {
                let r = m.rect;
                p.x >= r.x
                    && i64::from(p.x) < i64::from(r.x) + i64::from(r.width)
                    && p.y >= r.y
                    && i64::from(p.y) < i64::from(r.y) + i64::from(r.height)
            })
            .ok_or_else(|| {
                Error::InvalidArgument(format!(
                    "the element is at desktop ({}, {}), which is outside every monitor",
                    p.x, p.y
                ))
            })?;
        reach(input, &monitor)
    }

    /// The centre of an element of the latest `ui_tree`, in desktop pixels. Refuses a snapshot
    /// that a later `ui_tree` replaced, and an element that cannot be clicked, so that nothing
    /// is sent to a position that was only guessed.
    fn element_center(&self, index: u32, snapshot_id: Option<u64>) -> Result<Point, Error> {
        let guard = self.ui_snapshot.lock().unwrap();
        let Some((id, tree)) = guard.as_ref() else {
            return Err(Error::InvalidArgument(
                "call ui_tree first: element_index refers to its latest result".into(),
            ));
        };
        if snapshot_id.is_some_and(|given| given != *id) {
            return Err(Error::InvalidArgument(format!(
                "snapshot {} was replaced by snapshot {id}; call ui_tree again and use the new indices",
                snapshot_id.unwrap_or_default()
            )));
        }
        let node = tree.nodes.get(index as usize).ok_or_else(|| {
            Error::InvalidArgument(format!(
                "no element {index} in snapshot {id} ({} elements)",
                tree.nodes.len()
            ))
        })?;
        if node.is_covered() {
            return Err(Error::InvalidArgument(format!(
                "element {index} ({}) is covered: another window is on top of its centre, so a click \
                 would land on that window. Bring the element's window to the front first (click a \
                 part of it that shows), then call ui_tree again",
                node.role
            )));
        }
        if node.is_unavailable() {
            return Err(Error::InvalidArgument(format!(
                "element {index} ({}) is {}",
                node.role,
                node.states.join(", ")
            )));
        }
        node.center().ok_or_else(|| {
            Error::InvalidArgument(format!(
                "element {index} ({}) has no position on screen; use another element or the screenshot",
                node.role
            ))
        })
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

    /// Reads the UI tree, makes it the latest snapshot and returns what the model sees:
    /// `{"snapshot_id", "total", "truncated", "nodes"}`. `query` and `role` only filter `nodes`.
    fn read_ui_tree(
        &self,
        app: Option<String>,
        query: Option<String>,
        role: Option<String>,
        max_nodes: usize,
    ) -> Result<serde_json::Value, Error> {
        let backend = self.accessibility.clone().ok_or_else(|| {
            Error::Backend(
                "this setup cannot read the UI tree (the profile has no accessibility_command)"
                    .into(),
            )
        })?;
        if !(1..=MAX_UI_NODES).contains(&max_nodes) {
            return Err(Error::InvalidArgument(format!(
                "max_nodes must be between 1 and {MAX_UI_NODES}"
            )));
        }
        let tree = backend.snapshot(&UiRequest { app, max_nodes })?;
        tree.validate()?;
        let shown: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .filter(|n| {
                query.as_deref().is_none_or(|q| {
                    contains_ci(n.name.as_deref(), q)
                        || contains_ci(n.description.as_deref(), q)
                        || contains_ci(n.value.as_deref(), q)
                }) && role
                    .as_deref()
                    .is_none_or(|r| contains_ci(Some(&n.role), r))
            })
            .map(ui_node_json)
            .collect();
        let id = self.next_snapshot_id.fetch_add(1, Ordering::Relaxed);
        let result = serde_json::json!({
            "snapshot_id": id,
            "total": tree.nodes.len(),
            "truncated": tree.truncated,
            "nodes": shown,
        });
        *self.ui_snapshot.lock().unwrap() = Some((id, tree));
        Ok(result)
    }

    /// Finishes an action: waits `settle_ms` and, if asked, appends a fresh screenshot of
    /// the monitor the model was looking at.
    fn report(
        &self,
        after: &After,
        mut content: Vec<ContentBlock>,
    ) -> Result<Vec<ContentBlock>, Error> {
        if let Some(ms) = Some(after.settle()).filter(|ms| *ms > 0) {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(ms)));
        }
        if after.return_screenshot == Some(true) {
            let monitor = self.last_screenshot().map(|m| m.monitor);
            content.extend(self.grab(monitor)?);
        }
        if after.include_tree == Some(true) {
            // The action has happened: a tree that cannot be read is reported, not an error.
            let tree = self.read_ui_tree(
                None,
                None,
                None,
                after.tree_max_nodes.unwrap_or(DEFAULT_UI_NODES),
            );
            content.extend(text(match tree {
                Ok(tree) => serde_json::json!({ "ui_tree": tree }).to_string(),
                Err(e) => serde_json::json!({ "ui_tree_error": e.to_string() }).to_string(),
            }));
        }
        Ok(content)
    }

    /// Asks a person a yes/no question through the MCP client (elicitation), with a checkbox that
    /// has to be ticked. The question is a form, so a client that cannot show one is `CannotAsk`.
    pub(crate) async fn ask_person(
        &self,
        ctx: &RequestContext<RoleServer>,
        message: String,
        checkbox: &str,
    ) -> Result<Asked, Error> {
        let can_ask = ctx
            .client_capabilities()
            .is_some_and(|c| c.elicitation.is_some());
        if !can_ask {
            return Ok(Asked::CannotAsk);
        }
        let schema = ElicitationSchema::builder()
            .required_bool_property("approve", |b| b.description(checkbox.to_string()))
            .build()
            .map_err(|e| Error::Backend(format!("cannot build the confirmation form: {e}")))?;
        let request = ElicitRequestParams::FormElicitationParams {
            meta: None,
            message,
            requested_schema: schema,
        };
        let answer = ctx
            .peer
            .create_elicitation_with_timeout(request, Some(CONFIRM_TIMEOUT))
            .await;
        Ok(match answer {
            Ok(result)
                if result.action == ElicitationAction::Accept
                    && result
                        .content
                        .as_ref()
                        .and_then(|c| c.get("approve"))
                        .and_then(serde_json::Value::as_bool)
                        == Some(true) =>
            {
                Asked::Yes
            }
            Ok(_) => Asked::No,
            Err(e) => Asked::Failed(e.to_string()),
        })
    }

    /// Asks a person whether `combo` may be pressed. `Ok(())` only for a clear yes.
    async fn confirm_key(
        &self,
        ctx: &RequestContext<RoleServer>,
        combo: &KeyCombo,
    ) -> Result<(), Error> {
        let message = format!(
            "The model wants to press {combo}, which is on the confirmation list. Allow it?"
        );
        match self
            .ask_person(
                ctx,
                message,
                "Tick to let the model press this key combination",
            )
            .await?
        {
            Asked::Yes => Ok(()),
            Asked::CannotAsk => Err(Error::Blocked(format!(
                "{combo} needs a person's confirmation, but this MCP client cannot be asked \
                 (it does not support elicitation). Remove it from confirm_keys in the \
                 profile's safety settings to allow it without asking, or add it to blocked_keys \
                 to refuse it."
            ))),
            Asked::No => Err(Error::Blocked(format!(
                "{combo} was not confirmed by the person, so it was not pressed"
            ))),
            Asked::Failed(e) => Err(Error::Blocked(format!(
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

    /// Check that this setup works, without sending any input: the capture backend and its
    /// monitors, what each input backend reaches (and whether the USB device answers, whether the
    /// stop file is engaged, whether the focused window is allowed), and the helpers on the target
    /// (IME, window list, UI tree). Returns `{"ok", "summary", "checks":[{"name","status","detail"}]}`
    /// with `status` one of `ok`, `warn`, `fail` and `off` (not set up). Call it when something
    /// does not work, before guessing why.
    #[tool(annotations(read_only_hint = true))]
    async fn doctor(&self) -> CallToolResult {
        let this = self.clone();
        finish(
            blocking(move || {
                let checks = this.run_checks();
                Ok(text(doctor::report(&checks).to_string()))
            })
            .await,
        )
    }

    /// List the windows of the target machine: `id`, `pid`, `title`, executable `path`, window
    /// `class`, `bounds` (desktop pixels; none for a minimized window, which is nowhere on screen),
    /// `focused`, `minimized` and `elevated` (an administrator
    /// process; its UI cannot be read through `ui_tree`). Look here to see which windows exist and
    /// which one has the focus, before you click: a screenshot does not say. The order is the
    /// system's own, not necessarily front to back. An error means this setup has no way to read it.
    #[tool(annotations(read_only_hint = true))]
    async fn list_windows(&self, Parameters(p): Parameters<ListWindowsParams>) -> CallToolResult {
        let this = self.clone();
        finish(blocking(move || this.exec_list_windows(p)).await)
    }

    /// Read the UI tree of the focused application (or `app`) from the accessibility API: roles,
    /// names, states, actions and where each element is (desktop pixels). Returns a
    /// `snapshot_id` and the matching elements with an `index`; `click` takes that `element_index`
    /// (with the `snapshot_id`) and clicks the element's centre through the normal input backend.
    /// `query` and `role` only filter what is shown; indices are those of the whole tree. A state
    /// `covered` means another window is on top of the element's centre: `click` refuses it. A new
    /// call replaces the previous snapshot. An error means this setup has no way to read it; then
    /// work from the screenshot.
    #[tool(annotations(read_only_hint = true))]
    async fn ui_tree(&self, Parameters(p): Parameters<UiTreeParams>) -> CallToolResult {
        let this = self.clone();
        finish(blocking(move || this.exec_ui_tree(p)).await)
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
        finish(blocking(move || this.exec_zoom(p)).await)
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
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.exec_mouse_move(p)).await)
    }

    /// Click (or double/triple click) at a position in the latest screenshot, or at the
    /// current pointer position when no position is given.
    #[tool]
    async fn click(&self, Parameters(p): Parameters<ClickParams>) -> CallToolResult {
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.exec_click(p)).await)
    }

    /// Press at one position of the latest screenshot, move, and release at another.
    #[tool]
    async fn drag(&self, Parameters(p): Parameters<DragParams>) -> CallToolResult {
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.exec_drag(p)).await)
    }

    /// Scroll the mouse wheel, optionally after moving to a position in the latest screenshot.
    #[tool]
    async fn scroll(&self, Parameters(p): Parameters<ScrollParams>) -> CallToolResult {
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.exec_scroll(p)).await)
    }

    /// Type text into whatever has keyboard focus.
    #[tool]
    async fn type_text(&self, Parameters(p): Parameters<TypeTextParams>) -> CallToolResult {
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.exec_type_text(p)).await)
    }

    /// Run several steps in one call: a few actions that belong together, with what they are for.
    /// Give `intent` (what the whole batch is for, written for the person who may have to approve it)
    /// and `steps`, each `{"tool": "<name>", ...that tool's arguments}` for `mouse_move`, `click`,
    /// `drag`, `scroll`, `type_text`, `key`, `wait`, `screenshot`, `zoom`, `ui_tree` or
    /// `list_windows` (1 to 20). A step does exactly what the tool does, with the same safeguards.
    /// Coordinates refer to the latest screenshot when the step runs. If a step presses a key that
    /// needs a person's confirmation, say in `key_purposes` why each such key is needed (the error
    /// names them if you forget); the person then approves the whole batch once, seeing your intent
    /// and those reasons. A blocked key refuses the whole batch before anything runs. `on_error` is
    /// `stop` (default: skip the steps after a failure) or `continue`. The answer lists every step
    /// (`done`, `failed`, `skipped`), then the images that steps returned.
    #[tool]
    async fn run_batch(
        &self,
        Parameters(p): Parameters<batch::BatchParams>,
        ctx: RequestContext<RoleServer>,
    ) -> CallToolResult {
        self.execute_batch(p, &ctx).await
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
        // A backend that cannot be had (an unknown `via`, a tree that cannot be read) is refused here too,
        // before anybody is asked.
        if let Err(e) = self.backend(&p.after) {
            return finish(Err(e));
        }
        // Blocked wins: the backend refuses it, and asking first would be a pointless question.
        if self.confirm_keys.contains(&combo) && !self.blocked_keys.contains(&combo) {
            if let Err(e) = self.confirm_key(&ctx, &combo).await {
                return finish(Err(e));
            }
        }
        // After the question: a person who is being asked does not hold the other clients up.
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let this = self.clone();
        finish(blocking(move || this.press_key(&p.after, &combo)).await)
    }
}

impl ComputerUse {
    // The bodies of the tools, so that a call and a step of `run_batch` do exactly the same thing.
    pub(crate) fn exec_mouse_move(&self, p: MoveParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
        p.after.validate()?;
        let input = this.backend(&p.after)?;
        let to = this.locate(&*input, Point { x: p.x, y: p.y })?;
        input.mouse_move(to)?;
        this.report(
            &p.after,
            text(format!("moved to desktop ({}, {})", to.x, to.y)),
        )
    }

    pub(crate) fn exec_click(&self, p: ClickParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
        p.after.validate()?;
        let input = this.backend(&p.after)?;
        let count = p.count.unwrap_or(1);
        if !(1..=3).contains(&count) {
            return Err(Error::InvalidArgument("count must be 1, 2 or 3".into()));
        }
        let button: MouseButton = p.button.unwrap_or(Button::Left).into();
        let at = optional_point(p.x, p.y)?;
        let at = match (p.element_index, at) {
            (Some(_), Some(_)) => {
                return Err(Error::InvalidArgument(
                    "give element_index, or x and y, not both".into(),
                ))
            }
            (None, _) if p.snapshot_id.is_some() => {
                return Err(Error::InvalidArgument(
                    "snapshot_id goes with element_index".into(),
                ))
            }
            (Some(index), None) => {
                let center = this.element_center(index, p.snapshot_id)?;
                this.reach_desktop(&*input, center)?;
                input.mouse_move(center)?;
                let mut message = format!("clicked {button:?} x{count} on element {index}");
                message.push_str(&format!(" at desktop ({}, {})", center.x, center.y));
                input.mouse_click(button, count)?;
                return this.report(&p.after, text(message));
            }
            (None, at) => at,
        };
        let mut message = format!("clicked {button:?} x{count}");
        if let Some(at) = at {
            let to = this.locate(&*input, at)?;
            input.mouse_move(to)?;
            message.push_str(&format!(" at desktop ({}, {})", to.x, to.y));
        }
        input.mouse_click(button, count)?;
        this.report(&p.after, text(message))
    }

    pub(crate) fn exec_drag(&self, p: DragParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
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
    }

    pub(crate) fn exec_scroll(&self, p: ScrollParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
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
    }

    pub(crate) fn exec_type_text(&self, p: TypeTextParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
        p.after.validate()?;
        let input = this.backend(&p.after)?;
        input.type_text(&p.text)?;
        this.report(
            &p.after,
            text(format!("typed {} characters", p.text.chars().count())),
        )
    }

    pub(crate) fn exec_zoom(&self, p: ZoomParams) -> Result<Vec<ContentBlock>, Error> {
        let this = self;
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
    }

    pub(crate) fn exec_list_windows(
        &self,
        p: ListWindowsParams,
    ) -> Result<Vec<ContentBlock>, Error> {
        let lister = self.windows.clone().ok_or_else(|| {
            Error::Backend(
                "this setup cannot list the windows (the profile has no window_list_command, and its input is not the sendinput helper)"
                    .into(),
            )
        })?;
        let all = lister.list()?;
        let total = all.len();
        let shown: Vec<_> = all
            .into_iter()
            .filter(|w| !p.focused_only.unwrap_or(false) || w.focused)
            .filter(|w| p.query.as_deref().is_none_or(|q| w.matches(q)))
            .collect();
        Ok(text(
            serde_json::json!({"total": total, "windows": shown}).to_string(),
        ))
    }

    pub(crate) fn exec_ui_tree(&self, p: UiTreeParams) -> Result<Vec<ContentBlock>, Error> {
        let max_nodes = p.max_nodes.unwrap_or(DEFAULT_UI_NODES);
        let tree = self.read_ui_tree(p.app, p.query, p.role, max_nodes)?;
        Ok(text(tree.to_string()))
    }

    pub(crate) fn exec_screenshot(&self, p: ScreenshotParams) -> Result<Vec<ContentBlock>, Error> {
        self.grab(p.monitor)
    }

    /// Presses a key combination (already parsed, and confirmed if it needed to be).
    pub(crate) fn press_key(
        &self,
        after: &After,
        combo: &KeyCombo,
    ) -> Result<Vec<ContentBlock>, Error> {
        after.validate()?;
        let input = self.backend(after)?;
        input.key(combo)?;
        self.report(after, text(format!("pressed {combo}")))
    }

    /// The wait of the `wait` tool, for a caller that is already off the async runtime.
    pub(crate) fn exec_wait(&self, p: WaitParams) -> Result<Vec<ContentBlock>, Error> {
        if !(p.seconds.is_finite() && (0.0..=MAX_WAIT_SECS).contains(&p.seconds)) {
            return Err(Error::InvalidArgument(format!(
                "seconds must be between 0 and {MAX_WAIT_SECS}"
            )));
        }
        std::thread::sleep(std::time::Duration::from_secs_f64(p.seconds));
        Ok(text(format!("waited {} seconds", p.seconds)))
    }
}

impl ComputerUse {
    #[doc(hidden)]
    pub fn instructions_for_tests(&self) -> String {
        self.instructions()
    }

    fn instructions(&self) -> String {
        let mut text =
            "If something does not work, call `doctor` before guessing why. Take a `screenshot` first (`list_monitors` shows the monitors); `zoom` looks \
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
        text.push_str(
            " `run_batch` runs a few steps that belong together in one call: say what the batch is for \
             and, for a key that needs a person's confirmation, why it is pressed; the person then \
             approves the whole batch once.",
        );
        if self.windows.is_some() {
            text.push_str(" `list_windows` shows which windows exist and which one has the focus.");
        }
        if self.accessibility.is_some() {
            text.push_str(
                " `ui_tree` lists the UI's elements with names and positions; `click` can take its \
                 `element_index` (with the `snapshot_id`) instead of coordinates. Positions from the \
                 tree can lag behind the screen, so look at a screenshot when it matters.",
            );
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
