//! Can one monitor be captured at a time from a ScreenCast stream? (issue #16)
//!
//! It opens the same RemoteDesktop + ScreenCast session as `input-portal` (same stored restore token, so
//! no dialog once it has been approved), and for each monitor's PipeWire stream reads **one frame** with
//! `gst-launch-1.0 pipewiresrc` and writes it as a PNG. It prints, for every monitor, how long the frame
//! took, its size, and how much of it is pure black, **without looking at the picture**. The PNGs are
//! written to the directory given as the first argument and deleted at the end unless `--keep` is given.
//!
//! ```sh
//! cargo run --release -p helper-portal --example probe_screencast -- /some/dir
//! ```
//!
//! Needs `gst-launch-1.0` with the PipeWire plugin (gstreamer1.0-pipewire). It sends no input.
//!
//! What it showed on GNOME 50.1 (Ubuntu 26.04, four monitors, two rotated), issue #16:
//!
//! - The session starts in 0.02 s with the stored token (no dialog), and every monitor has a stream whose
//!   size is the monitor's own (1080x1920 for a rotated one).
//! - On a monitor whose picture changes a frame arrives in **0.1-0.2 s** (this includes starting
//!   `gst-launch-1.0`), at the monitor's own physical resolution, and it is the current picture (a solid
//!   `#202a44` window on a monitor came back as exactly that colour).
//! - On a monitor whose picture **does not change** (a full-screen window with nothing moving) **no frame
//!   comes**: 6 reads of 15 s each got none, and the one that succeeded (5.9 s) probably coincided with a
//!   repaint. The stream is damage-driven, and a new consumer is not sent the current picture. So one frame
//!   read on demand cannot replace the Screenshot portal on its own; a resident consumer that keeps the
//!   latest frame, with the Screenshot portal as the fallback until the first frame, could.
//! - `--only NAME`, `--rounds N` and `--patience SECS` make that measurable.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("probe_screencast only works on a GNOME session (Linux)");
}

#[cfg(target_os = "linux")]
fn main() {
    probe::run();
}

#[cfg(target_os = "linux")]
mod probe {
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use ashpd::desktop::{
        remote_desktop::{DeviceType, RemoteDesktop, SelectDevicesOptions},
        screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
        PersistMode,
    };
    use helper_portal::mapping::{match_streams, Stream};
    use helper_portal::{mutter, state};

