//! Coordinate work for the portal helpers, kept free of D-Bus so it can be tested.
//!
//! The server speaks **physical** virtual-desktop pixels (`computer-use-core`). GNOME/Wayland
//! speaks **logical** pixels (physical divided by the monitor's scale, which may be fractional).
//! The RemoteDesktop portal takes a position *inside a stream* (one stream per monitor). The stream
//! carries the monitor at its **physical** size (the PipeWire frames are 1920x1080 for a 1920x1080 monitor
//! at 125 %), although the portal says the stream is 1536x864 (its logical size), and the compositor takes
//! the position in the frames' pixels: measured with a monitor at 1.25, the middle of the monitor sent as
//! 768 of 1536 landed at 614 (768/1920 of the way), and sent as 960 of 1920 it lands in the middle. So a
//! position is the physical offset into the monitor, and no scale is applied; the logical size of a stream
//! is only used to tell which stream is which monitor.

use computer_use_core::{Monitor, Point, Rect};

/// A stream of the RemoteDesktop / ScreenCast session: one monitor, in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream {
    pub node_id: u32,
    /// Position of the monitor in the compositor's logical space.
    pub x: i32,
    pub y: i32,
    /// Logical size.
    pub width: u32,
    pub height: u32,
}

/// Which stream belongs to which monitor, by index into `monitors`.
///
/// Both lists are put in the order of their position (left to right, then top to bottom) and
/// paired; a pair is accepted only when the physical size is a plausible multiple of the logical
/// size (the same on both axes, between 1x and 4x). Anything else is an error: sending a pointer
/// move to a guessed monitor would be worse than refusing.
pub fn match_streams(
    monitors: &[Monitor],
    streams: &[Stream],
) -> Result<Vec<(usize, Stream)>, String> {
    if monitors.len() != streams.len() {
        return Err(format!(
            "the session has {} streams but the desktop has {} monitors",
            streams.len(),
            monitors.len()
        ));
    }
    let mut by_position: Vec<usize> = (0..monitors.len()).collect();
    by_position.sort_by_key(|&i| (monitors[i].rect.x, monitors[i].rect.y));
    let mut sorted_streams = streams.to_vec();
    sorted_streams.sort_by_key(|s| (s.x, s.y));

    let mut pairs = Vec::new();
    for (&i, stream) in by_position.iter().zip(sorted_streams) {
        let rect = monitors[i].rect;
        if is_rotated(rect, &stream) {
            // COSMIC says the stream of a monitor turned by 90 degrees at its unturned size (1920x1080 for
            // a 1080x1920 monitor). Where a position in such a stream lands has not been measured, and a
            // guess would move the pointer to the wrong place, so the monitor is left out: the others
            // stay usable, and `hello` reports only the monitors that are reachable.
            continue;
        }
        if !plausible_scale(rect, stream.width, stream.height) {
            return Err(format!(
                "monitor {} is {}x{} physical but its stream is {}x{} logical: not a usable scale",
                monitors[i].index, rect.width, rect.height, stream.width, stream.height
            ));
        }
        pairs.push((i, stream));
    }
    pairs.sort_by_key(|(i, _)| *i);
    Ok(pairs)
}

/// Whether `plausible_scale` holds for the sizes as they are given.
fn plausible_scale(rect: Rect, width: u32, height: u32) -> bool {
    let sx = rect.width as f64 / width.max(1) as f64;
    let sy = rect.height as f64 / height.max(1) as f64;
    (1.0 - 1e-3..=4.0 + 1e-3).contains(&sx) && (sx - sy).abs() < 0.01
}

/// A monitor whose stream has the width and the height the other way round (the monitor is turned by 90 or
/// 270 degrees): the sizes fit only when the stream is turned.
fn is_rotated(rect: Rect, stream: &Stream) -> bool {
    !plausible_scale(rect, stream.width, stream.height)
        && plausible_scale(rect, stream.height, stream.width)
}

/// The monitor that contains `p` (physical desktop pixels).
pub fn monitor_at(monitors: &[Monitor], p: Point) -> Option<usize> {
    monitors.iter().position(|m| contains(&m.rect, p))
}

fn contains(r: &Rect, p: Point) -> bool {
    (p.x as i64) >= r.x as i64
        && (p.y as i64) >= r.y as i64
        && (p.x as i64) < r.x as i64 + r.width as i64
        && (p.y as i64) < r.y as i64 + r.height as i64
}

