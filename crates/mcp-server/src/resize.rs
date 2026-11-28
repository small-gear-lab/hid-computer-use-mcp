use std::io::Cursor;

use computer_use_core::{Error, Size};
use image::{imageops::FilterType, ImageFormat};

/// Resizes a PNG to exactly `target` (lossless output). A PNG already at that size is
/// returned untouched, without a decode/encode round trip.
pub fn resize_png(png: &[u8], from: Size, target: Size) -> Result<Vec<u8>, Error> {
    if from == target {
        return Ok(png.to_vec());
    }
    let backend =
        |e: image::ImageError| Error::Backend(format!("cannot resize the screenshot: {e}"));
    let img = image::load_from_memory_with_format(png, ImageFormat::Png).map_err(backend)?;
    // Lanczos3 keeps small text readable; the extra time is small next to the capture.
    let resized = img.resize_exact(target.width, target.height, FilterType::Lanczos3);
    let mut out = Vec::new();
    resized
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(backend)?;
    Ok(out)
}
