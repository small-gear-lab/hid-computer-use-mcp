//! Resident input helper for GNOME/Wayland. Speaks docs/helper-session.md on stdin/stdout.

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    let mut handler = helper_portal::input_portal::PortalInput::new()?;
    helper_session::serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        &mut handler,
    )
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("input-portal only works on Linux (GNOME)");
    std::process::exit(1);
}
