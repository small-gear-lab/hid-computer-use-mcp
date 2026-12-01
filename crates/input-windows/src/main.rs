//! Windows input injection helper (`SendInput`).
//!
//! Positions are virtual-desktop pixels, the same space `capture --list` reports. They
//! reach every monitor (`MOUSEEVENTF_VIRTUALDESK`). Like any injected input this does not
//! reach the secure desktop (UAC, sign-in) or elevated windows. stdout carries only the
//! `cursor` JSON; diagnostics go to stderr.

// The Windows layer is the only caller of most of `plan`, so a non-Windows build (which
// only runs the tests) would report it as unused.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
mod indicator;
mod plan;
mod toplevel;
mod tree;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod win;

use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use computer_use_core::{KeyCombo, MouseButton, Point, Rect};

#[derive(Clone, Copy, ValueEnum)]
enum Button {
    Left,
    Right,
    Middle,
}

impl From<Button> for MouseButton {
    fn from(b: Button) -> Self {
        match b {
            Button::Left => MouseButton::Left,
            Button::Right => MouseButton::Right,
            Button::Middle => MouseButton::Middle,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum State {
    Down,
    Up,
}

#[derive(Parser)]
#[command(
    version,
    about = "Inject mouse and keyboard input on Windows with SendInput"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Move the pointer to a virtual-desktop position (may be negative).
    #[command(allow_negative_numbers = true)]
    Move { x: i32, y: i32 },
    /// Click at the current pointer position.
    Click {
        #[arg(long, value_enum, default_value = "left")]
        button: Button,
        /// 1 = click, 2 = double click, 3 = triple click.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=3))]
        count: u8,
    },
    /// Press or release a mouse button (for drags).
    Button {
        #[arg(value_enum)]
        button: Button,
        #[arg(value_enum)]
        state: State,
    },
    /// Scroll by wheel notches: dy > 0 scrolls down, dx > 0 scrolls right.
    #[command(allow_negative_numbers = true)]
    Scroll { dx: i32, dy: i32 },
    /// Press a key combination such as ctrl+shift+t.
    Key { combo: KeyCombo },
    /// Type text as Unicode characters.
    Type { text: String },
    /// Print the pointer position as JSON, in virtual-desktop pixels.
    Cursor,
    /// Print the window that has the keyboard focus as JSON: pid, executable path, title.
    Foreground,
    /// Print whether the IME of the window that has the keyboard focus is on, as JSON
    /// (`{"open":true,"conversion":9}`), or `null` when that cannot be read.
    Ime,
    /// Print the top-level windows as a JSON array, in the order the system enumerates them
    /// (the documentation does not call it the z-order): `id`, `pid`, `title`, `path`, `class`,
    /// `bounds` (desktop pixels), `focused`, `minimized`, `elevated`. A window that is not visible,
    /// cloaked, without a title or a tool window is left out.
    Windows,
    /// Print the UI tree (UI Automation) of the application that has the focus, or of the
    /// top-level window that `--app` names, as JSON for the server's accessibility backend:
    /// `{"nodes":[{"index":0,"role":"window","name":"...","bounds":{...}}],"truncated":false}`.
    /// Bounds are virtual-desktop pixels. An elevated window cannot be read and is an error.
    Tree {
        /// Title or executable name of the window to read (case-insensitive substring).
        #[arg(long)]
        app: Option<String>,
        /// Stop after this many nodes and mark the tree truncated.
        #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u32).range(1..=2000))]
        max_nodes: u32,
    },
}

fn main() -> ExitCode {
    match run(Args::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("input: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(_: Command) -> Result<(), String> {
    Err("this binary only works on Windows".into())
}

/// The events a command sends, or `None` for a command that only reads.
fn events_for(command: Command, desktop: &Rect) -> Result<Option<Vec<plan::Event>>, String> {
    Ok(Some(match command {
        Command::Move { x, y } => plan::move_to(desktop, Point { x, y }),
        Command::Click { button, count } => plan::click(button.into(), count),
        Command::Button { button, state } => {
            plan::button(button.into(), matches!(state, State::Down))
        }
        Command::Scroll { dx, dy } => plan::scroll(dx, dy),
        Command::Key { combo } => plan::key(&combo)?,
        Command::Type { text } => plan::text(&text),
        Command::Cursor
        | Command::Foreground
        | Command::Ime
        | Command::Windows
        | Command::Tree { .. } => return Ok(None),
    }))
}

#[cfg(windows)]
enum Kind {
    Foreground,
    Ime,
    Other,
}

#[cfg(windows)]
fn run(command: Command) -> Result<(), String> {
    win::init();
    if matches!(command, Command::Windows) {
        let windows: Vec<serde_json::Value> = win::top_level_windows()
            .into_iter()
            .map(|w| {
                serde_json::json!({
                    "id": w.id, "pid": w.pid, "title": w.title, "path": w.path, "class": w.class,
                    "bounds": w.bounds, "focused": w.focused, "minimized": w.minimized,
                    "elevated": w.elevated,
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(windows));
        return Ok(());
    }
    if let Command::Tree { app, max_nodes } = &command {
        let tree = uia::read(app.as_deref(), *max_nodes as usize)?;
        let json = serde_json::to_string(&tree).map_err(|e| e.to_string())?;
        println!("{json}");
        return Ok(());
    }
    let command_kind = match command {
        Command::Foreground => Kind::Foreground,
        Command::Ime => Kind::Ime,
        _ => Kind::Other,
    };
    match events_for(command, &win::virtual_desktop())? {
        Some(events) => match win::unreachable_target(&events) {
            Some(reason) => Err(reason),
            None => win::send(&events),
        },
        None if matches!(command_kind, Kind::Foreground) => {
            let json = match win::foreground() {
                Some(f) => {
                    serde_json::json!({"pid": f.pid, "path": f.path, "title": f.title, "elevated": f.elevated})
                }
                None => serde_json::Value::Null,
            };
            println!("{json}");
            Ok(())
        }
        None if matches!(command_kind, Kind::Ime) => {
            let json = match win::ime() {
                Some(i) => {
                    serde_json::json!({"open": i.open, "conversion": i.conversion, "source": i.source})
                }
                None => serde_json::Value::Null,
            };
            println!("{json}");
            Ok(())
        }
        None => {
            let p = win::cursor()?;
            println!(r#"{{"x":{},"y":{}}}"#, p.x, p.y);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESKTOP: Rect = Rect {
        x: 0,
        y: -1513,
        width: 5760,
        height: 2593,
    };

    fn events(args: &[&str]) -> Vec<plan::Event> {
        let args = Args::try_parse_from(std::iter::once("input").chain(args.iter().copied()))
            .unwrap_or_else(|e| panic!("{args:?}: {e}"));
        events_for(args.command, &DESKTOP).unwrap().unwrap()
    }

    #[test]
    fn negative_coordinates_parse() {
        assert_eq!(events(&["move", "-100", "-1000"]).len(), 1);
        assert_eq!(events(&["scroll", "0", "-3"]).len(), 1);
    }

    #[test]
    fn click_options() {
        assert_eq!(events(&["click"]).len(), 2);
        assert_eq!(
            events(&["click", "--button", "right", "--count", "2"]).len(),
            4
        );
        assert!(Args::try_parse_from(["input", "click", "--count", "4"]).is_err());
        assert!(Args::try_parse_from(["input", "click", "--count", "0"]).is_err());
    }

    #[test]
    fn button_state_and_keys() {
        assert_eq!(
            events(&["button", "left", "down"]),
            vec![plan::Event::Button {
                button: MouseButton::Left,
                down: true
            }]
        );
        assert_eq!(events(&["key", "ctrl+c"]).len(), 4);
        assert!(Args::try_parse_from(["input", "key", "ctrl+banana"]).is_err());
        assert_eq!(events(&["type", "abc"]).len(), 6);
    }

    #[test]
    fn the_readers_only_read() {
        for reader in ["cursor", "foreground", "ime", "tree", "windows"] {
            let args = Args::try_parse_from(["input", reader]).unwrap();
            assert!(
                events_for(args.command, &DESKTOP).unwrap().is_none(),
                "{reader}"
            );
        }
    }

    #[test]
    fn tree_options() {
        let parsed = |args: &[&str]| {
            Args::try_parse_from(std::iter::once("input").chain(args.iter().copied()))
        };
        let Command::Tree { app, max_nodes } = parsed(&["tree"]).unwrap().command else {
            panic!("not a tree command")
        };
        assert_eq!((app, max_nodes), (None, 300));
        // the server appends exactly these arguments to the configured command
        let Command::Tree { app, max_nodes } =
            parsed(&["tree", "--app", "Notepad", "--max-nodes", "50"])
                .unwrap()
                .command
        else {
            panic!("not a tree command")
        };
        assert_eq!((app.as_deref(), max_nodes), (Some("Notepad"), 50));
        assert!(parsed(&["tree", "--max-nodes", "0"]).is_err());
        assert!(parsed(&["tree", "--max-nodes", "2001"]).is_err());
    }

    #[test]
    fn cursor_only_reads() {
        let args = Args::try_parse_from(["input", "cursor"]).unwrap();
        assert!(events_for(args.command, &DESKTOP).unwrap().is_none());
    }

    #[test]
    fn a_key_that_has_no_virtual_key_is_an_error() {
        let args = Args::try_parse_from(["input", "key", "!"]).unwrap();
        assert!(events_for(args.command, &DESKTOP).is_err());
    }
}
