//! The monitor layout from a Wayland compositor that is not Mutter (COSMIC): what each output says about itself
//! in `wl_output` and `xdg_output`, which every desktop compositor serves. The arithmetic is free of Wayland (the
//! connection is in `read_outputs`), so it is tested anywhere; the result goes through `display::layout`, as
//! Mutter's does.
//!
//! Mutter reports a scale for each logical monitor. Wayland does not: an output has its **mode** (physical pixels)
//! and, in `xdg_output`, its **logical size** and **logical position**. The scale is the mode over the logical size
//! (1920 / 1536 = 1.25), along the axis that the transform leaves as the width. Wayland has no primary monitor
//! either; the one at the origin of the desktop (or else the leftmost) is called primary, which is informational.

use computer_use_core::Monitor;

use crate::display::{layout, swaps_axes, LogicalMonitor, PhysicalMonitor};

/// What one output says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    /// The connector (`DP-1`, `eDP-1`).
    pub name: String,
    /// `xdg_output.logical_position` and `logical_size`: where the output is in the compositor's logical space.
    pub logical_x: i32,
    pub logical_y: i32,
    pub logical_width: i32,
    pub logical_height: i32,
    /// The current mode (`wl_output.mode` with the `current` flag), in physical pixels.
    pub mode_width: i32,
    pub mode_height: i32,
    /// `wl_output.geometry.transform`, in Wayland's numbering.
    pub transform: u32,
}

/// Mutter's number for a `wl_output` transform. The first six are the same; Wayland's 6 is flipped and rotated 180
/// and its 7 flipped and rotated 270, while Mutter's 6 is flipped and rotated 270 and its 7 flipped and rotated
/// 180 (see `display::swaps_axes`). `None` for a value that Wayland does not define.
pub fn mutter_transform(wl_transform: u32) -> Option<u32> {
    match wl_transform {
        0..=5 => Some(wl_transform),
        6 => Some(7),
        7 => Some(6),
        _ => None,
    }
}

/// The physical and logical monitors that `display::layout` takes, from the outputs.
pub fn layout_inputs(
    outputs: &[Output],
) -> Result<(Vec<PhysicalMonitor>, Vec<LogicalMonitor>), String> {
    // The primary one: at the origin, or else the leftmost (then the topmost).
    let primary = outputs
        .iter()
        .enumerate()
        .min_by_key(|(_, o)| {
            (
                o.logical_x != 0 || o.logical_y != 0,
                o.logical_x,
                o.logical_y,
            )
        })
        .map(|(i, _)| i);

    let mut physical = Vec::new();
    let mut logical = Vec::new();
    for (i, o) in outputs.iter().enumerate() {
        if o.name.is_empty() {
            return Err("an output has no name".into());
        }
        let name = &o.name;
        let mode_width =
            u32::try_from(o.mode_width).map_err(|_| format!("{name} has no current mode"))?;
        let mode_height =
            u32::try_from(o.mode_height).map_err(|_| format!("{name} has no current mode"))?;
        if mode_width == 0 || mode_height == 0 || o.logical_width <= 0 || o.logical_height <= 0 {
            return Err(format!("{name} reports no mode or no logical size"));
        }
        let transform = mutter_transform(o.transform)
            .ok_or_else(|| format!("{name} reports the transform {}", o.transform))?;
        let on_its_side = swaps_axes(transform)
            .ok_or_else(|| format!("{name} reports the transform {transform}"))?;
        // The logical size is of the output as it is shown: turned on its side, its width is the mode's height.
        let across = if on_its_side { mode_height } else { mode_width };
        let scale = f64::from(across) / f64::from(o.logical_width);

        physical.push(PhysicalMonitor {
            connector: name.clone(),
            width: mode_width,
            height: mode_height,
        });
        logical.push(LogicalMonitor {
            x: o.logical_x,
            y: o.logical_y,
            scale,
            primary: Some(i) == primary,
            connectors: vec![name.clone()],
            transform,
        });
    }
    Ok((physical, logical))
}

/// The monitors as the project sees them, from the outputs.
pub fn layout_of(outputs: &[Output]) -> Result<Vec<Monitor>, String> {
    let (physical, logical) = layout_inputs(outputs)?;
    layout(&physical, &logical)
}

/// The monitors of the compositor that `WAYLAND_DISPLAY` names.
#[cfg(target_os = "linux")]
pub fn monitors() -> Result<Vec<Monitor>, String> {
    layout_of(&read_outputs()?)
}