/// A position inside a monitor's stream for the physical point `p` on the monitor `monitor`: the offset into
/// the monitor in physical pixels (the stream's frames are at the monitor's physical size), at the pixel's
/// centre (`+ 0.5`), kept inside the monitor.
pub fn to_stream_position(monitor: &Monitor, p: Point) -> (f64, f64) {
    let rect = monitor.rect;
    let (w, h) = (rect.width.max(1) as f64, rect.height.max(1) as f64);
    let x = (p.x as i64 - rect.x as i64) as f64 + 0.5;
    let y = (p.y as i64 - rect.y as i64) as f64 + 0.5;
    (
        x.clamp(0.0, w - f64::EPSILON * w),
        y.clamp(0.0, h - f64::EPSILON * h),
    )
}

/// The scale at which GNOME draws the whole desktop into a screenshot: the **largest** scale of any
/// monitor (at least 1). Measured on GNOME 50 with one monitor at 1.25 and three at 1.0: the picture was
/// the logical layout (4080x2449) drawn at 1.25, 5100x3061, so a monitor at a smaller scale is enlarged.
pub fn picture_scale(monitors: &[Monitor]) -> f64 {
    monitors
        .iter()
        .map(|m| m.scale_factor)
        .fold(1.0_f64, f64::max)
}

/// The top-left corner of the desktop (the smallest position of any monitor).
pub fn desktop_origin(monitors: &[Monitor]) -> Option<Point> {
    Some(Point {
        x: monitors.iter().map(|m| m.rect.x).min()?,
        y: monitors.iter().map(|m| m.rect.y).min()?,
    })
}

/// The region of `monitor` inside the Screenshot portal's picture, whose top-left is the desktop's
/// (`origin`). The monitors' positions are the logical ones times `factor` (see `display::layout`), so
/// they are already the positions in a picture drawn at `factor`; the size is the monitor's logical size
/// times `factor`, that is its physical size times `factor` over its own scale. It equals the physical
/// size for a monitor at the largest scale and is larger for one at a smaller scale.
pub fn picture_rect(monitor: &Monitor, factor: f64, origin: Point) -> Rect {
    let own = if monitor.scale_factor > 0.0 {
        monitor.scale_factor
    } else {
        1.0
    };
    Rect {
        x: monitor.rect.x - origin.x,
        y: monitor.rect.y - origin.y,
        width: (monitor.rect.width as f64 * factor / own).round() as u32,
        height: (monitor.rect.height as f64 * factor / own).round() as u32,
    }
}

pub use computer_use_core::logical_origin_to_desktop;

