//! What the compositor knows about the windows: the replacement of Mutter's `global.display.list_all_windows()`
//! of the GNOME Shell extension, which is the one thing there that only a compositor has.
//!
//! Every toplevel of cosmic-comp is told by two protocols together: `ext_foreign_toplevel_list_v1` (the handle, and
//! its identifier, title and app_id) and `zcosmic_toplevel_info_v1` (what COSMIC adds to a handle: its state, its
//! geometry and, since version 4, the process that owns it: see `protocol/`). cosmic-comp serves both to programs
//! that are not sandboxed, so this is an ordinary Wayland client.
//!
//! [`Toplevels`] is the bookkeeping, with no Wayland in it (tested below); the rest is the connection that feeds it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use wayland_client::backend::ObjectId;
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1 as foreign_handle, ext_foreign_toplevel_list_v1 as foreign_list,
};

use crate::policy::Candidate;
use crate::protocol::toplevel_info::v1::client::{
    zcosmic_toplevel_handle_v1 as cosmic_handle, zcosmic_toplevel_info_v1 as cosmic_info,
};

/// One window, as the compositor tells it. Positions are in the compositor's logical pixels, in the desktop's
/// own coordinates (cosmic-comp sends the global geometry of the toplevel: the window the client draws, with its
/// own decorations, without the shadow).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    /// A number that stays with the window as long as it lives (the compositor's `identifier` is a string; it is
    /// in `identifier`).
    pub id: u64,
    pub identifier: String,
    /// The process; 0 when the compositor did not say.
    pub pid: u32,
    pub title: String,
    pub app_id: String,
    /// `None` until the compositor has said where the window is.
    pub geometry: Option<Rect>,
    pub focused: bool,
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Candidate for Window {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn title(&self) -> &str {
        &self.title
    }
}

/// The windows now, shared between the thread that listens to the compositor and the one that answers on D-Bus.
pub type Shared = Arc<Mutex<Vec<Window>>>;

/// What the compositor says about one toplevel.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Identifier(String),
    Title(String),
    AppId(String),
    Pid(u32),
    Geometry(Rect),
    /// The `state` array of `zcosmic_toplevel_handle_v1`: the `States` as 32-bit numbers, in native byte order.
    States(Vec<u8>),
}

/// `zcosmic_toplevel_handle_v1.state` values.
const STATE_MINIMIZED: u32 = 1;
const STATE_ACTIVATED: u32 = 2;

/// The toplevels, by the key their handle has on the connection.
#[derive(Default)]
pub struct Toplevels<K: std::hash::Hash + Eq> {
    next_id: u64,
    windows: HashMap<K, Window>,
    /// The order they came in.
    order: Vec<K>,
    /// The windows the compositor has sent a `state` for. cosmic-comp sends the process (`pid`) and then the
    /// `state` in the first update of a window, so a window without one has not been told yet: it is not given
    /// out (a window that was known only by its title, with no process, could be taken for the window of any
    /// process that has the title).
    stated: std::collections::HashSet<K>,
}

impl<K: std::hash::Hash + Eq + Clone> Toplevels<K> {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            windows: HashMap::new(),
            order: Vec::new(),
            stated: std::collections::HashSet::new(),
        }
    }

    pub fn add(&mut self, key: K) {
        if self.windows.contains_key(&key) {
            return;
        }
        self.windows.insert(
            key.clone(),
            Window {
                id: self.next_id,
                identifier: String::new(),
                pid: 0,
                title: String::new(),
                app_id: String::new(),
                geometry: None,
                focused: false,
                minimized: false,
            },
        );
        self.next_id += 1;
        self.order.push(key);
    }

    pub fn remove(&mut self, key: &K) {
        if self.windows.remove(key).is_some() {
            self.order.retain(|k| k != key);
            self.stated.remove(key);
        }
    }

    pub fn update(&mut self, key: &K, update: Update) {
        let Some(w) = self.windows.get_mut(key) else {
            return;
        };
        match update {
            Update::Identifier(s) => w.identifier = s,
            Update::Title(s) => w.title = s,
            Update::AppId(s) => w.app_id = s,
            Update::Pid(pid) => w.pid = pid,
            // the compositor sends it once per output the window is on, and says the same each time
            Update::Geometry(rect) => w.geometry = Some(rect),
            Update::States(bytes) => {
                self.stated.insert(key.clone());
                // whole 32-bit numbers only: a tail that is cut short is not a state
                let states: Vec<u32> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_ne_bytes(*c))
                    .collect();
                w.focused = states.contains(&STATE_ACTIVATED);
                w.minimized = states.contains(&STATE_MINIMIZED);
            }
        }
    }

    /// The windows the compositor has told about (see `stated`), in the order they came in.
    pub fn snapshot(&self) -> Vec<Window> {
        self.order
            .iter()
            .filter(|k| self.stated.contains(*k))
            .filter_map(|k| self.windows.get(k).cloned())
            .collect()
    }
}

