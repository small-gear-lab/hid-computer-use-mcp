//! Coordinate work for the portal helpers, kept free of D-Bus so it can be tested.
//!
//! The server speaks **physical** virtual-desktop pixels (`computer-use-core`). GNOME/Wayland
//! speaks **logical** pixels (physical divided by the monitor's scale, which may be fractional).
//! The RemoteDesktop portal takes a position *inside a stream* (one stream per monitor) in that
//! stream's logical size, so the conversion needs, for each monitor, its physical rectangle and the
//! logical size of its stream. The scale is taken from that ratio, never from a reported scale
//! factor, so what is sent is consistent with what the compositor really shows.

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
        let sx = rect.width as f64 / stream.width.max(1) as f64;
        let sy = rect.height as f64 / stream.height.max(1) as f64;
        let plausible = (1.0 - 1e-3..=4.0 + 1e-3).contains(&sx) && (sx - sy).abs() < 0.01;
        if !plausible {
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

/// A position inside a stream, in the stream's logical pixels, for the physical point `p` on
/// the monitor `monitor`. The pixel's centre is used (`+ 0.5`), then scaled and kept inside the
/// stream.
pub fn to_stream_position(monitor: &Monitor, stream: &Stream, p: Point) -> (f64, f64) {
    let rect = monitor.rect;
    let scale_x = stream.width as f64 / rect.width.max(1) as f64;
    let scale_y = stream.height as f64 / rect.height.max(1) as f64;
    let x = ((p.x as i64 - rect.x as i64) as f64 + 0.5) * scale_x;
    let y = ((p.y as i64 - rect.y as i64) as f64 + 0.5) * scale_y;
    (
        x.clamp(
            0.0,
            stream.width as f64 - f64::EPSILON * stream.width as f64,
        ),
        y.clamp(
            0.0,
            stream.height as f64 - f64::EPSILON * stream.height as f64,
        ),
    )
}

/// The rectangle of `monitor` inside a whole-desktop image whose top-left is the desktop's
/// top-left corner (`origin`), for cropping the Screenshot portal's picture.
pub fn crop_rect(monitor: &Monitor, origin: Point) -> Rect {
    Rect {
        x: monitor.rect.x - origin.x,
        y: monitor.rect.y - origin.y,
        width: monitor.rect.width,
        height: monitor.rect.height,
    }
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
    fn fractional_scales_land_on_the_right_logical_pixel() {
        // 3840x2160 physical at 1.5 is 2560x1440 logical; 1.25 is 3072x1728; 1.75 is not exact.
        for (scale, lw, lh) in [
            (1.5, 2560u32, 1440u32),
            (1.25, 3072, 1728),
            (2.0, 1920, 1080),
        ] {
            let m = monitor(0, 0, 0, 3840, 2160);
            let s = stream(1, 0, 0, lw, lh);
            let (x, y) = to_stream_position(&m, &s, Point { x: 1920, y: 1080 });
            assert!((x - (1920.5 / scale)).abs() < 1e-9, "{scale}: {x}");
            assert!((y - (1080.5 / scale)).abs() < 1e-9, "{scale}: {y}");
        }
    }

    #[test]
    fn the_position_is_relative_to_the_monitor_including_negative_origins() {
        let m = monitor(1, 1920, -1513, 3072, 1728);
        let s = stream(7, 1920, -1513, 3072, 1728);
        assert_eq!(
            to_stream_position(&m, &s, Point { x: 1920, y: -1513 }),
            (0.5, 0.5)
        );
        let (x, y) = to_stream_position(
            &m,
            &s,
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
    fn the_last_pixel_stays_inside_the_stream() {
        let m = monitor(0, 0, 0, 1000, 500);
        let s = stream(1, 0, 0, 800, 400);
        let (x, y) = to_stream_position(&m, &s, Point { x: 999, y: 499 });
        assert!(x < 800.0 && y < 400.0, "{x} {y}");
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

    #[test]
    fn the_crop_is_relative_to_the_desktop_corner() {
        let m = monitor(1, 1920, -1513, 3072, 1728);
        let r = crop_rect(&m, Point { x: 0, y: -1513 });
        assert_eq!((r.x, r.y, r.width, r.height), (1920, 0, 3072, 1728));
    }
}
