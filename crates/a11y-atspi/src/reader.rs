//! Reads the AT-SPI tree of one application window (Linux only; the decisions are in `names`,
//! `geometry` and `tree`).
//!
//! Notes learned the hard way (see also the reference implementation's issue #31): every object is
//! opened with `as_accessible_proxy`, which pins the destination to the object's bus name. The peer to
//! peer route is not used: for GTK4 applications it builds a proxy with no destination and every read fails
//! with `ServiceUnknown`, which looks like an empty tree.

use std::future::Future;
use std::time::Duration;

use atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use atspi::proxy::proxy_ext::{Proxies, ProxyExt};
use atspi::{CoordType, ObjectRefOwned};
use atspi_connection::AccessibilityConnection;
use computer_use_core::{UiNode, UiTree};
use tokio::time::{timeout, Instant};
use zbus::fdo::DBusProxy;
use zbus::names::BusName;

use crate::geometry::{
    desktop_bounds, window_origin, Extents, Origin, Placement, Shell, WindowFacts, X11Space,
    X11Window,
};
use crate::names;
use crate::shell::{self, Locate};
use crate::tree::{Builder, MAX_DEPTH, WALK_BUDGET_SECS};

/// One read of one object. A call that takes longer is given up on, so one stuck application cannot hold the
/// whole walk.
const CALL: Duration = Duration::from_secs(3);

const ENABLE_HINT: &str = "is accessibility turned on? `gsettings set org.gnome.desktop.interface toolkit-accessibility true`";

async fn call<T>(f: impl Future<Output = zbus::Result<T>>) -> Option<T> {
    timeout(CALL, f).await.ok()?.ok()
}

/// A top-level window of an application, with what is needed to choose one.
struct Window {
    object: ObjectRefOwned,
    app_name: String,
    window_name: String,
    pid: Option<u32>,
    active: bool,
    showing: bool,
}

async fn pid_of(dbus: Option<&DBusProxy<'_>>, object: &ObjectRefOwned) -> Option<u32> {
    let dbus = dbus?;
    let name = object.name_as_str()?.to_string();
    let bus_name = BusName::try_from(name).ok()?;
    timeout(CALL, dbus.get_connection_unix_process_id(bus_name))
        .await
        .ok()?
        .ok()
}

/// The application whose windows are the title bars Mutter draws around X11 windows (the buttons and the title
/// of a window that has a server-side frame). It has a window named like the client's, so `--app` would find it
/// before the window itself, and it has none of the client's elements.
const X11_FRAMES_APP: &str = "mutter-x11-frames";

/// The top-level windows of every application, in the order AT-SPI lists the applications. With `only_active`,
/// only the windows that are active **and showing**: a window that is minimized or off screen can keep saying it is
/// active (a Chrome window did, with `minimized` and `offscreen` next to `active`), and it cannot have the focus,
/// so reading it would put the model on the wrong application.
async fn windows(
    conn: &AccessibilityConnection,
    dbus: Option<&DBusProxy<'_>>,
    needle: Option<&str>,
    only_active: bool,
) -> Result<Vec<Window>, String> {
    let registry = conn
        .root_accessible_on_registry()
        .await
        .map_err(|e| format!("cannot open the AT-SPI registry: {e}; {ENABLE_HINT}"))?;
    let apps = call(registry.get_children()).await.ok_or_else(|| {
        format!("cannot list the applications on the accessibility bus; {ENABLE_HINT}")
    })?;
    if apps.is_empty() {
        return Err(format!(
            "no application is registered with AT-SPI; {ENABLE_HINT}"
        ));
    }
    let needle = needle.map(str::to_lowercase);
    let mut found = Vec::new();
    for app in apps.iter().filter(|a| !a.is_null()) {
        let Ok(app_proxy) = app.as_accessible_proxy(conn.connection()).await else {
            continue;
        };
        let app_name = call(app_proxy.name()).await.unwrap_or_default();
        if app_name == X11_FRAMES_APP {
            continue;
        }
        let Some(children) = call(app_proxy.get_children()).await else {
            continue;
        };
        let pid = pid_of(dbus, app).await;
        let app_matches = needle
            .as_ref()
            .is_none_or(|n| app_name.to_lowercase().contains(n));
        for child in children.into_iter().filter(|c| !c.is_null()) {
            let Ok(proxy) = child.as_accessible_proxy(conn.connection()).await else {
                continue;
            };
            let window_name = call(proxy.name()).await.unwrap_or_default();
            if !app_matches
                && !needle
                    .as_ref()
                    .is_some_and(|n| window_name.to_lowercase().contains(n))
            {
                continue;
            }
            let state = call(proxy.get_state()).await;
            let (active, showing) = state.map_or((false, false), |s| {
                (
                    s.contains(atspi::State::Active),
                    s.contains(atspi::State::Showing),
                )
            });
            if only_active && !(active && showing) {
                continue;
            }
            found.push(Window {
                object: child,
                app_name: app_name.clone(),
                window_name,
                pid,
                active,
                showing,
            });
        }
    }
    Ok(found)
}