/// Asks the compositor for its outputs (blocking: a few round trips).
#[cfg(target_os = "linux")]
pub fn read_outputs() -> Result<Vec<Output>, String> {
    use wayland_client::protocol::{wl_output, wl_registry};
    use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
    use wayland_protocols::xdg::xdg_output::zv1::client::{
        zxdg_output_manager_v1::ZxdgOutputManagerV1,
        zxdg_output_v1::{self, ZxdgOutputV1},
    };

    struct Slot {
        wl: wl_output::WlOutput,
        output: Output,
        wl_name: Option<String>,
    }

    #[derive(Default)]
    struct State {
        slots: Vec<Slot>,
        manager: Option<ZxdgOutputManagerV1>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for State {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                match interface.as_str() {
                    // version 4 adds `name`; the mode and the transform are in every version
                    "wl_output" => {
                        let index = state.slots.len();
                        let wl = registry.bind::<wl_output::WlOutput, _, _>(
                            name,
                            version.min(4),
                            qh,
                            index,
                        );
                        state.slots.push(Slot {
                            wl,
                            output: Output::default(),
                            wl_name: None,
                        });
                    }
                    "zxdg_output_manager_v1" => {
                        state.manager = Some(registry.bind::<ZxdgOutputManagerV1, _, _>(
                            name,
                            version.min(3),
                            qh,
                            (),
                        ));
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<wl_output::WlOutput, usize> for State {
        fn event(
            state: &mut Self,
            _: &wl_output::WlOutput,
            event: wl_output::Event,
            index: &usize,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let Some(slot) = state.slots.get_mut(*index) else {
                return;
            };
            match event {
                wl_output::Event::Geometry { transform, .. } => {
                    slot.output.transform = match transform {
                        WEnum::Value(t) => u32::from(t),
                        WEnum::Unknown(raw) => raw,
                    };
                }
                wl_output::Event::Mode {
                    flags,
                    width,
                    height,
                    ..
                } => {
                    if matches!(flags, WEnum::Value(f) if f.contains(wl_output::Mode::Current)) {
                        slot.output.mode_width = width;
                        slot.output.mode_height = height;
                    }
                }
                wl_output::Event::Name { name } => slot.wl_name = Some(name),
                _ => {}
            }
        }
    }

    impl Dispatch<ZxdgOutputManagerV1, ()> for State {
        fn event(
            _: &mut Self,
            _: &ZxdgOutputManagerV1,
            _: <ZxdgOutputManagerV1 as wayland_client::Proxy>::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<ZxdgOutputV1, usize> for State {
        fn event(
            state: &mut Self,
            _: &ZxdgOutputV1,
            event: zxdg_output_v1::Event,
            index: &usize,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            let Some(slot) = state.slots.get_mut(*index) else {
                return;
            };
            match event {
                zxdg_output_v1::Event::LogicalPosition { x, y } => {
                    slot.output.logical_x = x;
                    slot.output.logical_y = y;
                }
                zxdg_output_v1::Event::LogicalSize { width, height } => {
                    slot.output.logical_width = width;
                    slot.output.logical_height = height;
                }
                zxdg_output_v1::Event::Name { name } => slot.output.name = name,
                _ => {}
            }
        }
    }

    let connection = Connection::connect_to_env()
        .map_err(|e| format!("cannot reach the Wayland compositor: {e}"))?;
    let mut queue = connection.new_event_queue();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut state = State::default();
    let round = |queue: &mut wayland_client::EventQueue<State>, state: &mut State| {
        queue
            .roundtrip(state)
            .map(|_| ())
            .map_err(|e| format!("the Wayland compositor stopped answering: {e}"))
    };
    round(&mut queue, &mut state)?;
    let manager = state
        .manager
        .clone()
        .ok_or("the compositor does not serve zxdg_output_manager_v1")?;
    let xdg_outputs: Vec<ZxdgOutputV1> = state
        .slots
        .iter()
        .enumerate()
        .map(|(index, slot)| manager.get_xdg_output(&slot.wl, &qh, index))
        .collect();
    // the state of the outputs, then the state of their xdg_output
    round(&mut queue, &mut state)?;
    round(&mut queue, &mut state)?;
    for xdg in &xdg_outputs {
        xdg.destroy();
    }
    manager.destroy();
    let _ = connection.flush();

    Ok(state
        .slots
        .into_iter()
        .map(|slot| {
            let mut output = slot.output;
            if output.name.is_empty() {
                output.name = slot.wl_name.unwrap_or_default();
            }
            output
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(name: &str, x: i32, y: i32, logical: (i32, i32), mode: (i32, i32)) -> Output {
        Output {
            name: name.into(),
            logical_x: x,
            logical_y: y,
            logical_width: logical.0,
            logical_height: logical.1,
            mode_width: mode.0,
            mode_height: mode.1,
            transform: 0,
        }
    }

    #[test]
    fn the_transforms_are_mutters_numbers() {
        // the same for the first six
        for t in 0..=5 {
            assert_eq!(mutter_transform(t), Some(t));
        }
        // Wayland: 6 flipped and rotated 180, 7 flipped and rotated 270. Mutter's: 7 and 6.
        assert_eq!(mutter_transform(6), Some(7));
        assert_eq!(mutter_transform(7), Some(6));
        assert_eq!(mutter_transform(8), None);
        // and so the monitors that are turned on their side stay turned on their side
        for wl in 0..=7 {
            let sideways_in_wayland = matches!(wl, 1 | 3 | 5 | 7);
            let mutter = mutter_transform(wl).unwrap();
            assert_eq!(swaps_axes(mutter), Some(sideways_in_wayland), "wl {wl}");
        }
    }

    #[test]
    fn one_output_at_scale_one() {
        let monitors = layout_of(&[output("eDP-1", 0, 0, (1920, 1080), (1920, 1080))]).unwrap();
        assert_eq!(monitors.len(), 1);
        assert_eq!(monitors[0].name, "eDP-1");
        assert_eq!(monitors[0].scale_factor, 1.0);
        assert!(monitors[0].primary);
        assert_eq!(
            (
                monitors[0].rect.x,
                monitors[0].rect.width,
                monitors[0].rect.height
            ),
            (0, 1920, 1080)
        );
    }

    #[test]
    fn the_scale_is_the_mode_over_the_logical_size() {
        // 1920x1080 at 125 %: 1536 x 864 logical
        let (_, logical) =
            layout_inputs(&[output("DP-1", 0, 0, (1536, 864), (1920, 1080))]).unwrap();
        assert_eq!(logical[0].scale, 1.25);
    }

    #[test]
    fn a_monitor_on_its_side_has_the_mode_the_other_way_round() {
        // 1920x1080 turned by 90 degrees: 1080 wide and 1920 high on the desktop, at scale 1
        let mut o = output("DP-2", 0, 0, (1080, 1920), (1920, 1080));
        o.transform = 1;
        let monitors = layout_of(&[o]).unwrap();
        assert_eq!(monitors[0].scale_factor, 1.0);
        assert_eq!(
            (monitors[0].rect.width, monitors[0].rect.height),
            (1080, 1920)
        );
    }

    #[test]
    fn two_monitors_side_by_side_are_in_order_and_the_one_at_the_origin_is_primary() {
        let monitors = layout_of(&[
            output("DP-2", 1920, 0, (2560, 1440), (2560, 1440)),
            output("DP-1", 0, 0, (1920, 1080), (1920, 1080)),
        ])
        .unwrap();
        assert_eq!(monitors[0].name, "DP-1");
        assert_eq!(monitors[1].name, "DP-2");
        assert!(monitors[0].primary);
        assert!(!monitors[1].primary);
        assert_eq!(monitors[1].rect.x, 1920);
    }

    #[test]
    fn a_negative_origin_is_kept() {
        let monitors = layout_of(&[
            output("DP-1", -1920, 0, (1920, 1080), (1920, 1080)),
            output("DP-2", 0, 0, (2560, 1440), (2560, 1440)),
        ])
        .unwrap();
        assert_eq!(monitors[0].rect.x, -1920);
        // the one at the origin is primary even though another is further left
        assert!(monitors[1].primary);
    }

    #[test]
    fn an_output_that_says_too_little_is_an_error_not_a_guess() {
        assert!(layout_of(&[]).is_err());
        let mut no_mode = output("DP-1", 0, 0, (1920, 1080), (0, 0));
        assert!(layout_of(&[no_mode.clone()]).is_err());
        no_mode.mode_width = 1920;
        no_mode.mode_height = 1080;
        no_mode.transform = 99;
        assert!(layout_of(&[no_mode]).is_err());
        assert!(layout_of(&[output("", 0, 0, (1920, 1080), (1920, 1080))]).is_err());
        assert!(layout_of(&[output("DP-1", 0, 0, (0, 0), (1920, 1080))]).is_err());
    }
}
