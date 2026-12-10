//! `capture-portal`: screenshots through the Screenshot portal (Linux only).
//!
//! The portal is asked non-interactively. Once the app has been allowed it answers without a
//! dialog, and returns a file with the whole desktop; the helper crops one monitor out of it.
//! The picture is the logical layout drawn at the largest monitor scale (measured on a real session, issue
//! #16: `mapping::picture_layout`), and the region of a monitor in it is brought back to the monitor's own
//! physical size. A picture whose size is not the one that layout gives is refused with a message that says
//! so, rather than cropped by guess.
//!
//! With `--screencast` (feature `screencast`, issue #67) a capture is answered from the latest frame of a
//! resident ScreenCast stream when there is one of the monitor's size, which is faster (about 0.1 s) and not
//! resampled; the Screenshot portal stays the fallback.

use std::io::Cursor;
use std::path::PathBuf;

use ashpd::desktop::screenshot::Screenshot;
use computer_use_core::{Capabilities, Error, Monitor, Result};
use helper_session::Handler;
use image::{imageops::FilterType, ImageFormat};

use crate::desktop::{AnyDesktop, Desktop};
use crate::mapping::picture_rect;

pub struct PortalCapture {
    runtime: tokio::runtime::Runtime,
    /// What differs between desktops: where the monitors are read and how the picture is laid out.
    desktop: AnyDesktop,
    /// `--screencast`: also keep a ScreenCast stream per monitor and answer from its latest frame.
    screencast: bool,
    #[cfg(feature = "screencast")]
    cast: Option<crate::screencast::Cast>,
}

impl PortalCapture {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            desktop: AnyDesktop::detect(),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
            screencast: false,
            #[cfg(feature = "screencast")]
            cast: None,
        })
    }

    /// Asks for the ScreenCast capture (issue #67); the session is started by `hello`. Without the `screencast` build
    /// feature there is nothing to ask, and that is said instead of silently using the slower path.
    pub fn with_screencast(mut self) -> std::result::Result<Self, String> {
        if cfg!(feature = "screencast") {
            self.screencast = true;
            Ok(self)
        } else {
            Err("this capture-portal was built without the `screencast` feature (cargo build --features screencast)"
                .into())
        }
    }

    /// The monitor's latest frame from the ScreenCast stream as a PNG, if there is one of the monitor's own size.
    #[cfg(feature = "screencast")]
    fn png_from_stream(&self, monitor: &Monitor) -> Option<Vec<u8>> {
        let cast = self.cast.as_ref()?;
        let node = *cast.nodes.get(&monitor.name)?;
        let (frame, _age) = cast
            .store
            .latest(node, monitor.rect.width, monitor.rect.height)?;
        frame.to_png().ok()
    }

    #[cfg(not(feature = "screencast"))]
    fn png_from_stream(&self, _monitor: &Monitor) -> Option<Vec<u8>> {
        None
    }
}

/// `file:///tmp/a%20b.png` to `/tmp/a b.png`.
fn path_of(uri: &str) -> Result<PathBuf> {
    let rest = uri
        .strip_prefix("file://")
        .ok_or_else(|| Error::Backend(format!("the portal returned {uri}, not a file")))?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&rest[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out)
        .map(PathBuf::from)
        .map_err(|_| Error::Backend("the portal's file name is not UTF-8".into()))
}

/// The picture may be a pixel or two off the size computed from the monitors: GNOME rounds the
/// fractional logical size times the scale (3061.25 became 3061), and each region is rounded too.
const PICTURE_TOLERANCE_PX: i64 = 2;

impl Handler for PortalCapture {
    fn start(&mut self) -> Result<Option<Capabilities>> {
        #[cfg(feature = "screencast")]
        if self.screencast && self.cast.is_none() {
            // A ScreenCast that cannot start (declined, no PipeWire) leaves the Screenshot portal, which still works.
            let monitors = self.monitors()?;
            match self.runtime.block_on(crate::screencast::start(&monitors)) {
                Ok(cast) => self.cast = Some(cast),
                Err(e) => {
                    eprintln!("capture-portal: no ScreenCast ({e}); using the Screenshot portal")
                }
            }
        }
        Ok(None)
    }

    fn monitors(&mut self) -> Result<Vec<Monitor>> {
        self.runtime
            .block_on(self.desktop.monitors())
            .map_err(Error::Backend)
    }

    fn capture(&mut self, index: usize) -> Result<Vec<u8>> {
        let monitors = self.monitors()?;
        let monitor = monitors
            .iter()
            .find(|m| m.index == index)
            .ok_or(Error::MonitorNotFound(index))?;
        // a frame the resident stream already holds is the monitor's current picture, and costs no portal round trip
        if let Some(png) = self.png_from_stream(monitor) {
            return Ok(png);
        }
        let (origin, width, height, factor) = self
            .desktop
            .picture_layout(&monitors)
            .expect("at least one monitor");

        let uri = self.runtime.block_on(async {
            let response = Screenshot::request()
                .interactive(false)
                .modal(false)
                .send()
                .await
                .map_err(|e| Error::Backend(format!("the Screenshot portal failed: {e}")))?
                .response()
                .map_err(|e| {
                    Error::Backend(format!(
                        "the Screenshot portal refused (was the permission dialog declined?): {e}"
                    ))
                })?;
            Ok::<_, Error>(response.uri().as_str().to_string())
        })?;
        let path = path_of(&uri)?;
        let bytes = std::fs::read(&path)
            .map_err(|e| Error::Backend(format!("cannot read {}: {e}", path.display())))?;
        let _ = std::fs::remove_file(&path);

        let picture = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .map_err(|e| Error::Backend(format!("the portal's picture is not a PNG: {e}")))?;
        let off =
            |got: u32, want: u32| (i64::from(got) - i64::from(want)).abs() > PICTURE_TOLERANCE_PX;
        if off(picture.width(), width) || off(picture.height(), height) {
            return Err(Error::Backend(format!(
                "the Screenshot portal returned a {}x{} picture but the desktop drawn at its largest scale \
                 ({factor}) is {width}x{height}; how the portal sizes it on this setup is not handled yet \
                 (issue #16)",
                picture.width(),
                picture.height()
            )));
        }
        // GNOME draws the whole desktop at the largest scale, so a monitor at a smaller scale is enlarged
        // in the picture. The server's contract is a capture of the monitor's own physical size, so the
        // region is cut out and brought back to that size.
        let r = picture_rect(monitor, factor, origin);
        let x = (r.x.max(0) as u32).min(picture.width().saturating_sub(1));
        let y = (r.y.max(0) as u32).min(picture.height().saturating_sub(1));
        let region = picture.crop_imm(
            x,
            y,
            r.width.min(picture.width() - x),
            r.height.min(picture.height() - y),
        );
        let cropped =
            if (region.width(), region.height()) == (monitor.rect.width, monitor.rect.height) {
                region
            } else {
                region.resize_exact(
                    monitor.rect.width,
                    monitor.rect.height,
                    FilterType::Lanczos3,
                )
            };
        let mut png = Vec::new();
        cropped
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .map_err(|e| Error::Backend(format!("cannot encode the PNG: {e}")))?;
        Ok(png)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_become_paths() {
        assert_eq!(
            path_of("file:///tmp/a.png").unwrap(),
            PathBuf::from("/tmp/a.png")
        );
        assert_eq!(
            path_of("file:///tmp/a%20b%2Fc.png").unwrap(),
            PathBuf::from("/tmp/a b/c.png")
        );
        assert!(path_of("https://example.com/x").is_err());
    }
}
