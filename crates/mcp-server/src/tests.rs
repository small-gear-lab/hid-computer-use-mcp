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

fn call_screenshot_args(monitor: usize) -> rmcp::model::CallToolRequestParams {
    CallToolRequestParams::new("screenshot").with_arguments(
        serde_json::json!({ "monitor": monitor })
            .as_object()
            .unwrap()
            .clone(),
    )
}

/// Returns the decoded size of the image block and the parsed metadata block.
fn image_and_meta(result: &rmcp::model::CallToolResult) -> ((u32, u32), serde_json::Value) {
    use base64::Engine;
    let json = serde_json::to_value(&result.content).unwrap();
    let png = base64::engine::general_purpose::STANDARD
        .decode(json[0]["data"].as_str().unwrap())
        .unwrap();
    let img = image::load_from_memory(&png).unwrap();
    let meta = serde_json::from_str(json[1]["text"].as_str().unwrap()).unwrap();
    ((img.width(), img.height()), meta)
}

#[tokio::test]
async fn a_4k_monitor_is_downscaled_and_described() {
    let client = connect().await;
    let result = client.call_tool(call_screenshot_args(0)).await.unwrap();
    let (size, meta) = image_and_meta(&result);

    assert_eq!(size, (1568, 882));
    assert_eq!(
        meta["source"],
        serde_json::json!({"x": 1920, "y": -1513, "width": 3840, "height": 2160})
    );
    assert_eq!(
        meta["image"],
        serde_json::json!({"width": 1568, "height": 882})
    );
    assert_eq!(meta["monitor"], 0);
    let sx = meta["derived"]["scale"]["x"].as_f64().unwrap();
    assert!((sx - 1568.0 / 3840.0).abs() < 1e-9, "{sx}");
}

#[tokio::test]
async fn the_returned_image_always_matches_the_metadata() {
    let client = connect().await;
    for monitor in 0..2 {
        let result = client
            .call_tool(call_screenshot_args(monitor))
            .await
            .unwrap();
        let (size, meta) = image_and_meta(&result);
        assert_eq!(
            meta["image"],
            serde_json::json!({"width": size.0, "height": size.1})
        );
    }
}

#[tokio::test]
async fn a_small_enough_monitor_is_returned_as_is() {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server =
        ComputerUse::new(Arc::new(MockCapture::new(sample_monitors()))).with_max_long_edge(4000);
    tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let client = ().serve(client_io).await.unwrap();
    let (size, meta) = image_and_meta(&client.call_tool(call_screenshot_args(0)).await.unwrap());
    assert_eq!(size, (3840, 2160));
    assert_eq!(meta["derived"]["scale"]["x"], 1.0);
}

#[tokio::test]
async fn the_last_screenshot_gives_the_basis_for_click_coordinates() {
    use computer_use_core::{image_to_desktop, Point};
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server = ComputerUse::new(Arc::new(MockCapture::new(sample_monitors())));
    let handle = server.clone();
    tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let client = ().serve(client_io).await.unwrap();
    assert!(handle.last_screenshot().is_none());

    client.call_tool(call_screenshot_args(0)).await.unwrap();
    let meta = handle.last_screenshot().expect("remembered");
    let p = image_to_desktop(&meta, Point { x: 1567, y: 881 });
    // the bottom-right image pixel lands inside the 4K monitor, in negative-y desktop space
    assert!(p.x < 1920 + 3840 && p.x > 1920 + 3800, "{p:?}");
    assert!(p.y < -1513 + 2160 && p.y > -1513 + 2120, "{p:?}");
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
