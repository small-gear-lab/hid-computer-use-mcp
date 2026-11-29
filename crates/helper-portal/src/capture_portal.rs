//! `capture-portal`: screenshots through the Screenshot portal (Linux only).
//!
//! The portal is asked non-interactively. Once the app has been allowed it answers without a
//! dialog, and returns a file with the whole desktop; the helper crops one monitor out of it.
//! What size that file has on a multi-monitor, fractionally scaled desktop is not known until it
//! is tried on a real GNOME session (issue #16, open point 1), so a picture whose size is not
//! the desktop's physical size is refused with a message that says so, rather than cropped by
//! guess.

use std::io::Cursor;
use std::path::PathBuf;

use ashpd::desktop::screenshot::Screenshot;
use computer_use_core::{Error, Monitor, Result};
use helper_session::Handler;
use image::ImageFormat;

use crate::mapping::crop_rect;
use crate::mutter;

pub struct PortalCapture {
    runtime: tokio::runtime::Runtime,
}

impl PortalCapture {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
        })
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

/// The top-left corner and size of the whole desktop.
fn desktop(monitors: &[Monitor]) -> Option<(computer_use_core::Point, u32, u32)> {
    let x0 = monitors.iter().map(|m| m.rect.x as i64).min()?;
    let y0 = monitors.iter().map(|m| m.rect.y as i64).min()?;
    let x1 = monitors
        .iter()
        .map(|m| m.rect.x as i64 + m.rect.width as i64)
        .max()?;
    let y1 = monitors
        .iter()
        .map(|m| m.rect.y as i64 + m.rect.height as i64)
        .max()?;
    Some((
        computer_use_core::Point {
            x: x0 as i32,
            y: y0 as i32,
        },
        (x1 - x0) as u32,
        (y1 - y0) as u32,
    ))
}

impl Handler for PortalCapture {
    fn monitors(&mut self) -> Result<Vec<Monitor>> {
        self.runtime
            .block_on(mutter::monitors())
            .map_err(Error::Backend)
    }

    fn capture(&mut self, index: usize) -> Result<Vec<u8>> {
        let monitors = self.monitors()?;
        let monitor = monitors
            .iter()
            .find(|m| m.index == index)
            .ok_or(Error::MonitorNotFound(index))?;
        let (origin, width, height) = desktop(&monitors).expect("at least one monitor");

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
        if picture.width() != width || picture.height() != height {
            return Err(Error::Backend(format!(
                "the Screenshot portal returned a {}x{} picture but the desktop is {width}x{height} \
                 physical pixels; how the portal sizes it on this setup is not handled yet (issue #16)",
                picture.width(),
                picture.height()
            )));
        }
        let r = crop_rect(monitor, origin);
        let cropped = picture.crop_imm(r.x as u32, r.y as u32, r.width, r.height);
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
