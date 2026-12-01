//! The client of the GNOME Shell extension `window-locator` (Linux only).
//!
//! The extension runs inside gnome-shell, which is the one process that knows where each window is on a
//! Wayland desktop (`gnome-shell-extension/window-locator@small-gear-lab.com`). It answers only a program the person
//! has allowed, and `Locate` only about a window the caller names by process and title, so this asks about the
//! window it is reading and nothing else.
//!
//! Every outcome that is not a position is a value, not an error: the tree is still worth having without one.

use std::time::Duration;

use tokio::time::timeout;
use zbus::Connection;

pub const NAME: &str = "com.small_gear_lab.WindowLocator";
pub const PATH: &str = "/com/small_gear_lab/WindowLocator";
pub const IFACE: &str = "com.small_gear_lab.WindowLocator1";
const ERROR_PREFIX: &str = "com.small_gear_lab.WindowLocator.Error.";

/// One call to the extension; a dialog is opened by the extension, not waited for here.
const CALL: Duration = Duration::from_secs(3);

/// What came of asking where a window is.
#[derive(Debug, PartialEq, Eq)]
pub enum Locate {
    /// No extension on the bus: it is not installed or not enabled.
    Absent,
    /// The extension is there and this program is not allowed to ask.
    NotAllowed,
    /// The extension has opened its dialog and waits for the person.
    ConsentPending,
    /// The extension is there and allowed it, but did not find (or could not choose) the window.
    NoWindow(String),
    /// The window's client area in the compositor's logical pixels.
    Found {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    /// Anything else (a timeout, an unreadable answer): the reason, for the log.
    Failed(String),
}

/// What an error name from the bus means.
#[derive(Debug, PartialEq, Eq)]
enum ErrorKind {
    Absent,
    NotAllowed,
    ConsentPending,
    Other,
}

fn kind_of(error_name: &str) -> ErrorKind {
    match error_name {
        "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => ErrorKind::Absent,
        n if n.strip_prefix(ERROR_PREFIX) == Some("NotAllowed") => ErrorKind::NotAllowed,
        n if n.strip_prefix(ERROR_PREFIX) == Some("ConsentPending") => ErrorKind::ConsentPending,
        _ => ErrorKind::Other,
    }
}

fn locate_from(error: &zbus::Error) -> Locate {
    match error {
        zbus::Error::MethodError(name, text, _) => match kind_of(name.as_str()) {
            ErrorKind::Absent => Locate::Absent,
            ErrorKind::NotAllowed => Locate::NotAllowed,
            ErrorKind::ConsentPending => Locate::ConsentPending,
            ErrorKind::Other => {
                Locate::Failed(format!("{name}: {}", text.as_deref().unwrap_or("")))
            }
        },
        other => Locate::Failed(other.to_string()),
    }
}

/// Where the window of this process with this title is, as the Shell says.
pub async fn locate(connection: &Connection, pid: u32, title: &str) -> Locate {
    let args = (pid, title);
    let call = connection.call_method(Some(NAME), PATH, Some(IFACE), "Locate", &args);
    match timeout(CALL, call).await {
        Err(_) => Locate::Failed("the extension did not answer in time".into()),
        Ok(Err(e)) => locate_from(&e),
        Ok(Ok(reply)) => match reply
            .body()
            .deserialize::<(bool, i32, i32, i32, i32, String)>()
        {
            Ok((true, x, y, width, height, _)) => Locate::Found {
                x,
                y,
                width,
                height,
            },
            Ok((false, _, _, _, _, detail)) => Locate::NoWindow(detail),
            Err(e) => Locate::Failed(format!("unreadable answer: {e}")),
        },
    }
}

/// Asks the extension to allow this program: it shows its dialog in the Shell (if the program is not allowed
/// yet) and answers `allowed`, `denied` or `pending`. The person may take a while: the call waits for them.
pub async fn request_access(connection: &Connection, patience: Duration) -> Result<String, String> {
    let args = ();
    let call = connection.call_method(Some(NAME), PATH, Some(IFACE), "RequestAccess", &args);
    match timeout(patience, call).await {
        Err(_) => Err("no answer: the dialog in the Shell was not answered in time".into()),
        Ok(Err(e)) => match locate_from(&e) {
            Locate::Absent => Err(
                "the GNOME Shell extension window-locator is not running (install it from \
                 gnome-shell-extension/ and enable it: `gnome-extensions enable window-locator@small-gear-lab.com`)"
                    .into(),
            ),
            other => Err(format!("{other:?}")),
        },
        Ok(Ok(reply)) => reply
            .body()
            .deserialize::<String>()
            .map_err(|e| format!("unreadable answer: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buss_and_the_extensions_error_names_are_told_apart() {
        for name in [
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "org.freedesktop.DBus.Error.NameHasNoOwner",
        ] {
            assert_eq!(kind_of(name), ErrorKind::Absent, "{name}");
        }
        assert_eq!(
            kind_of("com.small_gear_lab.WindowLocator.Error.NotAllowed"),
            ErrorKind::NotAllowed
        );
        assert_eq!(
            kind_of("com.small_gear_lab.WindowLocator.Error.ConsentPending"),
            ErrorKind::ConsentPending
        );
        for name in [
            "com.small_gear_lab.WindowLocator.Error.Failed",
            "com.small_gear_lab.WindowLocator.Error.NotAllowedAtAll",
            "org.freedesktop.DBus.Error.AccessDenied",
            "org.freedesktop.DBus.Error.NoReply",
            "",
        ] {
            assert_eq!(kind_of(name), ErrorKind::Other, "{name}");
        }
    }
}
