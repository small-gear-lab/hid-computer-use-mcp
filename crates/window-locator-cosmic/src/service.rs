//! The D-Bus side of the window locator: the service of `com.small_gear_lab.WindowLocator1`.
//!
//! A translation of `extension.js` of the GNOME Shell extension: the same name, path, interface, methods, error
//! names and answers, the same way of telling who is asking (`_identify`: the bus's credentials of the sender, the
//! executable in `/proc/<pid>/exe`, its SHA-256, checked again afterwards), the same configuration file read the
//! same way (`_readConfig`: a file that cannot be read or understood allows nobody), and the same limits
//! (`Locate` answers only about the window the caller names; `List` is a permission of its own).
//!
//! What differs from the original, and why:
//!
//! - **No dialog.** The original asks the person with a modal dialog in the Shell and writes the answer into the
//!   configuration. COSMIC has no such place for a program to ask, so `RequestAccess` answers `allowed` for a
//!   caller that the configuration allows and `denied` for any other, at once; `RequestListAccess` is `allowed`,
//!   `allowed-without-list` (allowed to `Locate`, not to `List`) or `denied`. The configuration is written by hand
//!   or with `window-locator-cosmic allow` (`main.rs`). `ConsentPending` is never raised: nothing waits.
//! - **The windows** come from the compositor (`wayland.rs`) instead of Mutter. A window of an X11 program is
//!   `client: "wayland"` here too (cosmic-comp does not say it is an Xwayland window), and its `pid` is the one in
//!   `_NET_WM_PID` when it has one, else 0.
//! - **The rectangle** of `Locate` and `List` is the geometry that cosmic-comp sends, as it is. The original had to
//!   choose between the frame and the client area of a window (Mutter's `_contentRect`); cosmic-comp has one
//!   geometry (the window the client draws, with its own decorations, without the shadow), which is the frame in
//!   the original's terms.
//! - `Locate` can say `no-geometry` in `detail` (found, but the compositor has not said where it is yet).

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use zbus::message::Header;
use zbus::Connection;

use crate::policy::CONFIG_VERSION;
use crate::policy::{
    can_list, empty_config, is_allowed, parse_config, pick_window_or_unattributed, Caller, Config,
    Pick,
};
use crate::wayland::{Shared, Window};

pub const NAME: &str = "com.small_gear_lab.WindowLocator";
pub const PATH: &str = "/com/small_gear_lab/WindowLocator";
pub const IFACE: &str = "com.small_gear_lab.WindowLocator1";
/// The version `Ping` answers: that of the interface, as the original's.
pub const VERSION: &str = "2";

/// The error names of the original: `com.small_gear_lab.WindowLocator.Error.{NotAllowed,ConsentPending,Failed}`.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "com.small_gear_lab.WindowLocator.Error")]
pub enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAllowed(String),
    #[allow(dead_code)]
    ConsentPending(String),
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}

/// `$XDG_CONFIG_HOME/hid-computer-use-mcp/window-locator.json` (the original's `_configPath`).
pub fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    base.join("hid-computer-use-mcp")
        .join("window-locator.json")
}

/// The configuration: a file that cannot be read or understood is the empty configuration (nobody allowed).
pub fn read_config(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_config(&text),
        Err(_) => empty_config(),
    }
}

/// Whether the text of a configuration file is one that `parse_config` understands (a version 1 file with a list
/// of entries), as opposed to one it reads as "nobody": writing over the second kind would lose what it holds.
pub fn config_is_understood(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| {
        v.get("version").and_then(serde_json::Value::as_f64) == Some(f64::from(CONFIG_VERSION))
            && v.get("allow").is_some_and(serde_json::Value::is_array)
    })
}

/// Writes the configuration (the original's `_writeConfig`): the directory is `0700` where it is made, the file
/// `0600` from the start, and it is replaced in one step so that no reader sees half of it.
pub fn write_config(path: &Path, config: &Config) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let tmp = path.with_extension("json.new");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(serde_json::to_string_pretty(config)?.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

/// What tells that a file is the one that was hashed: its size and modification time.
type FileKey = (u64, i64, i64);
type HashCache = Mutex<HashMap<String, (FileKey, String)>>;

/// The SHA-256 of a file (lowercase hex), read in chunks; kept until the file changes (the original's `_hash`).
pub fn hash_file(path: &str, cache: &HashCache) -> std::io::Result<String> {
    let meta = std::fs::metadata(path)?;
    let key = (meta.len(), meta.mtime(), meta.mtime_nsec());
    if let Some((known, sha256)) = cache.lock().unwrap().get(path) {
        if *known == key {
            return Ok(sha256.clone());
        }
    }
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
    }
    let sha256: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    cache
        .lock()
        .unwrap()
        .insert(path.to_string(), (key, sha256.clone()));
    Ok(sha256)
}

