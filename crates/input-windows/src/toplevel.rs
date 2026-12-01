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
}

/// Whether a window is one a person would call "a window": visible, on screen, with a title, and
/// on the taskbar (a tool window is not, unless it forces itself onto it).
pub fn listed(f: Facts) -> bool {
    let tool = f.ex_style & WS_EX_TOOLWINDOW != 0;
    let app = f.ex_style & WS_EX_APPWINDOW != 0;
    f.visible && !f.cloaked && f.has_title && (!tool || app)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: Facts = Facts {
        visible: true,
        cloaked: false,
        ex_style: 0,
        has_title: true,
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
}
