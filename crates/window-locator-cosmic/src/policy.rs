//! The decisions of the window locator, with no compositor and no D-Bus in them, so that they are tested
//! anywhere: who is allowed to ask, what each one may ask, and which window is the one that was asked about.
//!
//! This is a translation of `gnome-shell-extension/window-locator@small-gear-lab.com/policy.js`, function for
//! function (`parseConfig` is `parse_config`, `isAllowed` is `is_allowed`, and so on), and its cases are the
//! cases of `test-policy.js` (see the tests below). What differs from the original:
//!
//! - A window whose process the compositor did not tell has `pid() == 0` (the original gets the same from
//!   Mutter for a window it cannot attribute). `pick_window` is the original, and never matches such a window;
//!   [`pick_window_or_unattributed`] is what the service calls: it falls back to those windows, by title, only
//!   when the process has no window of its own. That is new here (the original's windows always had a process).

use serde::Serialize;
use serde_json::Value;

pub const CONFIG_VERSION: u32 = 1;

/// One program that is allowed: who (`exe`, and `sha256` of the file, or `None` for any file at that path) and
/// whether it may also list every window with its title (`list`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub exe: String,
    pub sha256: Option<String>,
    pub list: bool,
}

/// The configuration file's content (`~/.config/hid-computer-use-mcp/window-locator.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Config {
    pub version: u32,
    pub allow: Vec<Entry>,
}

/// Who is asking: the executable of the calling process, and the SHA-256 of that file (lowercase hex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caller {
    pub exe: String,
    pub sha256: String,
}

pub fn empty_config() -> Config {
    Config {
        version: CONFIG_VERSION,
        allow: Vec::new(),
    }
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The entry that the original calls valid: `exe` an absolute path, `sha256` present (a string of 64 lowercase
/// hex digits, or null; a missing key is not null).
fn valid_entry(e: &Value) -> Option<Entry> {
    let obj = e.as_object()?;
    let exe = obj.get("exe")?.as_str()?;
    if !exe.starts_with('/') {
        return None;
    }
    let sha256 = match obj.get("sha256")? {
        Value::Null => None,
        Value::String(s) if is_hex64(s) => Some(s.clone()),
        _ => return None,
    };
    // `list` is off unless it is exactly `true`
    let list = obj.get("list") == Some(&Value::Bool(true));
    Some(Entry {
        exe: exe.to_string(),
        sha256,
        list,
    })
}

/// The configuration file's text as a configuration. Anything that is not understood is an empty
/// configuration (nobody allowed): a damaged file must never allow more.
///
/// Each entry says who (`exe`, and `sha256` of the file or null for any file at that path) and whether that
/// program may also list every window with its title (`list`, which is off unless it is exactly `true`). The
/// `list_enabled` switch that older files carry is not read: a listing that was on for everybody is not carried
/// over to the entries; each program is asked about again.
pub fn parse_config(text: &str) -> Config {
    let Ok(raw) = serde_json::from_str::<Value>(text) else {
        return empty_config();
    };
    let Some(obj) = raw.as_object() else {
        return empty_config();
    };
    // a JSON number is a double in the original: `1.0` is version 1 there as well
    if obj.get("version").and_then(Value::as_f64) != Some(f64::from(CONFIG_VERSION)) {
        return empty_config();
    }
    let Some(allow) = obj.get("allow").and_then(Value::as_array) else {
        return empty_config();
    };
    Config {
        version: CONFIG_VERSION,
        allow: allow.iter().filter_map(valid_entry).collect(),
    }
}

/// Where the caller's entry is, if it has one. A caller that is `None`, or whose executable is gone from disk
/// (`/proc/<pid>/exe` says "(deleted)"), has none.
fn entry_index(config: &Config, caller: Option<&Caller>) -> Option<usize> {
    let caller = caller?;
    if caller.exe.ends_with(" (deleted)") {
        return None;
    }
    config
        .allow
        .iter()
        .position(|e| e.exe == caller.exe && e.sha256.as_ref().is_none_or(|h| *h == caller.sha256))
}

/// Whether the caller (its executable, and the SHA-256 of that file) is allowed. An entry with a hash allows
/// exactly that file; an entry with `sha256: None` allows whatever file is at that path (the weaker choice:
/// rebuilding the program does not ask again, replacing it does not either).
/// A caller whose executable is gone from disk (`/proc/<pid>/exe` says "(deleted)") is not allowed.
pub fn is_allowed(config: &Config, caller: Option<&Caller>) -> bool {
    entry_index(config, caller).is_some()
}

/// Whether the caller is allowed and its entry also lets it list every window.
pub fn can_list(config: &Config, caller: Option<&Caller>) -> bool {
    entry_index(config, caller).is_some_and(|i| config.allow[i].list)
}

/// The configuration with the caller allowed (replacing an earlier entry for the same executable).
pub fn with_allowed(config: &Config, caller: &Caller, pin_hash: bool, list: bool) -> Config {
    let mut allow: Vec<Entry> = config
        .allow
        .iter()
        .filter(|e| e.exe != caller.exe)
        .cloned()
        .collect();
    allow.push(Entry {
        exe: caller.exe.clone(),
        sha256: pin_hash.then(|| caller.sha256.clone()),
        list,
    });
    Config {
        version: config.version,
        allow,
    }
}

/// The configuration with the listing allowed for a caller that is already allowed. A caller that is not
/// allowed gets nothing from this: the listing is never a way in.
pub fn with_list_allowed(config: &Config, caller: &Caller) -> Config {
    let Some(index) = entry_index(config, Some(caller)) else {
        return config.clone();
    };
    let mut allow = config.allow.clone();
    allow[index].list = true;
    Config {
        version: config.version,
        allow,
    }
}

/// Whether the name AT-SPI gives a window is that window's title with something added after " - ": Chrome adds
/// the profile name ("Chatwork - Google Chrome" is "Chatwork - Google Chrome - Marie" in AT-SPI). A title that
/// is empty is not a prefix of anything.
pub fn title_with_suffix(window_title: &str, atspi_title: &str) -> bool {
    !window_title.is_empty()
        && atspi_title
            .strip_prefix(window_title)
            .is_some_and(|rest| rest.starts_with(" - "))
}

/// A window as far as choosing one is concerned.
pub trait Candidate {
    /// The process that owns the window; 0 when the compositor did not say.
    fn pid(&self) -> u32;
    fn title(&self) -> &str;
}

/// What `pick_window` found.
#[derive(Debug, PartialEq, Eq)]
pub enum Pick<'a, W> {
    /// The process has no window.
    None,
    Found(&'a W),
    /// The process has windows, none can be chosen.
    Ambiguous,
}

impl<W> Pick<'_, W> {
    /// The word the D-Bus answer carries in `detail` (`found`, `none`, `ambiguous`), as in the original.
    pub fn kind(&self) -> &'static str {
        match self {
            Pick::None => "none",
            Pick::Found(_) => "found",
            Pick::Ambiguous => "ambiguous",
        }
    }
}

