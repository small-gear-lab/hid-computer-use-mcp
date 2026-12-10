//! Which desktop this is, and so where to ask for the monitor layout: Mutter's `DisplayConfig` on GNOME, the
//! outputs of the Wayland compositor (`wayland_outputs`) on COSMIC.

/// Whether `XDG_CURRENT_DESKTOP` (a colon separated list, `COSMIC` or `ubuntu:GNOME`) names COSMIC.
pub fn is_cosmic(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|d| {
        d.split(':')
            .any(|name| name.trim().eq_ignore_ascii_case("COSMIC"))
    })
}

/// The monitors as the project sees them, from the compositor of this session.
#[cfg(target_os = "linux")]
pub async fn monitors() -> Result<Vec<computer_use_core::Monitor>, String> {
    if is_cosmic(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref()) {
        // the Wayland round trips block: not on the thread of the runtime
        tokio::task::spawn_blocking(crate::wayland_outputs::monitors)
            .await
            .map_err(|e| format!("the monitor layout could not be read: {e}"))?
    } else {
        crate::mutter::monitors().await
    }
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
}
