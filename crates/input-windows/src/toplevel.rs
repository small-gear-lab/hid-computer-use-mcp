//! Which top-level windows `input windows` lists. The facts come from Windows (`win`); the decision
//! is here, so it is tested on any system.
//!
//! What the documentation says, and what it leaves out:
//!
//! - `EnumWindows` does not say in which order it enumerates, so the list is "in the order the
//!   system gave them" and nothing here (or in the tool text) calls it the z-order.
//! - A window with the `WS_EX_TOOLWINDOW` style "does not appear in the taskbar or in the dialog that
//!   appears when the user presses ALT+TAB"; `WS_EX_APPWINDOW` "forces a top-level window onto the
//!   taskbar". The page does not say which wins when both are set; such a window is listed (the
//!   taskbar is where a person looks for it).
//! - `IsWindowVisible` is true for a window that is totally covered, and says nothing about cloaking:
//!   a cloaked window (`DWMWA_CLOAKED` is not 0; a window on another virtual desktop, a suspended
//!   app's ghost) is visible by that test but not on screen, so it is left out.
//! - WSLg shows a Linux window as one `RAIL_WINDOW` and adds more top-level windows for what it draws
//!   around it (borders, shadows, the title strip), all titled `sub-surface (Linux)`, each owned by
//!   the window it belongs to. Seen on a real session: 19 of 26 listed windows were these slivers
//!   (10 px wide and the like). They are styled like the real windows, so only the owner, the class
//!   and the title tell them apart; see [`is_wslg_sub_surface`].
//! - A minimized window has no place on screen. Windows keeps its rectangle at about
//!   (-32000, -32000), which is not where anything is, so no `bounds` is reported for it
//!   ([`reported_bounds`]).

use computer_use_core::Rect;

/// `WS_EX_TOOLWINDOW` and `WS_EX_APPWINDOW`, as documented on the extended window styles page.
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;

/// What is known about a top-level window.
#[derive(Clone, Copy, Debug)]
pub struct Facts {
    /// `IsWindowVisible`: the window has the `WS_VISIBLE` style.
    pub visible: bool,
    /// `DWMWA_CLOAKED` is not 0.
    pub cloaked: bool,
    /// The extended window styles (`GWL_EXSTYLE`).
    pub ex_style: u32,
    /// The window has a caption text.
    pub has_title: bool,
    /// [`is_wslg_sub_surface`]: a border or shadow piece that WSLg draws around a Linux window.
    pub sub_surface: bool,
}

/// Whether a window is one a person would call "a window": visible, on screen, with a title, and
/// on the taskbar (a tool window is not, unless it forces itself onto it), and not a piece WSLg
/// draws around another window.
pub fn listed(f: Facts) -> bool {
    let tool = f.ex_style & WS_EX_TOOLWINDOW != 0;
    let app = f.ex_style & WS_EX_APPWINDOW != 0;
    f.visible && !f.cloaked && f.has_title && !f.sub_surface && (!tool || app)
}

/// A piece WSLg draws around a Linux window: owned by another window, class `RAIL_WINDOW`, and a
/// title that starts with `sub-surface` (Weston's name for it). All three are required: an owned
/// window alone is often a real one (a "Save as" dialog), and so is a `RAIL_WINDOW` (a Linux
/// application's own dialog, which has its own title).
pub fn is_wslg_sub_surface(class: &str, title: &str, owned: bool) -> bool {
    owned && class == "RAIL_WINDOW" && title.starts_with("sub-surface")
}

/// The rectangle to report for a window: none for a minimized one (see the module text).
pub fn reported_bounds(minimized: bool, rect: Option<Rect>) -> Option<Rect> {
    if minimized {
        None
    } else {
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: Facts = Facts {
        visible: true,
        cloaked: false,
        ex_style: 0,
        has_title: true,
        sub_surface: false,
    };

    #[test]
    fn an_ordinary_window_is_listed() {
        assert!(listed(NORMAL));
    }

    #[test]
    fn what_is_not_on_screen_or_has_no_name_is_left_out() {
        assert!(!listed(Facts {
            visible: false,
            ..NORMAL
        }));
        assert!(!listed(Facts {
            cloaked: true,
            ..NORMAL
        }));
        assert!(!listed(Facts {
            has_title: false,
            ..NORMAL
        }));
    }

    #[test]
    fn a_tool_window_is_left_out_unless_it_forces_itself_onto_the_taskbar() {
        assert!(!listed(Facts {
            ex_style: WS_EX_TOOLWINDOW,
            ..NORMAL
        }));
        assert!(listed(Facts {
            ex_style: WS_EX_APPWINDOW,
            ..NORMAL
        }));
        assert!(listed(Facts {
            ex_style: WS_EX_TOOLWINDOW | WS_EX_APPWINDOW,
            ..NORMAL
        }));
        // other style bits change nothing
        assert!(listed(Facts {
            ex_style: 0x0000_0008 | 0x0000_0100,
            ..NORMAL
        }));
    }

    #[test]
    fn a_wslg_border_piece_is_left_out_but_a_real_window_of_the_same_class_is_not() {
        // what a real session showed: the pieces are owned RAIL_WINDOWs titled "sub-surface (Linux)"
        assert!(is_wslg_sub_surface(
            "RAIL_WINDOW",
            "sub-surface (Linux)",
            true
        ));
        assert!(!listed(Facts {
            sub_surface: true,
            ..NORMAL
        }));
        // the Linux window itself: not owned
        assert!(!is_wslg_sub_surface("RAIL_WINDOW", "note (Linux)", false));
        // a Linux application's own dialog: owned, but it has its own title
        assert!(!is_wslg_sub_surface("RAIL_WINDOW", "Save As (Linux)", true));
        // an owned dialog of an ordinary application
        assert!(!is_wslg_sub_surface("#32770", "sub-surface", true));
        // the title alone, without the owner, is not enough
        assert!(!is_wslg_sub_surface(
            "RAIL_WINDOW",
            "sub-surface (Linux)",
            false
        ));
    }

    #[test]
    fn a_minimized_window_has_no_bounds_and_another_keeps_them() {
        let rect = Rect {
            x: -32000,
            y: -32000,
            width: 160,
            height: 28,
        };
        assert!(reported_bounds(true, Some(rect)).is_none());
        assert!(reported_bounds(true, None).is_none());
        assert_eq!(reported_bounds(false, Some(rect)), Some(rect));
        assert!(reported_bounds(false, None).is_none());
    }
}
