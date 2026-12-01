//! `a11y-atspi windows`: the windows of the desktop as the JSON `window_list_command` expects
//! (`crates/mcp-server/src/window_list.rs`), from the GNOME Shell extension's list.
//!
//! The extension gives logical pixels; the project's desktop pixels are the logical layout times the largest
//! scale (`display::layout`), so each rectangle is moved and scaled by the monitor its middle is on, the same
//! conversion as for the origin of a window in the accessibility tree.

use computer_use_core::{Monitor, Rect};
use helper_portal::mapping::logical_origin_to_desktop;
use serde::Serialize;

use crate::shell::ShellWindow;

/// One entry of the JSON array; the names are those of `WindowInfo` in the server.
#[derive(Debug, PartialEq, Serialize)]
pub struct WindowOut {
    pub id: u64,
    pub pid: u32,
    pub title: String,
    pub path: Option<String>,
    pub class: Option<String>,
    pub bounds: Option<Rect>,
    pub focused: bool,
    pub minimized: bool,
}

/// The desktop rectangle of a window of the Shell. `None` when the window is minimized (its frame is where it
/// was, not where anyone can see it) or its middle is on no monitor.
fn desktop_rect(monitors: &[Monitor], w: &ShellWindow) -> Option<Rect> {
    if w.minimized {
        return None;
    }
    let (origin, scale) = logical_origin_to_desktop(monitors, w.x, w.y, w.width, w.height)?;
    let grow = |v: i32| u32::try_from((f64::from(v) * scale).round() as i64).ok();
    Some(Rect {
        x: origin.x,
        y: origin.y,
        width: grow(w.width)?.max(1),
        height: grow(w.height)?.max(1),
    })
}

/// The list for the server. `exe_of` says which file a process runs (`/proc/<pid>/exe`).
pub fn to_output(
    monitors: &[Monitor],
    windows: &[ShellWindow],
    exe_of: impl Fn(u32) -> Option<String>,
) -> Vec<WindowOut> {
    windows
        .iter()
        .map(|w| WindowOut {
            id: w.id,
            pid: w.pid,
            title: w.title.clone(),
            path: exe_of(w.pid),
            class: Some(w.class.clone()).filter(|c| !c.is_empty()),
            bounds: desktop_rect(monitors, w),
            focused: w.focused,
            minimized: w.minimized,
        })
        .collect()
}

/// The file a process runs, when the process is ours to look at.
pub fn exe_of_process(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(index: usize, x: i32, y: i32, w: u32, h: u32, scale: f64) -> Monitor {
        Monitor {
            index,
            name: format!("M{index}"),
            rect: Rect {
                x,
                y,
                width: w,
                height: h,
            },
            scale_factor: scale,
            primary: index == 0,
        }
    }

    fn window(x: i32, y: i32, w: i32, h: i32) -> ShellWindow {
        ShellWindow {
            id: 1,
            pid: 10,
            title: "t".into(),
            class: "c".into(),
            client: "wayland".into(),
            x,
            y,
            width: w,
            height: h,
            focused: false,
            minimized: false,
        }
    }

    // The 1.25 layout measured on the real machine: HDMI-1 at logical (1080,505) is desktop (1350,631).
    fn layout() -> Vec<Monitor> {
        vec![
            monitor(0, 1350, 631, 1920, 1080, 1.25),
            monitor(1, 1350, 2139, 1920, 1080, 1.0),
        ]
    }

    #[test]
    fn a_window_is_moved_and_scaled_by_its_monitor() {
        let r = desktop_rect(&layout(), &window(1100, 520, 640, 400)).unwrap();
        assert_eq!(
            r,
            Rect {
                x: 1375,
                y: 650,
                width: 800,
                height: 500
            }
        );
    }

    #[test]
    fn a_minimized_window_or_one_off_every_monitor_has_no_bounds() {
        let mut w = window(1100, 520, 640, 400);
        w.minimized = true;
        assert_eq!(desktop_rect(&layout(), &w), None);
        assert_eq!(
            desktop_rect(&layout(), &window(-5000, -5000, 100, 100)),
            None
        );
    }

    #[test]
    fn the_output_carries_what_the_server_reads() {
        let mut w = window(1100, 520, 640, 400);
        w.focused = true;
        w.class = String::new();
        let out = to_output(&layout(), &[w], |pid| Some(format!("/bin/p{pid}")));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].path.as_deref(), Some("/bin/p10"));
        assert_eq!(out[0].class, None);
        assert!(out[0].focused);
        let json = serde_json::to_value(&out).unwrap();
        assert_eq!(json[0]["bounds"]["width"], 800);
        assert_eq!(json[0]["title"], "t");
    }
}