/// The viewable windows on the X server that say which process they belong to, with where each is in root
/// (desktop) coordinates. Empty when there is no X server or it cannot be reached: then no window is taken for
/// an X11 one, which is the safe answer. The second value is the width of the X root in X pixels (what the X
/// server's scale is told from, on XWayland).
///
/// This is where the position of an X11 window comes from, **not** from AT-SPI's screen coordinates: GTK 4
/// reports window-relative ones even on X11, and a real (0, 0) cannot be told from one that is not.
fn x11_windows() -> (Vec<X11Window>, Option<u32>) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, MapState};

    let mut found = Vec::new();
    let Ok((conn, screen)) = x11rb::connect(None) else {
        return (found, None);
    };
    let root = conn.setup().roots[screen].root;
    let root_width = u32::from(conn.setup().roots[screen].width_in_pixels);
    let atom = |name: &[u8]| {
        conn.intern_atom(false, name)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
    };
    let (Some(pid_atom), Some(name_atom), Some(utf8), Some(frame_atom)) = (
        atom(b"_NET_WM_PID"),
        atom(b"_NET_WM_NAME"),
        atom(b"UTF8_STRING"),
        atom(b"_GTK_FRAME_EXTENTS"),
    ) else {
        return (found, Some(root_width));
    };
    // The windows of a client may sit a few levels down, inside frames the window manager adds.
    let mut stack = vec![(root, 0u8)];
    while let Some((window, depth)) = stack.pop() {
        let pid = conn
            .get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().and_then(|mut v| v.next()));
        if let Some(pid) = pid {
            let viewable = conn
                .get_window_attributes(window)
                .ok()
                .and_then(|c| c.reply().ok())
                .is_some_and(|a| a.map_state == MapState::VIEWABLE);
            let origin = conn
                .translate_coordinates(window, root, 0, 0)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| (i32::from(r.dst_x), i32::from(r.dst_y)));
            if let (true, Some((x, y))) = (viewable, origin) {
                let title = conn
                    .get_property(false, window, name_atom, utf8, 0, 256)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                    .unwrap_or_default();
                // left, right, top, bottom
                let (frame_left, frame_right, frame_top, frame_bottom) = conn
                    .get_property(false, window, frame_atom, AtomEnum::CARDINAL, 0, 4)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| r.value32().map(|v| v.collect::<Vec<u32>>()))
                    .filter(|v| v.len() == 4)
                    .map_or((0, 0, 0, 0), |v| {
                        (v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32)
                    });
                let (width, height) = conn
                    .get_geometry(window)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map_or((0, 0), |g| (i32::from(g.width), i32::from(g.height)));
                found.push(X11Window {
                    pid,
                    title,
                    x,
                    y,
                    frame_left,
                    frame_top,
                    frame_right,
                    frame_bottom,
                    width,
                    height,
                });
            }
        }
        if depth < 4 {
            if let Some(tree) = conn.query_tree(window).ok().and_then(|c| c.reply().ok()) {
                stack.extend(tree.children.into_iter().map(|c| (c, depth + 1)));
            }
        }
    }
    (found, Some(root_width))
}

/// How the X server's pixels relate to the desktop: the X root's width over the width of the compositor's
/// logical layout. `None` when there are no X windows to place, or the layout cannot be read (then X pixels are
/// taken for desktop pixels, as they are in an X11 session).
async fn x11_space(root_width: Option<u32>) -> Option<X11Space> {
    let root_width = f64::from(root_width?);
    let monitors = helper_portal::desktop::monitors().await.ok()?;
    let logical = computer_use_core::logical_bounding_rect(&monitors)?;
    if logical.width == 0 || root_width <= 0.0 {
        return None;
    }
    Some(X11Space {
        scale: root_width / f64::from(logical.width),
        monitors,
    })
}

