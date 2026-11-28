use serde::{Deserialize, Serialize};

use crate::geometry::{Rect, Size};

/// A monitor on the virtual desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    pub index: usize,
    pub name: String,
    /// Position and physical size on the virtual desktop. `x`/`y` may be negative.
    pub rect: Rect,
    /// Informational only; never used for coordinate conversion.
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