// ---- the connection ----------------------------------------------------------------------------------

struct App {
    info: Option<cosmic_info::ZcosmicToplevelInfoV1>,
    list: Option<foreign_list::ExtForeignToplevelListV1>,
    outputs: Vec<wl_output::WlOutput>,
    toplevels: Toplevels<ObjectId>,
    shared: Shared,
}

impl App {
    fn publish(&self) {
        let snapshot = self.toplevels.snapshot();
        if let Ok(mut shared) = self.shared.lock() {
            *shared = snapshot;
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for App {
    fn event(
        app: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                // version 2 is where `get_cosmic_toplevel` is, 4 where the `pid` event is: the pid is missing
                // (0) from a compositor that offers less
                "zcosmic_toplevel_info_v1" if version >= 2 => {
                    app.info = Some(registry.bind(name, version.min(4), qh, ()));
                }
                "ext_foreign_toplevel_list_v1" => {
                    app.list = Some(registry.bind(name, 1, qh, ()));
                }
                // the geometry of a toplevel comes for the outputs this client has bound
                "wl_output" => app.outputs.push(registry.bind(name, 1, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for App {
    fn event(
        _: &mut Self,
        _: &wl_output::WlOutput,
        _: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<cosmic_info::ZcosmicToplevelInfoV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &cosmic_info::ZcosmicToplevelInfoV1,
        event: cosmic_info::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // the compositor has said everything it had to say about the windows for now
        if let cosmic_info::Event::Done = event {
            app.publish();
        }
    }

    // The handles of version 1 (`toplevel`) are made by the compositor, with no foreign handle to tie them to; we
    // never bind version 1 (see the registry), and ask for ours (`get_cosmic_toplevel`) instead.
    event_created_child!(App, cosmic_info::ZcosmicToplevelInfoV1, [
        cosmic_info::EVT_TOPLEVEL_OPCODE => (cosmic_handle::ZcosmicToplevelHandleV1, ObjectId::null()),
    ]);
}

impl Dispatch<foreign_list::ExtForeignToplevelListV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &foreign_list::ExtForeignToplevelListV1,
        event: foreign_list::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let foreign_list::Event::Toplevel { toplevel } = event {
            let key = toplevel.id();
            app.toplevels.add(key.clone());
            if let Some(info) = &app.info {
                info.get_cosmic_toplevel(&toplevel, qh, key);
            }
        }
    }

    event_created_child!(App, foreign_list::ExtForeignToplevelListV1, [
        foreign_list::EVT_TOPLEVEL_OPCODE => (foreign_handle::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<foreign_handle::ExtForeignToplevelHandleV1, ()> for App {
    fn event(
        app: &mut Self,
        handle: &foreign_handle::ExtForeignToplevelHandleV1,
        event: foreign_handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let key = handle.id();
        match event {
            foreign_handle::Event::Identifier { identifier } => {
                app.toplevels.update(&key, Update::Identifier(identifier));
            }
            foreign_handle::Event::Title { title } => {
                app.toplevels.update(&key, Update::Title(title));
            }
            foreign_handle::Event::AppId { app_id } => {
                app.toplevels.update(&key, Update::AppId(app_id));
            }
            foreign_handle::Event::Closed => {
                app.toplevels.remove(&key);
                handle.destroy();
                app.publish();
            }
            // the title and the app_id of the window are complete
            foreign_handle::Event::Done => app.publish(),
            _ => {}
        }
    }
}

impl Dispatch<cosmic_handle::ZcosmicToplevelHandleV1, ObjectId> for App {
    fn event(
        app: &mut Self,
        _: &cosmic_handle::ZcosmicToplevelHandleV1,
        event: cosmic_handle::Event,
        key: &ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            cosmic_handle::Event::Pid { pid } => app.toplevels.update(key, Update::Pid(pid)),
            cosmic_handle::Event::Geometry {
                x,
                y,
                width,
                height,
                ..
            } => app.toplevels.update(
                key,
                Update::Geometry(Rect {
                    x,
                    y,
                    width,
                    height,
                }),
            ),
            cosmic_handle::Event::State { state } => {
                app.toplevels.update(key, Update::States(state));
            }
            _ => {}
        }
    }
}

/// Connects to the compositor and keeps `shared` as the list of its windows, for as long as the connection lives.
/// `ready` is sent to once the list has the windows the compositor already had (so that the D-Bus name is not
/// taken before there is anything to answer with, and not at all on a compositor that is not COSMIC).
/// It returns when the connection is lost (or at once, when the compositor is not COSMIC).
pub fn run(shared: Shared, ready: std::sync::mpsc::Sender<()>) -> Result<(), String> {
    let connection =
        Connection::connect_to_env().map_err(|e| format!("no Wayland display: {e}"))?;
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut app = App {
        info: None,
        list: None,
        outputs: Vec::new(),
        toplevels: Toplevels::new(),
        shared,
    };
    // the globals; the windows and the handles we ask for; what the compositor says about those handles
    for _ in 0..4 {
        queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    }
    if app.list.is_none() || app.info.is_none() {
        return Err("the compositor does not offer ext_foreign_toplevel_list_v1 and \
                    zcosmic_toplevel_info_v1 (version 2 or later) to this program: it is not COSMIC, \
                    or this program is sandboxed"
            .into());
    }
    app.publish();
    let _ = ready.send(());
    loop {
        queue
            .blocking_dispatch(&mut app)
            .map_err(|e| e.to_string())?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    #[test]
    fn a_window_collects_what_the_compositor_says() {
        let mut t = Toplevels::new();
        t.add("a");
        t.update(&"a", Update::Identifier("id-a".into()));
        t.update(&"a", Update::Title("A".into()));
        t.update(&"a", Update::AppId("zenity".into()));
        t.update(&"a", Update::Pid(42));
        t.update(&"a", Update::States(states(&[])));
        t.update(
            &"a",
            Update::Geometry(Rect {
                x: 490,
                y: 100,
                width: 300,
                height: 226,
            }),
        );
        let w = &t.snapshot()[0];
        assert_eq!(w.id, 1);
        assert_eq!(
            (
                w.identifier.as_str(),
                w.title.as_str(),
                w.app_id.as_str(),
                w.pid
            ),
            ("id-a", "A", "zenity", 42)
        );
        assert_eq!(
            w.geometry,
            Some(Rect {
                x: 490,
                y: 100,
                width: 300,
                height: 226
            })
        );
    }

    #[test]
    fn a_window_has_no_process_and_no_place_until_the_compositor_says() {
        let mut t = Toplevels::new();
        t.add("a");
        t.update(&"a", Update::States(states(&[])));
        let w = &t.snapshot()[0];
        assert_eq!(w.pid, 0);
        assert_eq!(w.geometry, None);
    }

    #[test]
    fn the_state_array_gives_focus_and_minimized() {
        let mut t = Toplevels::new();
        t.add("a");
        t.update(&"a", Update::States(states(&[0, 2])));
        assert!(t.snapshot()[0].focused && !t.snapshot()[0].minimized);
        t.update(&"a", Update::States(states(&[1])));
        assert!(!t.snapshot()[0].focused && t.snapshot()[0].minimized);
        t.update(&"a", Update::States(states(&[])));
        assert!(!t.snapshot()[0].focused && !t.snapshot()[0].minimized);
        // a state array that is cut short does not make up a state
        t.update(&"a", Update::States(vec![2, 0, 0]));
        assert!(!t.snapshot()[0].focused);
    }

    #[test]
    fn windows_keep_their_numbers_and_their_order_and_a_closed_one_goes() {
        let mut t = Toplevels::new();
        for key in ["a", "b", "c"] {
            t.add(key);
            t.update(&key, Update::States(states(&[])));
        }
        t.remove(&"b");
        t.add("d");
        t.update(&"d", Update::States(states(&[])));
        let ids: Vec<u64> = t.snapshot().iter().map(|w| w.id).collect();
        assert_eq!(ids, [1, 3, 4], "a number is not used again");
        // adding a handle that is there changes nothing, and an update for one that is gone is ignored
        t.add("a");
        t.update(&"b", Update::Title("gone".into()));
        assert_eq!(t.snapshot().len(), 3);
    }

    #[test]
    fn a_window_is_not_given_out_until_the_compositor_has_sent_its_state() {
        let mut t = Toplevels::new();
        t.add("a");
        t.update(&"a", Update::Title("A".into()));
        assert!(t.snapshot().is_empty(), "known by its title only: not yet");
        t.update(&"a", Update::Pid(42));
        assert!(t.snapshot().is_empty(), "nor with its process alone");
        t.update(&"a", Update::States(states(&[])));
        assert_eq!(t.snapshot().len(), 1);
        t.remove(&"a");
        t.add("a");
        assert!(
            t.snapshot().is_empty(),
            "a handle that is added again starts over"
        );
    }
}
