use std::sync::Arc;

use base64::Engine;
use computer_use_core::mock::{sample_monitors, InputEvent, MockCapture, MockInput};
use computer_use_core::{
    Capabilities, Key, KeyCombo, Modifier, MonitorReach, MouseButton, Point, PointerKind,
};
use rmcp::{
    model::{CallToolRequestParams, CallToolResult},
    service::RunningService,
    RoleClient, ServiceExt,
};
use serde_json::{json, Value};

use super::*;

/// A real MCP client connected to the server over an in-memory pipe.
struct Rig {
    client: RunningService<RoleClient, ()>,
    input: Arc<MockInput>,
    server: ComputerUse,
}

async fn rig_with(input: MockInput, tweak: impl FnOnce(ComputerUse) -> ComputerUse) -> Rig {
    let input = Arc::new(input);
    let server = tweak(ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        input.clone(),
    ));
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let running = server.clone();
    tokio::spawn(async move {
        running
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let client = ().serve(client_io).await.unwrap();
    Rig {
        client,
        input,
        server,
    }
}

async fn rig() -> Rig {
    rig_with(MockInput::reaching_all(), |s| s).await
}

impl Rig {
    async fn call(&self, tool: &'static str, args: Value) -> CallToolResult {
        self.client
            .call_tool(
                CallToolRequestParams::new(tool).with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap()
    }
}

fn content(result: &CallToolResult) -> Value {
    serde_json::to_value(&result.content).unwrap()
}

fn message(result: &CallToolResult) -> String {
    content(result)[0]["text"].as_str().unwrap().to_string()
}

fn is_error(result: &CallToolResult) -> bool {
    result.is_error == Some(true)
}

/// Returns the decoded size of the image block and the parsed metadata block.
fn image_and_meta(result: &CallToolResult) -> ((u32, u32), Value) {
    let json = content(result);
    let png = base64::engine::general_purpose::STANDARD
        .decode(json[0]["data"].as_str().unwrap())
        .unwrap();
    let img = image::load_from_memory(&png).unwrap();
    let meta = serde_json::from_str(json[1]["text"].as_str().unwrap()).unwrap();
    ((img.width(), img.height()), meta)
}

// ---- protocol and capture ----------------------------------------------------

#[tokio::test]
async fn tools_list_over_the_wire() {
    let rig = rig().await;
    let tools = rig.client.list_all_tools().await.unwrap();
    let names: Vec<_> = tools.iter().map(|t| t.name.to_string()).collect();
    for expected in [
        "list_monitors",
        "screenshot",
        "mouse_move",
        "click",
        "drag",
        "scroll",
        "type_text",
        "key",
    ] {
        assert!(
            names.contains(&expected.to_string()),
            "{expected}: {names:?}"
        );
    }
}

#[tokio::test]
async fn server_identifies_itself() {
    let rig = rig().await;
    let info = rig.client.peer_info().expect("initialized");
    assert_eq!(
        info.server_info.as_ref().unwrap().name,
        "hid-computer-use-mcp"
    );
}

#[tokio::test]
async fn a_4k_monitor_is_downscaled_and_described() {
    let rig = rig().await;
    let result = rig.call("screenshot", json!({"monitor": 0})).await;
    let json = content(&result);
    assert_eq!(json[0]["type"], "image");
    assert_eq!(json[0]["mimeType"], "image/png");
    let (size, meta) = image_and_meta(&result);

    assert_eq!(size, (1568, 882));
    assert_eq!(
        meta["source"],
        json!({"x": 1920, "y": -1513, "width": 3840, "height": 2160})
    );
    assert_eq!(meta["image"], json!({"width": 1568, "height": 882}));
    assert_eq!(meta["monitor"], 0);
    let sx = meta["derived"]["scale"]["x"].as_f64().unwrap();
    assert!((sx - 1568.0 / 3840.0).abs() < 1e-9, "{sx}");
}

#[tokio::test]
async fn the_returned_image_always_matches_the_metadata() {
    let rig = rig().await;
    for monitor in 0..2 {
        let result = rig.call("screenshot", json!({"monitor": monitor})).await;
        let (size, meta) = image_and_meta(&result);
        assert_eq!(meta["image"], json!({"width": size.0, "height": size.1}));
    }
}

#[tokio::test]
async fn a_small_enough_monitor_is_returned_as_is() {
    let rig = rig_with(MockInput::reaching_all(), |s| s.with_max_long_edge(4000)).await;
    let (size, meta) = image_and_meta(&rig.call("screenshot", json!({"monitor": 0})).await);
    assert_eq!(size, (3840, 2160));
    assert_eq!(meta["derived"]["scale"]["x"], 1.0);
}

#[tokio::test]
async fn an_unknown_monitor_is_a_tool_error_the_model_can_read() {
    let rig = rig().await;
    let result = rig.call("screenshot", json!({"monitor": 9})).await;
    assert!(is_error(&result));
    assert!(message(&result).contains("index 9"), "{}", message(&result));
}

#[tokio::test]
async fn the_screenshot_defaults_to_the_primary_monitor() {
    let rig = rig().await;
    let (_, meta) = image_and_meta(&rig.call("screenshot", json!({})).await);
    assert_eq!(meta["monitor"], 1);
}

// ---- input -------------------------------------------------------------------

#[tokio::test]
async fn pointer_tools_need_a_screenshot_first() {
    let rig = rig().await;
    for (tool, args) in [
        ("mouse_move", json!({"x": 1, "y": 1})),
        ("click", json!({"x": 1, "y": 1})),
        (
            "drag",
            json!({"from_x": 1, "from_y": 1, "to_x": 2, "to_y": 2}),
        ),
        ("scroll", json!({"x": 1, "y": 1, "dy": 3})),
    ] {
        let result = rig.call(tool, args).await;
        assert!(is_error(&result), "{tool}");
        assert!(message(&result).contains("screenshot"), "{tool}");
    }
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn a_click_is_converted_from_image_to_desktop_coordinates() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 0})).await;
    // image (0, 0) is the top-left of the 4K monitor, whose desktop origin is (1920, -1513)
    let result = rig.call("click", json!({"x": 0, "y": 0})).await;
    assert!(!is_error(&result), "{}", message(&result));
    let events = rig.input.events();
    let InputEvent::Move(p) = events[0].clone() else {
        panic!("{events:?}")
    };
    assert!(
        p.x >= 1920 && p.x < 1925 && p.y >= -1513 && p.y < -1508,
        "{p:?}"
    );
    assert_eq!(events[1], InputEvent::Click(MouseButton::Left, 1));
    assert_eq!(events.len(), 2);
}

