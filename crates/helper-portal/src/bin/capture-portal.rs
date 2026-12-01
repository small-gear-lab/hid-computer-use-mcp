//! Resident capture helper for GNOME/Wayland. Speaks docs/helper-session.md on stdin/stdout.

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    let mut handler = helper_portal::capture_portal::PortalCapture::new()?;
    if std::env::args().skip(1).any(|a| a == "--screencast") {
        handler = handler.with_screencast().map_err(std::io::Error::other)?;
    }
    helper_session::serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        &mut handler,
    )
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("capture-portal only works on Linux (GNOME)");
    std::process::exit(1);
}