    /// The size of a PNG, from its header, without decoding it.
    fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
        if bytes.len() < 24 || &bytes[1..4] != b"PNG" {
            return None;
        }
        let word =
            |i: usize| u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        Some((word(16), word(20)))
    }

    /// The colours of two pixels near opposite corners (away from the middle, where a window may draw text),
    /// so that a known solid-colour window on a monitor can be recognised without looking at the picture.
    fn corners(png: &[u8]) -> Option<String> {
        let img = image::load_from_memory(png).ok()?.to_rgba8();
        let (w, h) = (img.width(), img.height());
        let a = img.get_pixel(w / 16, h / 16).0;
        let b = img.get_pixel(w - 1 - w / 16, h - 1 - h / 16).0;
        Some(format!(
            "rgb({},{},{}) / rgb({},{},{})",
            a[0], a[1], a[2], b[0], b[1], b[2]
        ))
    }

    fn black_share(png: &[u8]) -> Option<f64> {
        let img = image::load_from_memory(png).ok()?.to_rgba8();
        let black = img
            .pixels()
            .filter(|p| (p[0] == 0 && p[1] == 0 && p[2] == 0) || p[3] == 0)
            .count();
        Some(black as f64 / (img.width() as f64 * img.height() as f64))
    }

    /// Runs `gst-launch-1.0` for one frame of the node; `None` on a timeout.
    fn one_frame(node: u32, out: &PathBuf, patience: Duration) -> Result<Duration, String> {
        let _ = std::fs::remove_file(out);
        let started = Instant::now();
        let mut child = Command::new("gst-launch-1.0")
            .args([
                "-q",
                "pipewiresrc",
                &format!("path={node}"),
                "num-buffers=1",
                "!",
                "videoconvert",
                "!",
                "pngenc",
                "!",
                "filesink",
                &format!("location={}", out.display()),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run gst-launch-1.0: {e}"))?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(started.elapsed()),
                Ok(Some(status)) => {
                    let mut message = String::new();
                    if let Some(mut stderr) = child.stderr.take() {
                        use std::io::Read;
                        let _ = stderr.read_to_string(&mut message);
                    }
                    return Err(format!(
                        "gst-launch-1.0 failed ({status}): {}",
                        message.trim()
                    ));
                }
                Ok(None) if started.elapsed() > patience => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("no frame within {patience:?} (killed)"));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(format!("waiting for gst-launch-1.0: {e}")),
            }
        }
    }

    #[tokio::main(flavor = "current_thread")]
    pub async fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let keep = args.iter().any(|a| a == "--keep");
        // `--only NAME` reads only that monitor, `--rounds N` repeats (default 2), `--patience SECS` is how
        // long to wait for a frame (default 20): a monitor whose picture does not change may send none.
        let option = |name: &str| {
            args.iter()
                .position(|a| a == name)
                .and_then(|i| args.get(i + 1))
                .cloned()
        };
        let only = option("--only");
        let rounds: u32 = option("--rounds").and_then(|v| v.parse().ok()).unwrap_or(2);
        let patience = Duration::from_secs(
            option("--patience")
                .and_then(|v| v.parse().ok())
                .unwrap_or(20),
        );
        let dir = PathBuf::from(
            args.iter()
                .find(|a| {
                    !a.starts_with("--")
                        && Some(*a) != only.as_ref()
                        && **a != rounds.to_string()
                        && option("--patience").as_deref() != Some(a.as_str())
                })
                .expect("usage: probe_screencast DIR [--keep]"),
        );
        std::fs::create_dir_all(&dir).expect("the directory");

        let monitors = mutter::monitors().await.expect("the monitor layout");
        let token_file = state::token_path(|k| std::env::var(k).ok());
        let token = token_file.as_deref().and_then(state::read_token);
        println!(
            "stored restore token: {}",
            if token.is_some() {
                "yes"
            } else {
                "no (a dialog will appear)"
            }
        );

        let session_started = Instant::now();
        let remote = RemoteDesktop::new().await.expect("RemoteDesktop portal");
        let screencast = Screencast::new().await.expect("ScreenCast portal");
        let session = remote
            .create_session(Default::default())
            .await
            .expect("create_session");
        remote
            .select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token.as_deref()),
            )
            .await
            .expect("select_devices");
        // no persistence options here: a RemoteDesktop session persists through select_devices only
        screencast
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::HIDDEN)
                    .set_sources(SourceType::MONITOR)
                    .set_multiple(true),
            )
            .await
            .expect("select_sources");
        let started = remote
            .start(&session, None, Default::default())
            .await
            .expect("start")
            .response()
            .expect("the session was not approved");
        if let (Some(new), Some(path)) = (started.restore_token(), &token_file) {
            // the token is single-use: keep the new one, as the helper does
            let _ = state::write_token(path, new);
        }
        println!(
            "session started in {:.2} s",
            session_started.elapsed().as_secs_f64()
        );

        let streams: Vec<Stream> = started
            .streams()
            .iter()
            .filter_map(|s| {
                let (x, y) = s.position()?;
                let (w, h) = s.size()?;
                Some(Stream {
                    node_id: s.pipe_wire_node_id(),
                    x,
                    y,
                    width: u32::try_from(w).ok()?,
                    height: u32::try_from(h).ok()?,
                })
            })
            .collect();
        let pairs = match_streams(&monitors, &streams).expect("streams matched to monitors");
        for (i, stream) in &pairs {
            let m = &monitors[*i];
            println!(
                "  monitor {} {:8} physical {}x{}  stream node {} at ({}, {}) {}x{} logical",
                m.index,
                m.name,
                m.rect.width,
                m.rect.height,
                stream.node_id,
                stream.x,
                stream.y,
                stream.width,
                stream.height
            );
        }

        for round in 1..=rounds {
            println!("-- round {round}: one frame per monitor");
            for (i, stream) in &pairs {
                let m = &monitors[*i];
                if only.as_deref().is_some_and(|name| name != m.name) {
                    continue;
                }
                let out = dir.join(format!("screencast-{}.png", m.name));
                match one_frame(stream.node_id, &out, patience) {
                    Ok(took) => {
                        let bytes = std::fs::read(&out).unwrap_or_default();
                        let size = png_size(&bytes);
                        let black = black_share(&bytes);
                        let corner = corners(&bytes).unwrap_or_default();
                        println!(
                            "  {:8} frame in {:5.2} s: {} bytes, PNG {:?} (monitor is {}x{}), {} black, corners {corner}",
                            m.name,
                            took.as_secs_f64(),
                            bytes.len(),
                            size,
                            m.rect.width,
                            m.rect.height,
                            black.map_or("?".to_string(), |b| format!("{:.1}%", b * 100.0)),
                        );
                    }
                    Err(e) => println!("  {:8} FAILED: {e}", m.name),
                }
            }
        }
        let _ = session.close().await;
        if !keep {
            for (i, _) in &pairs {
                let _ =
                    std::fs::remove_file(dir.join(format!("screencast-{}.png", monitors[*i].name)));
            }
        }
    }
}
