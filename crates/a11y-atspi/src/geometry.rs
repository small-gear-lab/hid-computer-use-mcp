//! Where an element is on the desktop, and when that can be said at all.
//!
//! AT-SPI gives an element's position in *window* coordinates reliably. Its *screen* coordinates are not
//! to be trusted, on any toolkit: a native Wayland window reports screen coordinates equal to its window
//! coordinates (a window at (1080, 289) said (0, 0); a popup, its offset inside its parent), and GTK 4 does
//! the same on X11 (an XWayland window at (1080, 1369) said (0, 0)), while Qt and Electron give real ones.
//! A (0, 0) that is real cannot be told from one that is not, and handing a wrong one on as desktop pixels
//! would send a click somewhere else. So the desktop position of an element is **the position of its window
//! plus its position in the window**, and the position of the window comes from something that knows it:
//!
//! 1. the compositor (the GNOME Shell extension), which knows every window, or
//! 2. the X server, for a window that is on it (XWayland on a Wayland session, or an X11 session), which
//!    knows where each of its windows is. The AT-SPI window is matched to an X window by process and title.
//!
//! Anything else has **no position**, and the server then refuses to click it instead of guessing.

use computer_use_core::{Point, Rect};

/// What AT-SPI answers for "this has no position" (it is `i32::MIN`: seen on a GNOME Shell dialog).
pub const NO_POSITION: i32 = i32::MIN;

/// Position and size as `GetExtents` returns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extents {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Extents {
    pub fn from_tuple((x, y, width, height): (i32, i32, i32, i32)) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Whether AT-SPI gave a position at all.
    pub fn has_position(&self) -> bool {
        self.x != NO_POSITION && self.y != NO_POSITION
    }
}

/// What is known about an AT-SPI top-level window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowFacts {
    /// The process that owns the window.
    pub pid: Option<u32>,
    /// The window's title, as AT-SPI names it.
    pub title: String,
}

/// A window on the X server, as it says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X11Window {
    pub pid: u32,
    pub title: String,
    /// Where the X window's top-left corner is, in root (desktop) coordinates.
    pub x: i32,
    pub y: i32,
    /// `_GTK_FRAME_EXTENTS` (left, top): the room a GTK window leaves inside its X window for its shadow; the
    /// window AT-SPI describes starts after it. Zero for a toolkit that does not use it.
    pub frame_left: i32,
    pub frame_top: i32,
}

/// What the machine can tell about window positions.
#[derive(Clone, Debug, Default)]
pub struct Placement {
    /// The viewable windows on the X server that said which process they belong to.
    pub x11_windows: Vec<X11Window>,
    /// Where the compositor says this window's content is, when something can tell (the Shell extension).
    pub shell_origin: Option<Point>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shell,
    X11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// A Wayland window: the compositor has not been asked, or cannot say.
    Wayland,
    /// An X11 window that could not be told apart from the others of its process.
    Ambiguous,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Known(Point, Source),
    Unknown(Unknown),
}

impl Origin {
    pub fn point(&self) -> Option<Point> {
        match self {
            Origin::Known(p, _) => Some(*p),
            Origin::Unknown(_) => None,
        }
    }

    /// What to tell the model about a window whose elements have no position.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Origin::Known(..) => None,
            Origin::Unknown(Unknown::Wayland) => Some(
                "positions unknown: this is a Wayland window and nothing tells where it is on the desktop, so no \
                 element has bounds and none can be clicked by index; roles, names and states are real, so find \
                 the element here and click it by its position in a screenshot",
            ),
            Origin::Unknown(Unknown::Ambiguous) => Some(
                "positions unknown: this application has several windows on the X server and this one could not \
                 be told apart from the others",
            ),
        }
    }
}

/// Where the window is on the desktop, if that is known.
pub fn window_origin(facts: &WindowFacts, placement: &Placement) -> Origin {
    if let Some(p) = placement.shell_origin {
        return Origin::Known(p, Source::Shell);
    }
    let Some(pid) = facts.pid else {
        return Origin::Unknown(Unknown::Wayland);
    };
    let of_process: Vec<&X11Window> = placement
        .x11_windows
        .iter()
        .filter(|w| w.pid == pid)
        .collect();
    if of_process.is_empty() {
        return Origin::Unknown(Unknown::Wayland);
    }
    let chosen = match of_process.as_slice() {
        [only] => Some(*only),
        many => {
            // several windows of one process: the title decides, and only when it decides exactly one
            let titled: Vec<&&X11Window> = many.iter().filter(|w| w.title == facts.title).collect();
            match titled.as_slice() {
                [one] => Some(**one),
                _ => None,
            }
        }
    };
    match chosen {
        Some(w) => Origin::Known(
            Point {
                x: w.x + w.frame_left,
                y: w.y + w.frame_top,
            },
            Source::X11,
        ),
        None => Origin::Unknown(Unknown::Ambiguous),
    }
}

