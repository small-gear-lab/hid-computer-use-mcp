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
        .map_err(|e| format!("capturing: {e}"))?;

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
