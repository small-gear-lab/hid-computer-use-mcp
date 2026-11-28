//! The MCP server. It only talks to the backend traits in `computer-use-core`, so
//! any capture/input implementation (command, mock, future HID) can be plugged in.

use std::sync::Arc;

use base64::Engine;
use computer_use_core::{CaptureBackend, Error};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{
        CallToolResult, ContentBlock, ErrorData, Implementation, ServerCapabilities, ServerConfig,
    },
    tool, tool_handler, tool_router, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Clone)]
pub struct ComputerUse {
    capture: Arc<dyn CaptureBackend>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScreenshotParams {
    /// Monitor index from `list_monitors`. Defaults to the primary monitor.
    pub monitor: Option<usize>,
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

fn backend_error(e: Error) -> ErrorData {
    match e {
        Error::MonitorNotFound(_) => ErrorData::invalid_params(e.to_string(), None),
        e => internal(e),
    }
}

/// Runs a blocking backend call off the async runtime.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, ErrorData> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(internal)?
        .map_err(backend_error)
}

#[tool_router]
impl ComputerUse {
    pub fn new(capture: Arc<dyn CaptureBackend>) -> Self {
        Self { capture }
    }

    /// List the monitors: index, name, position and size in desktop pixels, scale factor, primary flag.
    #[tool(annotations(read_only_hint = true))]
    async fn list_monitors(&self) -> Result<CallToolResult, ErrorData> {
        let capture = self.capture.clone();
        let monitors = blocking(move || capture.monitors()).await?;
        let json = serde_json::to_string(&monitors).map_err(internal)?;
        Ok(CallToolResult::success(vec![ContentBlock::text(json)]))
    }

    /// Take a screenshot of one monitor. Returns the image and its metadata.
    #[tool(annotations(read_only_hint = true))]
    async fn screenshot(
        &self,
        Parameters(params): Parameters<ScreenshotParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let capture = self.capture.clone();
        let shot = blocking(move || {
            let index = match params.monitor {
                Some(i) => i,
                None => capture
                    .monitors()?
                    .iter()
                    .find(|m| m.primary)
                    .map_or(0, |m| m.index),
            };
            capture.capture(index)
        })
        .await?;
        let meta = serde_json::json!({
            "monitor": shot.monitor.index,
            "source": shot.monitor.rect,
            "image": shot.size,
        });
        let png = base64::engine::general_purpose::STANDARD.encode(&shot.png);
        Ok(CallToolResult::success(vec![
            ContentBlock::image(png, "image/png"),
            ContentBlock::text(meta.to_string()),
        ]))
    }
}

#[tool_handler]
impl ServerHandler for ComputerUse {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "hid-computer-use-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Look at the screen with `screenshot` (use `list_monitors` to pick a monitor).",
            )
    }
}

#[cfg(test)]
mod tests;
