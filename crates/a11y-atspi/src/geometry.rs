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
//! 1. the compositor (the GNOME Shell extension `window-locator`, which tells a program the person has
//!    allowed where a window it names is), or
//! 2. the X server, for a window that is on it (XWayland on a Wayland session, or an X11 session), which
//!    knows where each of its windows is. The AT-SPI window is matched to an X window by process and title.
//!
//! Anything else has **no position**, and the server then refuses to click it instead of guessing.

use computer_use_core::{logical_origin_to_desktop_f, Monitor, Point, Rect};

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
    /// The window's width in AT-SPI's own units, when it said (the unit of an X window's elements is told from it).
    pub width: Option<i32>,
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
    pub frame_right: i32,
    pub frame_bottom: i32,
    /// The X window's size, in the X server's pixels.
    pub width: i32,
    pub height: i32,
}

/// How the X server's pixels relate to the desktop, when it is XWayland on a scaled Wayland desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct X11Space {
    /// X pixels per logical pixel: the X root's width over the width of the compositor's logical layout. 2 on a
    /// GNOME desktop with a fractional scale (XWayland runs at an integer scale and the compositor scales it
    /// down: measured, HDMI-1 at 125 % had its window at (2160, 1010) on X for the logical position (1080, 505)).
    pub scale: f64,
    pub monitors: Vec<Monitor>,
}

/// What the machine can tell about window positions.
#[derive(Clone, Debug, Default)]
pub struct Placement {
    /// The viewable windows on the X server that said which process they belong to.
    pub x11_windows: Vec<X11Window>,
    /// How X pixels relate to the desktop; `None` where they are desktop pixels already (an X11 session).
    pub x11_space: Option<X11Space>,
    /// What the Shell extension said about this window.
    pub shell: Shell,
}

/// What the GNOME Shell extension answered when asked where a window is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shell {
    /// Not asked, or no extension on the bus (not installed, not enabled): nothing to learn from it.
    #[default]
    Absent,
    /// The extension is there and this program is not allowed to ask.
    NotAllowed,
    /// The extension is asking the person to allow this program (a dialog in the Shell).
    ConsentPending,
    /// The extension is there and allowed it, but this program has several windows and none could be chosen
    /// by the title (the extension matches a window by process and title, and the title AT-SPI gives may differ
    /// from the compositor's: Chrome adds the profile name).
    Ambiguous,
    /// The window's client area, as a desktop pixel, and the scale of the monitor it is on: what the
    /// window's own logical pixels (and everything in it) are multiplied by.
    Origin { point: Point, scale: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Shell,
    X11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    /// A Wayland window and nothing that can say where it is (no Shell extension).
    Wayland,
    /// An X11 window that could not be told apart from the others of its process.
    Ambiguous,
    /// The Shell extension would know, but this program is not allowed to ask.
    ShellNotAllowed,
    /// The Shell extension is waiting for the person to answer its dialog.
    ShellConsentPending,
    /// The Shell extension is running and allowed, but could not choose among this application's windows.
    ShellAmbiguous,
    /// An X11 window on a scaled desktop whose units could not be told (the toolkit's pixels are neither the
    /// compositor's logical ones nor the X server's) or that is on no monitor.
    X11Units,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Origin {
    /// Where the window's content starts on the desktop, where that came from, and the scale to multiply
    /// the window's own pixels by (the monitor's scale; for an X window on a desktop that is not scaled, 1).
    Known {
        point: Point,
        source: Source,
        scale: f64,
    },
    Unknown(Unknown),
}

impl Origin {
    pub fn point(&self) -> Option<Point> {
        match self {
            Origin::Known { point, .. } => Some(*point),
            Origin::Unknown(_) => None,
        }
    }

    /// What to tell the model about a window whose elements have no position.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Origin::Known { .. } => None,
            Origin::Unknown(Unknown::Wayland) => Some(
                "positions unknown: this is a Wayland window and nothing tells where it is on the desktop (the \
                 GNOME Shell extension window-locator is not running), so no element has bounds and none can be \
                 clicked by index; roles, names and states are real, so find the element here and click it by its \
                 position in a screenshot",
            ),
            Origin::Unknown(Unknown::ShellNotAllowed) => Some(
                "positions unknown: the GNOME Shell extension window-locator knows where this window is but this \
                 program is not allowed to ask; run `a11y-atspi allow` and answer the dialog in the Shell, then read \
                 the tree again. Roles, names and states are real; meanwhile click by position in a screenshot",
            ),
            Origin::Unknown(Unknown::ShellConsentPending) => Some(
                "positions unknown: the GNOME Shell extension window-locator is asking the person to allow this \
                 program (a dialog in the Shell); once it is answered, read the tree again. Roles, names and states \
                 are real; meanwhile click by position in a screenshot",
            ),
            Origin::Unknown(Unknown::ShellAmbiguous) => Some(
                "positions unknown: the GNOME Shell extension window-locator is running and allows this program, but \
                 this application has several windows and it could not tell which one this is: it matches a window by \
                 its title, and the title AT-SPI gives differs from the compositor's (Chrome adds the profile name). \
                 Roles, names and states are real; meanwhile click by position in a screenshot",
            ),
            Origin::Unknown(Unknown::X11Units) => Some(
                "positions unknown: this is an X11 window on a scaled desktop and the unit its elements are \
                 measured in could not be told from the window's size, so no element has bounds",
            ),
            Origin::Unknown(Unknown::Ambiguous) => Some(
                "positions unknown: this application has several windows on the X server and this one could not \
                 be told apart from the others",
            ),
        }
    }
}

