use std::io::Cursor;

use computer_use_core::{Error, Rect, Size};
use image::{imageops::FilterType, ImageFormat};

/// Crops `crop` (pixels of the PNG, `None` = all of it) and resizes the result to exactly
/// `target`, as lossless PNG. A PNG that needs neither is returned untouched, without a
/// decode/encode round trip.
pub fn crop_and_resize_png(
    png: &[u8],
    from: Size,
    crop: Option<Rect>,
    target: Size,
) -> Result<Vec<u8>, Error> {
    let crop = crop
        .filter(|c| !(c.x == 0 && c.y == 0 && c.width == from.width && c.height == from.height));
    let cropped_size = crop.map_or(from, |c| Size {
        width: c.width,
        height: c.height,
    });
    if crop.is_none() && cropped_size == target {
        return Ok(png.to_vec());
    }
    let backend =
        |e: image::ImageError| Error::Backend(format!("cannot process the screenshot: {e}"));
    let mut img = image::load_from_memory_with_format(png, ImageFormat::Png).map_err(backend)?;
    if let Some(c) = crop {
        if c.x < 0
            || c.y < 0
            || c.x as u64 + c.width as u64 > img.width() as u64
            || c.y as u64 + c.height as u64 > img.height() as u64
        {
            return Err(Error::Backend(format!(
                "crop {c:?} lies outside the {}x{} capture",
                img.width(),
                img.height()
            )));
        }
        img = img.crop_imm(c.x as u32, c.y as u32, c.width, c.height);
    }
    if cropped_size != target {
        // Lanczos3 keeps small text readable; the extra time is small next to the capture.
        img = img.resize_exact(target.width, target.height, FilterType::Lanczos3);
    }
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(backend)?;
    Ok(out)
}
