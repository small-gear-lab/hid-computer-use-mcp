use std::sync::Arc;

use capture_command::CommandCapture;
use computer_use_mcp::{ComputerUse, NoInput};
use rmcp::{transport::stdio, ServiceExt};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Temporary wiring until the config file exists (#20): capture-only, with the
    // capture command taken from the arguments, e.g. `hid-computer-use-mcp capture.exe --monitor {monitor}`.
    let mut args = std::env::args().skip(1);
    let command: Vec<String> = args.by_ref().collect();
    if command.is_empty() {
        eprintln!(
            "usage: hid-computer-use-mcp <capture command...> (use {{monitor}} for the index)"
        );
        std::process::exit(2);
    }
    let list = {
        let mut l = vec![command[0].clone()];
        l.push("--list".into());
        l
    };
    let capture = CommandCapture::new(command).list_command(list);
    let server = ComputerUse::new(Arc::new(capture), Arc::new(NoInput))
        .serve(stdio())
        .await?;
    server.waiting().await?;
    Ok(())
}
