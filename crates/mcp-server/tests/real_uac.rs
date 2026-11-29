//! Real-device tests of what happens at a UAC prompt, which Windows shows on the *secure desktop*:
//! can the screen be captured there, does software input reach it, and does the USB HID device? The
//! prompt is asked for in two ways, `Start-Process -Verb RunAs` and Windows 11's `sudo` (which has to be
//! enabled; it is read off the machine, and the test says so when it is not).
//!
//! The elevated program is harmless: it only writes whether it runs as an administrator into a file
//! in the temp directory, which is also how the test sees that the prompt was answered. A test
//! answers it with the device (Alt+Y, the "Yes" button) and, if that did not work, cancels it
//! (Esc), so no prompt is left open. It needs the USB HID device, `input.exe`, `capture.exe` and an
//! account that gets a Yes/No consent prompt (not a password prompt, and not "never notify"):
//!
//! ```text
//! HID_SERIAL_PORT=COM6 INPUT_EXE=C:\path\to\input.exe CAPTURE_EXE=C:\path\to\capture.exe cargo test -p computer-use-mcp --test real_uac -- --ignored --nocapture
//! ```
//!
//! The pictures it takes (before the prompt and while it is up) are left in `hid-uac-test` in the temp
//! directory, so a person can look at what the capture saw.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use computer_use_core::mock::{sample_monitors, MockCapture};
use computer_use_core::{HidSpace, InputBackend, KeyCombo};
use hid_serial::{HidClient, HidInput};

/// What the elevated program runs: it records whether it is an administrator.
const ELEVATED_SCRIPT: &str = r#"param([string]$Proof)
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Set-Content -Path $Proof -Value "elevated=$admin"
"#;

