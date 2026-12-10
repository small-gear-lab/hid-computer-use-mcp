//! `input-portal`: pointer and keyboard through the RemoteDesktop portal (Linux only).
//!
//! The session is created once, in `start`, which is where the permission dialog shows up the first
//! time. With `persist_mode = 2` the portal hands back a restore token, which is kept in a private
//! file and offered next time, so later starts need no dialog (unless the monitors changed or the
//! permission was withdrawn; the dialog then simply appears again). The pointer is moved with
//! `NotifyPointerMotionAbsolute` relative to a monitor's stream, so the conversion is per monitor
//! (`mapping.rs`). Checked on a real session (issue #29): the pointer, clicks, discrete scrolling and keys.
//! Not known: whether every GNOME version honours the restore token.

use std::path::PathBuf;
use std::time::Duration;

use ashpd::desktop::{
    remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
    PersistMode, Session,
};
use computer_use_core::{
    Capabilities, Error, KeyCombo, Monitor, MonitorReach, MouseButton, Point, PointerKind, Result,
};
use helper_session::Handler;

use crate::desktop::{AnyDesktop, Desktop};
use crate::keys::{combo_events, keysym, untypeable, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
use crate::mapping::{match_streams, monitor_at, to_stream_position, Stream};
use crate::state;

/// How long a button or key stays down, and the gap between clicks of a double click.
const HOLD: Duration = Duration::from_millis(30);
const GAP: Duration = Duration::from_millis(60);

struct Active {
    remote: RemoteDesktop,
    session: Session<RemoteDesktop>,
    /// Monitor index in the list, with the stream that shows it.
    pairs: Vec<(Monitor, Stream)>,
}

pub struct PortalInput {
    runtime: tokio::runtime::Runtime,
    /// What differs between desktops: where the monitors are read and what the remote input drops.
    desktop: AnyDesktop,
    token_file: Option<PathBuf>,
    active: Option<Active>,
}

fn portal(what: &str, e: impl std::fmt::Display) -> Error {
    Error::Backend(format!("{what}: {e}"))
}

impl PortalInput {
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            desktop: AnyDesktop::detect(),
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
            token_file: state::token_path(|k| std::env::var(k).ok()),
            active: None,
        })
    }

    fn active(&self) -> Result<&Active> {
        self.active
            .as_ref()
            .ok_or_else(|| Error::Backend("the portal session is not started".into()))
    }

    fn key_state(&self, code: i32, pressed: bool, keysym: bool) -> Result<()> {
        let a = self.active()?;
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        self.runtime.block_on(async {
            if keysym {
                a.remote
                    .notify_keyboard_keysym(&a.session, code, state, Default::default())
                    .await
            } else {
                a.remote
                    .notify_keyboard_keycode(&a.session, code, state, Default::default())
                    .await
            }
            .map_err(|e| portal("keyboard", e))
        })
    }

    fn button_state(&self, button: i32, pressed: bool) -> Result<()> {
        let a = self.active()?;
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        self.runtime.block_on(async {
            a.remote
                .notify_pointer_button(&a.session, button, state, Default::default())
                .await
                .map_err(|e| portal("pointer button", e))
        })
    }
}

fn evdev_button(b: MouseButton) -> i32 {
    match b {
        MouseButton::Left => BTN_LEFT,
        MouseButton::Right => BTN_RIGHT,
        MouseButton::Middle => BTN_MIDDLE,
    }
}

