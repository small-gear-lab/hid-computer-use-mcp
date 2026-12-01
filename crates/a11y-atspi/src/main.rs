//! `a11y-atspi [--app NAME] --max-nodes N`: prints the AT-SPI tree as JSON on stdout. Diagnostics go to stderr.

use std::process::ExitCode;

use a11y_atspi::cli::Args;
#[cfg(target_os = "linux")]
use a11y_atspi::cli::Command;
use clap::Parser;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let args = Args::parse();
    if args.command == Some(Command::Allow) {
        return allow();
    }
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("a11y-atspi: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(a11y_atspi::reader::read(
        args.app.as_deref(),
        args.max_nodes as usize,
    )) {
        Ok(tree) => match serde_json::to_string(&tree) {
            Ok(json) => {
                println!("{json}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("a11y-atspi: cannot encode the tree: {e}");
                ExitCode::FAILURE
            }
        },
        Err(e) => {
            eprintln!("a11y-atspi: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `a11y-atspi allow`: shows the extension's dialog and says what the person chose.
#[cfg(target_os = "linux")]
fn allow() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("a11y-atspi: cannot start the runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let answer = runtime.block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|e| format!("cannot reach the session bus: {e}"))?;
        eprintln!("a11y-atspi: answer the dialog in the GNOME Shell (it times out in a minute)");
        a11y_atspi::shell::request_access(&connection, std::time::Duration::from_secs(75)).await
    });
    match answer {
        Ok(state) => {
            println!("{state}");
            if state == "allowed" {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            eprintln!("a11y-atspi: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    let _ = Args::parse();
    eprintln!("a11y-atspi only works on Linux (AT-SPI); on Windows use `input.exe tree`");
    ExitCode::FAILURE
}
