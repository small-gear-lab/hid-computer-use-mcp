//! `window-locator-cosmic`: the resident program that tells the programs you have allowed where a window is on a
//! COSMIC desktop, over `com.small_gear_lab.WindowLocator1` (what the GNOME Shell extension `window-locator`
//! does on GNOME). It runs for the length of the session: see the README for a user unit.

/// `window-locator-cosmic allow PATH [--any-build] [--list]`: allows the program at PATH in the configuration.
/// The extension did this with its dialog; here the person asks for it on the command line.
#[cfg(target_os = "linux")]
fn allow(args: &[String]) -> std::process::ExitCode {
    use std::collections::HashMap;
    use std::process::ExitCode;
    use std::sync::Mutex;

    use window_locator_cosmic::policy::{with_allowed, Caller};
    use window_locator_cosmic::service::{
        config_is_understood, config_path, hash_file, read_config, write_config,
    };

    const USAGE: &str = "usage: window-locator-cosmic allow PATH [--any-build] [--list]";
    let (mut path, mut any_build, mut list) = (None, false, false);
    for arg in args {
        match arg.as_str() {
            "--any-build" => any_build = true,
            "--list" => list = true,
            flag if flag.starts_with("--") => {
                eprintln!("window-locator-cosmic: unknown option {flag}\n{USAGE}");
                return ExitCode::from(2);
            }
            other if path.is_none() => path = Some(other),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(path) = path else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    // /proc/<pid>/exe is the real path of the file: that is what the entry has to say
    let exe = match std::fs::canonicalize(path) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(e) => {
            eprintln!("window-locator-cosmic: {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let sha256 = match hash_file(&exe, &Mutex::new(HashMap::new())) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("window-locator-cosmic: {exe}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let config_file = config_path();
    // a file that is not understood reads as "nobody": do not write over what it holds
    if let Ok(text) = std::fs::read_to_string(&config_file) {
        if !config_is_understood(&text) {
            eprintln!(
                "window-locator-cosmic: {} is not a configuration this program understands; \
                 fix or remove it first",
                config_file.display()
            );
            return ExitCode::FAILURE;
        }
    }
    let caller = Caller { exe, sha256 };
    let config = with_allowed(&read_config(&config_file), &caller, !any_build, list);
    if let Err(e) = write_config(&config_file, &config) {
        eprintln!("window-locator-cosmic: {}: {e}", config_file.display());
        return ExitCode::FAILURE;
    }
    println!(
        "allowed {} ({}{}) in {}",
        caller.exe,
        if any_build { "any build" } else { "this build" },
        if list { ", and the listing" } else { "" },
        config_file.display()
    );
    ExitCode::SUCCESS
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    use std::sync::mpsc;
    use std::thread;

    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {}
        Some("allow") => return allow(&args[1..]),
        Some(other) => {
            eprintln!(
                "window-locator-cosmic: unknown command {other}\n\
                 usage: window-locator-cosmic [allow PATH [--any-build] [--list]]"
            );
            return ExitCode::from(2);
        }
    }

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
