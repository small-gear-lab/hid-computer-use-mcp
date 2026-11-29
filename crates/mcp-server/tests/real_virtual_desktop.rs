//! A test with a real device on a real Windows desktop with more than one monitor: the absolute mouse,
//! with the `drivers/mousevdesk` filter installed, puts the pointer exactly where it is told on every
//! monitor, and can go back and forth between them. It only moves the pointer (no clicks, no keys), and
//! it is ignored by default:
//!
//! ```text
//! HID_SERIAL_PORT=COM5 INPUT_EXE=C:\path\to\input.exe CAPTURE_EXE=C:\path\to\capture.exe \
//!   cargo test -p computer-use-mcp --test real_virtual_desktop -- --ignored --nocapture
//! ```

#![cfg(windows)]

use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use computer_use_core::mock::MockCapture;
use computer_use_core::{HidSpace, InputBackend, Monitor, Point, Rect};
use hid_serial::{HidClient, HidInput};

fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().expect(program);
    assert!(out.status.success(), "{program} {args:?} failed");
    String::from_utf8(out.stdout).unwrap()
}

fn monitors(capture_exe: &str) -> Vec<Monitor> {
    let list: serde_json::Value = serde_json::from_str(&run(capture_exe, &["--list"])).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let n = |k: &str| m[k].as_i64().unwrap() as i32;
            Monitor {
                index: n("index") as usize,
                name: m["name"].as_str().unwrap().to_string(),
                rect: Rect {
                    x: n("x"),
                    y: n("y"),
                    width: n("width") as u32,
                    height: n("height") as u32,
                },
                scale_factor: m["scale_factor"].as_f64().unwrap(),
                primary: m["primary"].as_bool().unwrap(),
            }
        })
        .collect()
}

fn cursor(input_exe: &str) -> Point {
    let v: serde_json::Value = serde_json::from_str(&run(input_exe, &["cursor"])).unwrap();
    Point {
        x: v["x"].as_i64().unwrap() as i32,
        y: v["y"].as_i64().unwrap() as i32,
    }
}

#[test]
#[ignore = "needs the USB HID device with the mousevdesk driver, input.exe and capture.exe"]
fn the_pointer_goes_where_it_is_told_on_every_monitor_and_back() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");
    let capture_exe = std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE");

    let monitors = monitors(&capture_exe);
    assert!(monitors.len() >= 2, "this test needs at least two monitors");
    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(monitors.clone())),
        HidSpace::VirtualDesktop,
    );

    // The centre and the four corners (10 px inside) of every monitor, visited so that the pointer keeps
    // changing monitor: first all the points of the primary and the others alternately.
    let points_of = |m: &Monitor| {
        let r = m.rect;
        let (w, h) = (r.width as i32, r.height as i32);
        vec![
            Point {
                x: r.x + w / 2,
                y: r.y + h / 2,
            },
            Point {
                x: r.x + 10,
                y: r.y + 10,
            },
            Point {
                x: r.x + w - 11,
                y: r.y + 10,
            },
            Point {
                x: r.x + 10,
                y: r.y + h - 11,
            },
            Point {
                x: r.x + w - 11,
                y: r.y + h - 11,
            },
        ]
    };
    let per_monitor: Vec<Vec<Point>> = monitors.iter().map(points_of).collect();
    let mut order = Vec::new();
    for i in 0..per_monitor[0].len() {
        for (m, points) in per_monitor.iter().enumerate() {
            order.push((m, points[i]));
        }
    }

    let mut worst = 0;
    for (m, target) in order {
        device.mouse_move(target).expect("moving the pointer");
        std::thread::sleep(Duration::from_millis(150));
        let at = cursor(&input_exe);
        let off = (at.x - target.x).abs().max((at.y - target.y).abs());
        worst = worst.max(off);
        eprintln!(
            "monitor {m}: asked ({:5},{:5}) -> pointer ({:5},{:5}), off by {off}",
            target.x, target.y, at.x, at.y
        );
        assert!(
            off <= 1,
            "off by {off} px for {target:?} on monitor {m}: got {at:?}"
        );
    }
    eprintln!("worst error: {worst} px");
}