/// Where the window is on the desktop, if that is known: from the Shell extension when it answered, else from
/// the X server for a window on it, else not at all.
pub fn window_origin(facts: &WindowFacts, placement: &Placement) -> Origin {
    if let Shell::Origin { point, scale } = placement.shell {
        return Origin::Known {
            point,
            source: Source::Shell,
            scale,
        };
    }
    // the reason to give when the X server cannot place it either
    let without_x11 = match placement.shell {
        Shell::NotAllowed => Origin::Unknown(Unknown::ShellNotAllowed),
        Shell::ConsentPending => Origin::Unknown(Unknown::ShellConsentPending),
        Shell::Ambiguous => Origin::Unknown(Unknown::ShellAmbiguous),
        _ => Origin::Unknown(Unknown::Wayland),
    };
    let Some(pid) = facts.pid else {
        return without_x11;
    };
    let of_process: Vec<&X11Window> = placement
        .x11_windows
        .iter()
        .filter(|w| w.pid == pid)
        .collect();
    if of_process.is_empty() {
        return without_x11;
    }
    let chosen = match of_process.as_slice() {
        [only] => Some(*only),
        many => {
            // several windows of one process: the title decides, and only when it decides exactly one
            let titled: Vec<&&X11Window> = many.iter().filter(|w| w.title == facts.title).collect();
            match titled.as_slice() {
                [one] => Some(**one),
                [] => {
                    // no window has this very title: the name AT-SPI gives may be a title with " - profile" added
                    let with_suffix: Vec<&&X11Window> = many
                        .iter()
                        .filter(|w| title_with_suffix(&w.title, &facts.title))
                        .collect();
                    match with_suffix.as_slice() {
                        [one] => Some(**one),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
    };
    match chosen {
        Some(w) => x11_origin(w, facts, placement.x11_space.as_ref()),
        None => Origin::Unknown(Unknown::Ambiguous),
    }
}

/// Whether the name AT-SPI gives a window is the window's title with something added after " - ": Chrome adds the
/// profile name ("Chatwork - Google Chrome" is "Chatwork - Google Chrome - Marie" in AT-SPI). An empty title is not
/// a prefix of anything.
pub fn title_with_suffix(window_title: &str, atspi_title: &str) -> bool {
    !window_title.is_empty()
        && atspi_title
            .strip_prefix(window_title)
            .is_some_and(|rest| rest.starts_with(" - "))
}

/// Where an X window's content starts on the desktop, and the scale for its elements.
///
/// Without `space` the X server's pixels are desktop pixels (an X11 session) and the unit is 1. With it (XWayland
/// on a scaled desktop) the position is divided by the X server's scale to the compositor's logical position, which
/// the monitor layout turns into desktop pixels like a Wayland window's. What the elements are measured in is
/// told from the window's own size: GTK reports logical pixels (the X window is `space.scale` times as wide as
/// AT-SPI says), a toolkit that does not know about the scale reports X pixels (the same width). Anything else
/// has no position.
fn x11_origin(w: &X11Window, facts: &WindowFacts, space: Option<&X11Space>) -> Origin {
    let point = Point {
        x: w.x + w.frame_left,
        y: w.y + w.frame_top,
    };
    let Some(space) = space else {
        return Origin::Known {
            point,
            source: Source::X11,
            scale: 1.0,
        };
    };
    let unknown = Origin::Unknown(Unknown::X11Units);
    let content_width = w.width - w.frame_left - w.frame_right;
    let content_height = w.height - w.frame_top - w.frame_bottom;
    let (Some(atspi_width), true) = (facts.width.filter(|v| *v > 0), space.scale > 0.0) else {
        return unknown;
    };
    if content_width <= 0 || content_height <= 0 {
        return unknown;
    }
    let ratio = f64::from(content_width) / f64::from(atspi_width);
    let near = |a: f64, b: f64| (a - b).abs() <= 0.03 * b;
    let unit_is_logical = near(ratio, space.scale);
    if !unit_is_logical && !near(ratio, 1.0) {
        return unknown;
    }
    let Some((origin, monitor_scale)) = logical_origin_to_desktop_f(
        &space.monitors,
        f64::from(point.x) / space.scale,
        f64::from(point.y) / space.scale,
        f64::from(content_width) / space.scale,
        f64::from(content_height) / space.scale,
    ) else {
        return unknown;
    };
    Origin::Known {
        point: origin,
        source: Source::X11,
        scale: if unit_is_logical {
            monitor_scale
        } else {
            monitor_scale / space.scale
        },
    }
}

/// The element's rectangle on the desktop: its window-relative `extents`, in the window's own pixels,
/// multiplied by the scale of the monitor the window is on and moved by the window's origin. `None` when the
/// window's place is unknown, the element has no position, or it has no area.
pub fn desktop_bounds(origin: &Origin, extents: Extents) -> Option<Rect> {
    let Origin::Known { point, scale, .. } = origin else {
        return None;
    };
    // a scale that is zero, negative or not a number is not one to multiply by
    let usable_scale = scale.is_finite() && *scale > 0.0;
    if !extents.has_position() || extents.width <= 0 || extents.height <= 0 || !usable_scale {
        return None;
    }
    let grow = |v: i32| (f64::from(v) * scale).round();
    let x = i32::try_from(i64::from(point.x) + grow(extents.x) as i64).ok()?;
    let y = i32::try_from(i64::from(point.y) + grow(extents.y) as i64).ok()?;
    Some(Rect {
        x,
        y,
        width: u32::try_from(grow(extents.width) as i64).ok()?.max(1),
        height: u32::try_from(grow(extents.height) as i64).ok()?.max(1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(pid: Option<u32>, title: &str) -> WindowFacts {
        WindowFacts {
            pid,
            title: title.into(),
            width: None,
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
            frame_right: 0,
            frame_bottom: 0,
            width: 0,
            height: 0,
        }
    }

    fn placement(windows: Vec<X11Window>, shell: Shell) -> Placement {
        Placement {
            x11_windows: windows,
            x11_space: None,
            shell,
        }
    }

    fn known(x: i32, y: i32, source: Source) -> Origin {
        Origin::Known {
            point: Point { x, y },
            source,
            scale: 1.0,
        }
    }

    #[test]
    fn a_wayland_window_with_no_extension_has_no_position() {
        // no window of this process is on the X server and nothing else can say
        let p = placement(vec![x11(200, "other", 5, 5, (0, 0))], Shell::Absent);
        let origin = window_origin(&facts(Some(100), "mine"), &p);
        assert_eq!(origin, Origin::Unknown(Unknown::Wayland));
        assert!(origin
            .note()
            .unwrap()
            .contains("window-locator is not running"));
        assert_eq!(
            window_origin(&facts(None, "mine"), &p),
            Origin::Unknown(Unknown::Wayland)
        );
    }

    #[test]
    fn a_title_with_the_profile_name_added_picks_its_window() {
        let chrome = vec![
            x11(200, "Chatwork - Google Chrome", 0, 0, (0, 0)),
            x11(200, "Sheet - Google Chrome", 500, 500, (0, 0)),
            x11(200, "Drive - Google Chrome", 900, 0, (0, 0)),
        ];
        let at = |title: &str| {
            window_origin(
                &facts(Some(200), title),
                &placement(chrome.clone(), Shell::Absent),
            )
        };
        assert_eq!(
            at("Sheet - Google Chrome - Marie"),
            known(500, 500, Source::X11)
        );
        // the exact title still wins, and no window is guessed when none fits
        assert_eq!(at("Drive - Google Chrome"), known(900, 0, Source::X11));
        assert_eq!(
            at("Other - Google Chrome - Marie"),
            Origin::Unknown(Unknown::Ambiguous)
        );
        // two titles that are both prefixes of the name are not told apart
        let two = vec![x11(200, "A", 1, 1, (0, 0)), x11(200, "A - B", 2, 2, (0, 0))];
        assert_eq!(
            window_origin(
                &facts(Some(200), "A - B - Marie"),
                &placement(two, Shell::Absent)
            ),
            Origin::Unknown(Unknown::Ambiguous)
        );
        assert!(title_with_suffix("Chat", "Chat - Chrome"));
        assert!(!title_with_suffix("Chat", "Chatwork - Chrome"));
        assert!(!title_with_suffix("", " - x"));
        assert!(!title_with_suffix("A", "A"));
    }

    #[test]
    fn an_ambiguous_answer_is_not_a_missing_extension() {
        // measured: Chrome's AT-SPI window name has the profile name added, so several Chrome windows were not told
        // apart, and the note said the extension was not running while it was
        let origin = window_origin(
            &facts(Some(100), "mine"),
            &placement(vec![], Shell::Ambiguous),
        );
        assert_eq!(origin, Origin::Unknown(Unknown::ShellAmbiguous));
        let note = origin.note().unwrap();
        assert!(note.contains("is running"), "{note}");
        assert!(!note.contains("is not running"), "{note}");
        assert!(note.contains("profile name"), "{note}");
    }

    #[test]
    fn the_reason_is_the_extensions_when_it_would_know_but_will_not_tell() {
        for (shell, unknown, words) in [
            (
                Shell::NotAllowed,
                Unknown::ShellNotAllowed,
                "a11y-atspi allow",
            ),
            (
                Shell::ConsentPending,
                Unknown::ShellConsentPending,
                "asking the person",
            ),
        ] {
            let origin = window_origin(&facts(Some(100), "mine"), &placement(vec![], shell));
            assert_eq!(origin, Origin::Unknown(unknown));
            assert!(origin.note().unwrap().contains(words), "{shell:?}");
        }
    }

    #[test]
    fn an_x11_window_takes_its_position_from_the_x_server_not_from_atspi() {
        // measured: a GTK 4 window at (1080, 1369) on XWayland said (0, 0) to AT-SPI
        let p = placement(vec![x11(200, "probe", 1080, 1369, (0, 0))], Shell::Absent);
        let origin = window_origin(&facts(Some(200), "probe"), &p);
        assert_eq!(origin, known(1080, 1369, Source::X11));
        assert_eq!(origin.note(), None);
    }

    #[test]
    fn the_shadow_a_gtk_window_leaves_inside_its_x_window_is_skipped() {
        // the X window is 38 px left of and 26 px above the window AT-SPI describes
        let p = placement(vec![x11(200, "editor", 100, 50, (38, 26))], Shell::Absent);
        let origin = window_origin(&facts(Some(200), "editor"), &p);
        assert_eq!(origin, known(138, 76, Source::X11));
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
            Shell::Absent,
        );
        assert_eq!(
            window_origin(&facts(Some(200), "two"), &p),
            known(500, 500, Source::X11)
        );
        // two windows with the same title, or a title that matches none: not guessed
        for title in ["same", "nothing like it"] {
            let origin = window_origin(&facts(Some(200), title), &p);
            assert_eq!(origin, Origin::Unknown(Unknown::Ambiguous), "{title}");
            assert!(origin.note().unwrap().contains("several windows"));
        }
    }

    #[test]
    fn what_the_compositor_says_wins_and_brings_its_scale() {
        let shell = Shell::Origin {
            point: Point { x: 1375, y: 650 },
            scale: 1.25,
        };
        let p = placement(vec![x11(200, "probe", 7, 7, (0, 0))], shell);
        for pid in [Some(100), Some(200), None] {
            assert_eq!(
                window_origin(&facts(pid, "probe"), &p),
                Origin::Known {
                    point: Point { x: 1375, y: 650 },
                    source: Source::Shell,
                    scale: 1.25,
                }
            );
        }
    }

    #[test]
    fn the_x_server_still_places_a_window_the_extension_will_not_tell_about() {
        let p = placement(vec![x11(200, "probe", 10, 20, (0, 0))], Shell::NotAllowed);
        assert_eq!(
            window_origin(&facts(Some(200), "probe"), &p),
            known(10, 20, Source::X11)
        );
    }

    #[test]
    fn an_element_is_its_windows_origin_plus_its_place_in_the_window() {
        let origin = known(1080, 289, Source::Shell);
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
        let rect = desktop_bounds(
            &known(0, -1080, Source::X11),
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
    fn at_a_fractional_scale_the_place_and_the_size_in_the_window_are_scaled_too() {
        let origin = Origin::Known {
            point: Point { x: 1375, y: 650 },
            source: Source::Shell,
            scale: 1.25,
        };
        // 40 and 80 window pixels in, 100 x 30 big: 50 and 100 desktop pixels in, 125 x 38 big (37.5 rounds up)
        let rect = desktop_bounds(
            &origin,
            Extents {
                x: 40,
                y: 80,
                width: 100,
                height: 30,
            },
        )
        .unwrap();
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (1425, 750, 125, 38)
        );
    }

    #[test]
    fn an_element_without_a_place_or_an_area_has_no_bounds() {
        let known1 = known(0, 0, Source::X11);
        let unknown = Origin::Unknown(Unknown::Wayland);
        let ext = |x, y, width, height| Extents {
            x,
            y,
            width,
            height,
        };
        assert!(desktop_bounds(&unknown, ext(1, 1, 10, 10)).is_none());
        assert!(desktop_bounds(
            &known1,
            ext(NO_POSITION, NO_POSITION, NO_POSITION, NO_POSITION)
        )
        .is_none());
        assert!(desktop_bounds(&known1, ext(1, 1, 0, 10)).is_none());
        assert!(desktop_bounds(&known1, ext(1, 1, 10, -1)).is_none());
        // the sum does not wrap, and a scale that is not positive is not used
        assert!(desktop_bounds(&known(i32::MAX, 0, Source::X11), ext(10, 0, 5, 5)).is_none());
        let broken = Origin::Known {
            point: Point { x: 0, y: 0 },
            source: Source::Shell,
            scale: 0.0,
        };
        assert!(desktop_bounds(&broken, ext(1, 1, 10, 10)).is_none());
    }
    // ---- XWayland on a scaled desktop (measured on the real machine at 125 %) ----

    fn monitor(index: usize, x: i32, y: i32, scale: f64, w: u32, h: u32) -> Monitor {
        Monitor {
            index,
            name: format!("M{index}"),
            rect: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            scale_factor: scale,
            primary: index == 1,
        }
    }

    /// HDMI-1 at 125 % (logical (1080, 505)) next to monitors at 100 %, X root 8160 x 4898 = twice the logical layout.
    fn space() -> X11Space {
        X11Space {
            scale: 2.0,
            monitors: vec![
                monitor(0, 0, 23, 1.0, 1080, 1920),
                monitor(1, 1350, 631, 1.25, 1920, 1080),
                monitor(2, 1350, 1711, 1.0, 1920, 1080),
                monitor(3, 3750, 0, 1.0, 1080, 1920),
            ],
        }
    }

    fn scaled(w: X11Window, atspi_width: i32) -> (Origin, Origin) {
        let p = Placement {
            x11_windows: vec![w],
            x11_space: Some(space()),
            shell: Shell::Absent,
        };
        let f = WindowFacts {
            pid: Some(200),
            title: "probe".into(),
            width: Some(atspi_width),
        };
        (
            window_origin(&f, &p),
            window_origin(
                &f,
                &Placement {
                    x11_space: None,
                    ..p
                },
            ),
        )
    }

    fn x_window(x: i32, y: i32, width: i32, height: i32) -> X11Window {
        X11Window {
            pid: 200,
            title: "probe".into(),
            x,
            y,
            frame_left: 0,
            frame_top: 0,
            frame_right: 0,
            frame_bottom: 0,
            width,
            height,
        }
    }

    #[test]
    fn an_x11_window_on_a_scaled_desktop_goes_through_the_logical_layout() {
        // the full-screen test window on HDMI-1: X (2160, 1010) 3072 x 1728, GTK says its content is 1536 wide
        let (origin, without) = scaled(x_window(2160, 1010, 3072, 1728), 1536);
        assert_eq!(
            origin,
            Origin::Known {
                point: Point { x: 1350, y: 631 },
                source: Source::X11,
                scale: 1.25
            }
        );
        // the label of that window, 1536 x 864 in GTK's units: the monitor's whole rectangle
        assert_eq!(
            desktop_bounds(
                &origin,
                Extents {
                    x: 0,
                    y: 0,
                    width: 1536,
                    height: 864
                }
            ),
            Some(Rect {
                x: 1350,
                y: 631,
                width: 1920,
                height: 1080
            })
        );
        // what it did before: X pixels taken for desktop pixels, twice too far
        assert_eq!(without.point(), Some(Point { x: 2160, y: 1010 }));
    }

    #[test]
    fn a_window_on_a_100_percent_monitor_of_a_scaled_desktop() {
        // eDP-1: logical (1080, 1369) 1920 x 1080 is X (2160, 2738) 3840 x 2160
        let (origin, _) = scaled(x_window(2160, 2738, 3840, 2160), 1920);
        assert_eq!(
            origin,
            Origin::Known {
                point: Point { x: 1350, y: 1711 },
                source: Source::X11,
                scale: 1.0
            }
        );
    }

    #[test]
    fn a_toolkit_that_measures_in_x_pixels_is_scaled_down_by_the_x_scale_too() {
        // the same window, but the toolkit says 3072 (X pixels): its elements are twice as many units
        let (origin, _) = scaled(x_window(2160, 1010, 3072, 1728), 3072);
        let Origin::Known { point, scale, .. } = origin else {
            panic!("{origin:?}")
        };
        assert_eq!(point, Point { x: 1350, y: 631 });
        assert_eq!(scale, 0.625);
        assert_eq!(
            desktop_bounds(
                &origin,
                Extents {
                    x: 0,
                    y: 0,
                    width: 3072,
                    height: 1728
                }
            ),
            Some(Rect {
                x: 1350,
                y: 631,
                width: 1920,
                height: 1080
            })
        );
    }

    #[test]
    fn a_unit_that_is_neither_gets_no_position() {
        // 2000 is neither 3072 (X pixels) nor 1536 (logical)
        let (origin, _) = scaled(x_window(2160, 1010, 3072, 1728), 2000);
        assert_eq!(origin, Origin::Unknown(Unknown::X11Units));
        assert!(origin.note().unwrap().contains("could not be told"));
        // the width unknown
        let p = Placement {
            x11_windows: vec![x_window(2160, 1010, 3072, 1728)],
            x11_space: Some(space()),
            shell: Shell::Absent,
        };
        assert_eq!(
            window_origin(&facts(Some(200), "probe"), &p),
            Origin::Unknown(Unknown::X11Units)
        );
        // on no monitor
        let (origin, _) = scaled(x_window(20000, 20000, 3072, 1728), 1536);
        assert_eq!(origin, Origin::Unknown(Unknown::X11Units));
    }

    #[test]
    fn the_shadow_of_a_gtk_window_is_taken_off_before_the_size_is_compared() {
        let mut w = x_window(2160 - 28, 1010 - 24, 3072 + 56, 1728 + 48);
        w.frame_left = 28;
        w.frame_right = 28;
        w.frame_top = 24;
        w.frame_bottom = 24;
        let (origin, _) = scaled(w, 1536);
        assert_eq!(origin.point(), Some(Point { x: 1350, y: 631 }));
    }
}
