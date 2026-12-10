//! What differs between desktops, behind one trait, so that the rest of the helpers does not name a compositor.
//!
//! The portals (Screenshot, ScreenCast, RemoteDesktop) are the same interfaces everywhere: `ashpd` is called alike on
//! GNOME and on COSMIC. What the desktop decides is around them: where the monitor layout is read, how the picture of
//! the Screenshot portal is laid out, and what the remote input does with a key that the layout does not have.
//! [`Gnome`] holds what was measured on a real GNOME session; [`Cosmic`] holds what is known of COSMIC and says,
//! next to each point, what is only assumed. [`AnyDesktop`] is the one that the helpers hold: it is chosen from
//! `XDG_CURRENT_DESKTOP`.

use std::future::Future;

use computer_use_core::{Monitor, Point};

/// What the helpers need to know about the desktop they run in.
pub trait Desktop {
    /// For messages: `GNOME`, `COSMIC`.
    fn name(&self) -> &'static str;

    /// The monitors as the project sees them (physical pixels, negative origins kept).
    fn monitors(&self) -> impl Future<Output = Result<Vec<Monitor>, String>> + Send;

    /// What the picture of the Screenshot portal of the whole desktop should be: its origin, its size and the scale it
    /// is drawn at. A picture of another size is refused by the capture, not cropped by guess.
    fn picture_layout(&self, monitors: &[Monitor]) -> Option<(Point, u32, u32, f64)>;

    /// Whether the remote input takes a keysym that no key of the keyboard layout types and drops it without a word,
    /// so that `type_text` has to refuse what it cannot be sure to type.
    fn drops_untypeable_keysyms(&self) -> bool;
}

/// GNOME (Mutter). Everything here was measured on a real session.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gnome;

impl Desktop for Gnome {
    fn name(&self) -> &'static str {
        "GNOME"
    }

    #[cfg(target_os = "linux")]
    fn monitors(&self) -> impl Future<Output = Result<Vec<Monitor>, String>> + Send {
        crate::mutter::monitors()
    }

    #[cfg(not(target_os = "linux"))]
    async fn monitors(&self) -> Result<Vec<Monitor>, String> {
        Err("the monitor layout is read on Linux only".to_string())
    }

    /// The logical layout drawn at the largest scale of the monitors (issue #16).
    fn picture_layout(&self, monitors: &[Monitor]) -> Option<(Point, u32, u32, f64)> {
        crate::mapping::picture_layout(monitors)
    }

    /// Measured with a Japanese layout: `é`, `ñ`, half-width katakana and Japanese text were lost, and the call said ok.
    fn drops_untypeable_keysyms(&self) -> bool {
        true
    }
}

/// COSMIC (cosmic-comp, `xdg-desktop-portal-cosmic`). The monitors come from `xdg_output`, which is tested; the other
/// two points are **assumed** to be GNOME's until they are measured on a real COSMIC session:
/// the picture of the Screenshot portal (a picture of another size is refused, so a wrong guess is not silent) and
/// the keysyms that the remote input drops (the refusal is the careful side).
#[derive(Debug, Clone, Copy, Default)]
pub struct Cosmic;

impl Desktop for Cosmic {
    fn name(&self) -> &'static str {
        "COSMIC"
    }

    #[cfg(target_os = "linux")]
    async fn monitors(&self) -> Result<Vec<Monitor>, String> {
        // the Wayland round trips block: not on the thread of the runtime
        tokio::task::spawn_blocking(crate::wayland_outputs::monitors)
            .await
            .map_err(|e| format!("the monitor layout could not be read: {e}"))?
    }

    #[cfg(not(target_os = "linux"))]
    async fn monitors(&self) -> Result<Vec<Monitor>, String> {
        Err("the monitor layout is read on Linux only".to_string())
    }

    /// Assumed to be GNOME's: not measured yet.
    fn picture_layout(&self, monitors: &[Monitor]) -> Option<(Point, u32, u32, f64)> {
        crate::mapping::picture_layout(monitors)
    }

    /// Assumed: not measured yet.
    fn drops_untypeable_keysyms(&self) -> bool {
        true
    }
}

