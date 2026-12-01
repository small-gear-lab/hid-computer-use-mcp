//! The desktop layout, from what GNOME's Mutter reports, as the project's physical monitors.
//! Free of D-Bus (the D-Bus call is in `mutter.rs`), so the arithmetic is tested.
//!
//! Mutter reports **logical** monitors (a position, a scale, and the monitors in it) and the
//! **modes** of each physical monitor. A monitor's physical size is its current mode; its
//! position is the logical position times one factor shared by all monitors, the **largest scale**.
//! A single factor keeps the arrangement (left of, above) and, since each monitor keeps its own
//! physical size, never makes two monitors overlap; with different scales it may leave gaps,
//! which belong to no monitor. Conversions are always relative to one monitor, so the absolute
//! offset only has to be consistent between `monitors` and the pointer/crop code.

use computer_use_core::{Monitor, Rect};

#[derive(Clone, Debug, PartialEq)]
pub struct PhysicalMonitor {
    pub connector: String,
    /// Size of the current mode, in physical pixels.
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LogicalMonitor {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub primary: bool,
    /// The connectors shown in this logical monitor (more than one when mirrored).
    pub connectors: Vec<String>,
    /// Mutter's `transform` of the logical monitor (see [`swaps_axes`]).
    pub transform: u32,
}

/// Whether a Mutter `transform` turns the monitor on its side, so that its width and height trade
/// places. The values are those of `org.gnome.Mutter.DisplayConfig` as Mutter's own `gdctl` reads them:
/// 0 normal, 1 rotated 90, 2 rotated 180, 3 rotated 270, 4 flipped, 5 flipped and rotated 90,
/// **6 flipped and rotated 270**, **7 flipped and rotated 180**. That is not the order of Wayland's
/// `wl_output` transform for the last two, so it must not be assumed from there. `None` for a value
/// Mutter does not define: guessing a size would put a monitor in the wrong place.
pub fn swaps_axes(transform: u32) -> Option<bool> {
    match transform {
        0 | 2 | 4 | 7 => Some(false),
        1 | 3 | 5 | 6 => Some(true),
        _ => None,
    }
}

pub fn layout(
    physical: &[PhysicalMonitor],
    logical: &[LogicalMonitor],
) -> Result<Vec<Monitor>, String> {
    if logical.is_empty() {
        return Err("the compositor reports no monitor".into());
    }
    let factor = logical.iter().map(|l| l.scale).fold(1.0_f64, f64::max);
    let mut found: Vec<(Monitor, i32, i32)> = Vec::new();
    for l in logical {
        let connector = l
            .connectors
            .first()
            .ok_or_else(|| "a logical monitor has no monitor in it".to_string())?;
        let p = physical
            .iter()
            .find(|p| &p.connector == connector)
            .ok_or_else(|| format!("no mode known for {connector}"))?;
        if !(l.scale.is_finite() && l.scale >= 1.0 / 4.0 && l.scale <= 8.0) {
            return Err(format!("{connector} reports the scale {}", l.scale));
        }
        let on_its_side = swaps_axes(l.transform)
            .ok_or_else(|| format!("{connector} reports the transform {}", l.transform))?;
        // A monitor turned on its side shows its mode the other way round: 1920x1080 rotated by 90
        // is 1080 wide and 1920 high on the desktop.
        let (width, height) = if on_its_side {
            (p.height, p.width)
        } else {
            (p.width, p.height)
        };
        found.push((
            Monitor {
                index: 0,
                name: connector.clone(),
                rect: Rect {
                    x: (l.x as f64 * factor).round() as i32,
                    y: (l.y as f64 * factor).round() as i32,
                    width,
                    height,
                },
                scale_factor: l.scale,
                primary: l.primary,
            },
            l.x,
            l.y,
        ));
    }
    // A stable order: left to right, then top to bottom, by logical position.
    found.sort_by_key(|(_, x, y)| (*x, *y));
    Ok(found
        .into_iter()
        .enumerate()
        .map(|(index, (mut m, _, _))| {
            m.index = index;
            m
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phys(connector: &str, width: u32, height: u32) -> PhysicalMonitor {
        PhysicalMonitor {
            connector: connector.into(),
            width,
            height,
        }
    }

    fn logical(connector: &str, x: i32, y: i32, scale: f64, primary: bool) -> LogicalMonitor {
        LogicalMonitor {
            x,
            y,
            scale,
            primary,
            connectors: vec![connector.into()],
            transform: 0,
        }
    }

    fn turned(mut l: LogicalMonitor, transform: u32) -> LogicalMonitor {
        l.transform = transform;
        l
    }

    #[test]
    fn one_monitor_at_scale_one() {
        let m = layout(
            &[phys("eDP-1", 1920, 1080)],
            &[logical("eDP-1", 0, 0, 1.0, true)],
        )
        .unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!(
            (m[0].rect.x, m[0].rect.y, m[0].rect.width, m[0].rect.height),
            (0, 0, 1920, 1080)
        );
        assert!(m[0].primary);
    }

    #[test]
    fn negative_origins_and_the_order_are_kept() {
        let m = layout(
            &[phys("DP-1", 3072, 1728), phys("eDP-1", 1920, 1080)],
            &[
                logical("DP-1", 1920, -1513, 1.0, false),
                logical("eDP-1", 0, 0, 1.0, true),
            ],
        )
        .unwrap();
        assert_eq!(m[0].name, "eDP-1");
        assert_eq!(m[1].name, "DP-1");
        assert_eq!((m[1].rect.x, m[1].rect.y), (1920, -1513));
        assert_eq!((m[0].index, m[1].index), (0, 1));
    }

    #[test]
    fn mixed_scales_keep_each_size_and_never_overlap() {
        // Left: 3840x2160 at 2 (logical 1920x1080). Right: 1920x1080 at 1 starts at logical 1920.
        let m = layout(
            &[phys("A", 3840, 2160), phys("B", 1920, 1080)],
            &[
                logical("A", 0, 0, 2.0, true),
                logical("B", 1920, 0, 1.0, false),
            ],
        )
        .unwrap();
        let (a, b) = (&m[0].rect, &m[1].rect);
        assert_eq!(
            (a.width, a.height, b.width, b.height),
            (3840, 2160, 1920, 1080)
        );
        assert!(a.x + a.width as i32 <= b.x, "{a:?} {b:?}");
    }

    #[test]
    fn this_machines_four_monitors_two_of_them_turned_on_their_side() {
        // Read from a real GNOME 50 session (`gdctl show`): all four modes are 1920x1080 at scale 1;
        // DVI-I-1 and DVI-I-2 are rotated by 90 (transform 1), which is why HDMI-1 starts at x = 1080
        // (the width of the rotated DVI-I-1) and DVI-I-2 at x = 3000 (HDMI-1 ends there).
        let monitors = layout(
            &[
                phys("HDMI-1", 1920, 1080),
                phys("eDP-1", 1920, 1080),
                phys("DVI-I-1", 1920, 1080),
                phys("DVI-I-2", 1920, 1080),
            ],
            &[
                turned(logical("DVI-I-2", 3000, 0, 1.0, false), 1),
                logical("HDMI-1", 1080, 289, 1.0, true),
                logical("eDP-1", 1080, 1369, 1.0, false),
                turned(logical("DVI-I-1", 0, 18, 1.0, false), 1),
            ],
        )
        .unwrap();
        let seen: Vec<_> = monitors
            .iter()
            .map(|m| {
                (
                    m.name.as_str(),
                    m.rect.x,
                    m.rect.y,
                    m.rect.width,
                    m.rect.height,
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("DVI-I-1", 0, 18, 1080, 1920),
                ("HDMI-1", 1080, 289, 1920, 1080),
                ("eDP-1", 1080, 1369, 1920, 1080),
                ("DVI-I-2", 3000, 0, 1080, 1920),
            ]
        );
        // the monitors tile without overlapping: each starts where its neighbour ends
        assert_eq!(
            monitors[0].rect.x + monitors[0].rect.width as i32,
            monitors[1].rect.x
        );
        assert_eq!(
            monitors[1].rect.x + monitors[1].rect.width as i32,
            monitors[3].rect.x
        );
    }

    #[test]
    fn only_the_quarter_turns_trade_width_and_height() {
        // Mutter's values: 6 is flipped-270 (it turns), 7 is flipped-180 (it does not): the reverse of
        // what Wayland's wl_output order would suggest.
        for (transform, swaps) in [
            (0, false),
            (1, true),
            (2, false),
            (3, true),
            (4, false),
            (5, true),
            (6, true),
            (7, false),
        ] {
            let m = layout(
                &[phys("A", 1920, 1080)],
                &[turned(logical("A", 0, 0, 1.0, true), transform)],
            )
            .unwrap();
            let (w, h) = (m[0].rect.width, m[0].rect.height);
            assert_eq!(
                (w, h),
                if swaps { (1080, 1920) } else { (1920, 1080) },
                "{transform}"
            );
        }
    }

    #[test]
    fn a_transform_mutter_does_not_define_is_an_error_not_a_guess() {
        let error = layout(
            &[phys("A", 1920, 1080)],
            &[turned(logical("A", 0, 0, 1.0, true), 8)],
        )
        .unwrap_err();
        assert!(error.contains("transform 8"), "{error}");
    }

    #[test]
    fn a_mirrored_monitor_counts_once() {
        let mut l = logical("A", 0, 0, 1.0, true);
        l.connectors.push("B".into());
        let m = layout(&[phys("A", 1280, 720), phys("B", 1280, 720)], &[l]).unwrap();
        assert_eq!(m.len(), 1);
    }

    #[test]
    fn missing_information_is_an_error() {
        assert!(layout(&[], &[]).is_err());
        assert!(layout(&[], &[logical("A", 0, 0, 1.0, true)])
            .unwrap_err()
            .contains("no mode"));
        assert!(layout(&[phys("A", 1, 1)], &[logical("A", 0, 0, 0.0, true)]).is_err());
        let empty = LogicalMonitor {
            connectors: vec![],
            ..logical("A", 0, 0, 1.0, true)
        };
        assert!(layout(&[phys("A", 1, 1)], &[empty]).is_err());
    }
}