/// What the Screenshot portal's picture should be: its origin, its size (the bounding box of every
/// monitor's region) and the scale it is drawn at.
pub fn picture_layout(monitors: &[Monitor]) -> Option<(Point, u32, u32, f64)> {
    let origin = desktop_origin(monitors)?;
    let factor = picture_scale(monitors);
    let (mut width, mut height) = (0i64, 0i64);
    for m in monitors {
        let r = picture_rect(m, factor, origin);
        width = width.max(r.x as i64 + r.width as i64);
        height = height.max(r.y as i64 + r.height as i64);
    }
    Some((origin, width as u32, height as u32, factor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(index: usize, x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            index,
            name: format!("M{index}"),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            scale_factor: 1.0,
            primary: index == 0,
        }
    }

    fn stream(node_id: u32, x: i32, y: i32, width: u32, height: u32) -> Stream {
        Stream {
            node_id,
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_monitor_turned_by_90_degrees_is_left_out_and_the_others_are_kept() {
        // Measured on COSMIC: the portal says a 1080x1920 monitor (DVI-I-1, rotate90) has a 1920x1080 stream.
        let monitors = [
            monitor(0, 0, 0, 1080, 1920),
            monitor(1, 1080, 330, 1920, 1080),
        ];
        let streams = [
            stream(10, 0, 0, 1920, 1080),
            stream(11, 1080, 330, 1920, 1080),
        ];
        let pairs = match_streams(&monitors, &streams).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, 1);
        assert_eq!(pairs[0].1.node_id, 11);
    }

    #[test]
    fn a_size_that_fits_neither_way_is_still_an_error() {
        let monitors = [monitor(0, 0, 0, 1000, 1000)];
        let streams = [stream(1, 0, 0, 1920, 1080)];
        assert!(match_streams(&monitors, &streams).is_err());
    }

    #[test]
    fn a_position_is_the_physical_offset_whatever_the_scale() {
        // Measured with a 1920x1080 monitor at 1.25 (stream 1536x864 logical, frames 1920x1080): the middle of
        // the monitor has to be sent as 960.5 of 1920; 768 of 1536 landed at 614 (0.8 of the way).
        for (lw, lh) in [(1920u32, 1080u32), (1536, 864), (1280, 720)] {
            let m = monitor(0, 1350, 631, 1920, 1080);
            let _ = stream(1, 1080, 505, lw, lh); // however big the portal says the stream is
            let (x, y) = to_stream_position(
                &m,
                Point {
                    x: 1350 + 960,
                    y: 631 + 540,
                },
            );
            assert_eq!((x, y), (960.5, 540.5), "stream {lw}x{lh}");
        }
        // the monitor's corners
        let m = monitor(0, 1350, 631, 1920, 1080);
        assert_eq!(
            to_stream_position(&m, Point { x: 1350, y: 631 }),
            (0.5, 0.5)
        );
    }

    #[test]
    fn the_position_is_relative_to_the_monitor_including_negative_origins() {
        let m = monitor(1, 1920, -1513, 3072, 1728);
        assert_eq!(
            to_stream_position(&m, Point { x: 1920, y: -1513 }),
            (0.5, 0.5)
        );
        let (x, y) = to_stream_position(
            &m,
            Point {
                x: 1920 + 3071,
                y: -1513 + 1727,
            },
        );
        assert!(
            x < 3072.0 && y < 1728.0 && x > 3071.0 && y > 1727.0,
            "{x} {y}"
        );
    }

    #[test]
    fn the_last_pixel_stays_inside_the_monitor() {
        let m = monitor(0, 0, 0, 1000, 500);
        let (x, y) = to_stream_position(&m, Point { x: 999, y: 499 });
        assert!(x < 1000.0 && y < 500.0, "{x} {y}");
        // and a point beyond it is kept in
        let (x, y) = to_stream_position(&m, Point { x: 5000, y: 5000 });
        assert!(x < 1000.0 && y < 500.0, "{x} {y}");
    }

    #[test]
    fn streams_are_matched_to_monitors_by_position_whatever_their_order() {
        let monitors = vec![
            monitor(0, 0, 0, 1920, 1080),
            monitor(1, 1920, -1513, 3840, 2160),
        ];
        // Logical layout of the same desktop with the second monitor at 1.5, listed in reverse.
        let streams = vec![
            stream(20, 1920, -1009, 2560, 1440),
            stream(10, 0, 0, 1920, 1080),
        ];
        let pairs = match_streams(&monitors, &streams).unwrap();
        assert_eq!(pairs[0].0, 0);
        assert_eq!(pairs[0].1.node_id, 10);
        assert_eq!(pairs[1].0, 1);
        assert_eq!(pairs[1].1.node_id, 20);
    }

    #[test]
    fn a_mismatch_is_an_error_not_a_guess() {
        let monitors = vec![monitor(0, 0, 0, 1920, 1080)];
        assert!(match_streams(&monitors, &[]).is_err(), "no stream");
        let wrong = [stream(1, 0, 0, 1000, 1000)];
        assert!(match_streams(&monitors, &wrong)
            .unwrap_err()
            .contains("scale"));
        let shrunk = [stream(1, 0, 0, 3840, 2160)];
        assert!(
            match_streams(&monitors, &shrunk).is_err(),
            "logical larger than physical"
        );
        let skewed = [stream(1, 0, 0, 1920, 540)];
        assert!(
            match_streams(&monitors, &skewed).is_err(),
            "different scale per axis"
        );
    }

    #[test]
    fn a_point_in_the_gap_belongs_to_no_monitor() {
        let monitors = vec![
            monitor(0, 0, 0, 1920, 1080),
            monitor(1, 1920, -1513, 3072, 1728),
        ];
        assert_eq!(monitor_at(&monitors, Point { x: 100, y: 100 }), Some(0));
        assert_eq!(monitor_at(&monitors, Point { x: 3000, y: -500 }), Some(1));
        assert_eq!(monitor_at(&monitors, Point { x: 2000, y: 900 }), None);
        assert_eq!(monitor_at(&monitors, Point { x: 1920, y: 215 }), None);
    }

    fn scaled(index: usize, x: i32, y: i32, width: u32, height: u32, scale: f64) -> Monitor {
        Monitor {
            scale_factor: scale,
            ..monitor(index, x, y, width, height)
        }
    }

    #[test]
    fn at_one_scale_the_picture_regions_are_the_physical_rectangles() {
        // the layout of the earlier tests: a 4K monitor above and right of a 1080p one
        let monitors = [
            monitor(0, 0, 0, 1920, 1080),
            monitor(1, 1920, -1513, 3072, 1728),
        ];
        let (origin, width, height, factor) = picture_layout(&monitors).unwrap();
        assert_eq!((origin, factor), (Point { x: 0, y: -1513 }, 1.0));
        assert_eq!((width, height), (4992, 2593));
        let r = picture_rect(&monitors[1], factor, origin);
        assert_eq!((r.x, r.y, r.width, r.height), (1920, 0, 3072, 1728));
    }

    #[test]
    fn a_picture_is_the_logical_layout_drawn_at_the_largest_scale() {
        // Measured on a real GNOME 50 session: HDMI-1 at 1.25, the others at 1.0, two of them rotated.
        // The portal returned a 5100x3061 picture; the monitors' regions in it (each 0-0.1 % black, the
        // gaps between them 98 % black) were the positions as laid out here and the sizes below.
        let monitors = [
            scaled(0, 0, 23, 1080, 1920, 1.0),
            scaled(1, 1350, 631, 1920, 1080, 1.25),
            scaled(2, 1350, 1711, 1920, 1080, 1.0),
            scaled(3, 3750, 0, 1080, 1920, 1.0),
        ];
        let (origin, width, height, factor) = picture_layout(&monitors).unwrap();
        assert_eq!((origin, factor), (Point { x: 0, y: 0 }, 1.25));
        assert_eq!((width, height), (5100, 3061), "what the portal returned");
        let seen: Vec<_> = monitors
            .iter()
            .map(|m| {
                let r = picture_rect(m, factor, origin);
                (r.x, r.y, r.width, r.height)
            })
            .collect();
        assert_eq!(
            seen,
            [
                (0, 23, 1350, 2400),     // 1080x1920 enlarged by 1.25
                (1350, 631, 1920, 1080), // the monitor at the largest scale keeps its own size
                (1350, 1711, 2400, 1350),
                (3750, 0, 1350, 2400),
            ]
        );
    }

    #[test]
    fn the_largest_scale_is_never_below_one_and_a_bad_scale_is_not_trusted() {
        assert_eq!(picture_scale(&[scaled(0, 0, 0, 100, 100, 0.5)]), 1.0);
        assert_eq!(picture_scale(&[]), 1.0);
        assert!(picture_layout(&[]).is_none());
        // a monitor that reports no scale counts as 1 rather than dividing by zero
        let r = picture_rect(&scaled(0, 0, 0, 200, 100, 0.0), 1.0, Point { x: 0, y: 0 });
        assert_eq!((r.width, r.height), (200, 100));
    }

    #[test]
    fn a_logical_window_origin_is_a_desktop_pixel_at_one_scale() {
        // this machine's layout at scale 1: logical and desktop pixels are the same
        let monitors = [
            scaled(0, 0, 18, 1080, 1920, 1.0),
            scaled(1, 1080, 289, 1920, 1080, 1.0),
            scaled(2, 1080, 1369, 1920, 1080, 1.0),
        ];
        let (p, scale) = logical_origin_to_desktop(&monitors, 1640, 614, 800, 500).unwrap();
        assert_eq!((p, scale), (Point { x: 1640, y: 614 }, 1.0));
        // a window on the rotated monitor on the left
        let (p, _) = logical_origin_to_desktop(&monitors, 100, 200, 400, 300).unwrap();
        assert_eq!(p, Point { x: 100, y: 200 });
    }

    #[test]
    fn with_a_fractional_scale_a_window_is_placed_by_its_own_monitors_scale() {
        // measured layout with HDMI-1 at 1.25: logical positions (1080, 505) and (1080, 1369), model positions
        // x1.25 (the largest scale): (1350, 631) and (1350, 1711)
        let monitors = [
            scaled(1, 1350, 631, 1920, 1080, 1.25),
            scaled(2, 1350, 1711, 1920, 1080, 1.0),
        ];
        // 20 logical px right of and 15 below the corner of the 1.25 monitor: 25 and 18.75 desktop px
        let (p, scale) = logical_origin_to_desktop(&monitors, 1100, 520, 400, 300).unwrap();
        assert_eq!((p, scale), (Point { x: 1375, y: 650 }, 1.25));
        // on the monitor at 1.0: the same distances are 20 and 31 desktop px
        let (p, scale) = logical_origin_to_desktop(&monitors, 1100, 1400, 400, 300).unwrap();
        assert_eq!((p, scale), (Point { x: 1370, y: 1742 }, 1.0));
    }

    #[test]
    fn a_window_pushed_partly_off_its_monitor_still_belongs_to_it() {
        let monitors = [scaled(1, 1080, 289, 1920, 1080, 1.0)];
        // its corner is 100 px left of the monitor, its middle is inside
        let (p, _) = logical_origin_to_desktop(&monitors, 980, 300, 800, 400).unwrap();
        assert_eq!(p, Point { x: 980, y: 300 });
    }

    #[test]
    fn a_window_whose_middle_is_on_no_monitor_has_no_desktop_position() {
        let monitors = [scaled(1, 1080, 289, 1920, 1080, 1.0)];
        assert!(logical_origin_to_desktop(&monitors, 5000, 5000, 100, 100).is_none());
        assert!(logical_origin_to_desktop(&[], 0, 0, 10, 10).is_none());
    }
}
