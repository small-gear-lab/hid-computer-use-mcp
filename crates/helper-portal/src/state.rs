//! Where the RemoteDesktop restore token is kept: one small file with private permissions.
//!
//! The portal returns a new token every time it restores a session and the old one stops working,
//! so the newest one is written each time, through a temporary file and a rename, so that a crash
//! never leaves a half-written token.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `$XDG_STATE_HOME` or `~/.local/state`, then `hid-computer-use-mcp/portal-restore-token`.
pub fn token_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    token_path_named(env, "portal-restore-token")
}

/// The same directory, another file: the ScreenCast-only session of `capture-portal --screencast` has a token of its
/// own, because a restore token is for one session and is single-use.
pub fn token_path_named(env: impl Fn(&str) -> Option<String>, name: &str) -> Option<PathBuf> {
    let base = env("XDG_STATE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".local").join("state"))
        })?;
    Some(base.join("hid-computer-use-mcp").join(name))
}

pub fn read_token(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let token = text.trim();
    (!token.is_empty()).then(|| token.to_string())
}

#[cfg(unix)]
fn private_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn private_file(path: &Path) -> std::io::Result<fs::File> {
    fs::File::create(path)
}

pub fn write_token(path: &Path, token: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = private_file(&temporary)?;
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_follows_xdg_then_home() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        assert_eq!(
            token_path(env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])).unwrap(),
            PathBuf::from("/s/hid-computer-use-mcp/portal-restore-token")
        );
        assert_eq!(
            token_path(env(&[("HOME", "/h")])).unwrap(),
            PathBuf::from("/h/.local/state/hid-computer-use-mcp/portal-restore-token")
        );
        assert_eq!(token_path(env(&[])), None);
    }

    #[test]
    fn another_token_file_sits_beside_the_first() {
        let env = |k: &str| (k == "HOME").then(|| "/h".to_string());
        assert_eq!(
            token_path_named(env, "screencast-restore-token").unwrap(),
            PathBuf::from("/h/.local/state/hid-computer-use-mcp/screencast-restore-token")
        );
    }

    #[test]
    fn a_token_is_replaced_and_only_the_owner_can_read_it() {
        let dir = std::env::temp_dir().join(format!("portal-token-test-{}", std::process::id()));
        let path = dir.join("nested").join("token");
        assert_eq!(read_token(&path), None);
        write_token(&path, "first").unwrap();
        write_token(&path, "second\n").unwrap();
        assert_eq!(read_token(&path).as_deref(), Some("second"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
