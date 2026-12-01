use serde::{Deserialize, Serialize};

use crate::geometry::{Point, Rect, Size};

/// A monitor on the virtual desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    pub index: usize,
    pub name: String,
    /// Position and physical size on the virtual desktop. `x`/`y` may be negative.
    pub rect: Rect,
    /// Informational, except for `HidSpace::LogicalDesktop`: the monitor's scale in the compositor (1.25 for 125 %).
    /// The desktop pixels themselves are never converted with it.
    pub scale_factor: f64,
    pub primary: bool,
}

impl Monitor {
    pub fn size(&self) -> Size {
        Size {
            width: self.rect.width,
            height: self.rect.height,
        }
    }
}

/// The largest scale factor of any monitor (at least 1): the factor by which the project's desktop pixels
/// are the compositor's logical pixels (`Monitor::rect` positions are logical positions times it, and each monitor
/// keeps its physical size).
pub fn largest_scale(monitors: &[Monitor]) -> f64 {
    monitors
        .iter()
        .map(|m| m.scale_factor)
        .filter(|s| s.is_finite() && *s > 0.0)
        .fold(1.0_f64, f64::max)
}

fn own_scale(m: &Monitor) -> f64 {
    if m.scale_factor.is_finite() && m.scale_factor > 0.0 {
        m.scale_factor
    } else {
        1.0
    }
}

/// The rectangle of a monitor in the compositor's logical pixels, as floating point.
fn logical_rect(m: &Monitor, factor: f64) -> (f64, f64, f64, f64) {
    let scale = own_scale(m);
    (
        f64::from(m.rect.x) / factor,
        f64::from(m.rect.y) / factor,
        f64::from(m.rect.width) / scale,
        f64::from(m.rect.height) / scale,
    )
}

/// The smallest rectangle, in the compositor's logical pixels, containing every monitor. On GNOME (Mutter) this
/// is what an absolute pointer's range covers: with monitors of different scales it is *not* the bounding
/// rectangle of the desktop pixels scaled down by one number, because the positions are scaled and the sizes are
/// not.
pub fn logical_bounding_rect(monitors: &[Monitor]) -> Option<Rect> {
    let factor = largest_scale(monitors);
    let mut rects = monitors.iter().map(|m| logical_rect(m, factor));
    let (x, y, w, h) = rects.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (x, y, x + w, y + h);
    for (x, y, w, h) in rects {
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x + w);
        y1 = y1.max(y + h);
    }
    Some(Rect {
        x: x0.round() as i32,
        y: y0.round() as i32,
        width: (x1 - x0).round().max(1.0) as u32,
        height: (y1 - y0).round().max(1.0) as u32,
    })
}

/// A desktop pixel as the compositor's logical position: the monitor the pixel is on moves it to that monitor's
/// logical origin and divides the offset into the monitor by the monitor's own scale. A pixel on no monitor is
/// taken to the nearest one first.
pub fn desktop_to_logical(monitors: &[Monitor], p: Point) -> Option<Point> {
    let factor = largest_scale(monitors);
    let distance = |m: &Monitor| {
        let dx = (m.rect.x - p.x)
            .max(0)
            .max(p.x - (m.rect.x + m.rect.width as i32 - 1));
        let dy = (m.rect.y - p.y)
            .max(0)
            .max(p.y - (m.rect.y + m.rect.height as i32 - 1));
        i64::from(dx).pow(2) + i64::from(dy).pow(2)
    };
    let m = monitors.iter().min_by_key(|m| distance(m))?;
    let x = p.x.clamp(m.rect.x, m.rect.x + m.rect.width as i32 - 1);
    let y = p.y.clamp(m.rect.y, m.rect.y + m.rect.height as i32 - 1);
    let scale = own_scale(m);
    Some(Point {
        x: (f64::from(m.rect.x) / factor + f64::from(x - m.rect.x) / scale).round() as i32,
        y: (f64::from(m.rect.y) / factor + f64::from(y - m.rect.y) / scale).round() as i32,
    })
}

/// A window's client rectangle as the compositor says it, in logical pixels, turned into the desktop pixel of
/// its top-left corner and the scale of the monitor it is on (which the window's own logical pixels, and
/// everything inside it, are multiplied by to get desktop pixels).
///
/// The monitor is the one that holds the **middle** of the rectangle, so a window pushed partly off its monitor
/// still belongs to one. A monitor sits at its logical position times the largest scale (`display::layout`), and
/// a point `d` logical pixels into it is `d` times the monitor's own scale pixels into its rectangle.
/// `None` when the middle is on no monitor.
pub fn logical_origin_to_desktop(
    monitors: &[Monitor],
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) -> Option<(Point, f64)> {
    logical_origin_to_desktop_f(
        monitors,
        f64::from(x),
        f64::from(y),
        f64::from(width),
        f64::from(height),
    )
}

