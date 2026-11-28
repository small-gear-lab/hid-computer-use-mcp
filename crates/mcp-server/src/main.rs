use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use computer_use_mcp::config::{default_config_path, Config};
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
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // stdout belongs to the MCP protocol; diagnostics go to stderr.
            eprintln!("hid-computer-use-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> Result<(), String> {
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

    let running = server
        .serve(stdio())
        .await
        .map_err(|e| format!("cannot start the MCP server: {e}"))?;
    running.waiting().await.map_err(|e| e.to_string())?;
    Ok(())
}
