//! A frame read from a ScreenCast stream: the raw pixels the compositor sent, and the PNG made from them.
//!
//! A stream is damage-driven (nothing is sent for a monitor whose picture does not change), so the consumer keeps
//! the **latest** frame of every monitor and a capture is a PNG of it. Keeping the raw pixels (and encoding only when a
//! capture is asked for) costs a copy per frame and no encoding while nothing is asked: a PNG of every frame would burn
//! the CPU on a monitor that is playing a video.

use std::io::Cursor;

use image::{ImageBuffer, ImageFormat, Rgba};

/// The pixel layouts the helper asks the stream for (the ones a compositor sends for a desktop), by the order of
/// their bytes in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// blue, green, red, then a byte that is not alpha (what a desktop is: opaque)
    Bgrx,
    Bgra,
    Rgbx,
    Rgba,
}

impl Layout {
    pub const BYTES: usize = 4;

    /// The index of the red, green and blue bytes of a pixel.
    fn rgb(self) -> [usize; 3] {
        match self {
            Layout::Bgrx | Layout::Bgra => [2, 1, 0],
            Layout::Rgbx | Layout::Rgba => [0, 1, 2],
        }
    }
}

/// One frame, as the stream delivered it.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Bytes from the start of one row to the start of the next (may be more than `width * 4`).
    pub stride: usize,
    pub layout: Layout,
    pub data: Vec<u8>,
}

/// Why a frame cannot be turned into a picture.
#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    Empty,
    /// The buffer is shorter than `stride * height` says.
    Short {
        have: usize,
        need: usize,
    },
    Encode(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Empty => write!(f, "the frame has no pixels"),
            FrameError::Short { have, need } => {
                write!(f, "the frame has {have} bytes, {need} are needed")
            }
            FrameError::Encode(e) => write!(f, "cannot encode the PNG: {e}"),
        }
    }
}

impl Frame {
    /// The frame as an opaque PNG of its own size (alpha is dropped: a desktop is opaque, and the byte that a `x`
    /// layout leaves is not alpha).
    pub fn to_png(&self) -> Result<Vec<u8>, FrameError> {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 {
            return Err(FrameError::Empty);
        }
        let row = w * Layout::BYTES;
        if self.stride < row {
            return Err(FrameError::Short {
                have: self.stride,
                need: row,
            });
        }
        let need = self.stride * (h - 1) + row;
        if self.data.len() < need {
            return Err(FrameError::Short {
                have: self.data.len(),
                need,
            });
        }
        let [r, g, b] = self.layout.rgb();
        let mut pixels = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let line = &self.data[y * self.stride..y * self.stride + row];
            for px in line.as_chunks::<{ Layout::BYTES }>().0 {
                pixels.extend_from_slice(&[px[r], px[g], px[b], 255]);
            }
        }
        let image: ImageBuffer<Rgba<u8>, _> =
            ImageBuffer::from_raw(self.width, self.height, pixels).ok_or(FrameError::Empty)?;
        let mut png = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .map_err(|e| FrameError::Encode(e.to_string()))?;
        Ok(png)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(png: &[u8]) -> image::RgbaImage {
        image::load_from_memory(png).unwrap().to_rgba8()
    }

    #[test]
    fn blue_green_red_bytes_come_out_as_red_green_blue() {
        // one pixel, B=10 G=20 R=30, the fourth byte garbage (an x layout)
        let frame = Frame {
            width: 1,
            height: 1,
            stride: 4,
            layout: Layout::Bgrx,
            data: vec![10, 20, 30, 7],
        };
        let img = decode(&frame.to_png().unwrap());
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10, 255]);
    }

    #[test]
    fn the_layouts_and_a_stride_longer_than_a_row_are_read_right() {
        // 2x2, rows 12 bytes apart (4 bytes of padding after each row of 8)
        let mut data = vec![0u8; 12 * 2];
        let put = |data: &mut Vec<u8>, x: usize, y: usize, px: [u8; 4]| {
            data[y * 12 + x * 4..y * 12 + x * 4 + 4].copy_from_slice(&px);
        };
        put(&mut data, 0, 0, [1, 2, 3, 255]);
        put(&mut data, 1, 0, [4, 5, 6, 255]);
        put(&mut data, 0, 1, [7, 8, 9, 255]);
        put(&mut data, 1, 1, [10, 11, 12, 255]);
        let rgba = Frame {
            width: 2,
            height: 2,
            stride: 12,
            layout: Layout::Rgba,
            data: data.clone(),
        };
        let img = decode(&rgba.to_png().unwrap());
        assert_eq!(img.get_pixel(1, 0).0, [4, 5, 6, 255]);
        assert_eq!(img.get_pixel(0, 1).0, [7, 8, 9, 255]);
        assert_eq!(img.get_pixel(1, 1).0, [10, 11, 12, 255]);
        let bgra = Frame {
            layout: Layout::Bgra,
            ..rgba
        };
        let img = decode(&bgra.to_png().unwrap());
        assert_eq!(img.get_pixel(1, 1).0, [12, 11, 10, 255]);
    }

    #[test]
    fn alpha_is_dropped_whatever_the_stream_put_in_it() {
        let frame = Frame {
            width: 1,
            height: 1,
            stride: 4,
            layout: Layout::Rgba,
            data: vec![5, 6, 7, 0],
        };
        assert_eq!(decode(&frame.to_png().unwrap()).get_pixel(0, 0).0[3], 255);
    }

    #[test]
    fn a_frame_that_is_too_short_or_empty_is_refused() {
        let short = Frame {
            width: 2,
            height: 2,
            stride: 8,
            layout: Layout::Bgrx,
            data: vec![0; 15],
        };
        assert_eq!(
            short.to_png().unwrap_err(),
            FrameError::Short { have: 15, need: 16 }
        );
        let narrow = Frame {
            stride: 4,
            ..short.clone()
        };
        assert!(matches!(
            narrow.to_png().unwrap_err(),
            FrameError::Short { .. }
        ));
        let empty = Frame { width: 0, ..short };
        assert_eq!(empty.to_png().unwrap_err(), FrameError::Empty);
    }
}
