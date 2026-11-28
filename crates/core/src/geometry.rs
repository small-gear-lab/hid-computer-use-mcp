use serde::{Deserialize, Serialize};

/// Maximum value of an absolute HID axis.
pub const HID_MAX: u16 = 32767;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// A rectangle on the virtual desktop, in physical pixels. `x`/`y` may be negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Authoritative description of how a returned image relates to the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotMeta {
    pub monitor: usize,
    /// The region of the virtual desktop that was captured.
    pub source: Rect,
    /// Pixel size of the image returned to the model.
    pub image: Size,
}

/// Convert a point on the returned image to virtual-desktop pixels.
///
/// Uses the pixel centre (`(2x+1) * source / (2 * image)`) and floors, so the
/// result always lies inside `source`. Out-of-range input is clamped.
impl ScreenshotMeta {
    /// Image-per-source ratio for each axis. Informational only: the integer sizes
    /// are what coordinate conversion uses, and the two axes can differ slightly
    /// because the image size is rounded to whole pixels.
    pub fn derived_scale(&self) -> (f64, f64) {
        (
            self.image.width as f64 / self.source.width.max(1) as f64,
            self.image.height as f64 / self.source.height.max(1) as f64,
        )
    }
}

/// The size an image of `size` is returned at so that its long edge is at most
/// `max_long_edge`. The aspect ratio is kept, the result is rounded to whole pixels,
/// each side is at least 1, and an image is never enlarged.
pub fn fit_long_edge(size: Size, max_long_edge: u32) -> Size {
    let long = size.width.max(size.height);
    if long <= max_long_edge.max(1) {
        return size;
    }
    let max = max_long_edge.max(1) as u64;
    let scale = |v: u32| (((v as u64 * max * 2 + long as u64) / (2 * long as u64)).max(1)) as u32;
    Size {
        width: scale(size.width),
        height: scale(size.height),
    }
}

pub fn image_to_desktop(meta: &ScreenshotMeta, p: Point) -> Point {
    Point {
        x: meta.source.x + axis(p.x, meta.image.width, meta.source.width) as i32,
        y: meta.source.y + axis(p.y, meta.image.height, meta.source.height) as i32,
    }
}

/// Convert virtual-desktop pixels to an absolute HID position `(x, y)`.
///
/// `hid_space` is the desktop rectangle that `0..=HID_MAX` maps onto: the
/// primary monitor or the whole virtual desktop, depending on the target OS.
/// Uses the pixel centre and floors; out-of-range input is clamped.
pub fn desktop_to_hid(hid_space: &Rect, p: Point) -> (u16, u16) {
    (
        normalize_axis(p.x, hid_space.x, hid_space.width, HID_MAX as u32) as u16,
        normalize_axis(p.y, hid_space.y, hid_space.height, HID_MAX as u32) as u16,
    )
}

/// Maps a desktop coordinate to `0..=max` over an axis that starts at `origin` and is
/// `size` pixels long. The pixel's centre is mapped and the result is floored; positions
/// outside the axis are clamped. This is the one rounding rule for every absolute
/// pointer scale (HID uses `HID_MAX`, Windows `SendInput` uses 65535).
pub fn normalize_axis(v: i32, origin: i32, size: u32, max: u32) -> u32 {
    let size = size.max(1) as i64;
    let v = (v as i64 - origin as i64).clamp(0, size - 1);
    (((2 * v + 1) * max as i64) / (2 * size)) as u32
}