/// The element's rectangle on the desktop: its window-relative `extents` moved by the window's origin.
/// `None` when the window's place is unknown, the element has no position, or it has no area.
pub fn desktop_bounds(origin: &Origin, extents: Extents) -> Option<Rect> {
    let origin = origin.point()?;
    if !extents.has_position() || extents.width <= 0 || extents.height <= 0 {
        return None;
    }
    let x = i32::try_from(i64::from(origin.x) + i64::from(extents.x)).ok()?;
    let y = i32::try_from(i64::from(origin.y) + i64::from(extents.y)).ok()?;
    Some(Rect {
        x,
        y,
        width: u32::try_from(extents.width).ok()?,
        height: u32::try_from(extents.height).ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(pid: Option<u32>, title: &str) -> WindowFacts {
        WindowFacts {
            pid,
            title: title.into(),
        }
    }

    fn x11(pid: u32, title: &str, x: i32, y: i32, frame: (i32, i32)) -> X11Window {
        X11Window {
            pid,
            title: title.into(),
            x,
            y,
            frame_left: frame.0,
            frame_top: frame.1,
        }
    }

    fn placement(windows: Vec<X11Window>, shell: Option<Point>) -> Placement {
        Placement {
            x11_windows: windows,
            shell_origin: shell,
        }
    }

    #[test]
    fn a_wayland_window_has_no_position() {
        // no window of this process is on the X server
        let p = placement(vec![x11(200, "other", 5, 5, (0, 0))], None);
        let origin = window_origin(&facts(Some(100), "mine"), &p);
        assert_eq!(origin, Origin::Unknown(Unknown::Wayland));
        assert!(origin.note().unwrap().contains("Wayland"));
        assert_eq!(
            window_origin(&facts(None, "mine"), &p),
            Origin::Unknown(Unknown::Wayland)
        );
    }

    #[test]
    fn an_x11_window_takes_its_position_from_the_x_server_not_from_atspi() {
        // measured: a GTK 4 window at (1080, 1369) on XWayland said (0, 0) to AT-SPI
        let p = placement(vec![x11(200, "probe", 1080, 1369, (0, 0))], None);
        let origin = window_origin(&facts(Some(200), "probe"), &p);
        assert_eq!(
            origin,
            Origin::Known(Point { x: 1080, y: 1369 }, Source::X11)
        );
        assert_eq!(origin.note(), None);
    }

    #[test]
    fn the_shadow_a_gtk_window_leaves_inside_its_x_window_is_skipped() {
        // the X window is 38 px left of and 26 px above the window AT-SPI describes
        let p = placement(vec![x11(200, "editor", 100, 50, (38, 26))], None);
        let origin = window_origin(&facts(Some(200), "editor"), &p);
        assert_eq!(origin, Origin::Known(Point { x: 138, y: 76 }, Source::X11));
    }

    #[test]
    fn several_windows_of_a_process_are_told_apart_by_title_or_not_at_all() {
        let p = placement(
            vec![
                x11(200, "one", 0, 0, (0, 0)),
                x11(200, "two", 500, 500, (0, 0)),
                x11(200, "same", 900, 0, (0, 0)),
                x11(200, "same", 0, 900, (0, 0)),
            ],
            None,
        );
        assert_eq!(
            window_origin(&facts(Some(200), "two"), &p),
            Origin::Known(Point { x: 500, y: 500 }, Source::X11)
        );
        // two windows with the same title, or a title that matches none: not guessed
        for title in ["same", "nothing like it"] {
            let origin = window_origin(&facts(Some(200), title), &p);
            assert_eq!(origin, Origin::Unknown(Unknown::Ambiguous), "{title}");
            assert!(origin.note().unwrap().contains("several windows"));
        }
    }

    #[test]
    fn what_the_compositor_says_wins() {
        let shell = Some(Point { x: 1080, y: 289 });
        let p = placement(vec![x11(200, "probe", 7, 7, (0, 0))], shell);
        for pid in [Some(100), Some(200), None] {
            assert_eq!(
                window_origin(&facts(pid, "probe"), &p),
                Origin::Known(Point { x: 1080, y: 289 }, Source::Shell)
            );
        }
    }

    #[test]
    fn an_element_is_its_windows_origin_plus_its_place_in_the_window() {
        let origin = Origin::Known(Point { x: 1080, y: 289 }, Source::Shell);
        let rect = desktop_bounds(
            &origin,
            Extents {
                x: 10,
                y: 20,
                width: 100,
                height: 30,
            },
        )
        .unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (1090, 309, 100, 30)
        );
        // a window on a monitor above the primary has a negative origin
        let above = Origin::Known(Point { x: 0, y: -1080 }, Source::X11);
        let rect = desktop_bounds(
            &above,
            Extents {
                x: 5,
                y: 5,
                width: 1,
                height: 1,
            },
        )
        .unwrap();
        assert_eq!((rect.x, rect.y), (5, -1075));
    }

    #[test]
    fn an_element_without_a_place_or_an_area_has_no_bounds() {
        let known = Origin::Known(Point { x: 0, y: 0 }, Source::X11);
        let unknown = Origin::Unknown(Unknown::Wayland);
        let ext = |x, y, width, height| Extents {
            x,
            y,
            width,
            height,
        };
        assert!(desktop_bounds(&unknown, ext(1, 1, 10, 10)).is_none());
        assert!(desktop_bounds(
            &known,
            ext(NO_POSITION, NO_POSITION, NO_POSITION, NO_POSITION)
        )
        .is_none());
        assert!(desktop_bounds(&known, ext(1, 1, 0, 10)).is_none());
        assert!(desktop_bounds(&known, ext(1, 1, 10, -1)).is_none());
        // the sum does not wrap
        let far = Origin::Known(Point { x: i32::MAX, y: 0 }, Source::X11);
        assert!(desktop_bounds(&far, ext(10, 0, 5, 5)).is_none());
    }
}