#[tokio::test]
async fn clicks_follow_the_most_recent_screenshot() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 0})).await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    rig.call("mouse_move", json!({"x": 784, "y": 441})).await;
    let InputEvent::Move(p) = rig.input.events()[0].clone() else {
        panic!()
    };
    // the middle of the 1920x1080 primary monitor
    assert!((p.x - 960).abs() <= 2 && (p.y - 540).abs() <= 2, "{p:?}");
}

#[tokio::test]
async fn click_options_are_passed_through() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    rig.call(
        "click",
        json!({"x": 10, "y": 10, "button": "right", "count": 2}),
    )
    .await;
    assert_eq!(
        rig.input.events().last().unwrap(),
        &InputEvent::Click(MouseButton::Right, 2)
    );
}

#[tokio::test]
async fn click_without_a_position_clicks_where_the_pointer_is() {
    let rig = rig().await;
    let result = rig.call("click", json!({})).await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(
        rig.input.events(),
        vec![InputEvent::Click(MouseButton::Left, 1)]
    );
}

#[tokio::test]
async fn bad_click_arguments_are_rejected_before_anything_is_sent() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    for args in [
        json!({"x": 5}),
        json!({"y": 5}),
        json!({"x": 1, "y": 1, "count": 0}),
        json!({"x": 1, "y": 1, "count": 4}),
    ] {
        assert!(is_error(&rig.call("click", args.clone()).await), "{args}");
    }
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn an_unreachable_monitor_is_refused_not_misdirected() {
    let primary_only = MockInput::new(Capabilities {
        monitors: MonitorReach::PrimaryOnly,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: false,
        pre_boot: false,
        needs_target_software: false,
    });
    let rig = rig_with(primary_only, |s| s).await;

    rig.call("screenshot", json!({"monitor": 0})).await; // the 4K, non-primary monitor
    let result = rig.call("click", json!({"x": 10, "y": 10})).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("cannot reach monitor 0"),
        "{}",
        message(&result)
    );
    assert!(rig.input.events().is_empty());

    rig.call("screenshot", json!({"monitor": 1})).await; // the primary monitor
    assert!(!is_error(
        &rig.call("click", json!({"x": 10, "y": 10})).await
    ));
}

