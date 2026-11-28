//! In-memory backends for tests and for running the server without hardware.

use std::sync::Mutex;

use crate::capture::{Capture, CaptureBackend};
use crate::error::{Error, Result};
use crate::geometry::{Point, Rect, Size};
use crate::input::{Capabilities, InputBackend, MonitorReach, MouseButton, PointerKind};
use crate::key::KeyCombo;
use crate::monitor::Monitor;

/// A two-monitor layout with a negative coordinate, matching a real setup:
/// a 4K monitor above and to the right of a 1080p primary.
pub fn sample_monitors() -> Vec<Monitor> {
    vec![
        Monitor {
            index: 0,
            name: "mock-4k".into(),
            rect: Rect {
                x: 1920,
                y: -1513,
                width: 3840,
                height: 2160,
            },
            scale_factor: 1.25,
            primary: false,
        },
        Monitor {
            index: 1,
            name: "mock-primary".into(),
            rect: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            scale_factor: 1.0,
            primary: true,
        },
    ]
}

/// Returns flat-coloured PNGs of each monitor's size.
pub struct MockCapture {
    monitors: Vec<Monitor>,
}

impl MockCapture {
    pub fn new(monitors: Vec<Monitor>) -> Self {
        Self { monitors }
    }
}

impl Default for MockCapture {
    fn default() -> Self {
        Self::new(sample_monitors())
    }
}

impl CaptureBackend for MockCapture {
    fn monitors(&self) -> Result<Vec<Monitor>> {
        Ok(self.monitors.clone())
    }

    fn capture(&self, monitor: usize) -> Result<Capture> {
        let m = self
            .monitors
            .iter()
            .find(|m| m.index == monitor)
            .ok_or(Error::MonitorNotFound(monitor))?;
        let size = m.size();
        let shade = (40 + 60 * (m.index as u32 % 3)) as u8;
        let img = image::RgbaImage::from_pixel(
            size.width,
            size.height,
            image::Rgba([shade, shade, shade, 255]),
        );
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| Error::Backend(e.to_string()))?;
        Ok(Capture {
            monitor: m.clone(),
            png,
            size: Size {
                width: size.width,
                height: size.height,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    Move(Point),
    Click(MouseButton, u8),
    Button(MouseButton, bool),
    Scroll(i32, i32),
    Key(KeyCombo),
    Text(String),
}

/// Records every operation so tests can assert on them.
pub struct MockInput {
    capabilities: Capabilities,
    events: Mutex<Vec<InputEvent>>,
}

impl MockInput {
    pub fn new(capabilities: Capabilities) -> Self {
        Self {
            capabilities,
            events: Mutex::new(Vec::new()),
        }
    }

    /// Reaches every monitor, absolute pointer.
    pub fn reaching_all() -> Self {
        Self::new(Capabilities {
            monitors: MonitorReach::All,
            pointer: PointerKind::Absolute,
            hid_space: None,
            secure_desktop: false,
            pre_boot: false,
            needs_target_software: false,
        })
    }

    pub fn events(&self) -> Vec<InputEvent> {
        self.events.lock().unwrap().clone()
    }

    fn push(&self, e: InputEvent) -> Result<()> {
        self.events.lock().unwrap().push(e);
        Ok(())
    }
}

impl InputBackend for MockInput {
    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }
    fn mouse_move(&self, to: Point) -> Result<()> {
        self.push(InputEvent::Move(to))
    }
    fn mouse_click(&self, button: MouseButton, count: u8) -> Result<()> {
        self.push(InputEvent::Click(button, count))
    }
    fn mouse_button(&self, button: MouseButton, pressed: bool) -> Result<()> {
        self.push(InputEvent::Button(button, pressed))
    }
    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.push(InputEvent::Scroll(dx, dy))
    }
    fn key(&self, combo: &KeyCombo) -> Result<()> {
        self.push(InputEvent::Key(combo.clone()))
    }
    fn type_text(&self, text: &str) -> Result<()> {
        self.push(InputEvent::Text(text.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{desktop_to_hid, image_to_desktop, ScreenshotMeta};
    use crate::input::HidSpace;
    use crate::monitor::bounding_rect;

    #[test]
    fn capture_returns_png_of_monitor_size() {
        let cap = MockCapture::default().capture(0).unwrap();
        let img = image::load_from_memory_with_format(&cap.png, image::ImageFormat::Png).unwrap();
        assert_eq!((img.width(), img.height()), (3840, 2160));
        assert_eq!(
            cap.size,
            Size {
                width: 3840,
                height: 2160
            }
        );
    }

    #[test]
    fn unknown_monitor_is_an_error() {
        assert!(matches!(
            MockCapture::default().capture(9),
            Err(Error::MonitorNotFound(9))
        ));
    }

    #[test]
    fn bounding_rect_covers_negative_origin() {
        let r = bounding_rect(&sample_monitors()).unwrap();
        assert_eq!(
            r,
            Rect {
                x: 0,
                y: -1513,
                width: 5760,
                height: 2593
            }
        );
    }

    #[test]
    fn hid_space_rects() {
        let ms = sample_monitors();
        assert_eq!(HidSpace::Primary.rect(&ms).unwrap(), ms[1].rect);
        assert_eq!(HidSpace::Monitor(0).rect(&ms).unwrap(), ms[0].rect);
        assert_eq!(HidSpace::VirtualDesktop.rect(&ms).unwrap().width, 5760);
        assert!(HidSpace::Monitor(7).rect(&ms).is_none());
    }

    #[test]
    fn primary_only_backend_refuses_secondary_monitor() {
        let ms = sample_monitors();
        let caps = Capabilities {
            monitors: MonitorReach::PrimaryOnly,
            ..MockInput::reaching_all().capabilities()
        };
        assert!(caps.ensure_reach(&ms[1]).is_ok());
        assert!(matches!(
            caps.ensure_reach(&ms[0]),
            Err(Error::Unreachable(0))
        ));
    }

    #[test]
    fn click_on_secondary_monitor_end_to_end() {
        // image point -> desktop -> (backend records the desktop point)
        let ms = sample_monitors();
        let cap = MockCapture::default().capture(0).unwrap();
        let meta = ScreenshotMeta {
            monitor: 0,
            source: ms[0].rect,
            image: Size {
                width: 1568,
                height: 882,
            },
        };
        let backend = MockInput::reaching_all();
        backend.capabilities().ensure_reach(&cap.monitor).unwrap();

        let desktop = image_to_desktop(&meta, Point { x: 784, y: 441 });
        backend.mouse_move(desktop).unwrap();
        backend.mouse_click(MouseButton::Left, 1).unwrap();
        assert_eq!(
            backend.events(),
            vec![
                InputEvent::Move(desktop),
                InputEvent::Click(MouseButton::Left, 1)
            ]
        );

        // and what an absolute HID backend would send for it, in virtual-desktop space
        let space = HidSpace::VirtualDesktop.rect(&ms).unwrap();
        let (hx, hy) = desktop_to_hid(&space, desktop);
        assert!(hx > 0 && hy > 0);
    }
}