/// Which of `windows` is the one the caller means. The caller knows a process and a title (from AT-SPI). One
/// window of that process is it; several are told apart by the title, and only when the title picks out exactly
/// one: the same title, or else the one that the AT-SPI name is the title plus " - suffix" of (the profile name
/// Chrome adds). Anything else is "ambiguous" (the process has windows, none can be chosen) or "none" (it has
/// none): never a guess.
pub fn pick_window<'a, W: Candidate>(windows: &'a [W], pid: u32, title: &str) -> Pick<'a, W> {
    let of_process: Vec<&W> = windows.iter().filter(|w| w.pid() == pid).collect();
    pick_by_title(&of_process, title)
}

fn pick_by_title<'a, W: Candidate>(of_process: &[&'a W], title: &str) -> Pick<'a, W> {
    match of_process {
        [] => return Pick::None,
        [only] => return Pick::Found(only),
        _ => {}
    }
    let titled: Vec<&&W> = of_process.iter().filter(|w| w.title() == title).collect();
    if let [one] = titled.as_slice() {
        return Pick::Found(**one);
    }
    if titled.is_empty() {
        let with_suffix: Vec<&&W> = of_process
            .iter()
            .filter(|w| title_with_suffix(w.title(), title))
            .collect();
        if let [one] = with_suffix.as_slice() {
            return Pick::Found(**one);
        }
    }
    Pick::Ambiguous
}

