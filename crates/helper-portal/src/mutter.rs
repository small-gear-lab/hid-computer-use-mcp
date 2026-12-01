//! The monitor layout from `org.gnome.Mutter.DisplayConfig` (Linux only; the arithmetic is in
//! `display.rs`).

use std::collections::HashMap;

use ashpd::zbus::{self, OwnedVariant, Variant};
use computer_use_core::Monitor;

use crate::display::{layout, LogicalMonitor, PhysicalMonitor};

type Id = (String, String, String, String);
type Mode = (
    String,
    i32,
    i32,
    f64,
    f64,
    Vec<f64>,
    HashMap<String, OwnedVariant>,
);
type Physical = (Id, Vec<Mode>, HashMap<String, OwnedVariant>);
type Logical = (
    i32,
    i32,
    f64,
    u32,
    bool,
    Vec<Id>,
    HashMap<String, OwnedVariant>,
);
type State = (
    u32,
    Vec<Physical>,
    Vec<Logical>,
    HashMap<String, OwnedVariant>,
);

fn is_current(mode: &Mode) -> bool {
    matches!(
        mode.6.get("is-current").map(|v| &**v),
        Some(Variant::Bool(true))
    )
}

/// The monitors as the project sees them (physical pixels, negative origins kept).
pub async fn monitors() -> Result<Vec<Monitor>, String> {
    let connection = zbus::Connection::session()
        .await
        .map_err(|e| format!("cannot reach the session bus: {e}"))?;
    let reply = connection
        .call_method(
            Some("org.gnome.Mutter.DisplayConfig"),
            "/org/gnome/Mutter/DisplayConfig",
            Some("org.gnome.Mutter.DisplayConfig"),
            "GetCurrentState",
            &(),
        )
        .await
        .map_err(|e| format!("GetCurrentState failed (is this GNOME?): {e}"))?;
    let (_serial, physical, logical, _properties): State = reply
        .body()
        .deserialize()
        .map_err(|e| format!("unexpected GetCurrentState reply: {e}"))?;

    let physical: Vec<PhysicalMonitor> = physical
        .iter()
        .filter_map(|(id, modes, _)| {
            let current = modes.iter().find(|m| is_current(m))?;
            Some(PhysicalMonitor {
                connector: id.0.clone(),
                width: u32::try_from(current.1).ok()?,
                height: u32::try_from(current.2).ok()?,
            })
        })
        .collect();
    let logical: Vec<LogicalMonitor> = logical
        .iter()
        .map(
            |(x, y, scale, transform, primary, monitors, _)| LogicalMonitor {
                x: *x,
                y: *y,
                scale: *scale,
                transform: *transform,
                primary: *primary,
                connectors: monitors.iter().map(|m| m.0.clone()).collect(),
            },
        )
        .collect();
    layout(&physical, &logical)
}
