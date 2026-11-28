use std::sync::Arc;

use computer_use_core::mock::{sample_monitors, MockCapture};
use rmcp::{model::CallToolRequestParams, ServiceExt};

use super::*;

/// Connects a real MCP client to the server over an in-memory pipe.
async fn connect() -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server = ComputerUse::new(Arc::new(MockCapture::new(sample_monitors())));
    tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    ().serve(client_io).await.unwrap()
}

#[tokio::test]
async fn tools_list_over_the_wire() {
    let client = connect().await;
    let tools = client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    assert!(names.contains(&"list_monitors".to_string()), "{names:?}");
    assert!(names.contains(&"screenshot".to_string()), "{names:?}");
}

#[tokio::test]
async fn screenshot_returns_an_image_and_metadata() {
    let client = connect().await;
    let result = client
        .call_tool(
            CallToolRequestParams::new("screenshot").with_arguments(
                serde_json::json!({"monitor": 0})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap();
    let json = serde_json::to_value(&result.content).unwrap();
    assert_eq!(json[0]["type"], "image");
    assert_eq!(json[0]["mimeType"], "image/png");
    assert_eq!(json[1]["type"], "text");
}

#[tokio::test]
async fn unknown_monitor_is_an_invalid_params_error() {
    let client = connect().await;
    let err = client
        .call_tool(
            CallToolRequestParams::new("screenshot").with_arguments(
                serde_json::json!({"monitor": 9})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("monitor"), "{err}");
}

#[tokio::test]
async fn server_identifies_itself() {
    let client = connect().await;
    let info = client.peer_info().expect("initialized");
    assert_eq!(
        info.server_info.as_ref().unwrap().name,
        "hid-computer-use-mcp"
    );
}
