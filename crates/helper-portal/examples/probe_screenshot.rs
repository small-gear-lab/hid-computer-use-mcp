//! Looks at what the Screenshot portal returns on this desktop, **without looking at the picture**:
//! it prints sizes and per-region statistics, so that a picture of the person's screen need not be read
//! to learn how the portal lays the desktop out (issue #16: fractional scales, rotated monitors).
//!
//! ```sh
//! cargo run --release -p helper-portal --example probe_screenshot
//! ```
//!
//! It asks the portal for a screenshot (the first run may show the permission dialog), compares the
//! picture with the layout the helper computes from Mutter, and for every monitor and for the gaps
//! between monitors prints how much of the region is pure black. A monitor shows content (little
//! black); a gap in the desktop is empty (all black). If the picture follows the helper's layout, that
//! is what you see. The picture is deleted afterwards and never written anywhere else.

// The portal, Mutter and the helper's D-Bus code exist only on Linux, and `--all-targets` builds examples on
// every system, so everything real is in a module that is compiled there only.
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("probe_screenshot only works on a GNOME session (Linux)");
}

#[cfg(target_os = "linux")]
fn main() {
    probe::run();
}

#[cfg(target_os = "linux")]
mod probe {

    use ashpd::desktop::screenshot::Screenshot;
    use computer_use_core::Monitor;
    use helper_portal::mapping::{picture_layout, picture_rect};

    fn black_fraction(
        img: &image::RgbaImage,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        skip: &dyn Fn(i64, i64) -> bool,
    ) -> (f64, u64) {
        let (mut black, mut total) = (0u64, 0u64);
        for py in y.max(0)..(y + h).min(i64::from(img.height())) {
            for px in x.max(0)..(x + w).min(i64::from(img.width())) {
                if skip(px, py) {
                    continue;
                }
                let p = img.get_pixel(px as u32, py as u32).0;
                // a pixel with no colour, or none at all (a transparent one)
                if (p[0] == 0 && p[1] == 0 && p[2] == 0) || p[3] == 0 {
                    black += 1;
                }
                total += 1;
            }
        }
        (
            if total == 0 {
                0.0
            } else {
                black as f64 / total as f64
            },
            total,
        )
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn run() {
        let monitors: Vec<Monitor> = helper_portal::mutter::monitors()
            .await
            .expect("the monitor layout");
        let (origin, want_w, want_h, factor) = picture_layout(&monitors).expect("a monitor");
        println!(
            "factor (largest scale) = {factor}; the layout's origin = ({}, {})",
            origin.x, origin.y
        );
        for m in &monitors {
            println!(
                "  monitor {} {:8} scale {} rect ({}, {}) {}x{}",
                m.index, m.name, m.scale_factor, m.rect.x, m.rect.y, m.rect.width, m.rect.height
            );
        }
        println!("the helper expects a picture of {want_w}x{want_h}");

        let started = std::time::Instant::now();
        let response = Screenshot::request()
            .interactive(false)
            .modal(false)
            .send()
            .await
            .expect("the portal")
            .response()
            .expect("the portal's answer (was the permission declined?)");
        let portal_secs = started.elapsed().as_secs_f64();
        let uri = response.uri().as_str().to_string();
        let path = uri
            .strip_prefix("file://")
            .expect("a file URI")
            .replace("%20", " ");
        let bytes = std::fs::read(&path).expect("the picture");
        let _ = std::fs::remove_file(&path);
        let decoding = std::time::Instant::now();
        let img = image::load_from_memory(&bytes).expect("a PNG").to_rgba8();
        println!(
            "picture: {}x{} ({} bytes); the portal took {portal_secs:.2} s, decoding {:.2} s",
            img.width(),
            img.height(),
            bytes.len(),
            decoding.elapsed().as_secs_f64()
        );

        // The regions of the monitors in the picture, if it is the logical layout drawn at the largest scale.
        let regions: Vec<(String, i64, i64, i64, i64)> = monitors
            .iter()
            .map(|m| {
                let r = picture_rect(m, factor, origin);
                (
                    m.name.clone(),
                    i64::from(r.x),
                    i64::from(r.y),
                    i64::from(r.width),
                    i64::from(r.height),
                )
            })
            .collect();
        let inside = |px: i64, py: i64| {
            regions
                .iter()
                .any(|(_, x, y, w, h)| px >= *x && px < x + w && py >= *y && py < y + h)
        };
        // The time to cut one region out, bring it to its monitor's own size and encode it: the part of a
        // capture that is the helper's own work, apart from the portal.
        if let Some((_, x, y, w, h)) = regions
            .iter()
            .find(|(_, _, _, w, h)| (*w, *h) != (1920, 1080))
            .or(regions.first())
        {
            let work = std::time::Instant::now();
            let region = image::DynamicImage::ImageRgba8(img.clone())
                .crop_imm(*x as u32, *y as u32, *w as u32, *h as u32);
            let cropped = work.elapsed().as_secs_f64();
            let physical = (
                (*w as f64 / factor).round() as u32,
                (*h as f64 / factor).round() as u32,
            );
            let resized = region.resize_exact(
                physical.0,
                physical.1,
                image::imageops::FilterType::Lanczos3,
            );
            let resizing = work.elapsed().as_secs_f64() - cropped;
            let mut png = Vec::new();
            resized
                .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .expect("encode");
            println!(
            "one region {w}x{h} -> {}x{}: crop {cropped:.2} s, resize {resizing:.2} s, encode {:.2} s",
            physical.0,
            physical.1,
            work.elapsed().as_secs_f64() - cropped - resizing
        );
        }
        for (name, x, y, w, h) in &regions {
            let (black, total) = black_fraction(&img, *x, *y, *w, *h, &|_, _| false);
            println!(
                "  {name:8} region ({x}, {y}) {w}x{h}: {:5.1}% black of {total} pixels",
                black * 100.0
            );
        }
        let (black, total) = black_fraction(
            &img,
            0,
            0,
            i64::from(img.width()),
            i64::from(img.height()),
            &|px, py| inside(px, py),
        );
        println!(
            "  gaps (outside every region): {:5.1}% black of {total} pixels",
            black * 100.0
        );
    }
}