/// [`pick_window`], and when the process has no window of its own, the windows whose process the compositor
/// did not tell (pid 0: an X11 window without `_NET_WM_PID`, a compositor that does not send the pid), by the
/// same rules; there the title is all there is to go on, so even a single such window is chosen only when its
/// title is the caller's (or the caller's with " - suffix" added). Not new in kind: still never a guess.
pub fn pick_window_or_unattributed<'a, W: Candidate>(
    windows: &'a [W],
    pid: u32,
    title: &str,
) -> Pick<'a, W> {
    let own = pick_window(windows, pid, title);
    if !matches!(own, Pick::None) {
        return own;
    }
    let unattributed: Vec<&W> = windows.iter().filter(|w| w.pid() == 0).collect();
    if unattributed.is_empty() {
        return Pick::None;
    }
    let titled: Vec<&&W> = unattributed.iter().filter(|w| w.title() == title).collect();
    if let [one] = titled.as_slice() {
        return Pick::Found(**one);
    }
    if titled.is_empty() {
        let with_suffix: Vec<&&W> = unattributed
            .iter()
            .filter(|w| title_with_suffix(w.title(), title))
            .collect();
        if let [one] = with_suffix.as_slice() {
            return Pick::Found(**one);
        }
    }
    Pick::Ambiguous
}

#[cfg(test)]
mod tests {
    //! The cases of `test-policy.js`, in its order and under its names (each `assert!` message is the name of the
    //! case there), then the cases of what is new here.
    use super::*;

    fn a() -> String {
        "a".repeat(64)
    }
    fn b() -> String {
        "b".repeat(64)
    }
    fn helper() -> Caller {
        Caller {
            exe: "/home/u/a11y-atspi".into(),
            sha256: a(),
        }
    }
    fn caller(exe: &str, sha256: String) -> Caller {
        Caller {
            exe: exe.into(),
            sha256,
        }
    }
    fn with_hash(c: &Caller, sha256: String) -> Caller {
        Caller {
            exe: c.exe.clone(),
            sha256,
        }
    }

    #[derive(Debug, PartialEq, Eq)]
    struct W {
        pid: u32,
        title: &'static str,
    }
    impl Candidate for W {
        fn pid(&self) -> u32 {
            self.pid
        }
        fn title(&self) -> &str {
            self.title
        }
    }
    fn w(pid: u32, title: &'static str) -> W {
        W { pid, title }
    }