/// [`logical_origin_to_desktop`] for a rectangle that is not on whole logical pixels (an X window's position
/// divided by the X server's scale).
pub fn logical_origin_to_desktop_f(
    monitors: &[Monitor],
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(Point, f64)> {
    let factor = largest_scale(monitors);
    let cx = x + width.max(0.0) / 2.0;
    let cy = y + height.max(0.0) / 2.0;
    monitors.iter().find_map(|m| {
        let scale = own_scale(m);
        let (x0, y0, w, h) = logical_rect(m, factor);
        if cx >= x0 && cx < x0 + w && cy >= y0 && cy < y0 + h {
            Some((
                Point {
                    x: (f64::from(m.rect.x) + (x - x0) * scale).round() as i32,
                    y: (f64::from(m.rect.y) + (y - y0) * scale).round() as i32,
                },
                scale,
            ))
        } else {
            None
        }
    })
}

/// The smallest rectangle containing every monitor.
pub fn bounding_rect(monitors: &[Monitor]) -> Option<Rect> {
    let first = monitors.first()?;
    let (mut x0, mut y0) = (first.rect.x as i64, first.rect.y as i64);
    let (mut x1, mut y1) = (x0 + first.rect.width as i64, y0 + first.rect.height as i64);
    for m in &monitors[1..] {
        x0 = x0.min(m.rect.x as i64);
        y0 = y0.min(m.rect.y as i64);
        x1 = x1.max(m.rect.x as i64 + m.rect.width as i64);
        y1 = y1.max(m.rect.y as i64 + m.rect.height as i64);
    }
    Some(Rect {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0) as u32,
        height: (y1 - y0) as u32,
    })
}

#[cfg(test)]
mod logical_tests {
    use super::*;
    use crate::geometry::desktop_to_hid;
    use crate::input::HidSpace;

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

    // Measured on the GNOME desktop with the USB device: HDMI-1 at 125 % next to monitors at 100 %.
    // Desktop pixels are logical positions times 1.25 and each monitor keeps its physical size.
    fn gnome_125() -> Vec<Monitor> {
        vec![
            monitor(0, 0, 23, 1.0, 1080, 1920),
            monitor(1, 1350, 631, 1.25, 1920, 1080),
            monitor(2, 1350, 1711, 1.0, 1920, 1080),
            monitor(3, 3750, 0, 1.0, 1080, 1920),
        ]
    }

    #[test]
    fn the_logical_bounding_rectangle_is_not_the_desktop_one_scaled() {
        let ms = gnome_125();
        assert_eq!(
            logical_bounding_rect(&ms).unwrap(),
            Rect {
                x: 0,
                y: 0,
                width: 4080,
                height: 2449
            }
        );
        // the desktop pixels' own rectangle, which a range mapped by Mutter does not cover
        assert_eq!(bounding_rect(&ms).unwrap().width, 4830);
    }

    #[test]
    fn a_desktop_pixel_is_taken_to_the_logical_position_by_its_monitor() {
        let ms = gnome_125();
        // the middle of HDMI-1 (125 %): 1080 + 960 / 1.25, 504.8 + 540 / 1.25
        assert_eq!(
            desktop_to_logical(&ms, Point { x: 2310, y: 1171 }),
            Some(Point { x: 1848, y: 937 })
        );
        // the middle of eDP-1 (100 %) is moved by the largest scale, not scaled
        assert_eq!(
            desktop_to_logical(&ms, Point { x: 2310, y: 2251 }),
            Some(Point { x: 2040, y: 1909 })
        );
        // a pixel in a gap goes to the nearest monitor first
        assert_eq!(
            desktop_to_logical(&ms, Point { x: 1200, y: 100 }),
            desktop_to_logical(&ms, Point { x: 1079, y: 100 })
        );
        assert_eq!(desktop_to_logical(&[], Point { x: 0, y: 0 }), None);
    }

    #[test]
    fn the_logical_space_aims_where_the_desktop_one_missed() {
        let ms = gnome_125();
        let aim = Point { x: 2310, y: 1171 };
        let logical = HidSpace::LogicalDesktop.rect(&ms).unwrap();
        let (hx, hy) = desktop_to_hid(&logical, HidSpace::LogicalDesktop.place(&ms, aim));
        // what the compositor does with the device's range: it covers the logical rectangle
        let landed = (
            f64::from(hx) / 32767.0 * f64::from(logical.width),
            f64::from(hy) / 32767.0 * f64::from(logical.height),
        );
        assert!(
            (landed.0 - 1848.0).abs() < 1.0 && (landed.1 - 937.0).abs() < 1.0,
            "{landed:?}"
        );
        // the desktop-pixel space lands 100 px away (measured: (+103.5, +90.5) in the window)
        let desktop = HidSpace::VirtualDesktop.rect(&ms).unwrap();
        let (dx, dy) = desktop_to_hid(&desktop, aim);
        let missed = (
            f64::from(dx) / 32767.0 * f64::from(logical.width),
            f64::from(dy) / 32767.0 * f64::from(logical.height),
        );
        assert!((missed.0 - 1848.0).abs() > 90.0, "{missed:?}");
    }

    #[test]
    fn with_one_scale_everywhere_the_two_spaces_agree() {
        let ms = vec![
            monitor(0, 0, 0, 1.0, 1920, 1080),
            monitor(1, 1920, 0, 1.0, 1920, 1080),
        ];
        assert_eq!(HidSpace::LogicalDesktop.rect(&ms), bounding_rect(&ms));
        let p = Point { x: 2500, y: 300 };
        assert_eq!(HidSpace::LogicalDesktop.place(&ms, p), p);
        assert_eq!(HidSpace::VirtualDesktop.place(&ms, p), p);
    }
}