#[tokio::test]
async fn drag_presses_moves_and_releases() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    let result = rig
        .call(
            "drag",
            json!({"from_x": 100, "from_y": 100, "to_x": 500, "to_y": 300}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let events = rig.input.events();
    assert!(matches!(events[0], InputEvent::Move(_)));
    assert_eq!(events[1], InputEvent::Button(MouseButton::Left, true));
    assert!(matches!(events[2], InputEvent::Move(_)));
    assert_eq!(events[3], InputEvent::Button(MouseButton::Left, false));
    assert_eq!(events.len(), 4);
    assert_ne!(events[0], events[2]);
}

#[tokio::test]
async fn scroll_moves_first_when_given_a_position() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    rig.call("scroll", json!({"x": 50, "y": 60, "dy": 3})).await;
    let events = rig.input.events();
    assert!(matches!(events[0], InputEvent::Move(_)));
    assert_eq!(events[1], InputEvent::Scroll(0, 3));

    assert!(is_error(&rig.call("scroll", json!({})).await));
}

#[tokio::test]
async fn type_text_is_sent_verbatim() {
    let rig = rig().await;
    let result = rig
        .call("type_text", json!({"text": "héllo 日本語\n"}))
        .await;
    assert!(!is_error(&result));
    assert_eq!(
        rig.input.events(),
        vec![InputEvent::Text("héllo 日本語\n".into())]
    );
}

#[tokio::test]
async fn key_combinations_are_parsed() {
    let rig = rig().await;
    let result = rig.call("key", json!({"combo": "Ctrl+Shift+T"})).await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(
        rig.input.events(),
        vec![InputEvent::Key(KeyCombo {
            modifiers: vec![Modifier::Ctrl, Modifier::Shift],
            key: Key::Char('t'),
        })]
    );
    assert_eq!(message(&result), "pressed ctrl+shift+t");
}

#[tokio::test]
async fn an_invalid_key_is_reported_and_nothing_is_sent() {
    let rig = rig().await;
    let result = rig.call("key", json!({"combo": "ctrl+banana"})).await;
    assert!(is_error(&result));
    assert!(message(&result).contains("banana"), "{}", message(&result));
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn capture_only_mode_refuses_input_but_still_captures() {
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    let server = ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        Arc::new(NoInput),
    );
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
    let call = |tool: &'static str, args: Value| {
        let client = &client;
        async move {
            client
                .call_tool(
                    CallToolRequestParams::new(tool)
                        .with_arguments(args.as_object().unwrap().clone()),
                )
                .await
                .unwrap()
        }
    };
    assert!(!is_error(&call("screenshot", json!({"monitor": 1})).await));
    assert!(is_error(&call("key", json!({"combo": "a"})).await));
    let click = call("click", json!({"x": 1, "y": 1})).await;
    assert!(is_error(&click));
}

#[tokio::test]
async fn the_last_screenshot_gives_the_basis_for_click_coordinates() {
    use computer_use_core::image_to_desktop;
    let rig = rig().await;
    assert!(rig.server.last_screenshot().is_none());
    rig.call("screenshot", json!({"monitor": 0})).await;
    let meta = rig.server.last_screenshot().expect("remembered");
    let p = image_to_desktop(&meta, Point { x: 1567, y: 881 });
    // the bottom-right image pixel lands inside the 4K monitor, in negative-y desktop space
    assert!(p.x < 1920 + 3840 && p.x > 1920 + 3800, "{p:?}");
    assert!(p.y < -1513 + 2160 && p.y > -1513 + 2120, "{p:?}");
}
