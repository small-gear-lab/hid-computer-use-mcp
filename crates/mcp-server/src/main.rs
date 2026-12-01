use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use computer_use_mcp::config::{default_config_path, Config};
use computer_use_mcp::shared;
use rmcp::{transport::stdio, ServiceExt};

#[derive(Parser)]
#[command(
    version,
    about = "MCP server: screen capture and input through pluggable backends"
)]
struct Args {
    /// Configuration file. Defaults to ~/.config/hid-computer-use-mcp/config.toml.
    #[arg(long, short, env = "HID_COMPUTER_USE_CONFIG")]
    config: Option<PathBuf>,

    /// Profile to use. Defaults to `default_profile` in the file.
    #[arg(long, short, env = "HID_COMPUTER_USE_PROFILE")]
    profile: Option<String>,

    /// Run as the resident server that several clients share: listen on --endpoint instead of speaking MCP on
    /// stdio. The device and the helpers belong to this process; clients start `--connect`.
    #[arg(long, conflicts_with = "connect")]
    serve: bool,

    /// Relay stdio to the resident server at --endpoint (what a client starts instead of the whole server, so
    /// that it can run at the same time as other clients). Needs no configuration.
    #[arg(long)]
    connect: bool,

    /// The Unix socket (a named pipe on Windows) of the resident server. Defaults to
    /// $XDG_RUNTIME_DIR/hid-computer-use-mcp.sock, or \\.\pipe\hid-computer-use-mcp-<user> on Windows.
    #[arg(long, env = "HID_COMPUTER_USE_ENDPOINT")]
    endpoint: Option<String>,
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = Args::parse();
    let relay = args.connect;
    let outcome = run(args).await;
    let code = match &outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // stdout belongs to the MCP protocol; diagnostics go to stderr.
            eprintln!("hid-computer-use-mcp: {e}");
            ExitCode::FAILURE
        }
    };
    if relay {
        // The relay may be left with a read of stdin that never returns (a client that stays but says nothing); the
        // runtime would wait for it for ever.
        std::process::exit(if outcome.is_ok() { 0 } else { 1 });
    }
    code
}

/// The endpoint of the resident server: the one asked for, or the default of this machine.
fn endpoint(args: &Args) -> Result<String, String> {
    args.endpoint
        .clone()
        .or_else(|| shared::default_endpoint(|k| std::env::var(k).ok()))
        .ok_or_else(|| {
            "no endpoint for the resident server: pass --endpoint (XDG_RUNTIME_DIR is not set)"
                .to_string()
        })
}

async fn run(args: Args) -> Result<(), String> {
    if args.connect {
        return shared::relay(&endpoint(&args)?).await;
    }
    // before `args` is taken apart below
    let listen_on = if args.serve {
        Some(endpoint(&args)?)
    } else {
        None
    };
    let path = args
        .config
        .or_else(|| default_config_path(|k| std::env::var(k).ok()))
        .ok_or("no configuration file: pass --config")?;
    let config = Config::load(&path)?;
    let (name, profile) = config
        .profile(args.profile.as_deref())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    eprintln!(
        "hid-computer-use-mcp: profile {name:?} from {}",
        path.display()
    );
    let server = profile
        .build()
        .map_err(|e| format!("profile {name:?}: {e}"))?;

    if let Some(endpoint) = listen_on {
        return shared::serve(&endpoint, server).await;
    }

    let running = server
        .serve(stdio())
        .await
        .map_err(|e| format!("cannot start the MCP server: {e}"))?;
    running.waiting().await.map_err(|e| e.to_string())?;
    Ok(())
}
