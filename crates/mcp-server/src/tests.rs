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
    rig_over(Arc::new(MockCapture::new(sample_monitors())), input, tweak).await
}

async fn rig_over(
    capture: Arc<dyn CaptureBackend>,
    input: MockInput,
    tweak: impl FnOnce(ComputerUse) -> ComputerUse,
) -> Rig {
    let input = Arc::new(input);
    let server = tweak(ComputerUse::new(capture, input.clone()));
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

// ---- zoom and wait -------------------------------------------------------------

/// A monitor whose pixel (x, y) has the colour (x % 256, y % 256, 7): the content of a
/// crop shows exactly where it was cut from.
struct Gradient {
    monitor: computer_use_core::Monitor,
}

impl Gradient {
    fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            monitor: computer_use_core::Monitor {
                index: 0,
                name: "gradient".into(),
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                scale_factor: 1.0,
                primary: true,
            },
        }
    }
}

impl CaptureBackend for Gradient {
    fn monitors(&self) -> computer_use_core::Result<Vec<computer_use_core::Monitor>> {
        Ok(vec![self.monitor.clone()])
    }
    fn capture(&self, _: usize) -> computer_use_core::Result<computer_use_core::Capture> {
        let r = self.monitor.rect;
        let img = image::RgbaImage::from_fn(r.width, r.height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 7, 255])
        });
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        Ok(computer_use_core::Capture {
            monitor: self.monitor.clone(),
            png,
            size: Size {
                width: r.width,
                height: r.height,
            },
        })
    }
}

async fn gradient_rig(monitor: Gradient, max_long_edge: u32) -> Rig {
    let input = Arc::new(MockInput::reaching_all());
    let server =
        ComputerUse::new(Arc::new(monitor), input.clone()).with_max_long_edge(max_long_edge);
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
    Rig {
        client: ().serve(client_io).await.unwrap(),
        input,
        server,
    }
}

fn first_pixel(result: &CallToolResult) -> [u8; 4] {
    let json = content(result);
    let png = base64::engine::general_purpose::STANDARD
        .decode(json[0]["data"].as_str().unwrap())
        .unwrap();
    image::load_from_memory(&png)
        .unwrap()
        .to_rgba8()
        .get_pixel(0, 0)
        .0
}

#[tokio::test]
async fn zoom_crops_the_requested_region_at_full_resolution() {
    // not scaled (the long edge is below the limit), origin at (1000, -500)
    let rig = gradient_rig(Gradient::new(1000, -500, 400, 300), 1568).await;
    rig.call("screenshot", json!({})).await;

    let result = rig
        .call(
            "zoom",
            json!({"x": 100, "y": 50, "width": 80, "height": 40}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let (size, meta) = image_and_meta(&result);

    assert_eq!(size, (80, 40));
    assert_eq!(
        meta["source"],
        json!({"x": 1100, "y": -450, "width": 80, "height": 40})
    );
    assert_eq!(meta["image"], json!({"width": 80, "height": 40}));
    // the crop starts at monitor pixel (100, 50)
    assert_eq!(first_pixel(&result), [100, 50, 7, 255]);
}

#[tokio::test]
async fn zoom_uses_the_original_pixels_not_the_downscaled_ones() {
    // 400x300 shown at 200x150: image (10,10) is monitor pixel (20,20)
    let rig = gradient_rig(Gradient::new(0, 0, 400, 300), 200).await;
    let (size, _) = image_and_meta(&rig.call("screenshot", json!({})).await);
    assert_eq!(size, (200, 150));

    let result = rig
        .call("zoom", json!({"x": 10, "y": 10, "width": 50, "height": 30}))
        .await;
    let (size, meta) = image_and_meta(&result);
    // 50x30 image pixels are 100x60 source pixels, returned at that detail
    assert_eq!(size, (100, 60));
    assert_eq!(
        meta["source"],
        json!({"x": 20, "y": 20, "width": 100, "height": 60})
    );
    assert_eq!(first_pixel(&result), [20, 20, 7, 255]);
}

#[tokio::test]
async fn a_large_zoom_is_downscaled_like_a_screenshot() {
    let rig = gradient_rig(Gradient::new(0, 0, 400, 300), 100).await;
    rig.call("screenshot", json!({})).await;
    let (size, meta) = image_and_meta(
        &rig.call("zoom", json!({"x": 0, "y": 0, "width": 100, "height": 75}))
            .await,
    );
    assert_eq!(size, (100, 75));
    assert_eq!(
        meta["source"],
        json!({"x": 0, "y": 0, "width": 400, "height": 300})
    );
}

#[tokio::test]
async fn clicks_after_a_zoom_use_the_zoomed_coordinates() {
    let rig = gradient_rig(Gradient::new(1000, -500, 400, 300), 1568).await;
    rig.call("screenshot", json!({})).await;
    rig.call(
        "zoom",
        json!({"x": 100, "y": 50, "width": 80, "height": 40}),
    )
    .await;
    assert_eq!(
        rig.server.last_screenshot().unwrap().source,
        Rect {
            x: 1100,
            y: -450,
            width: 80,
            height: 40
        }
    );
    rig.call("mouse_move", json!({"x": 0, "y": 0})).await;
    // the top-left of the zoomed image is desktop (1100, -450)
    assert_eq!(
        rig.input.events(),
        vec![InputEvent::Move(Point { x: 1100, y: -450 })]
    );
}

#[tokio::test]
async fn zoom_needs_a_screenshot_and_a_region_inside_it() {
    let rig = gradient_rig(Gradient::new(0, 0, 400, 300), 1568).await;
    let result = rig
        .call("zoom", json!({"x": 0, "y": 0, "width": 10, "height": 10}))
        .await;
    assert!(is_error(&result) && message(&result).contains("screenshot first"));

    rig.call("screenshot", json!({})).await;
    for region in [
        json!({"x": 500, "y": 0, "width": 10, "height": 10}),
        json!({"x": 0, "y": 0, "width": 0, "height": 10}),
    ] {
        let result = rig.call("zoom", region).await;
        assert!(is_error(&result), "{}", message(&result));
        assert!(message(&result).contains("outside"), "{}", message(&result));
    }
}

#[tokio::test]
async fn wait_waits_and_rejects_silly_durations() {
    let rig = rig().await;
    let start = std::time::Instant::now();
    let result = rig.call("wait", json!({"seconds": 0.2})).await;
    assert!(!is_error(&result));
    assert!(start.elapsed() >= std::time::Duration::from_millis(190));

    for seconds in [-1.0, 31.0, 1e9] {
        assert!(
            is_error(&rig.call("wait", json!({"seconds": seconds})).await),
            "{seconds}"
        );
    }
}

#[tokio::test]
async fn zoom_and_wait_are_listed() {
    let rig = rig().await;
    let names: Vec<_> = rig
        .client
        .list_all_tools()
        .await
        .unwrap()
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(names.contains(&"zoom".to_string()) && names.contains(&"wait".to_string()));
}

// ---- settle_ms and return_screenshot ---------------------------------------------

fn kinds(result: &CallToolResult) -> Vec<String> {
    content(result)
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["type"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn actions_return_only_text_by_default() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    for (tool, args) in [
        ("click", json!({"x": 5, "y": 5})),
        ("mouse_move", json!({"x": 5, "y": 5})),
        ("scroll", json!({"dy": 1})),
        ("type_text", json!({"text": "a"})),
        ("key", json!({"combo": "a"})),
        (
            "drag",
            json!({"from_x": 1, "from_y": 1, "to_x": 9, "to_y": 9}),
        ),
    ] {
        let result = rig.call(tool, args).await;
        assert_eq!(kinds(&result), ["text"], "{tool}");
    }
}

#[tokio::test]
async fn return_screenshot_appends_a_fresh_image_of_the_same_monitor() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 0})).await;
    let result = rig
        .call(
            "click",
            json!({"x": 10, "y": 10, "return_screenshot": true}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(kinds(&result), ["text", "image", "text"]);
    let json = content(&result);
    let meta: Value = serde_json::from_str(json[2]["text"].as_str().unwrap()).unwrap();
    assert_eq!(meta["monitor"], 0, "the monitor the model was looking at");
    // the click happened before the screenshot was taken
    assert_eq!(rig.input.events().len(), 2);
    assert_eq!(rig.server.last_screenshot().unwrap().monitor, 0);
}

#[tokio::test]
async fn return_screenshot_works_for_every_action_even_before_any_screenshot() {
    let rig = rig().await;
    let result = rig
        .call("key", json!({"combo": "enter", "return_screenshot": true}))
        .await;
    assert_eq!(kinds(&result), ["text", "image", "text"]);
    let json = content(&result);
    let meta: Value = serde_json::from_str(json[2]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        meta["monitor"], 1,
        "no earlier screenshot: the primary monitor"
    );

    let result = rig
        .call("type_text", json!({"text": "x", "return_screenshot": true}))
        .await;
    assert_eq!(kinds(&result), ["text", "image", "text"]);
    let result = rig
        .call("scroll", json!({"dy": 2, "return_screenshot": false}))
        .await;
    assert_eq!(kinds(&result), ["text"]);
}

#[tokio::test]
async fn settle_ms_waits_after_the_action() {
    let rig = rig().await;
    let start = std::time::Instant::now();
    let result = rig
        .call("key", json!({"combo": "a", "settle_ms": 250}))
        .await;
    assert!(!is_error(&result));
    assert!(start.elapsed() >= std::time::Duration::from_millis(240));
    assert_eq!(kinds(&result), ["text"], "waiting alone returns no image");
}

#[tokio::test]
async fn an_excessive_settle_time_is_refused_before_the_action() {
    let rig = rig().await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    for (tool, args) in [
        ("click", json!({"x": 1, "y": 1, "settle_ms": 10001})),
        ("key", json!({"combo": "a", "settle_ms": 99999})),
        ("type_text", json!({"text": "a", "settle_ms": 10001})),
        ("mouse_move", json!({"x": 1, "y": 1, "settle_ms": 10001})),
        ("scroll", json!({"dy": 1, "settle_ms": 10001})),
        (
            "drag",
            json!({"from_x": 1, "from_y": 1, "to_x": 2, "to_y": 2, "settle_ms": 10001}),
        ),
    ] {
        let result = rig.call(tool, args).await;
        assert!(is_error(&result), "{tool}");
        assert!(message(&result).contains("settle_ms"), "{tool}");
    }
    assert!(rig.input.events().is_empty(), "nothing was sent");
}

#[tokio::test]
async fn a_failed_action_returns_no_screenshot() {
    let rig = rig().await;
    let result = rig
        .call(
            "key",
            json!({"combo": "ctrl+banana", "return_screenshot": true}),
        )
        .await;
    assert!(is_error(&result));
    assert_eq!(kinds(&result), ["text"]);
}

#[tokio::test]
async fn the_options_are_in_every_action_schema() {
    let rig = rig().await;
    let tools = rig.client.list_all_tools().await.unwrap();
    for name in ["mouse_move", "click", "drag", "scroll", "type_text", "key"] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let schema = serde_json::to_value(&tool.input_schema).unwrap();
        let props = &schema["properties"];
        assert!(props["settle_ms"].is_object(), "{name}: {schema}");
        assert!(props["return_screenshot"].is_object(), "{name}: {schema}");
        // optional: not in `required`
        let required = schema["required"].as_array().cloned().unwrap_or_default();
        assert!(
            !required
                .iter()
                .any(|r| r == "settle_ms" || r == "return_screenshot"),
            "{name}"
        );
    }
}