/// The desktop of this session, chosen from `XDG_CURRENT_DESKTOP`: COSMIC when it names COSMIC, GNOME otherwise (the
/// helpers have run on GNOME until now, and Mutter is what they ask when nothing says another).
#[derive(Debug, Clone, Copy)]
pub enum AnyDesktop {
    Gnome(Gnome),
    Cosmic(Cosmic),
}

impl AnyDesktop {
    /// From the value of `XDG_CURRENT_DESKTOP` (a colon separated list: `COSMIC`, `ubuntu:GNOME`).
    pub fn from_current_desktop(current_desktop: Option<&str>) -> Self {
        if is_cosmic(current_desktop) {
            Self::Cosmic(Cosmic)
        } else {
            Self::Gnome(Gnome)
        }
    }

    /// From the environment of this process.
    pub fn detect() -> Self {
        Self::from_current_desktop(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
    }
}

impl Desktop for AnyDesktop {
    fn name(&self) -> &'static str {
        match self {
            Self::Gnome(d) => d.name(),
            Self::Cosmic(d) => d.name(),
        }
    }

    async fn monitors(&self) -> Result<Vec<Monitor>, String> {
        match self {
            Self::Gnome(d) => d.monitors().await,
            Self::Cosmic(d) => d.monitors().await,
        }
    }

    fn picture_layout(&self, monitors: &[Monitor]) -> Option<(Point, u32, u32, f64)> {
        match self {
            Self::Gnome(d) => d.picture_layout(monitors),
            Self::Cosmic(d) => d.picture_layout(monitors),
        }
    }

    fn drops_untypeable_keysyms(&self) -> bool {
        match self {
            Self::Gnome(d) => d.drops_untypeable_keysyms(),
            Self::Cosmic(d) => d.drops_untypeable_keysyms(),
        }
    }
}

/// Whether `XDG_CURRENT_DESKTOP` (a colon separated list, `COSMIC` or `ubuntu:GNOME`) names COSMIC.
pub fn is_cosmic(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|d| {
        d.split(':')
            .any(|name| name.trim().eq_ignore_ascii_case("COSMIC"))
    })
}

/// The monitors as the project sees them, from the compositor of this session.
pub async fn monitors() -> Result<Vec<Monitor>, String> {
    AnyDesktop::detect().monitors().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosmic_is_found_in_the_list_of_desktops() {
        assert!(is_cosmic(Some("COSMIC")));
        assert!(is_cosmic(Some("pop:COSMIC")));
        assert!(is_cosmic(Some("cosmic")));
        assert!(!is_cosmic(Some("ubuntu:GNOME")));
        assert!(!is_cosmic(Some("")));
        assert!(!is_cosmic(None));
        // a name that only contains it is another desktop
        assert!(!is_cosmic(Some("COSMIC-ish")));
    }

    #[test]
    fn the_desktop_is_chosen_from_the_environment() {
        assert_eq!(
            AnyDesktop::from_current_desktop(Some("COSMIC")).name(),
            "COSMIC"
        );
        assert_eq!(
            AnyDesktop::from_current_desktop(Some("ubuntu:GNOME")).name(),
            "GNOME"
        );
        // nothing says another desktop: GNOME, as the helpers have always asked Mutter
        assert_eq!(AnyDesktop::from_current_desktop(None).name(), "GNOME");
        assert_eq!(
            AnyDesktop::from_current_desktop(Some("KDE")).name(),
            "GNOME"
        );
    }

    #[test]
    fn both_desktops_lay_the_picture_out_by_the_rule_that_was_measured() {
        let monitors = crate::wayland_outputs::layout_of(&[crate::wayland_outputs::Output {
            name: "DP-1".into(),
            logical_x: 0,
            logical_y: 0,
            logical_width: 1536,
            logical_height: 864,
            mode_width: 1920,
            mode_height: 1080,
            transform: 0,
        }])
        .unwrap();
        let expected = crate::mapping::picture_layout(&monitors);
        assert!(expected.is_some());
        assert_eq!(Gnome.picture_layout(&monitors), expected);
        assert_eq!(Cosmic.picture_layout(&monitors), expected);
    }

    #[test]
    fn typing_refuses_what_the_layout_may_not_have_on_both() {
        assert!(Gnome.drops_untypeable_keysyms());
        assert!(Cosmic.drops_untypeable_keysyms());
    }
}
