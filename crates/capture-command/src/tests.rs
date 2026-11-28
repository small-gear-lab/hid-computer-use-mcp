use std::sync::Mutex;
use std::time::Duration;

use computer_use_core::{CaptureBackend, Error, Rect, Result};

use super::*;

/// Output of `capture.exe --list` on a real two-monitor machine.
const LIST_JSON: &str = r#"[
{"index":0,"name":"\\\\.\\DISPLAY4","x":1920,"y":-1513,"width":3840,"height":2160,"scale_factor":1.25,"primary":false},
{"index":1,"name":"\\\\.\\DISPLAY1","x":0,"y":0,"width":1920,"height":1080,"scale_factor":1,"primary":true}]
"#;

fn png(width: u32, height: u32) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn ok(stdout: Vec<u8>) -> Output {
    Output {
        stdout,
        stderr: String::new(),
        success: true,
        code: Some(0),
    }
}

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

/// Answers by the first argument after the program, and records every call.
struct Fake {
    list: Output,
    shot: Output,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Fake {
    fn new(list: Output, shot: Output) -> Self {
        Self {
            list,
            shot,
            calls: Mutex::new(Vec::new()),
        }
    }
    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

impl CommandRunner for &Fake {
    fn run(&self, argv: &[String], _timeout: Duration) -> Result<Output> {
        self.calls.lock().unwrap().push(argv.to_vec());
        Ok(if argv.iter().any(|a| a == "--list") {
            self.list.clone()
        } else {
            self.shot.clone()
        })
    }
}

fn backend(fake: &Fake) -> CommandCapture<&Fake> {
    CommandCapture::with_runner(argv(&["cap", "--monitor", "{monitor}"]), fake)
        .list_command(argv(&["cap", "--list"]))
}

#[test]
fn parses_the_monitor_list_from_capture_exe() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(png(1, 1)));
    let monitors = backend(&fake).monitors().unwrap();

    assert_eq!(monitors.len(), 2);
    assert_eq!(
        monitors[0].rect,
        Rect {
            x: 1920,
            y: -1513,
            width: 3840,
            height: 2160
        }
    );
    assert_eq!(monitors[0].scale_factor, 1.25);
    assert!(!monitors[0].primary);
    assert!(monitors[1].primary);
    assert_eq!(monitors[1].name, r"\\.\DISPLAY1");
}

#[test]
fn monitors_are_sorted_by_index() {
    let json = r#"[{"index":1,"x":0,"y":0,"width":2,"height":2},{"index":0,"x":2,"y":0,"width":2,"height":2}]"#;
    let fake = Fake::new(ok(json.into()), ok(png(1, 1)));
    let monitors = backend(&fake).monitors().unwrap();
    assert_eq!(
        monitors.iter().map(|m| m.index).collect::<Vec<_>>(),
        vec![0, 1]
    );
    // optional fields default sensibly
    assert_eq!(monitors[0].scale_factor, 1.0);
    assert!(!monitors[0].primary);
}

#[test]
fn capture_substitutes_the_monitor_index_and_reports_the_png_size() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(png(3840, 2160)));
    let cap = backend(&fake).capture(0).unwrap();

    assert_eq!(cap.monitor.index, 0);
    assert_eq!(
        cap.size,
        Size {
            width: 3840,
            height: 2160
        }
    );
    assert!(cap.png.starts_with(&PNG_SIGNATURE));
    let shot_call = fake
        .calls()
        .into_iter()
        .find(|c| !c.contains(&"--list".to_string()))
        .unwrap();
    assert_eq!(shot_call, argv(&["cap", "--monitor", "0"]));
}

#[test]
fn the_monitor_list_is_not_fetched_again_for_every_screenshot() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(png(2, 2)));
    let b = backend(&fake);
    b.capture(0).unwrap();
    b.capture(1).unwrap();
    b.capture(0).unwrap();
    let lists = fake
        .calls()
        .iter()
        .filter(|c| c.contains(&"--list".to_string()))
        .count();
    assert_eq!(lists, 1);
}

#[test]
fn explicit_monitors_call_refreshes_the_list() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(png(2, 2)));
    let b = backend(&fake);
    b.monitors().unwrap();
    b.monitors().unwrap();
    let lists = fake
        .calls()
        .iter()
        .filter(|c| c.contains(&"--list".to_string()))
        .count();
    assert_eq!(lists, 2);
}

#[test]
fn unknown_monitor_is_reported_without_running_the_capture() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(png(2, 2)));
    let err = backend(&fake).capture(5).unwrap_err();
    assert!(matches!(err, Error::MonitorNotFound(5)));
    assert!(fake
        .calls()
        .iter()
        .all(|c| c.contains(&"--list".to_string())));
}

#[test]
fn failing_command_reports_status_and_stderr() {
    let failed = Output {
        stdout: vec![],
        stderr: "no such monitor\n".into(),
        success: false,
        code: Some(1),
    };
    let fake = Fake::new(ok(LIST_JSON.into()), failed);
    let msg = backend(&fake).capture(0).unwrap_err().to_string();
    assert!(
        msg.contains("status 1") && msg.contains("no such monitor"),
        "{msg}"
    );
}

