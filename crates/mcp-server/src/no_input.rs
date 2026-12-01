use computer_use_core::{
    Capabilities, Check, Error, InputBackend, KeyCombo, MonitorReach, MouseButton, Point,
    PointerKind, Result,
};

/// Capture-only mode: reaches no monitor and refuses every operation.
pub struct NoInput;

fn unsupported<T>() -> Result<T> {
    Err(Error::Unsupported(
        "input (this server is running without an input backend)",
    ))
}

impl InputBackend for NoInput {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            monitors: MonitorReach::Only(Vec::new()),
            pointer: PointerKind::Absolute,
            hid_space: None,
            secure_desktop: false,
            pre_boot: false,
            needs_target_software: false,
        }
    }
    fn mouse_move(&self, _: Point) -> Result<()> {
        unsupported()
    }
    fn mouse_click(&self, _: MouseButton, _: u8) -> Result<()> {
        unsupported()
    }
    fn mouse_button(&self, _: MouseButton, _: bool) -> Result<()> {
        unsupported()
    }
    fn scroll(&self, _: i32, _: i32) -> Result<()> {
        unsupported()
    }
    fn key(&self, _: &KeyCombo) -> Result<()> {
        unsupported()
    }
    fn type_text(&self, _: &str) -> Result<()> {
        unsupported()
    }
    fn checks(&self) -> Vec<Check> {
        vec![Check::ok(
            "input",
            "look-only: every input operation is refused",
        )]
    }
}
