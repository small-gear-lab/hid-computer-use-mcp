//! `a11y-atspi [--app NAME] --max-nodes N`: prints the AT-SPI tree as JSON on stdout. Diagnostics go to stderr.

use std::process::ExitCode;

use a11y_atspi::cli::Args;
use clap::Parser;

#[cfg(target_os = "linux")]
fn main() -> ExitCode {
    let args = Args::parse();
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

#[cfg(not(target_os = "linux"))]
fn main() -> ExitCode {
    let _ = Args::parse();
    eprintln!("a11y-atspi only works on Linux (AT-SPI); on Windows use `input.exe tree`");
    ExitCode::FAILURE
}