/// What the GNOME Shell extension says about this window, as far as it can be turned into a desktop position.
/// Anything but a position is not an error: the tree is still read, without positions, for a reason the root says.
async fn shell_answer(pid: Option<u32>, title: &str) -> Shell {
    let Some(pid) = pid else {
        return Shell::Absent;
    };
    let Ok(connection) = zbus::Connection::session().await else {
        return Shell::Absent;
    };
    match shell::locate(&connection, pid, title).await {
        Locate::NotAllowed => Shell::NotAllowed,
        Locate::ConsentPending => Shell::ConsentPending,
        Locate::Absent => Shell::Absent,
        Locate::NoWindow(detail) => {
            eprintln!("a11y-atspi: window-locator did not place the window ({detail})");
            // "ambiguous": the extension is there and this program's windows could not be told apart by title
            if detail == "ambiguous" {
                Shell::Ambiguous
            } else {
                Shell::Absent
            }
        }
        Locate::Failed(why) => {
            eprintln!("a11y-atspi: window-locator: {why}");
            Shell::Absent
        }
        Locate::Found {
            x,
            y,
            width,
            height,
        } => match helper_portal::desktop::monitors().await {
            Ok(monitors) => {
                match helper_portal::mapping::logical_origin_to_desktop(
                    &monitors, x, y, width, height,
                ) {
                    Some((point, scale)) => Shell::Origin { point, scale },
                    None => {
                        eprintln!("a11y-atspi: the window's middle is on no monitor");
                        Shell::Absent
                    }
                }
            }
            Err(e) => {
                eprintln!("a11y-atspi: cannot read the monitor layout: {e}");
                Shell::Absent
            }
        },
    }
}

/// What one object said about itself.
struct Read {
    node: UiNode,
    children: Vec<ObjectRefOwned>,
}

async fn value_of(proxies: Option<&Proxies<'_>>, states: &[String], role: &str) -> Option<String> {
    if names::is_password(role) {
        return None;
    }
    let proxies = proxies?;
    if states.iter().any(|s| s == "Editable") {
        if let Ok(text) = proxies.text().await {
            let count = call(text.character_count()).await?;
            let end = count.min(names::MAX_TEXT_CHARS as i32 + 1);
            return names::limit_text(&call(text.get_text(0, end)).await?);
        }
    }
    if let Ok(value) = proxies.value().await {
        if let Some(text) = call(value.text()).await.filter(|t| !t.is_empty()) {
            return names::limit_text(&text);
        }
        if let Some(current) = call(value.current_value()).await {
            return Some(format!("{current}"));
        }
    }
    None
}

async fn read_node(
    conn: &AccessibilityConnection,
    object: &ObjectRefOwned,
    parent: Option<u32>,
    depth: u32,
    origin: &Origin,
) -> Option<Read> {
    let acc: AccessibleProxy<'_> = object.as_accessible_proxy(conn.connection()).await.ok()?;
    let proxies = acc.proxies().await.ok();
    // Everything about the node is asked for at once: each answer is a round trip over D-Bus (Chrome's tree of
    // 2000 nodes took 5 s when the position and the actions were asked for one after the other).
    let extents_of = async {
        match &proxies {
            Some(p) => match p.component().await {
                Ok(component) => call(component.get_extents(CoordType::Window))
                    .await
                    .map(Extents::from_tuple),
                Err(_) => None,
            },
            None => None,
        }
    };
    let actions_of = async {
        match &proxies {
            Some(p) => match p.action().await {
                Ok(action) => call(action.get_actions())
                    .await
                    .map(|list| {
                        list.into_iter()
                            .map(|a| a.name)
                            .filter(|n| !n.is_empty())
                            .collect::<Vec<String>>()
                    })
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            },
            None => Vec::new(),
        }
    };
    let (name, description, role_name, state, children, extents, actions) = tokio::join!(
        call(acc.name()),
        call(acc.description()),
        call(acc.get_role_name()),
        call(acc.get_state()),
        call(acc.get_children()),
        extents_of,
        actions_of,
    );
    let role_name = match role_name.filter(|r| !r.trim().is_empty()) {
        Some(r) => r,
        None => call(acc.get_role())
            .await
            .map_or_else(|| "unknown".to_string(), |r| format!("{r:?}")),
    };
    // atspi's own names for the states, e.g. `Sensitive`, `Showing`
    let raw_states: Vec<String> =
        state.map_or_else(Vec::new, |s| s.iter().map(|s| format!("{s:?}")).collect());
    let raw_refs: Vec<&str> = raw_states.iter().map(String::as_str).collect();
    let states = names::states(&raw_refs, &role_name);

    let value = value_of(proxies.as_ref(), &raw_states, &role_name).await;

    let mut description = description.filter(|d| !d.is_empty());
    if depth == 0 {
        // The window itself says why its elements have no position, once.
        if let Some(note) = origin.note() {
            description = Some(match description {
                Some(d) => format!("{d}; {note}"),
                None => note.to_string(),
            });
        }
    }
    Some(Read {
        node: UiNode {
            index: 0, // set by the builder
            parent,
            depth,
            role: names::role(&role_name),
            name: name.as_deref().and_then(names::limit_text),
            description: description.as_deref().and_then(names::limit_text),
            value,
            states,
            actions,
            bounds: extents.and_then(|e| desktop_bounds(origin, e)),
        },
        children: children
            .unwrap_or_default()
            .into_iter()
            .filter(|c| !c.is_null())
            .collect(),
    })
}

