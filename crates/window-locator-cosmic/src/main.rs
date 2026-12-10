//! `window-locator-cosmic`: the resident program that tells the programs you have allowed where a window is on a
//! COSMIC desktop, over `com.small_gear_lab.WindowLocator1` (what the GNOME Shell extension `window-locator`
//! does on GNOME). It runs for the length of the session: see the README for a user unit.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use std::sync::mpsc;
    use std::thread;

    use window_locator_cosmic::service::{config_path, WindowLocator, NAME, PATH};
    use window_locator_cosmic::wayland::{self, Shared};

    let shared = Shared::default();
    let (ready_tx, ready_rx) = mpsc::channel();
    let windows = Shared::clone(&shared);
    let connection = thread::spawn(move || wayland::run(windows, ready_tx));
    // The D-Bus name is taken only once there is a list to answer with: on a compositor that is not COSMIC (the
    // GNOME Shell has the extension for this) the program ends here and does not hold the name.
    if ready_rx.recv().is_err() {
        match connection.join() {
            Ok(Err(e)) => eprintln!("window-locator-cosmic: {e}"),
            _ => eprintln!("window-locator-cosmic: the connection to the compositor ended"),
        }
        return ExitCode::FAILURE;
    }
    // From here on the program lives as long as the connection to the compositor does.
    thread::spawn(move || {
        match connection.join() {
            Ok(Err(e)) => eprintln!("window-locator-cosmic: lost the compositor: {e}"),
            _ => eprintln!("window-locator-cosmic: lost the compositor"),
        }
        std::process::exit(1);
    });

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("window-locator-cosmic: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let config = config_path();
    let served = runtime.block_on(async {
        let _connection = zbus::connection::Builder::session()?
            .name(NAME)?
            .serve_at(PATH, WindowLocator::new(config.clone(), shared))?
            .build()
            .await?;
        eprintln!(
            "window-locator-cosmic: serving {NAME} (configuration: {})",
            config.display()
        );
        std::future::pending::<()>().await;
        Ok::<(), zbus::Error>(())
    });
    if let Err(e) = served {
        eprintln!("window-locator-cosmic: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("window-locator-cosmic: Linux only");
    std::process::exit(1);
}