/// One monitor as a PNG, or why it could not be had.
fn capture(capture_exe: &str) -> Result<Vec<u8>, String> {
    let out = Command::new(capture_exe)
        .args(["--monitor", "0"])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() && !out.stdout.is_empty() {
        Ok(out.stdout)
    } else {
        Err(format!(
            "capture.exe failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Mean brightness (0..255) of a PNG, and its size.
fn describe(png: &[u8]) -> (f64, (u32, u32)) {
    let image = image::load_from_memory(png).expect("a PNG").to_luma8();
    let sum: u64 = image.pixels().map(|p| u64::from(p.0[0])).sum();
    (
        sum as f64 / (image.width() as f64 * image.height() as f64),
        image.dimensions(),
    )
}

/// How different two pictures of the same size are: the mean absolute difference per pixel (0..255).
fn difference(a: &[u8], b: &[u8]) -> Option<f64> {
    let a = image::load_from_memory(a).ok()?.to_luma8();
    let b = image::load_from_memory(b).ok()?.to_luma8();
    if a.dimensions() != b.dimensions() {
        return None;
    }
    let sum: u64 = a
        .pixels()
        .zip(b.pixels())
        .map(|(x, y)| u64::from(x.0[0].abs_diff(y.0[0])))
        .sum();
    Some(sum as f64 / (a.width() as f64 * a.height() as f64))
}

fn wait_for(path: &Path, seconds: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < end {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    path.exists()
}

/// Two prompts at once would answer each other's keys: the tests take turns.
static ONE_PROMPT_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A way of asking for consent to run the script elevated. It gets the script and the proof file, and
/// returns the process it started at once (the prompt is then up).
type Launch = dyn Fn(&Path, &Path) -> std::process::Child;

fn answer_prompt(name: &str, launch: &Launch) {
    let _one = ONE_PROMPT_AT_A_TIME
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");
    let capture_exe = std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE");

    let dir: PathBuf = std::env::temp_dir().join(format!("hid-uac-test-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("elevated.ps1");
    let proof = dir.join("proof.txt");
    std::fs::write(&script, ELEVATED_SCRIPT).unwrap();
    eprintln!("[{name}] pictures and files go to {}", dir.display());

    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(sample_monitors())),
        HidSpace::Primary,
    );

    // Before the prompt: the ordinary desktop, as the baseline.
    let before = capture(&capture_exe).expect("capturing the desktop before the prompt");
    std::fs::write(dir.join("1-before.png"), &before).unwrap();
    let (luma, size) = describe(&before);
    eprintln!("[{name}] before the prompt: {size:?}, mean brightness {luma:.1}");

    // The prompt: a harmless program is started elevated, which asks for consent.
    let mut starter = launch(&script, &proof);
    std::thread::sleep(Duration::from_secs(3));

    if proof.exists() {
        eprintln!(
            "[{name}] the elevated program ran without asking: this account is not prompted by UAC, so there is nothing to test"
        );
        let _ = starter.wait();
        return;
    }

    // What the model could do at this moment: ask for the focused window, and take a screenshot.
    let focus = Command::new(&input_exe).arg("foreground").output().unwrap();
    eprintln!(
        "[{name}] input.exe foreground while the prompt is up: {}",
        String::from_utf8_lossy(&focus.stdout).trim()
    );
    match capture(&capture_exe) {
        Ok(png) => {
            std::fs::write(dir.join("2-during-prompt.png"), &png).unwrap();
            let (luma, size) = describe(&png);
            eprintln!(
                "[{name}] during the prompt: {size:?}, mean brightness {luma:.1}, difference from before: {:?}",
                difference(&before, &png)
            );
        }
        Err(e) => eprintln!("[{name}] capturing during the prompt: {e}"),
    }

    // Software input first: it is not expected to reach the prompt.
    let software = Command::new(&input_exe)
        .args(["key", "alt+y"])
        .output()
        .unwrap();
    eprintln!(
        "[{name}] input.exe key alt+y (SendInput): exit {}, {}",
        software.status,
        String::from_utf8_lossy(&software.stderr).trim()
    );
    let answered_by_software = wait_for(&proof, 3);
    eprintln!("[{name}] the prompt was answered by software input: {answered_by_software}");

    // The device: Alt+Y presses "Yes".
    let mut answered_by_device = false;
    if !answered_by_software {
        device
            .key(&"alt+y".parse::<KeyCombo>().unwrap())
            .expect("the device pressing Alt+Y");
        answered_by_device = wait_for(&proof, 10);
        eprintln!("[{name}] the prompt was answered by the device (Alt+Y): {answered_by_device}");
        if !answered_by_device {
            // Do not leave the prompt open.
            device
                .key(&"esc".parse::<KeyCombo>().unwrap())
                .expect("the device pressing Esc");
            eprintln!("[{name}] cancelled the prompt with Esc");
        }
    }
    let _ = starter.wait();

    if proof.exists() {
        eprintln!(
            "[{name}] what the elevated program wrote: {}",
            std::fs::read_to_string(&proof).unwrap().trim()
        );
    }
    let after = capture(&capture_exe).expect("capturing the desktop after the prompt");
    std::fs::write(dir.join("3-after.png"), &after).unwrap();
    eprintln!(
        "[{name}] after the prompt, difference from before: {:?}",
        difference(&before, &after)
    );
    let _ = std::fs::remove_file(&script);

    assert!(
        !answered_by_software,
        "software input reached the secure desktop, which is not supposed to happen"
    );
    assert!(
        answered_by_device,
        "the device did not answer the prompt (a password prompt, a different button, or no prompt?)"
    );
}

#[test]
#[ignore = "shows a UAC prompt and answers it with the USB HID device (set HID_SERIAL_PORT, INPUT_EXE and CAPTURE_EXE)"]
fn the_uac_prompt_is_seen_and_answered_only_by_the_device() {
    answer_prompt("runas", &|script, proof| {
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile','-File','{}','-Proof','{}'",
                    script.display(),
                    proof.display()
                ),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start PowerShell")
    });
}

#[test]
#[ignore = "shows a UAC prompt through Windows sudo (enabled, any mode) and answers it with the USB HID device (set HID_SERIAL_PORT, INPUT_EXE and CAPTURE_EXE)"]
fn a_sudo_prompt_is_answered_by_the_device_too() {
    answer_prompt("sudo", &|script, proof| {
        Command::new("sudo.exe")
            .args(["powershell.exe", "-NoProfile", "-File"])
            .arg(script)
            .arg("-Proof")
            .arg(proof)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start sudo.exe (is Windows sudo enabled?)")
    });
}
