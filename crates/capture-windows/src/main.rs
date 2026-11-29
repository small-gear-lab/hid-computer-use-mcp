//! Windows desktop capture helper.
//!
//! Writes a PNG of one monitor to stdout (or `--output`). stdout carries only
//! image bytes (or the JSON for `--list`); diagnostics go to stderr.

use std::process::ExitCode;

use clap::{Parser, ValueEnum};

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Png,
}

#[derive(Parser)]
#[command(version, about = "Capture a Windows monitor and write a PNG to stdout")]
struct Args {
    /// Output format (only png is supported).
    #[arg(long, value_enum, default_value = "png")]
    format: Format,

    /// Monitor index as shown by --list. Defaults to the primary monitor.
    #[arg(long, short)]
    monitor: Option<usize>,

    /// List monitors as JSON and exit.
    #[arg(long)]
    list: bool,

    /// Write to this file instead of stdout.
    #[arg(long, short)]
    output: Option<std::path::PathBuf>,
}

/// Windows answers "invalid handle" for this HRESULT (`E_HANDLE`, 0x80070006), whatever the language of
/// the message that goes with it.
const INVALID_HANDLE: &str = "0x80070006";

/// The text of a failed capture. While the secure desktop is up (measured with a UAC prompt; the sign-in
/// screen is the same kind of desktop) nothing in the user's session can capture the screen, and Windows
/// says only "invalid handle". The model reads this text and sees nothing else, so it is told what it
/// probably means and what can be done: the USB HID device is the one thing that reaches that desktop.
#[cfg_attr(not(windows), allow(dead_code))]
fn capture_failure(error: &str) -> String {
    if error.contains(INVALID_HANDLE) {
        format!(
            "capturing: {error}. This is what Windows answers while the secure desktop is showing, \
             such as a UAC prompt (or the sign-in screen): it cannot be captured, and software input \
             does not reach it either. Only the USB HID device does, by keys: for a UAC prompt Alt+Y \
             is \"Yes\" and Esc cancels"
        )
    } else {
        format!("capturing: {error}")
    }
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("capture: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(_: Args) -> Result<(), String> {
    Err("this binary only works on Windows".into())
}

#[cfg(windows)]
fn run(args: Args) -> Result<(), String> {
    use std::io::Write;

    use xcap::Monitor;

    let monitors = Monitor::all().map_err(|e| format!("enumerating monitors: {e}"))?;

    if args.list {
        let mut out = String::from("[");
        for (i, m) in monitors.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!(
                r#"{{"index":{},"name":{:?},"x":{},"y":{},"width":{},"height":{},"scale_factor":{},"primary":{}}}"#,
                i,
                m.name().unwrap_or_default(),
                m.x().unwrap_or(0),
                m.y().unwrap_or(0),
                m.width().unwrap_or(0),
                m.height().unwrap_or(0),
                m.scale_factor().unwrap_or(1.0),
                m.is_primary().unwrap_or(false),
            ));
        }
        out.push_str("]\n");
        std::io::stdout()
            .write_all(out.as_bytes())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    let monitor = match args.monitor {
        Some(i) => monitors
            .get(i)
            .ok_or_else(|| format!("no monitor with index {i} ({} found)", monitors.len()))?,
        None => monitors
            .iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .or(monitors.first())
            .ok_or("no monitors found")?,
    };

    let img = monitor
        .capture_image()
        .map_err(|e| capture_failure(&e.to_string()))?;

    let mut png = Vec::new();
    let Format::Png = args.format;
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("encoding png: {e}"))?;

    match args.output {
        Some(path) => {
            std::fs::write(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => std::io::stdout()
            .lock()
            .write_all(&png)
            .map_err(|e| format!("writing stdout: {e}"))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_invalid_handle_is_explained_as_the_secure_desktop() {
        // the English and the Japanese text of the same error, as xcap hands it over
        for error in [
            "The handle is invalid. (0x80070006)",
            "ハンドルが無効です。 (0x80070006)",
        ] {
            let text = capture_failure(error);
            assert!(text.starts_with(&format!("capturing: {error}")), "{text}");
            assert!(text.contains("secure desktop"), "{text}");
            assert!(text.contains("UAC"), "{text}");
            assert!(text.contains("USB HID device"), "{text}");
        }
    }

    #[test]
    fn other_failures_are_left_as_they_are() {
        assert_eq!(
            capture_failure("Access is denied. (0x80070005)"),
            "capturing: Access is denied. (0x80070005)"
        );
        assert_eq!(capture_failure("boom"), "capturing: boom");
    }
}