/// The window's own width in AT-SPI's units, from its extents.
async fn window_width(conn: &AccessibilityConnection, object: &ObjectRefOwned) -> Option<i32> {
    let acc: AccessibleProxy<'_> = object.as_accessible_proxy(conn.connection()).await.ok()?;
    let proxies = acc.proxies().await.ok()?;
    let component = proxies.component().await.ok()?;
    call(component.get_extents(CoordType::Window))
        .await
        .map(|(_, _, width, _)| width)
}

/// The window to read: the active one, or the best match of `--app`.
fn choose(mut windows: Vec<Window>, app: Option<&str>) -> Result<Window, String> {
    // active first, then showing, then the order AT-SPI gave
    windows.sort_by_key(|w| (!w.active, !w.showing));
    windows.into_iter().next().ok_or_else(|| match app {
        Some(name) => format!("no application or window matches {name:?}"),
        None => {
            "no application has an active window (AT-SPI reports none); pass --app NAME".to_string()
        }
    })
}

pub async fn read(app: Option<&str>, max_nodes: usize) -> Result<UiTree, String> {
    let conn = AccessibilityConnection::new()
        .await
        .map_err(|e| format!("cannot reach the accessibility bus: {e}; {ENABLE_HINT}"))?;
    let dbus = DBusProxy::new(conn.connection()).await.ok();
    let candidates = windows(&conn, dbus.as_ref(), app, app.is_none()).await?;
    let window = choose(candidates, app)?;
    eprintln!(
        "a11y-atspi: reading {:?} (window {:?}, pid {})",
        window.app_name,
        window.window_name,
        window
            .pid
            .map_or_else(|| "?".to_string(), |p| p.to_string())
    );

    // where the window is on the desktop, if anything can tell (the X server for an X11 window)
    let (x11_windows, root_width) = x11_windows();
    let placement = Placement {
        x11_space: if x11_windows.iter().any(|w| Some(w.pid) == window.pid) {
            x11_space(root_width).await
        } else {
            None
        },
        x11_windows,
        shell: shell_answer(window.pid, &window.window_name).await,
    };
    let origin = window_origin(
        &WindowFacts {
            pid: window.pid,
            title: window.window_name.clone(),
            width: window_width(&conn, &window.object).await,
        },
        &placement,
    );

    let deadline = Instant::now() + Duration::from_secs(WALK_BUDGET_SECS);
    let mut out = Builder::new(max_nodes);
    // depth first, parents before children: children are pushed in reverse so the first comes off first
    let mut stack = vec![(window.object.clone(), None::<u32>, 0u32)];
    while let Some((object, parent, depth)) = stack.pop() {
        if Instant::now() >= deadline {
            out.mark_truncated();
            break;
        }
        let Some(read) = read_node(&conn, &object, parent, depth, &origin).await else {
            continue;
        };
        let has_children = !read.children.is_empty();
        let Some(index) = out.push(read.node) else {
            break;
        };
        if depth >= MAX_DEPTH {
            if has_children {
                out.mark_truncated();
            }
            continue;
        }
        for child in read.children.into_iter().rev() {
            stack.push((child, Some(index), depth + 1));
        }
    }
    Ok(out.finish())
}