fn axis(v: i32, from: u32, to: u32) -> u32 {
    let from = from.max(1) as i64;
    let v = (v as i64).clamp(0, from - 1);
    (((2 * v + 1) * to as i64) / (2 * from)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    // Monitor layout measured with capture.exe --list.
    const PRIMARY: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const UHD: Rect = Rect {
        x: 1920,
        y: -1513,
        width: 3840,
        height: 2160,
    };
    const DESKTOP: Rect = Rect {
        x: 0,
        y: -1513,
        width: 5760,
        height: 2593,
    };

    fn meta(source: Rect, w: u32, h: u32) -> ScreenshotMeta {
        ScreenshotMeta {
            monitor: 0,
            source,
            image: Size {
                width: w,
                height: h,
            },
        }
    }

    #[test]
    fn fit_long_edge_keeps_aspect_ratio_and_never_enlarges() {
        let s = |width, height| Size { width, height };
        assert_eq!(fit_long_edge(s(3840, 2160), 1568), s(1568, 882));
        assert_eq!(fit_long_edge(s(1920, 1080), 1568), s(1568, 882));
        assert_eq!(fit_long_edge(s(1080, 1920), 1568), s(882, 1568));
        assert_eq!(fit_long_edge(s(1280, 720), 1568), s(1280, 720));
        assert_eq!(fit_long_edge(s(1568, 900), 1568), s(1568, 900));
        // extreme aspect ratio: the short side never collapses to 0
        assert_eq!(fit_long_edge(s(10000, 2), 100), s(100, 1));
        assert_eq!(fit_long_edge(s(100, 100), 0), s(1, 1));
    }

    #[test]
    fn derived_scale_is_per_axis() {
        let m = meta(UHD, 1568, 882);
        let (x, y) = m.derived_scale();
        assert!((x - 0.408333).abs() < 1e-5, "{x}");
        assert!((y - 0.408333).abs() < 1e-3, "{y}");
    }

    #[test]
    fn normalize_axis_uses_the_pixel_centre_for_any_scale() {
        // Windows SendInput scale over the 5760x2593 virtual desktop that starts at y=-1513
        assert_eq!(normalize_axis(0, 0, 5760, 65535), 5);
        assert_eq!(normalize_axis(5759, 0, 5760, 65535), 65529);
        assert_eq!(normalize_axis(-1513, -1513, 2593, 65535), 12);
        assert_eq!(normalize_axis(1079, -1513, 2593, 65535), 65522);
        // clamped outside the axis
        assert_eq!(
            normalize_axis(-9999, 0, 100, 65535),
            normalize_axis(0, 0, 100, 65535)
        );
        assert_eq!(
            normalize_axis(9999, 0, 100, 65535),
            normalize_axis(99, 0, 100, 65535)
        );
        // monotonic over the whole axis
        let mut last = 0;
        for v in 0..1920 {
            let n = normalize_axis(v, 0, 1920, 65535);
            assert!(n >= last);
            last = n;
        }
    }

    #[test]
    fn identity_when_not_scaled() {
        let m = meta(PRIMARY, 1920, 1080);
        assert_eq!(
            image_to_desktop(&m, Point { x: 0, y: 0 }),
            Point { x: 0, y: 0 }
        );
        assert_eq!(
            image_to_desktop(&m, Point { x: 1919, y: 1079 }),
            Point { x: 1919, y: 1079 }
        );
    }

    #[test]
    fn scaled_4k_maps_into_source_with_negative_origin() {
        let m = meta(UHD, 1568, 882);
        let a = image_to_desktop(&m, Point { x: 0, y: 0 });
        let b = image_to_desktop(&m, Point { x: 1567, y: 881 });
        assert!(a.x >= 1920 && a.y >= -1513);
        assert!(b.x < 1920 + 3840 && b.y < -1513 + 2160);
        // centre of the image lands near the centre of the monitor
        let c = image_to_desktop(&m, Point { x: 784, y: 441 });
        assert!((c.x - (1920 + 1920)).abs() <= 3 && (c.y - (-1513 + 1080)).abs() <= 3);
    }

    #[test]
    fn out_of_range_is_clamped_inside_source() {
        let m = meta(UHD, 1568, 882);
        let p = image_to_desktop(&m, Point { x: 99999, y: -5 });
        assert!(p.x < 1920 + 3840 && p.y >= -1513);
    }

    #[test]
    fn hid_corners_primary_space() {
        let (x0, y0) = desktop_to_hid(&PRIMARY, Point { x: 0, y: 0 });
        let (x1, y1) = desktop_to_hid(&PRIMARY, Point { x: 1919, y: 1079 });
        assert!(x0 < 20 && y0 < 20);
        assert!(x1 > HID_MAX - 20 && y1 > HID_MAX - 20);
    }

    #[test]
    fn hid_virtual_desktop_space_with_negative_y() {
        // Top-left pixel of the 4K monitor is at the very top of the desktop.
        let (_, y) = desktop_to_hid(&DESKTOP, Point { x: 1920, y: -1513 });
        assert!(y < 20);
        // Primary monitor's origin is lower down and to the left.
        let (x, y) = desktop_to_hid(&DESKTOP, Point { x: 0, y: 0 });
        assert!(x < 20);
        assert!((y as i64 - (1513 * HID_MAX as i64 / 2593)).abs() < 20);
    }

    #[test]
    fn hid_is_monotonic() {
        let mut last = 0;
        for px in 0..5760 {
            let (x, _) = desktop_to_hid(&DESKTOP, Point { x: px, y: 0 });
            assert!(x >= last);
            last = x;
        }
    }
}