// ---- safeguards through the server -------------------------------------------------

use crate::safety::{SafeInput, SafetyPolicy, SystemClock};

async fn guarded_rig(policy: SafetyPolicy) -> Rig {
    let mock = Arc::new(MockInput::reaching_all());
    let safe = SafeInput::new(mock.clone(), policy, Arc::new(SystemClock::default())).unwrap();
    let server = ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        Arc::new(safe),
    );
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
    Rig {
        client: ().serve(client_io).await.unwrap(),
        input: mock,
        server,
    }
}

#[tokio::test]
async fn a_blocked_key_comes_back_as_a_readable_error_and_sends_nothing() {
    let rig = guarded_rig(SafetyPolicy {
        blocked_keys: vec!["alt+f4".parse().unwrap()],
        ..SafetyPolicy::default()
    })
    .await;
    let result = rig.call("key", json!({"combo": "Alt+F4"})).await;
    assert!(is_error(&result));
    let text = message(&result);
    assert!(
        text.contains("alt+f4") && text.contains("blocked_keys"),
        "{text}"
    );
    assert!(rig.input.events().is_empty());

    // an ordinary key still works through the same server
    let ok = rig.call("key", json!({"combo": "ctrl+c"})).await;
    assert!(!is_error(&ok), "{}", message(&ok));
    assert_eq!(rig.input.events().len(), 1);
}