impl Handler for PortalInput {
    fn start(&mut self) -> Result<Option<Capabilities>> {
        let token = self.token_file.as_deref().and_then(state::read_token);
        let monitors = self
            .runtime
            .block_on(self.desktop.monitors())
            .map_err(Error::Backend)?;
        let token_file = self.token_file.clone();

        let active = self.runtime.block_on(async {
            let remote = RemoteDesktop::new()
                .await
                .map_err(|e| portal("the RemoteDesktop portal is not available", e))?;
            let screencast = Screencast::new()
                .await
                .map_err(|e| portal("the ScreenCast portal is not available", e))?;
            let session = remote
                .create_session(Default::default())
                .await
                .map_err(|e| portal("cannot create the session", e))?;
            remote
                .select_devices(
                    &session,
                    SelectDevicesOptions::default()
                        .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token.as_deref()),
                )
                .await
                .map_err(|e| portal("select_devices", e))?;
            // No persist_mode or restore_token here: for a RemoteDesktop session the portal manages
            // persistence only through `select_devices` above (the token comes back from `start`), and
            // refuses them on the ScreenCast side ("Remote desktop sessions cannot persist"; the
            // documentation says they "must not be used with a remote desktop session").
            screencast
                .select_sources(
                    &session,
                    SelectSourcesOptions::default()
                        .set_cursor_mode(CursorMode::HIDDEN)
                        .set_sources(SourceType::MONITOR)
                        .set_multiple(true),
                )
                .await
                .map_err(|e| portal("select_sources", e))?;
            eprintln!("input-portal: starting the session (a permission dialog may appear)");
            let started = remote
                .start(&session, None, Default::default())
                .await
                .map_err(|e| portal("start", e))?
                .response()
                .map_err(|e| portal("the session was not approved", e))?;
            if let (Some(new), Some(path)) = (started.restore_token(), &token_file) {
                if let Err(e) = state::write_token(path, new) {
                    eprintln!("input-portal: cannot keep the restore token ({e}); the dialog will appear again next time");
                }
            }
            if !started.devices().contains(DeviceType::POINTER | DeviceType::KEYBOARD) {
                return Err(Error::Backend(
                    "the session did not grant both the keyboard and the pointer".into(),
                ));
            }
            let streams: Vec<Stream> = started
                .streams()
                .iter()
                .filter_map(|s| {
                    let (x, y) = s.position()?;
                    let (w, h) = s.size()?;
                    Some(Stream {
                        node_id: s.pipe_wire_node_id(),
                        x,
                        y,
                        width: u32::try_from(w).ok()?,
                        height: u32::try_from(h).ok()?,
                    })
                })
                .collect();
            let pairs = match_streams(&monitors, &streams)
                .map_err(Error::Backend)?
                .into_iter()
                .map(|(i, s)| (monitors[i].clone(), s))
                .collect();
            Ok::<_, Error>(Active {
                remote,
                session,
                pairs,
            })
        })?;
        let reach = active.pairs.iter().map(|(m, _)| m.index).collect();
        self.active = Some(active);
        Ok(Some(Capabilities {
            monitors: MonitorReach::Only(reach),
            pointer: PointerKind::Absolute,
            hid_space: None,
            secure_desktop: false,
            pre_boot: false,
            needs_target_software: true,
        }))
    }

    fn mouse_move(&mut self, to: Point) -> Result<()> {
        let a = self.active()?;
        let monitors: Vec<Monitor> = a.pairs.iter().map(|(m, _)| m.clone()).collect();
        let at = monitor_at(&monitors, to).ok_or_else(|| {
            Error::InvalidArgument(format!("({}, {}) is on no monitor", to.x, to.y))
        })?;
        let (monitor, stream) = &a.pairs[at];
        let (x, y) = to_stream_position(monitor, to);
        self.runtime.block_on(async {
            a.remote
                .notify_pointer_motion_absolute(
                    &a.session,
                    stream.node_id,
                    x,
                    y,
                    Default::default(),
                )
                .await
                .map_err(|e| portal("pointer motion", e))
        })
    }

    fn mouse_click(&mut self, button: MouseButton, count: u8) -> Result<()> {
        for i in 0..count {
            if i > 0 {
                std::thread::sleep(GAP);
            }
            self.button_state(evdev_button(button), true)?;
            std::thread::sleep(HOLD);
            self.button_state(evdev_button(button), false)?;
        }
        Ok(())
    }

    fn mouse_button(&mut self, button: MouseButton, pressed: bool) -> Result<()> {
        self.button_state(evdev_button(button), pressed)
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
        use ashpd::desktop::remote_desktop::Axis;
        let a = self.active()?;
        self.runtime.block_on(async {
            if dy != 0 {
                a.remote
                    .notify_pointer_axis_discrete(
                        &a.session,
                        Axis::Vertical,
                        dy,
                        Default::default(),
                    )
                    .await
                    .map_err(|e| portal("scroll", e))?;
            }
            if dx != 0 {
                a.remote
                    .notify_pointer_axis_discrete(
                        &a.session,
                        Axis::Horizontal,
                        dx,
                        Default::default(),
                    )
                    .await
                    .map_err(|e| portal("scroll", e))?;
            }
            Ok(())
        })
    }

    fn key(&mut self, combo: &KeyCombo) -> Result<()> {
        let events = combo_events(combo).map_err(Error::InvalidArgument)?;
        for (code, pressed) in events {
            self.key_state(code as i32, pressed, false)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        // Everything is checked first, so nothing is typed when part of the text cannot be: the remote input of GNOME
        // drops a keysym that no key of the layout types, and the call still says ok.
        if self.desktop.drops_untypeable_keysyms() {
            if let Some(c) = untypeable(text) {
                return Err(Error::InvalidArgument(format!(
                    "cannot type {c:?} through the portal: {} drops characters that are not on the keyboard layout \
                     without saying so, so only printable ASCII, Enter and Tab are typed. For Japanese turn the IME on \
                     (zenkakuhankaku), type the reading in romaji and convert it with henkan and Enter",
                    self.desktop.name()
                )));
            }
        }
        for c in text.chars() {
            let sym = keysym(c) as i32;
            self.key_state(sym, true, true)?;
            self.key_state(sym, false, true)?;
        }
        Ok(())
    }
}