    // --- parsing: a damaged file never allows more
    #[test]
    fn parsing_a_damaged_file_never_allows_more() {
        assert_eq!(
            parse_config(""),
            empty_config(),
            "empty text is the empty configuration"
        );
        assert!(parse_config("{{{").allow.is_empty(), "not JSON is empty");
        assert!(
            parse_config(r#"{"version":2,"allow":[{"exe":"/x","sha256":null}]}"#)
                .allow
                .is_empty(),
            "wrong version is empty"
        );
        assert!(
            parse_config(r#"{"version":1,"allow":"all"}"#)
                .allow
                .is_empty(),
            "allow that is not a list is empty"
        );
        let parsed = parse_config(
            &serde_json::json!({"version": 1, "allow": [
                {"exe": "/ok", "sha256": a()},
                {"exe": "/path-only", "sha256": null, "list": true},
                {"exe": "relative", "sha256": a()},
                {"exe": "/short", "sha256": "abc"},
                {"exe": 5, "sha256": a()},
                null,
            ]})
            .to_string(),
        );
        assert_eq!(parsed.allow.len(), 2, "only well-formed entries are kept");
        assert!(
            !parsed.allow[0].list,
            "list is off when the entry does not say"
        );
        assert!(parsed.allow[1].list, "list is read");
        assert!(
            !parse_config(r#"{"version":1,"allow":[{"exe":"/x","sha256":null,"list":"yes"}]}"#)
                .allow[0]
                .list,
            "list must be exactly true"
        );
        let legacy = parse_config(
            r#"{"version":1,"list_enabled":true,"allow":[{"exe":"/x","sha256":null}]}"#,
        );
        assert!(
            !legacy.allow[0].list
                && !serde_json::to_string(&legacy)
                    .unwrap()
                    .contains("list_enabled"),
            "the old global list_enabled is not carried over to the entries"
        );
    }

    // --- who is allowed
    #[test]
    fn who_is_allowed() {
        let h = helper();
        let pinned = with_allowed(&empty_config(), &h, true, false);
        assert!(is_allowed(&pinned, Some(&h)), "an allowed build is allowed");
        assert!(
            !is_allowed(&pinned, Some(&with_hash(&h, b()))),
            "a rebuilt file at the same path is not"
        );
        assert!(
            !is_allowed(&pinned, Some(&caller("/home/u/other", a()))),
            "another path is not"
        );
        assert!(
            !is_allowed(&empty_config(), Some(&h)),
            "nobody is allowed by default"
        );
        let path_only = with_allowed(&empty_config(), &h, false, false);
        assert!(
            is_allowed(&path_only, Some(&with_hash(&h, b()))),
            "a path-only entry allows any build at that path"
        );
        assert!(
            !is_allowed(&path_only, Some(&caller("/tmp/a11y-atspi", a()))),
            "but not another path"
        );
        assert!(
            !is_allowed(
                &path_only,
                Some(&caller("/home/u/a11y-atspi (deleted)", a()))
            ),
            "an executable deleted from disk is not allowed"
        );
        // `null` and `{}` in the original: no caller, and a caller without an executable
        assert!(
            !is_allowed(&pinned, None) && !is_allowed(&pinned, Some(&caller("", String::new()))),
            "no caller is not allowed"
        );
        assert_eq!(
            with_allowed(&pinned, &with_hash(&h, b()), true, false)
                .allow
                .len(),
            1,
            "allowing again replaces the entry"
        );
        assert_eq!(
            with_allowed(&pinned, &caller("/x/y", b()), true, false)
                .allow
                .len(),
            2,
            "allowing keeps the other entries"
        );
    }

    // --- who may list the windows
    #[test]
    fn who_may_list_the_windows() {
        let h = helper();
        let pinned = with_allowed(&empty_config(), &h, true, false);
        let listing = with_allowed(&empty_config(), &h, true, true);
        assert!(
            can_list(&listing, Some(&h)),
            "an entry made with the listing ticked can list"
        );
        assert!(
            !can_list(&pinned, Some(&h)),
            "an entry made without it cannot"
        );
        assert!(
            is_allowed(&pinned, Some(&h)) && !can_list(&pinned, Some(&h)),
            "allowed does not mean list"
        );
        assert!(
            !can_list(&listing, Some(&with_hash(&h, b()))),
            "a file that does not match the hash cannot list"
        );
        assert!(
            !can_list(&empty_config(), Some(&h)) && !can_list(&listing, None),
            "nobody can list by default"
        );
        assert!(
            !can_list(
                &with_allowed(&empty_config(), &caller("/x/y", a()), false, true),
                Some(&caller("/x/y (deleted)", a()))
            ),
            "an executable deleted from disk cannot list"
        );
        let upgraded = with_list_allowed(&pinned, &h);
        assert!(
            can_list(&upgraded, Some(&h)),
            "allowing the listing later turns it on for that entry"
        );
        assert!(
            !is_allowed(&upgraded, Some(&with_hash(&h, b()))),
            "and keeps the hash"
        );
        let two = with_allowed(&pinned, &caller("/x/y", b()), true, false);
        assert!(
            !can_list(&with_list_allowed(&two, &caller("/x/y", b())), Some(&h)),
            "and leaves the other entries as they were"
        );
        assert_eq!(
            with_list_allowed(&pinned, &caller("/x/y", b())),
            pinned,
            "the listing is never a way in for a caller that is not allowed"
        );
        assert!(
            !can_list(&with_allowed(&listing, &h, true, false), Some(&h)),
            "allowing again without the box ticked takes the listing away"
        );
    }

    // --- which window
    #[test]
    fn which_window() {
        let windows = [
            w(10, "one"),
            w(20, "only"),
            w(30, "same"),
            w(30, "same"),
            w(40, "x"),
            w(40, "y"),
        ];
        let title_of = |p: Pick<'_, W>| match p {
            Pick::Found(w) => Some(w.title),
            _ => None,
        };
        assert_eq!(
            title_of(pick_window(&windows, 20, "whatever")),
            Some("only"),
            "a process with one window: that window"
        );
        assert_eq!(
            title_of(pick_window(&windows, 40, "y")),
            Some("y"),
            "several windows: the title decides"
        );
        assert_eq!(
            pick_window(&windows, 30, "same").kind(),
            "ambiguous",
            "two with the same title is ambiguous"
        );
        assert_eq!(
            pick_window(&windows, 40, "zzz").kind(),
            "ambiguous",
            "a title that matches none is ambiguous"
        );
        assert_eq!(
            pick_window(&windows, 99, "one").kind(),
            "none",
            "a process with no window is none"
        );
        assert_eq!(
            title_of(pick_window(&windows, 10, "only")),
            Some("one"),
            "the pid decides before the title"
        );
    }

    // --- the name AT-SPI gives has something added after " - " (Chrome adds the profile name)
    #[test]
    fn the_name_at_spi_gives_has_something_added_after_a_dash() {
        let chrome = [
            w(50, "Chatwork - Google Chrome"),
            w(50, "Sheet - Google Chrome"),
            w(50, "Drive - Google Chrome"),
        ];
        let title_of = |p: Pick<'_, W>| match p {
            Pick::Found(w) => Some(w.title),
            _ => None,
        };
        assert_eq!(
            title_of(pick_window(&chrome, 50, "Sheet - Google Chrome - Marie")),
            Some("Sheet - Google Chrome"),
            "a title with the profile name added picks its window"
        );
        assert_eq!(
            title_of(pick_window(&chrome, 50, "Drive - Google Chrome")),
            Some("Drive - Google Chrome"),
            "the exact title still wins"
        );
        assert_eq!(
            pick_window(&chrome, 50, "Other - Google Chrome - Marie").kind(),
            "ambiguous",
            "a name that is the title of none and the prefix of none is ambiguous"
        );
        assert_eq!(
            pick_window(
                &[w(60, "A - Chrome"), w(60, "A - Chrome")],
                60,
                "A - Chrome - Marie"
            )
            .kind(),
            "ambiguous",
            "two windows with the same title are still ambiguous with a suffix"
        );
        assert_eq!(
            pick_window(&[w(70, "A"), w(70, "A - B")], 70, "A - B - Marie").kind(),
            "ambiguous",
            "two titles that are prefixes of the name are ambiguous, not a guess"
        );
        assert!(
            !title_with_suffix("Chat", "Chatwork - Google Chrome")
                && title_with_suffix("Chat", "Chat - Chrome"),
            "a prefix needs the \" - \" after it"
        );
        assert!(
            !title_with_suffix("", " - x") && !title_with_suffix("", ""),
            "an empty title is not a prefix of anything"
        );
        assert!(
            !title_with_suffix("A", "A"),
            "an exact match is not a \"suffix\" case"
        );
    }

    // --- new here: windows whose process the compositor did not tell
    #[test]
    fn windows_without_a_process_are_chosen_by_title_only_when_the_process_has_none() {
        let title_of = |p: Pick<'_, W>| match p {
            Pick::Found(w) => Some(w.title),
            _ => None,
        };
        let windows = [w(10, "mine"), w(0, "x11 a"), w(0, "x11 b")];
        assert_eq!(
            title_of(pick_window_or_unattributed(&windows, 10, "mine")),
            Some("mine"),
            "a process with a window of its own gets that window"
        );
        assert_eq!(
            title_of(pick_window_or_unattributed(&windows, 99, "x11 b")),
            Some("x11 b"),
            "a process with none gets the unattributed window of its title"
        );
        assert_eq!(
            title_of(pick_window_or_unattributed(&windows, 99, "x11 b - Marie")),
            Some("x11 b"),
            "or the one whose title it is the prefix of, with the suffix added"
        );
        assert_eq!(
            pick_window_or_unattributed(&windows, 99, "other").kind(),
            "ambiguous",
            "a title that picks none of them is ambiguous, not a guess"
        );
        assert_eq!(
            pick_window_or_unattributed(&[w(0, "same"), w(0, "same")], 99, "same").kind(),
            "ambiguous",
            "two unattributed windows with the title are ambiguous"
        );
        assert_eq!(
            pick_window_or_unattributed(&[w(0, "only")], 99, "not it").kind(),
            "ambiguous",
            "a single unattributed window is not taken for any title"
        );
        assert_eq!(
            pick_window_or_unattributed(&[w(10, "mine")], 99, "mine").kind(),
            "none",
            "no unattributed window at all is none"
        );
        assert_eq!(
            pick_window_or_unattributed(&[w(10, "a"), w(10, "b"), w(0, "a")], 10, "a").kind(),
            "found",
            "the process's own windows are decided first"
        );
    }
}