pub struct WindowLocator {
    config_path: PathBuf,
    windows: Shared,
    hashes: Arc<HashCache>,
}

impl WindowLocator {
    pub fn new(config_path: PathBuf, windows: Shared) -> Self {
        Self {
            config_path,
            windows,
            hashes: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// The caller's executable and the hash of that file, from what the bus says about the connection.
    /// The process id can be reused by another process after the caller exits; the bus answers for a live
    /// connection and the check is repeated after the hash, so the window for that is a few milliseconds.
    async fn identify(&self, connection: &Connection, sender: &str) -> Result<Caller, Error> {
        let bus = zbus::fdo::DBusProxy::new(connection)
            .await
            .map_err(failed)?;
        let name = zbus::names::BusName::try_from(sender).map_err(failed)?;
        let credentials = bus.get_connection_credentials(name).await.map_err(failed)?;
        let pid = credentials
            .process_id()
            .ok_or_else(|| failed("the bus did not say the process of the caller"))?;
        // the owner of our own /proc entry is the user we run as
        let uid = std::fs::metadata("/proc/self").map_err(failed)?.uid();
        if credentials.unix_user_id() != Some(uid) {
            return Err(failed("the caller runs as another user"));
        }
        let link = format!("/proc/{pid}/exe");
        let exe = std::fs::read_link(&link)
            .map_err(failed)?
            .to_string_lossy()
            .into_owned();
        let hashes = Arc::clone(&self.hashes);
        let path = exe.clone();
        let sha256 = tokio::task::spawn_blocking(move || hash_file(&path, &hashes))
            .await
            .map_err(failed)?
            .map_err(failed)?;
        let again = std::fs::read_link(&link).map(|p| p.to_string_lossy().into_owned());
        if again.ok().as_deref() != Some(exe.as_str()) {
            return Err(failed("the caller changed while it was being identified"));
        }
        Ok(Caller { exe, sha256 })
    }

    async fn caller(&self, connection: &Connection, header: &Header<'_>) -> Result<Caller, Error> {
        let sender = header
            .sender()
            .ok_or_else(|| failed("the message has no sender"))?;
        self.identify(connection, sender.as_str()).await
    }

    fn windows(&self) -> Vec<Window> {
        self.windows.lock().map(|w| w.clone()).unwrap_or_default()
    }
}

/// One window of `List`, as the original's `_list()` makes it (logical pixels), and `identifier`, which is new.
fn window_json(w: &Window) -> serde_json::Value {
    let r = w.geometry.unwrap_or(crate::wayland::Rect {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    });
    serde_json::json!({
        "id": w.id,
        "identifier": w.identifier,
        "pid": w.pid,
        "title": w.title,
        "class": w.app_id,
        "client": "wayland",
        "x": r.x,
        "y": r.y,
        "width": r.width,
        "height": r.height,
        "focused": w.focused,
        "minimized": w.minimized,
    })
}

/// `Locate`'s answer: `(found, x, y, width, height, detail)`.
fn locate(windows: &[Window], pid: u32, title: &str) -> (bool, i32, i32, i32, i32, String) {
    let pick = pick_window_or_unattributed(windows, pid, title);
    match pick {
        Pick::Found(w) => match w.geometry {
            Some(r) => (true, r.x, r.y, r.width, r.height, "found".into()),
            None => (false, 0, 0, 0, 0, "no-geometry".into()),
        },
        other => (false, 0, 0, 0, 0, other.kind().into()),
    }
}

#[zbus::interface(name = "com.small_gear_lab.WindowLocator1")]
impl WindowLocator {
    /// Anyone; says the locator is there.
    async fn ping(&self) -> String {
        VERSION.to_string()
    }

    /// `allowed` for a caller the configuration allows, else `denied`: there is no dialog to show.
    async fn request_access(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<String, Error> {
        let caller = self
            .caller(connection, &header)
            .await
            .inspect_err(|e| log("RequestAccess", e))?;
        let config = read_config(&self.config_path);
        Ok(if is_allowed(&config, Some(&caller)) {
            "allowed"
        } else {
            "denied"
        }
        .to_string())
    }

    /// `allowed` for a caller that can list; `allowed-without-list` for one that is allowed but cannot; else `denied`.
    async fn request_list_access(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<String, Error> {
        let caller = self
            .caller(connection, &header)
            .await
            .inspect_err(|e| log("RequestListAccess", e))?;
        let config = read_config(&self.config_path);
        Ok(if can_list(&config, Some(&caller)) {
            "allowed"
        } else if is_allowed(&config, Some(&caller)) {
            "allowed-without-list"
        } else {
            "denied"
        }
        .to_string())
    }

    /// Where the window of this process with this title is: allowed callers only.
    async fn locate(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
        pid: u32,
        title: String,
    ) -> Result<(bool, i32, i32, i32, i32, String), Error> {
        let caller = self
            .caller(connection, &header)
            .await
            .inspect_err(|e| log("Locate", e))?;
        let config = read_config(&self.config_path);
        if !is_allowed(&config, Some(&caller)) {
            return Err(Error::NotAllowed(format!(
                "{} is not allowed to ask where windows are",
                caller.exe
            )));
        }
        Ok(locate(&self.windows(), pid, &title))
    }

    /// Every window, with its title: callers allowed to list only.
    async fn list(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &Connection,
    ) -> Result<String, Error> {
        let caller = self
            .caller(connection, &header)
            .await
            .inspect_err(|e| log("List", e))?;
        let config = read_config(&self.config_path);
        if !can_list(&config, Some(&caller)) {
            return Err(Error::NotAllowed(format!(
                "{} is not allowed to list the windows",
                caller.exe
            )));
        }
        let windows: Vec<serde_json::Value> = self.windows().iter().map(window_json).collect();
        Ok(serde_json::Value::Array(windows).to_string())
    }
}

fn log(method: &str, e: &Error) {
    eprintln!("window-locator-cosmic: {method} failed: {e}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wayland::Rect;

    fn window(id: u64, pid: u32, title: &str, geometry: Option<Rect>) -> Window {
        Window {
            id,
            identifier: format!("id-{id}"),
            pid,
            title: title.into(),
            app_id: "app".into(),
            geometry,
            focused: false,
            minimized: false,
        }
    }
    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn locate_answers_found_with_the_rectangle() {
        let ws = [window(1, 10, "a", Some(rect(1, 2, 3, 4)))];
        assert_eq!(locate(&ws, 10, "a"), (true, 1, 2, 3, 4, "found".into()));
    }

    #[test]
    fn locate_says_why_it_did_not_find() {
        let ws = [
            window(1, 10, "a", None),
            window(2, 20, "x", Some(rect(0, 0, 1, 1))),
            window(3, 20, "x", Some(rect(0, 0, 1, 1))),
        ];
        assert_eq!(
            locate(&ws, 10, "a"),
            (false, 0, 0, 0, 0, "no-geometry".into())
        );
        assert_eq!(
            locate(&ws, 20, "x"),
            (false, 0, 0, 0, 0, "ambiguous".into())
        );
        assert_eq!(locate(&ws, 99, "x"), (false, 0, 0, 0, 0, "none".into()));
    }

    #[test]
    fn a_window_of_the_list_has_the_fields_the_original_has() {
        let mut w = window(7, 42, "T", Some(rect(5, 6, 7, 8)));
        w.focused = true;
        let json = window_json(&w);
        let keys: std::collections::BTreeSet<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for key in [
            "id",
            "pid",
            "title",
            "class",
            "client",
            "x",
            "y",
            "width",
            "height",
            "focused",
            "minimized",
        ] {
            assert!(keys.contains(key), "{key} is in a window of the list");
        }
        assert_eq!(json["id"], 7);
        assert_eq!(json["class"], "app");
        assert_eq!(json["client"], "wayland");
        assert_eq!(json["focused"], true);
        assert_eq!(json["width"], 7);
    }

    #[test]
    fn a_file_is_hashed_and_the_hash_is_kept_until_the_file_changes() {
        let dir = std::env::temp_dir().join(format!("wl-cosmic-hash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("f");
        std::fs::write(&file, b"abc").unwrap();
        let cache = Mutex::new(HashMap::new());
        let path = file.to_str().unwrap();
        // SHA-256("abc")
        assert_eq!(
            hash_file(path, &cache).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        std::fs::write(&file, b"abcd").unwrap();
        assert_eq!(
            hash_file(path, &cache).unwrap(),
            "88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_written_configuration_is_read_back_and_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("wl-cosmic-config-{}", std::process::id()));
        let path = dir.join("sub").join("window-locator.json");
        let caller = Caller {
            exe: "/home/u/a11y-atspi".into(),
            sha256: "a".repeat(64),
        };
        let config = crate::policy::with_allowed(&empty_config(), &caller, true, true);
        write_config(&path, &config).unwrap();
        assert_eq!(read_config(&path), config);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "the file is private");
        assert_eq!(
            mode(path.parent().unwrap()),
            0o700,
            "so is the directory made for it"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_version_1_file_with_a_list_is_understood() {
        assert!(config_is_understood(r#"{"version":1,"allow":[]}"#));
        assert!(config_is_understood(
            r#"{"version":1,"allow":[{"exe":"junk"}]}"#
        ));
        assert!(!config_is_understood(""));
        assert!(!config_is_understood("{{{"));
        assert!(!config_is_understood(r#"{"version":2,"allow":[]}"#));
        assert!(!config_is_understood(r#"{"version":1,"allow":"all"}"#));
    }

    #[test]
    fn a_configuration_that_cannot_be_read_allows_nobody() {
        assert_eq!(
            read_config(Path::new("/nonexistent/window-locator.json")),
            empty_config()
        );
    }
}