#[tokio::test]
async fn the_rate_limit_is_reported_to_the_model() {
    let policy = SafetyPolicy {
        max_per_second: 2,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    let rig = guarded_rig(policy).await;
    assert!(!is_error(&rig.call("key", json!({"combo": "a"})).await));
    assert!(!is_error(&rig.call("key", json!({"combo": "b"})).await));
    let third = rig.call("key", json!({"combo": "c"})).await;
    assert!(is_error(&third));
    assert!(
        message(&third).contains("per second"),
        "{}",
        message(&third)
    );
    assert_eq!(rig.input.events().len(), 2);
}

#[tokio::test]
async fn the_stop_file_stops_every_input_tool_and_leaves_screenshots_alone() {
    let dir = tempfile::tempdir().unwrap();
    let stop = dir.path().join("STOP");
    let policy = SafetyPolicy {
        stop_file: Some(stop.clone()),
        max_per_second: 0,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    let rig = guarded_rig(policy).await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    assert!(!is_error(&rig.call("click", json!({"x": 5, "y": 5})).await));

    std::fs::write(&stop, "").unwrap();
    for (tool, args) in [
        ("click", json!({"x": 5, "y": 5})),
        ("mouse_move", json!({"x": 5, "y": 5})),
        ("key", json!({"combo": "a"})),
        ("type_text", json!({"text": "a"})),
        ("scroll", json!({"dy": 1})),
        (
            "drag",
            json!({"from_x": 1, "from_y": 1, "to_x": 9, "to_y": 9}),
        ),
    ] {
        let result = rig.call(tool, args).await;
        assert!(is_error(&result), "{tool}");
        assert!(
            message(&result).contains("stopped"),
            "{tool}: {}",
            message(&result)
        );
    }
    // looking is still allowed, so the model can see what is on screen
    assert!(!is_error(
        &rig.call("screenshot", json!({"monitor": 1})).await
    ));
    assert!(!is_error(&rig.call("list_monitors", json!({})).await));

    std::fs::remove_file(&stop).unwrap();
    assert!(
        !is_error(&rig.call("key", json!({"combo": "a"})).await),
        "resumes when the file is removed"
    );
}

#[tokio::test]
async fn a_drag_that_hits_the_limit_still_lets_go_of_the_button() {
    // mouse_move + press use the two operations in the second; the move to the end point
    // is refused, but the release must still be sent
    let policy = SafetyPolicy {
        max_per_second: 2,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    let rig = guarded_rig(policy).await;
    rig.call("screenshot", json!({"monitor": 1})).await;
    let result = rig
        .call(
            "drag",
            json!({"from_x": 10, "from_y": 10, "to_x": 200, "to_y": 200}),
        )
        .await;
    assert!(is_error(&result), "the second move is over the limit");
    let events = rig.input.events();
    assert_eq!(
        events.last(),
        Some(&InputEvent::Button(MouseButton::Left, false)),
        "the button is released: {events:?}"
    );
    let pressed = events
        .iter()
        .filter(|e| matches!(e, InputEvent::Button(_, true)))
        .count();
    let released = events
        .iter()
        .filter(|e| matches!(e, InputEvent::Button(_, false)))
        .count();
    assert_eq!(pressed, released, "never left held: {events:?}");
}

// ---- scroll limit ------------------------------------------------------------------

#[tokio::test]
async fn a_scroll_beyond_the_limit_is_refused_not_shortened() {
    let rig = rig().await;
    for args in [
        json!({"dy": 201}),
        json!({"dy": -201}),
        json!({"dx": 201}),
        json!({"dx": -1000, "dy": 1}),
        json!({"dy": 100000}),
        json!({"dy": i32::MAX}),
        json!({"dx": i32::MIN}),
        json!({"dy": i32::MIN}),
    ] {
        let result = rig.call("scroll", args.clone()).await;
        assert!(is_error(&result), "{args}");
        let text = message(&result);
        assert!(
            text.contains("200") && text.contains("again"),
            "{args}: {text}"
        );
    }
    assert!(
        rig.input.events().is_empty(),
        "nothing is sent, so nothing is half done"
    );
}

#[tokio::test]
async fn a_scroll_at_the_limit_goes_through_in_full() {
    let rig = rig().await;
    for args in [
        json!({"dy": 200}),
        json!({"dy": -200}),
        json!({"dx": 200}),
        json!({"dx": -200, "dy": 200}),
    ] {
        let result = rig.call("scroll", args.clone()).await;
        assert!(!is_error(&result), "{args}: {}", message(&result));
    }
    assert_eq!(
        rig.input.events().first(),
        Some(&InputEvent::Scroll(0, 200)),
        "the whole amount reaches the backend"
    );
}

// ---- confirmation through elicitation ------------------------------------------------

use std::sync::atomic::{AtomicUsize, Ordering};

use rmcp::model::{
    ClientCapabilities, ClientConfig, ElicitRequestParams, ElicitResult, ElicitationAction,
    ElicitationCapability, FormElicitationCapability,
};
use rmcp::service::RequestContext;
use rmcp::{ClientHandler, ErrorData};

/// What the person at the other end does when the server asks.
#[derive(Clone, Copy)]
enum Answer {
    Approve,
    AcceptButUntick,
    Decline,
    Cancel,
    Fail,
}

/// An MCP client that supports elicitation and answers as told, remembering what it was asked.
struct Asker {
    answer: Answer,
    asked: Arc<AtomicUsize>,
    messages: Arc<std::sync::Mutex<Vec<String>>>,
}

impl ClientHandler for Asker {
    fn get_info(&self) -> ClientConfig {
        let mut elicitation = ElicitationCapability::new();
        elicitation.form = Some(FormElicitationCapability::default());
        let capabilities = ClientCapabilities::builder().enable_elicitation().build();
        let mut config = ClientConfig::default();
        config.capabilities = capabilities;
        config.capabilities.elicitation = Some(elicitation);
        config
    }

    async fn create_elicitation(
        &self,
        request: ElicitRequestParams,
        _context: RequestContext<RoleClient>,
    ) -> Result<ElicitResult, ErrorData> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if let ElicitRequestParams::FormElicitationParams { message, .. } = &request {
            self.messages.lock().unwrap().push(message.clone());
        }
        match self.answer {
            Answer::Approve => {
                Ok(ElicitResult::new(ElicitationAction::Accept)
                    .with_content(json!({"approve": true})))
            }
            Answer::AcceptButUntick => Ok(ElicitResult::new(ElicitationAction::Accept)
                .with_content(json!({"approve": false}))),
            Answer::Decline => Ok(ElicitResult::new(ElicitationAction::Decline)),
            Answer::Cancel => Ok(ElicitResult::new(ElicitationAction::Cancel)),
            Answer::Fail => Err(ErrorData::internal_error("the person walked away", None)),
        }
    }
}

struct Confirmed {
    client: RunningService<RoleClient, Asker>,
    input: Arc<MockInput>,
    asked: Arc<AtomicUsize>,
    messages: Arc<std::sync::Mutex<Vec<String>>>,
}

fn alt_f4() -> KeyCombo {
    "alt+f4".parse().unwrap()
}

async fn confirm_rig(answer: Answer, confirm: Vec<KeyCombo>, blocked: Vec<KeyCombo>) -> Confirmed {
    use crate::safety::{SafeInput, SafetyPolicy, SystemClock};
    let mock = Arc::new(MockInput::reaching_all());
    let blocked_for_server = blocked.clone();
    let policy = SafetyPolicy {
        blocked_keys: blocked,
        max_per_second: 0,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    let safe = SafeInput::new(mock.clone(), policy, Arc::new(SystemClock::default())).unwrap();
    let server = ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        Arc::new(safe),
    )
    .with_confirm_keys(confirm)
    .with_blocked_keys(blocked_for_server);
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        server
            .serve(server_io)
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let asked = Arc::new(AtomicUsize::new(0));
    let messages = Arc::new(std::sync::Mutex::new(Vec::new()));
    let client = Asker {
        answer,
        asked: asked.clone(),
        messages: messages.clone(),
    }
    .serve(client_io)
    .await
    .unwrap();
    Confirmed {
        client,
        input: mock,
        asked,
        messages,
    }
}

impl Confirmed {
    async fn key(&self, combo: &str) -> CallToolResult {
        self.client
            .call_tool(
                CallToolRequestParams::new("key")
                    .with_arguments(json!({ "combo": combo }).as_object().unwrap().clone()),
            )
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn an_approved_key_is_pressed_once_after_the_person_says_yes() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    let result = rig.key("alt+f4").await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(rig.asked.load(Ordering::SeqCst), 1, "asked exactly once");
    assert_eq!(rig.input.events().len(), 1, "and pressed exactly once");
    let asked = rig.messages.lock().unwrap().clone();
    assert!(
        asked[0].contains("alt+f4"),
        "the person is told which key: {asked:?}"
    );
}

#[tokio::test]
async fn declined_cancelled_unticked_and_failed_answers_all_refuse() {
    for answer in [
        Answer::Decline,
        Answer::Cancel,
        Answer::AcceptButUntick,
        Answer::Fail,
    ] {
        let rig = confirm_rig(answer, vec![alt_f4()], vec![]).await;
        let result = rig.key("alt+f4").await;
        assert!(is_error(&result), "a refused answer must not run the key");
        assert!(
            message(&result).contains("alt+f4"),
            "the model is told which key: {}",
            message(&result)
        );
        assert_eq!(rig.asked.load(Ordering::SeqCst), 1);
        assert!(
            rig.input.events().is_empty(),
            "nothing is pressed without a yes"
        );
    }
}

#[tokio::test]
async fn a_key_that_is_not_on_the_list_is_never_asked_about() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    for combo in ["ctrl+c", "enter", "f4", "alt+tab"] {
        assert!(!is_error(&rig.key(combo).await), "{combo}");
    }
    assert_eq!(rig.asked.load(Ordering::SeqCst), 0, "nobody was bothered");
    assert_eq!(rig.input.events().len(), 4);
}

#[tokio::test]
async fn aliases_and_modifier_order_are_asked_about_too() {
    let rig = confirm_rig(Answer::Decline, vec!["meta+l".parse().unwrap()], vec![]).await;
    for sneaky in ["win+l", "super+l", "CMD+L"] {
        assert!(is_error(&rig.key(sneaky).await), "{sneaky}");
    }
    assert_eq!(
        rig.asked.load(Ordering::SeqCst),
        3,
        "each one went to the person"
    );
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn a_client_that_cannot_be_asked_gets_a_refusal_that_says_how_to_change_it() {
    // the plain `()` client declares no elicitation capability
    let mock = Arc::new(MockInput::reaching_all());
    let server = ComputerUse::new(Arc::new(MockCapture::new(sample_monitors())), mock.clone())
        .with_confirm_keys(vec![alt_f4()]);
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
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
    let result = client
        .call_tool(
            CallToolRequestParams::new("key")
                .with_arguments(json!({"combo": "alt+f4"}).as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    assert!(is_error(&result));
    let text = message(&result);
    assert!(
        text.contains("cannot be asked") && text.contains("confirm_keys"),
        "{text}"
    );
    assert!(mock.events().is_empty(), "no way to ask means no key");
}

#[tokio::test]
async fn blocked_wins_over_confirm_and_nobody_is_asked() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![alt_f4()]).await;
    let result = rig.key("alt+f4").await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("blocked_keys"),
        "{}",
        message(&result)
    );
    assert_eq!(
        rig.asked.load(Ordering::SeqCst),
        0,
        "a hard block is not negotiable"
    );
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn a_bad_request_never_bothers_the_person() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    for args in [
        json!({"combo": "ctrl+banana"}),
        json!({"combo": "alt+f4", "settle_ms": 99999}),
    ] {
        let result = rig
            .client
            .call_tool(
                CallToolRequestParams::new("key").with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        assert!(is_error(&result), "{args}");
    }
    assert_eq!(rig.asked.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_empty_confirm_list_asks_about_nothing() {
    let rig = confirm_rig(Answer::Decline, vec![], vec![]).await;
    assert!(!is_error(&rig.key("alt+f4").await));
    assert_eq!(rig.asked.load(Ordering::SeqCst), 0);
}

// ---- choosing an input backend (`via`) -----------------------------------------------

async fn two_backends() -> (Rig, Arc<MockInput>) {
    let other = Arc::new(MockInput::reaching_all());
    let alt = other.clone();
    let rig = rig_with(MockInput::reaching_all(), move |s| {
        s.with_alternative("hid", alt)
    })
    .await;
    (rig, other)
}

#[tokio::test]
async fn input_goes_to_the_default_unless_via_names_another() {
    let (rig, other) = two_backends().await;
    rig.call("type_text", json!({"text": "a"})).await;
    rig.call("type_text", json!({"text": "b", "via": "hid"}))
        .await;
    rig.call("type_text", json!({"text": "c", "via": "default"}))
        .await;
    let texts = |events: Vec<InputEvent>| -> Vec<String> {
        events
            .into_iter()
            .filter_map(|e| match e {
                InputEvent::Text(t) => Some(t),
                _ => None,
            })
            .collect()
    };
    assert_eq!(texts(rig.input.events()), ["a", "c"]);
    assert_eq!(texts(other.events()), ["b"]);
}

#[tokio::test]
async fn an_unknown_backend_is_an_error_that_lists_the_choices_and_sends_nothing() {
    let (rig, other) = two_backends().await;
    for tool in ["type_text", "key", "scroll", "click"] {
        let args = match tool {
            "type_text" => json!({"text": "x", "via": "nope"}),
            "key" => json!({"combo": "enter", "via": "nope"}),
            "scroll" => json!({"dy": 1, "via": "nope"}),
            _ => json!({"via": "nope"}),
        };
        let result = rig.call(tool, args).await;
        assert!(is_error(&result), "{tool}");
        let text = message(&result);
        assert!(
            text.contains("default") && text.contains("hid"),
            "{tool}: {text}"
        );
    }
    assert!(rig.input.events().is_empty() && other.events().is_empty());
}

#[tokio::test]
async fn the_alternative_is_asked_whether_it_reaches_the_monitor() {
    // The default reaches everything, the alternative only the primary monitor (index 1 in the
    // sample): a click on monitor 0 through it is refused, not sent somewhere else.
    let other = Arc::new(MockInput::new(Capabilities {
        monitors: MonitorReach::PrimaryOnly,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: true,
        pre_boot: true,
        needs_target_software: false,
    }));
    let alt = other.clone();
    let rig = rig_with(MockInput::reaching_all(), move |s| {
        s.with_alternative("hid", alt)
    })
    .await;
    rig.call("screenshot", json!({"monitor": 0})).await;
    let result = rig
        .call("click", json!({"x": 5, "y": 5, "via": "hid"}))
        .await;
    assert!(is_error(&result), "{}", message(&result));
    assert!(other.events().is_empty());
    let ok = rig.call("click", json!({"x": 5, "y": 5})).await;
    assert!(!is_error(&ok));
}

#[tokio::test]
async fn the_instructions_name_the_alternatives_only_when_there_are_some() {
    let (rig, _) = two_backends().await;
    let with = rig.server.instructions();
    assert!(with.contains("`via`") && with.contains("hid"), "{with}");
    let plain = ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        Arc::new(MockInput::reaching_all()),
    );
    assert!(!plain.instructions().contains("via"));
}

// ---- ime_state -------------------------------------------------------------------

struct FakeIme(Result<crate::ime::ImeState, &'static str>);

impl crate::ime::ImeSource for FakeIme {
    fn state(&self) -> computer_use_core::Result<crate::ime::ImeState> {
        self.0
            .map_err(|e| computer_use_core::Error::Backend(e.into()))
    }
}

async fn rig_with_ime(state: Result<crate::ime::ImeState, &'static str>) -> Rig {
    rig_with(MockInput::reaching_all(), |s| {
        s.with_ime_source(Arc::new(FakeIme(state)))
    })
    .await
}

#[tokio::test]
async fn ime_state_says_on_off_or_unknown() {
    use crate::ime::ImeState;
    for (state, expected) in [
        (
            ImeState {
                open: Some(true),
                conversion: Some(25),
            },
            json!({"ime": "on", "conversion": 25}),
        ),
        (
            ImeState {
                open: Some(false),
                conversion: None,
            },
            json!({"ime": "off"}),
        ),
        (
            ImeState::default(),
            json!({"ime": "unknown", "hint": crate::ime::UNKNOWN_HINT}),
        ),
    ] {
        let rig = rig_with_ime(Ok(state)).await;
        let result = rig.call("ime_state", json!({})).await;
        assert!(!is_error(&result), "{result:?}");
        let answer: Value = serde_json::from_str(&message(&result)).unwrap();
        assert_eq!(answer, expected);
    }
}

#[tokio::test]
async fn ime_state_failures_and_a_missing_source_are_errors_the_model_can_read() {
    let failing = rig_with_ime(Err("the IME command failed: boom")).await;
    let result = failing.call("ime_state", json!({})).await;
    assert!(is_error(&result));
    assert!(message(&result).contains("boom"), "{}", message(&result));

    let without = rig().await;
    let result = without.call("ime_state", json!({})).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("ime_command"),
        "{}",
        message(&result)
    );
}

#[tokio::test]
async fn ime_state_is_listed_and_read_only() {
    let rig = rig().await;
    let tools = rig.client.list_all_tools().await.unwrap();
    let tool = tools
        .iter()
        .find(|t| t.name == "ime_state")
        .expect("listed");
    assert_eq!(
        tool.annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true)
    );
}

#[tokio::test]
async fn the_instructions_mention_the_ime_only_when_it_can_be_read() {
    let without = rig().await.server.instructions_for_tests();
    assert!(!without.contains("ime_state"), "{without}");
    let with = rig_with_ime(Ok(crate::ime::ImeState::default()))
        .await
        .server
        .instructions_for_tests();
    assert!(with.contains("ime_state"), "{with}");
}

// ---- ui_tree and click by element_index ---------------------------------------------

use computer_use_core::mock::MockAccessibility;
use computer_use_core::{UiNode, UiTree};

async fn rig_with_tree(input: MockInput) -> (Rig, Arc<MockAccessibility>) {
    let a11y = Arc::new(MockAccessibility::default());
    let for_server = a11y.clone();
    let rig = rig_with(input, move |s| s.with_accessibility(for_server)).await;
    (rig, a11y)
}

fn tree_json(result: &CallToolResult) -> Value {
    serde_json::from_str(&message(result)).unwrap()
}

#[tokio::test]
async fn ui_tree_returns_a_snapshot_and_filters_without_renumbering() {
    let (rig, a11y) = rig_with_tree(MockInput::reaching_all()).await;
    let all = tree_json(&rig.call("ui_tree", json!({})).await);
    assert_eq!(all["total"], 5);
    assert_eq!(all["nodes"].as_array().unwrap().len(), 5);
    let first = all["snapshot_id"].as_u64().unwrap();

    let buttons = tree_json(&rig.call("ui_tree", json!({"role": "BUTTON"})).await);
    let indices: Vec<_> = buttons["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["index"].as_u64().unwrap())
        .collect();
    assert_eq!(indices, [2, 3], "indices are those of the whole tree");
    assert!(buttons["snapshot_id"].as_u64().unwrap() > first);

    let by_value = tree_json(&rig.call("ui_tree", json!({"query": "HELLO"})).await);
    assert_eq!(by_value["nodes"][0]["name"], "Name");

    rig.call("ui_tree", json!({"app": "Settings", "max_nodes": 2}))
        .await;
    let last = a11y.requests().pop().unwrap();
    assert_eq!(last.app.as_deref(), Some("Settings"));
    assert_eq!(last.max_nodes, 2);
}

#[tokio::test]
async fn ui_tree_without_a_backend_or_with_a_bad_limit_is_an_error_the_model_can_read() {
    let result = rig().await.call("ui_tree", json!({})).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("accessibility_command"),
        "{}",
        message(&result)
    );

    let (rig, _) = rig_with_tree(MockInput::reaching_all()).await;
    for bad in [0, 2001] {
        let result = rig.call("ui_tree", json!({"max_nodes": bad})).await;
        assert!(is_error(&result), "{bad}");
    }
}

#[tokio::test]
async fn click_on_an_element_moves_to_its_centre_and_clicks() {
    let (rig, _) = rig_with_tree(MockInput::reaching_all()).await;
    let id = tree_json(&rig.call("ui_tree", json!({})).await)["snapshot_id"]
        .as_u64()
        .unwrap();
    let result = rig
        .call(
            "click",
            json!({"element_index": 2, "snapshot_id": id, "count": 2}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(
        rig.input.events(),
        vec![
            InputEvent::Move(Point { x: 850, y: 620 }),
            InputEvent::Click(MouseButton::Left, 2)
        ]
    );
}

#[tokio::test]
async fn click_refuses_what_it_cannot_aim_at_and_sends_nothing() {
    let (rig, a11y) = rig_with_tree(MockInput::reaching_all()).await;
    // before any ui_tree
    let result = rig.call("click", json!({"element_index": 2})).await;
    assert!(is_error(&result) && message(&result).contains("ui_tree"));

    let id = tree_json(&rig.call("ui_tree", json!({})).await)["snapshot_id"]
        .as_u64()
        .unwrap();
    for args in [
        json!({"element_index": 3}),                        // disabled
        json!({"element_index": 1}),                        // no position
        json!({"element_index": 99}),                       // no such element
        json!({"element_index": 2, "x": 1, "y": 1}),        // both ways to aim
        json!({"snapshot_id": id}),                         // id without an index
        json!({"element_index": 2, "snapshot_id": id + 1}), // an id that never existed
    ] {
        let result = rig.call("click", args.clone()).await;
        assert!(is_error(&result), "{args}");
    }

    // a newer snapshot makes the old id stale
    rig.call("ui_tree", json!({})).await;
    let result = rig
        .call("click", json!({"element_index": 2, "snapshot_id": id}))
        .await;
    assert!(
        is_error(&result) && message(&result).contains("replaced"),
        "{}",
        message(&result)
    );
    let _ = a11y;
    assert!(rig.input.events().is_empty(), "{:?}", rig.input.events());
}

#[tokio::test]
async fn click_on_an_element_respects_what_the_input_backend_reaches() {
    let primary_only = MockInput::new(Capabilities {
        monitors: MonitorReach::PrimaryOnly,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: false,
        pre_boot: false,
        needs_target_software: false,
    });
    let (rig, a11y) = rig_with_tree(primary_only).await;
    let node = |x, y| UiNode {
        index: 0,
        parent: None,
        depth: 0,
        role: "push button".into(),
        name: Some("far".into()),
        description: None,
        value: None,
        states: vec![],
        actions: vec![],
        bounds: Some(computer_use_core::Rect {
            x,
            y,
            width: 10,
            height: 10,
        }),
    };
    // on the 4K monitor, which this backend cannot reach
    a11y.set_tree(UiTree {
        nodes: vec![node(2000, -1000)],
        truncated: false,
    });
    rig.call("ui_tree", json!({})).await;
    let result = rig.call("click", json!({"element_index": 0})).await;
    assert!(is_error(&result), "{}", message(&result));
    // outside every monitor
    a11y.set_tree(UiTree {
        nodes: vec![node(-500, -500)],
        truncated: false,
    });
    rig.call("ui_tree", json!({})).await;
    let result = rig.call("click", json!({"element_index": 0})).await;
    assert!(is_error(&result) && message(&result).contains("outside every monitor"));
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn click_refuses_an_element_that_another_window_is_on_top_of() {
    let (rig, a11y) = rig_with_tree(MockInput::reaching_all()).await;
    // `covered` is what the Windows helper says when the window at the element's centre is not the
    // element's own (measured: the text area of a Notepad window under a terminal)
    let node = |index: u32, states: &[&str]| UiNode {
        index,
        parent: None,
        depth: 0,
        role: "push button".into(),
        name: Some(format!("button {index}")),
        description: None,
        value: None,
        states: states.iter().map(ToString::to_string).collect(),
        actions: vec![],
        bounds: Some(computer_use_core::Rect {
            x: 800 + 100 * index as i32,
            y: 600,
            width: 50,
            height: 30,
        }),
    };
    a11y.set_tree(UiTree {
        nodes: vec![node(0, &["covered"]), node(1, &[])],
        truncated: false,
    });
    rig.call("ui_tree", json!({})).await;
    let result = rig.call("click", json!({"element_index": 0})).await;
    assert!(is_error(&result), "{}", message(&result));
    let text = message(&result);
    assert!(
        text.contains("covered") && text.contains("another window"),
        "{text}"
    );
    assert!(
        rig.input.events().is_empty(),
        "nothing is sent to a covered element"
    );
    // the element next to it is not covered and is clicked at its centre
    let result = rig.call("click", json!({"element_index": 1})).await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(
        rig.input.events(),
        vec![
            InputEvent::Move(Point { x: 925, y: 615 }),
            InputEvent::Click(MouseButton::Left, 1)
        ]
    );
}

#[tokio::test]
async fn the_instructions_mention_ui_tree_only_when_it_can_be_read() {
    let without = rig().await.server.instructions_for_tests();
    assert!(!without.contains("ui_tree"), "{without}");
    let (rig, _) = rig_with_tree(MockInput::reaching_all()).await;
    assert!(rig.server.instructions_for_tests().contains("ui_tree"));
}

// ---- include_tree after an action ---------------------------------------------------

#[test]
fn the_tree_is_read_after_a_short_wait_unless_the_caller_says_otherwise() {
    let after = |settle_ms: Option<u32>, include_tree: Option<bool>| After {
        settle_ms,
        include_tree,
        ..After::default()
    };
    // nothing asked: no wait, as before
    assert_eq!(after(None, None).settle(), 0);
    assert_eq!(after(Some(250), None).settle(), 250);
    // the tree is read a moment after the action, because an application has not updated it the instant after
    assert_eq!(after(None, Some(true)).settle(), DEFAULT_TREE_SETTLE_MS);
    assert_eq!(after(None, Some(false)).settle(), 0);
    // what the caller says wins, 0 included
    assert_eq!(after(Some(0), Some(true)).settle(), 0);
    assert_eq!(after(Some(600), Some(true)).settle(), 600);
}

/// The text blocks of a result, parsed as JSON where they are JSON.
fn json_blocks(result: &CallToolResult) -> Vec<Value> {
    content(result)
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["text"].as_str())
        .filter_map(|t| serde_json::from_str(t).ok())
        .collect()
}

#[tokio::test]
async fn include_tree_returns_the_tree_after_the_action_and_makes_it_the_latest_snapshot() {
    let (rig, a11y) = rig_with_tree(MockInput::reaching_all()).await;
    let first = tree_json(&rig.call("ui_tree", json!({})).await)["snapshot_id"]
        .as_u64()
        .unwrap();
    let result = rig
        .call(
            "click",
            json!({"element_index": 2, "snapshot_id": first, "include_tree": true, "tree_max_nodes": 3}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let tree = json_blocks(&result)
        .into_iter()
        .find_map(|b| b.get("ui_tree").cloned())
        .expect("a ui_tree block");
    let second = tree["snapshot_id"].as_u64().unwrap();
    assert!(second > first);
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(a11y.requests().last().unwrap().max_nodes, 3);
    assert_eq!(a11y.requests().last().unwrap().app, None);

    // the old snapshot is stale now; the new one works
    let stale = rig
        .call("click", json!({"element_index": 2, "snapshot_id": first}))
        .await;
    assert!(is_error(&stale));
    let fresh = rig
        .call("click", json!({"element_index": 2, "snapshot_id": second}))
        .await;
    assert!(!is_error(&fresh), "{}", message(&fresh));
}

#[tokio::test]
async fn include_tree_works_after_every_kind_of_action() {
    let (rig, _) = rig_with_tree(MockInput::reaching_all()).await;
    for (tool, args) in [
        ("mouse_move", json!({"x": 10, "y": 10})),
        ("scroll", json!({"dy": 1})),
        ("type_text", json!({"text": "a"})),
        ("key", json!({"combo": "enter"})),
    ] {
        rig.call("screenshot", json!({})).await;
        let mut args = args;
        args["include_tree"] = json!(true);
        let result = rig.call(tool, args).await;
        assert!(!is_error(&result), "{tool}: {}", message(&result));
        assert!(
            json_blocks(&result)
                .iter()
                .any(|b| b.get("ui_tree").is_some()),
            "{tool}"
        );
    }
}

#[tokio::test]
async fn include_tree_without_a_reader_is_refused_before_anything_is_sent() {
    let rig = rig().await;
    let result = rig
        .call("click", json!({"x": 1, "y": 1, "include_tree": true}))
        .await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("accessibility_command"),
        "{}",
        message(&result)
    );
    assert!(rig.input.events().is_empty());
    // and not asking for it is as before
    rig.call("screenshot", json!({})).await;
    let result = rig.call("click", json!({"x": 1, "y": 1})).await;
    assert!(!is_error(&result));
}

#[tokio::test]
async fn a_bad_tree_max_nodes_is_refused_before_anything_is_sent() {
    let (rig, _) = rig_with_tree(MockInput::reaching_all()).await;
    rig.call("screenshot", json!({})).await;
    for bad in [0, 2001] {
        let result = rig
            .call(
                "click",
                json!({"x": 1, "y": 1, "include_tree": true, "tree_max_nodes": bad}),
            )
            .await;
        assert!(is_error(&result), "{bad}");
    }
    assert!(rig.input.events().is_empty());
}

struct FailingTree;

impl computer_use_core::AccessibilityBackend for FailingTree {
    fn snapshot(&self, _: &computer_use_core::UiRequest) -> computer_use_core::Result<UiTree> {
        Err(computer_use_core::Error::Backend(
            "the accessibility command failed: boom".into(),
        ))
    }
}

#[tokio::test]
async fn a_tree_that_cannot_be_read_after_the_action_is_reported_and_the_action_stands() {
    let rig = rig_with(MockInput::reaching_all(), |s| {
        s.with_accessibility(Arc::new(FailingTree))
    })
    .await;
    rig.call("screenshot", json!({})).await;
    let result = rig
        .call("click", json!({"x": 1, "y": 1, "include_tree": true}))
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let error = json_blocks(&result)
        .into_iter()
        .find_map(|b| b.get("ui_tree_error").cloned())
        .expect("the error in place of the tree");
    assert!(error.as_str().unwrap().contains("boom"), "{error}");
    assert!(!rig.input.events().is_empty(), "the click was sent");
}

// ---- list_windows -----------------------------------------------------------------------

use crate::window_list::{WindowInfo, WindowLister};

struct FakeWindows(Result<Vec<WindowInfo>, &'static str>);

impl WindowLister for FakeWindows {
    fn list(&self) -> computer_use_core::Result<Vec<WindowInfo>> {
        self.0
            .clone()
            .map_err(|e| computer_use_core::Error::Backend(e.into()))
    }
}

fn window(id: u64, title: &str, path: &str, focused: bool) -> WindowInfo {
    WindowInfo {
        id,
        pid: id as u32,
        title: title.into(),
        path: Some(path.into()),
        class: None,
        bounds: None,
        focused,
        minimized: false,
        elevated: None,
    }
}

async fn rig_with_windows(windows: Result<Vec<WindowInfo>, &'static str>) -> Rig {
    rig_with(MockInput::reaching_all(), |s| {
        s.with_window_lister(Arc::new(FakeWindows(windows)))
    })
    .await
}

fn three_windows() -> Vec<WindowInfo> {
    vec![
        window(1, "Untitled - Notepad", r"C:\Windows\notepad.exe", true),
        window(2, "Inbox - Mail", r"C:\Apps\mail.exe", false),
        window(3, "Notes", r"C:\Apps\notes.exe", false),
    ]
}

#[tokio::test]
async fn list_windows_lists_filters_and_says_the_total() {
    let rig = rig_with_windows(Ok(three_windows())).await;
    let all: Value =
        serde_json::from_str(&message(&rig.call("list_windows", json!({})).await)).unwrap();
    assert_eq!(all["total"], 3);
    assert_eq!(all["windows"].as_array().unwrap().len(), 3);
    assert_eq!(all["windows"][0]["title"], "Untitled - Notepad");

    let by_query: Value = serde_json::from_str(&message(
        &rig.call("list_windows", json!({"query": "NOTE"})).await,
    ))
    .unwrap();
    let titles: Vec<_> = by_query["windows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["title"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(titles, ["Untitled - Notepad", "Notes"]);
    assert_eq!(by_query["total"], 3, "the total is before filtering");

    let focused: Value = serde_json::from_str(&message(
        &rig.call("list_windows", json!({"focused_only": true}))
            .await,
    ))
    .unwrap();
    assert_eq!(focused["windows"].as_array().unwrap().len(), 1);
    assert_eq!(focused["windows"][0]["id"], 1);
}

#[tokio::test]
async fn list_windows_failures_and_a_missing_source_are_errors_the_model_can_read() {
    let failing = rig_with_windows(Err("the window list command failed: boom")).await;
    let result = failing.call("list_windows", json!({})).await;
    assert!(is_error(&result) && message(&result).contains("boom"));

    let without = rig().await.call("list_windows", json!({})).await;
    assert!(is_error(&without));
    assert!(
        message(&without).contains("window_list_command"),
        "{}",
        message(&without)
    );
}

#[tokio::test]
async fn list_windows_is_read_only_and_mentioned_only_when_it_can_be_read() {
    let rig = rig_with_windows(Ok(vec![])).await;
    let tools = rig.client.list_all_tools().await.unwrap();
    let tool = tools
        .iter()
        .find(|t| t.name == "list_windows")
        .expect("listed");
    assert_eq!(
        tool.annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true)
    );
    assert!(rig.server.instructions_for_tests().contains("list_windows"));
    assert!(!self::rig()
        .await
        .server
        .instructions_for_tests()
        .contains("list_windows"));
}

// ---- doctor ---------------------------------------------------------------------------

fn report_of(result: &CallToolResult) -> Value {
    serde_json::from_str(&message(result)).unwrap()
}

fn check<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no check {name}: {report}"))
}

#[tokio::test]
async fn a_click_says_why_the_input_backend_cannot_be_used_not_that_a_monitor_is_out_of_reach() {
    let why = "the session was not approved: Portal request was cancelled";
    let rig = rig_with(MockInput::reaching_all().unavailable(why), |s| s).await;
    rig.call("screenshot", json!({"monitor": 0})).await;
    let result = rig.call("click", json!({"x": 5, "y": 5})).await;
    assert!(is_error(&result));
    let text = message(&result);
    assert!(text.contains("was not approved"), "{text}");
    assert!(!text.contains("cannot reach monitor"), "{text}");
    assert!(rig.input.events().is_empty(), "nothing is sent");
}

#[tokio::test]
async fn doctor_fails_the_input_check_with_the_reason_an_input_backend_cannot_be_used() {
    let why = "the session was not approved: Portal request was cancelled";
    let rig = rig_with(MockInput::reaching_all().unavailable(why), |s| s).await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    assert_eq!(report["ok"], false, "{report}");
    let input = check(&report, "input");
    assert_eq!(input["status"], "fail", "{input}");
    assert!(input["detail"]
        .as_str()
        .unwrap()
        .contains("was not approved"));
}

/// A capture backend that lists its monitors and refuses to grab one, as the Screenshot portal does when its
/// permission was declined.
struct RefusingCapture;

impl CaptureBackend for RefusingCapture {
    fn monitors(&self) -> computer_use_core::Result<Vec<computer_use_core::Monitor>> {
        Ok(sample_monitors())
    }
    fn capture(&self, _: usize) -> computer_use_core::Result<computer_use_core::Capture> {
        Err(computer_use_core::Error::Backend(
            "the Screenshot portal refused (was the permission dialog declined?)".into(),
        ))
    }
}

#[tokio::test]
async fn doctor_fails_the_capture_check_when_the_monitors_list_but_a_grab_is_refused() {
    let rig = rig_over(Arc::new(RefusingCapture), MockInput::reaching_all(), |s| s).await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    assert_eq!(report["ok"], false, "{report}");
    let capture = check(&report, "capture");
    assert_eq!(capture["status"], "fail", "{capture}");
    let detail = capture["detail"].as_str().unwrap();
    assert!(detail.contains("2 monitor"), "{detail}");
    assert!(detail.contains("grabbing monitor"), "{detail}");
    assert!(detail.contains("refused"), "{detail}");
}

#[tokio::test]
async fn doctor_says_it_grabbed_a_monitor_and_dropped_the_picture() {
    let rig = rig().await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    let detail = check(&report, "capture")["detail"].as_str().unwrap();
    assert!(detail.contains("grabbed"), "{detail}");
    assert!(detail.contains("dropped"), "{detail}");
}

#[tokio::test]
async fn doctor_on_a_bare_setup_is_ok_and_says_what_is_not_set_up() {
    let rig = rig().await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    assert_eq!(report["ok"], true, "{report}");
    assert_eq!(check(&report, "capture")["status"], "ok");
    assert!(check(&report, "capture")["detail"]
        .as_str()
        .unwrap()
        .contains("2 monitor"));
    assert_eq!(check(&report, "input.reach")["status"], "ok");
    for name in ["ime", "windows", "accessibility"] {
        assert_eq!(check(&report, name)["status"], "off", "{name}");
    }
    assert!(rig.input.events().is_empty(), "a check sends no input");
}

#[tokio::test]
async fn doctor_with_everything_set_up_reads_each_part_once() {
    let a11y = Arc::new(MockAccessibility::default());
    let for_server = a11y.clone();
    let rig = rig_with(MockInput::reaching_all(), move |s| {
        s.with_ime_source(Arc::new(FakeIme(Ok(crate::ime::ImeState {
            open: Some(true),
            conversion: Some(9),
        }))))
        .with_window_lister(Arc::new(FakeWindows(Ok(three_windows()))))
        .with_accessibility(for_server)
    })
    .await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    assert_eq!(report["ok"], true, "{report}");
    assert!(check(&report, "ime")["detail"]
        .as_str()
        .unwrap()
        .contains("on"));
    assert!(check(&report, "windows")["detail"]
        .as_str()
        .unwrap()
        .contains("3 windows"));
    assert_eq!(check(&report, "accessibility")["status"], "ok");
    // the tree is read as small as it can be: one node
    assert_eq!(a11y.requests().len(), 1);
    assert_eq!(a11y.requests()[0].max_nodes, 1);
    // and reading it for the check does not replace the model's snapshot
    let result = rig.call("click", json!({"element_index": 2})).await;
    assert!(
        is_error(&result) && message(&result).contains("ui_tree"),
        "{}",
        message(&result)
    );
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn doctor_reports_each_failing_part_with_its_message_and_is_not_ok() {
    let rig = rig_with(MockInput::reaching_all(), |s| {
        s.with_ime_source(Arc::new(FakeIme(Err("the IME command failed: ime boom"))))
            .with_window_lister(Arc::new(FakeWindows(Err(
                "the window list command failed: win boom",
            ))))
            .with_accessibility(Arc::new(FailingTree))
    })
    .await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    assert_eq!(report["ok"], false);
    for (name, boom) in [
        ("ime", "ime boom"),
        ("windows", "win boom"),
        ("accessibility", "boom"),
    ] {
        let c = check(&report, name);
        assert_eq!(c["status"], "fail", "{name}");
        assert!(c["detail"].as_str().unwrap().contains(boom), "{c}");
    }
    assert!(report["summary"].as_str().unwrap().starts_with("3 failed"));
}

#[tokio::test]
async fn an_empty_tree_and_an_unknown_ime_are_told_apart_from_a_failure() {
    let rig = rig_with(MockInput::reaching_all(), |s| {
        s.with_ime_source(Arc::new(FakeIme(Ok(crate::ime::ImeState::default()))))
            .with_accessibility(Arc::new(MockAccessibility::new(UiTree::default())))
    })
    .await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    // an IME that cannot be read is a warning: the tool works, the window may not have one
    assert_eq!(check(&report, "ime")["status"], "warn");
    // a helper that answers with nothing is not working
    assert_eq!(check(&report, "accessibility")["status"], "fail");
    assert_eq!(report["ok"], false);
}

#[tokio::test]
async fn doctor_warns_about_monitors_the_input_cannot_reach_and_stays_ok() {
    let primary_only = MockInput::new(Capabilities {
        monitors: MonitorReach::PrimaryOnly,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: true,
        pre_boot: true,
        needs_target_software: false,
    });
    let rig = rig_with(primary_only, |s| s).await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    let reach = check(&report, "input.reach");
    assert_eq!(reach["status"], "warn");
    assert!(
        reach["detail"].as_str().unwrap().contains("monitor(s) 0"),
        "{reach}"
    );
    assert_eq!(report["ok"], true, "a warning is not a failure");
}

#[tokio::test]
async fn doctor_checks_every_input_alternative_under_its_own_name() {
    let rig = rig_with(MockInput::reaching_all(), |s| {
        s.with_alternative("hid", Arc::new(crate::NoInput))
    })
    .await;
    let report = report_of(&rig.call("doctor", json!({})).await);
    // the look-only backend reaches nothing and says so itself, instead of a reach warning
    assert_eq!(check(&report, "input.hid.input")["status"], "ok");
    assert!(check(&report, "input.hid.input")["detail"]
        .as_str()
        .unwrap()
        .contains("look-only"));
    assert!(report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["name"] != "input.hid.reach"));
}

#[tokio::test]
async fn doctor_with_a_look_only_input_says_so() {
    let server = ComputerUse::new(
        Arc::new(MockCapture::new(sample_monitors())),
        Arc::new(crate::NoInput),
    );
    let checks = server.run_checks();
    let report = doctor::report(&checks);
    assert_eq!(report["ok"], true);
    assert_eq!(check(&report, "input")["status"], "ok");
}

#[tokio::test]
async fn doctor_is_read_only_and_listed() {
    let rig = rig().await;
    let tools = rig.client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "doctor").expect("listed");
    assert_eq!(
        tool.annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true)
    );
}

// ---- run_batch ---------------------------------------------------------------------------

fn summary(result: &CallToolResult) -> Value {
    serde_json::from_str(&message(result)).unwrap()
}

fn step_status(summary: &Value) -> Vec<String> {
    summary["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["status"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_batch_runs_its_steps_in_order_and_reports_each() {
    let rig = rig().await;
    let result = rig
        .call(
            "run_batch",
            json!({
                "intent": "type a greeting into the focused field",
                "steps": [
                    {"tool": "screenshot"},
                    {"tool": "click", "x": 784, "y": 441, "settle_ms": 1},
                    {"tool": "type_text", "text": "hi"},
                    {"tool": "key", "combo": "enter"},
                    {"tool": "list_windows"},
                ],
                "on_error": "stop",
            }),
        )
        .await;
    // list_windows has no source in this rig: that step fails, the others did what they were asked
    let s = summary(&result);
    assert_eq!(
        step_status(&s),
        ["done", "done", "done", "done", "failed"],
        "{s}"
    );
    assert!(is_error(&result), "a failed step makes the result an error");
    assert_eq!(s["ok"], false);
    assert_eq!(
        rig.input.events(),
        vec![
            InputEvent::Move(Point { x: 960, y: 540 }),
            InputEvent::Click(MouseButton::Left, 1),
            InputEvent::Text("hi".into()),
            InputEvent::Key("enter".parse().unwrap()),
        ]
    );
    // the screenshot's image comes after the summary, under a line that says whose it is
    let blocks = content(&result);
    assert!(blocks[1]["text"]
        .as_str()
        .unwrap()
        .starts_with("step 1 (screenshot)"));
    assert_eq!(blocks[2]["type"], "image");
}

#[tokio::test]
async fn a_batch_of_steps_that_all_work_is_a_success() {
    let rig = rig().await;
    let result = rig
        .call(
            "run_batch",
            json!({"intent": "look and move", "steps": [
                {"tool": "screenshot"}, {"tool": "mouse_move", "x": 10, "y": 10},
                {"tool": "scroll", "dy": 2}, {"tool": "wait", "seconds": 0},
            ]}),
        )
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let s = summary(&result);
    assert_eq!(
        (s["ok"].clone(), s["done"].clone(), s["failed"].clone()),
        (json!(true), json!(4), json!(0))
    );
}

#[tokio::test]
async fn by_default_a_failed_step_stops_the_batch_and_skips_the_rest() {
    let rig = rig().await;
    rig.call("screenshot", json!({})).await;
    let result = rig
        .call(
            "run_batch",
            json!({"intent": "x", "steps": [
                {"tool": "click", "x": 10},                      // x without y: fails
                {"tool": "type_text", "text": "never"},
                {"tool": "key", "combo": "enter"},
            ]}),
        )
        .await;
    let s = summary(&result);
    assert_eq!(step_status(&s), ["failed", "skipped", "skipped"], "{s}");
    assert!(s["steps"][0]["error"]
        .as_str()
        .unwrap()
        .contains("both x and y"));
    assert_eq!(
        (s["failed"].clone(), s["skipped"].clone()),
        (json!(1), json!(2))
    );
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn on_error_continue_runs_the_rest_after_a_failure() {
    let rig = rig().await;
    rig.call("screenshot", json!({})).await;
    let result = rig
        .call(
            "run_batch",
            json!({"intent": "x", "on_error": "continue", "steps": [
                {"tool": "click", "x": 10},
                {"tool": "type_text", "text": "still typed"},
            ]}),
        )
        .await;
    let s = summary(&result);
    assert_eq!(step_status(&s), ["failed", "done"], "{s}");
    assert_eq!(
        rig.input.events(),
        vec![InputEvent::Text("still typed".into())]
    );
    assert!(
        is_error(&result),
        "one failure still makes the result an error"
    );
}

#[tokio::test]
async fn a_batch_that_cannot_be_run_as_asked_is_refused_with_nothing_run() {
    let rig = rig().await;
    rig.call("screenshot", json!({})).await;
    let click = json!({"tool": "click", "x": 10, "y": 10});
    let many: Vec<Value> = (0..21).map(|_| click.clone()).collect();
    for (args, expected) in [
        (json!({"intent": "", "steps": [click]}), "intent"),
        (json!({"intent": "   ", "steps": [click]}), "intent"),
        (json!({"intent": "x", "steps": []}), "at least one"),
        (json!({"intent": "x", "steps": many}), "at most 20"),
        (
            json!({"intent": "x".repeat(601), "steps": [click]}),
            "at most 600",
        ),
        (
            json!({"intent": "x", "steps": [click, {"tool": "key", "combo": "ctrl+banana"}]}),
            "step 2",
        ),
        (
            json!({"intent": "x", "steps": [click, {"tool": "wait", "seconds": 31}]}),
            "step 2 (wait)",
        ),
        (
            json!({"intent": "x", "steps": [
            {"tool": "wait", "seconds": 30}, {"tool": "wait", "seconds": 30}, {"tool": "wait", "seconds": 30},
            {"tool": "wait", "seconds": 30}, {"tool": "wait", "seconds": 1}]}),
            "add up",
        ),
        (
            json!({"intent": "x", "steps": [click, {"tool": "click", "x": 1, "y": 1, "settle_ms": 20000}]}),
            "settle_ms",
        ),
        (
            json!({"intent": "x", "steps": [click, {"tool": "key", "combo": "enter", "include_tree": true}]}),
            "include_tree",
        ),
        (
            json!({"intent": "x", "steps": [click, {"tool": "key", "combo": "enter", "via": "nope"}]}),
            "nope",
        ),
    ] {
        let result = rig.call("run_batch", args.clone()).await;
        assert!(is_error(&result), "{args}");
        assert!(
            message(&result).contains(expected),
            "{expected}: {}",
            message(&result)
        );
    }
    assert!(rig.input.events().is_empty(), "{:?}", rig.input.events());
}

#[tokio::test]
async fn a_step_that_is_not_one_of_the_listed_tools_is_not_accepted() {
    let rig = rig().await;
    for tool in ["run_batch", "doctor", "nonsense"] {
        let outcome = rig
            .client
            .call_tool(
                CallToolRequestParams::new("run_batch").with_arguments(
                    json!({"intent": "x", "steps": [{"tool": tool}]})
                        .as_object()
                        .unwrap()
                        .clone(),
                ),
            )
            .await;
        let refused = outcome.is_err() || outcome.unwrap().is_error == Some(true);
        assert!(refused, "{tool}");
    }
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn run_batch_is_listed_and_the_instructions_mention_it() {
    let rig = rig().await;
    let tools = rig.client.list_all_tools().await.unwrap();
    let tool = tools
        .iter()
        .find(|t| t.name == "run_batch")
        .expect("listed");
    assert_ne!(
        tool.annotations.as_ref().and_then(|a| a.read_only_hint),
        Some(true)
    );
    assert!(rig.server.instructions_for_tests().contains("run_batch"));
}

// ---- run_batch and the confirmation keys -------------------------------------------------

impl Confirmed {
    async fn batch(&self, args: Value) -> CallToolResult {
        self.client
            .call_tool(
                CallToolRequestParams::new("run_batch")
                    .with_arguments(args.as_object().unwrap().clone()),
            )
            .await
            .unwrap()
    }

    fn events(&self) -> Vec<InputEvent> {
        self.input.events()
    }
}

fn closing_batch() -> Value {
    json!({
        "intent": "save the note, then close Notepad so the desktop is as it was",
        "steps": [
            {"tool": "key", "combo": "ctrl+s"},
            {"tool": "type_text", "text": "done"},
            {"tool": "key", "combo": "alt+f4"},
        ],
        "key_purposes": [{"key": "ALT+F4", "purpose": "close the Notepad window I opened"}],
    })
}

#[tokio::test]
async fn a_confirmation_key_without_a_purpose_is_refused_and_the_error_names_it() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    let mut args = closing_batch();
    args.as_object_mut().unwrap().remove("key_purposes");
    let result = rig.batch(args).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("alt+f4") && message(&result).contains("key_purposes"),
        "{}",
        message(&result)
    );
    assert_eq!(
        rig.asked.load(Ordering::SeqCst),
        0,
        "nobody is asked about a batch that is not ready"
    );
    assert!(rig.events().is_empty());
}

#[tokio::test]
async fn the_whole_batch_is_approved_once_with_the_intent_and_the_reasons() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    let result = rig.batch(closing_batch()).await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(
        rig.asked.load(Ordering::SeqCst),
        1,
        "one question for the batch, none for the key"
    );
    let asked = rig.messages.lock().unwrap().join("\n");
    for expected in [
        "save the note, then close Notepad",
        "alt+f4: close the Notepad window I opened",
        "1. press ctrl+s",
        "2. type 4 characters",
        "3. press alt+f4",
    ] {
        assert!(asked.contains(expected), "{expected}\n---\n{asked}");
    }
    assert!(!asked.contains("done"), "typed text is not shown: {asked}");
    assert_eq!(rig.events().len(), 3);
    assert_eq!(rig.events()[2], InputEvent::Key("alt+f4".parse().unwrap()));
}

#[tokio::test]
async fn a_batch_that_is_not_approved_runs_nothing_not_even_the_steps_before_the_key() {
    for answer in [
        Answer::Decline,
        Answer::Cancel,
        Answer::AcceptButUntick,
        Answer::Fail,
    ] {
        let rig = confirm_rig(answer, vec![alt_f4()], vec![]).await;
        let result = rig.batch(closing_batch()).await;
        assert!(is_error(&result));
        assert!(
            message(&result).contains("nothing was run"),
            "{}",
            message(&result)
        );
        assert_eq!(rig.asked.load(Ordering::SeqCst), 1);
        assert!(rig.events().is_empty(), "{:?}", rig.events());
    }
}

#[tokio::test]
async fn a_client_that_cannot_be_asked_runs_nothing_and_says_why() {
    let rig = rig_with(MockInput::reaching_all(), |s| {
        s.with_confirm_keys(vec![alt_f4()])
    })
    .await;
    let result = rig.call("run_batch", closing_batch()).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("elicitation"),
        "{}",
        message(&result)
    );
    assert!(rig.input.events().is_empty());
}

#[tokio::test]
async fn a_blocked_key_refuses_the_whole_batch_before_any_step_and_asks_nobody() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![alt_f4()]).await;
    let result = rig.batch(closing_batch()).await;
    assert!(is_error(&result));
    assert!(
        message(&result).contains("blocked") && message(&result).contains("step 3"),
        "{}",
        message(&result)
    );
    assert_eq!(rig.asked.load(Ordering::SeqCst), 0);
    assert!(
        rig.events().is_empty(),
        "the steps before the blocked key did not run either"
    );
}

#[tokio::test]
async fn a_batch_without_confirmation_keys_is_not_put_to_anyone() {
    let rig = confirm_rig(Answer::Decline, vec![alt_f4()], vec![]).await;
    let result = rig
        .batch(json!({"intent": "copy", "steps": [{"tool": "key", "combo": "ctrl+c"}]}))
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    assert_eq!(rig.asked.load(Ordering::SeqCst), 0);
    assert_eq!(rig.events().len(), 1);
}

#[tokio::test]
async fn purposes_for_keys_that_are_not_in_the_batch_are_ignored_and_a_key_is_explained_once() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    let result = rig
        .batch(json!({
            "intent": "close two windows",
            "steps": [{"tool": "key", "combo": "alt+f4"}, {"tool": "key", "combo": "ALT+f4"}],
            "key_purposes": [
                {"key": "alt+f4", "purpose": "close each window"},
                {"key": "ctrl+alt+delete", "purpose": "not in the batch"},
            ],
        }))
        .await;
    assert!(!is_error(&result), "{}", message(&result));
    let asked = rig.messages.lock().unwrap().join("\n");
    assert_eq!(
        asked.matches("alt+f4: close each window").count(),
        1,
        "{asked}"
    );
    assert!(!asked.contains("not in the batch"), "{asked}");
    assert_eq!(rig.events().len(), 2);
}

#[tokio::test]
async fn a_failure_before_the_confirmation_key_stops_the_batch_and_the_key_is_not_pressed() {
    let rig = confirm_rig(Answer::Approve, vec![alt_f4()], vec![]).await;
    let result = rig
        .batch(json!({
            "intent": "close the window",
            "steps": [{"tool": "click", "x": 5}, {"tool": "key", "combo": "alt+f4"}],
            "key_purposes": [{"key": "alt+f4", "purpose": "close it"}],
        }))
        .await;
    let s = summary(&result);
    assert_eq!(step_status(&s), ["failed", "skipped"], "{s}");
    assert!(rig.events().is_empty());
}