#[test]
fn non_png_output_is_rejected() {
    let fake = Fake::new(ok(LIST_JSON.into()), ok(b"hello".to_vec()));
    let msg = backend(&fake).capture(0).unwrap_err().to_string();
    assert!(msg.contains("did not write a PNG"), "{msg}");
}

#[test]
fn truncated_png_is_rejected() {
    let mut bytes = png(10, 10);
    bytes.truncate(12);
    let fake = Fake::new(ok(LIST_JSON.into()), ok(bytes));
    assert!(backend(&fake).capture(0).is_err());
}

#[test]
fn invalid_monitor_list_is_rejected() {
    let fake = Fake::new(ok(b"not json".to_vec()), ok(png(1, 1)));
    let msg = backend(&fake).monitors().unwrap_err().to_string();
    assert!(msg.contains("invalid monitor list"), "{msg}");
}

#[test]
fn without_list_command_a_single_monitor_is_assumed() {
    let fake = Fake::new(ok(vec![]), ok(png(1280, 720)));
    let b = CommandCapture::with_runner(argv(&["grab"]), &fake);

    let monitors = b.monitors().unwrap();
    assert_eq!(monitors.len(), 1);
    assert_eq!(
        monitors[0].rect,
        Rect {
            x: 0,
            y: 0,
            width: 1280,
            height: 720
        }
    );
    assert!(monitors[0].primary);

    let cap = b.capture(0).unwrap();
    assert_eq!(
        cap.size,
        Size {
            width: 1280,
            height: 720
        }
    );
    assert!(matches!(b.capture(1), Err(Error::MonitorNotFound(1))));
}

#[test]
fn empty_command_is_an_error() {
    let err = ProcessRunner.run(&[], Duration::from_secs(1)).unwrap_err();
    assert!(err.to_string().contains("empty"));
}

// ---- real processes (Unix) -------------------------------------------------

#[cfg(unix)]
mod process {
    use std::time::Instant;

    use super::*;

    fn fixture(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_large_png_survives_the_pipe_without_deadlock() {
        // Noise does not compress, so this is several MB, far above the pipe buffer.
        let (w, h) = (1600u32, 900u32);
        let mut img = image::RgbaImage::new(w, h);
        let mut seed = 12345u32;
        for p in img.pixels_mut() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *p = image::Rgba(seed.to_le_bytes());
        }
        let mut bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        assert!(bytes.len() > 1_000_000);

        let dir = tempfile::tempdir().unwrap();
        let file = fixture(&dir, "shot.png", &bytes);
        let cap = CommandCapture::new(argv(&["cat", &file]))
            .capture(0)
            .unwrap();
        assert_eq!(cap.png, bytes);
        assert_eq!(
            cap.size,
            Size {
                width: w,
                height: h
            }
        );
    }

    #[test]
    fn list_and_capture_through_real_commands() {
        let dir = tempfile::tempdir().unwrap();
        let list = fixture(&dir, "list.json", LIST_JSON.as_bytes());
        let shot = fixture(&dir, "shot.png", &png(64, 36));
        let b = CommandCapture::new(argv(&["cat", &shot])).list_command(argv(&["cat", &list]));

        assert_eq!(b.monitors().unwrap().len(), 2);
        let cap = b.capture(1).unwrap();
        assert_eq!(cap.monitor.index, 1);
        assert_eq!(
            cap.size,
            Size {
                width: 64,
                height: 36
            }
        );
    }

    #[test]
    fn nonzero_exit_carries_stderr() {
        let b = CommandCapture::new(argv(&["sh", "-c", "echo boom >&2; exit 3"]));
        let msg = b.capture(0).unwrap_err().to_string();
        assert!(msg.contains("status 3") && msg.contains("boom"), "{msg}");
    }

    #[test]
    fn missing_program_is_reported() {
        let msg = CommandCapture::new(argv(&["/nonexistent/capture"]))
            .capture(0)
            .unwrap_err()
            .to_string();
        assert!(msg.contains("failed to start"), "{msg}");
    }

    #[test]
    fn a_hung_command_is_killed_at_the_timeout() {
        let b = CommandCapture::new(argv(&["sleep", "30"])).timeout(Duration::from_millis(200));
        let start = Instant::now();
        let msg = b.capture(0).unwrap_err().to_string();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(msg.contains("did not finish"), "{msg}");
    }

    /// Needs the real helper: `CAPTURE_EXE=/mnt/c/.../capture.exe cargo test -- --ignored`
    #[test]
    #[ignore = "needs a real capture.exe (set CAPTURE_EXE)"]
    fn real_capture_exe() {
        let exe = std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE");
        let b = CommandCapture::new(argv(&[&exe, "--monitor", "{monitor}"]))
            .list_command(argv(&[&exe, "--list"]));

        let monitors = b.monitors().unwrap();
        assert!(!monitors.is_empty());
        assert!(monitors.iter().any(|m| m.primary));
        for m in &monitors {
            let cap = b.capture(m.index).unwrap();
            assert_eq!(
                cap.size,
                m.size(),
                "PNG size must equal the monitor's physical size"
            );
            eprintln!(
                "monitor {} {:?} -> {} bytes",
                m.index,
                m.rect,
                cap.png.len()
            );
        }
    }
}
