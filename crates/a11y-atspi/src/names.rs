//! The words of the tree: AT-SPI's state names turned into the vocabulary the server and the model use.
//!
//! The names come from `atspi::State` (`{:?}`: `Sensitive`, `Showing`, `Focused`, ...), passed in as
//! strings, so this is tested without the bus. The vocabulary matches the Windows helper: `disabled`,
//! `offscreen`, `focused`, `checked`, `selected`, `expanded`, `collapsed`, `editable`, `password`.

/// The longest value or name copied into the tree, in characters.
pub const MAX_TEXT_CHARS: usize = 200;

/// A role name as AT-SPI writes it (`push button`, `frame`), which is already lower case.
pub fn role(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        "unknown".to_string()
    } else {
        name.to_lowercase()
    }
}

/// `disabled` and `offscreen` are what the server refuses to click, so they are reported when AT-SPI
/// says the object cannot respond (neither `Sensitive` nor `Enabled`) or is not on screen (no
/// `Showing`); the others only say what the element is.
pub fn states(raw: &[&str], role_name: &str) -> Vec<String> {
    let has = |name: &str| raw.contains(&name);
    let mut out = Vec::new();
    if !(has("Sensitive") || has("Enabled")) {
        out.push("disabled");
    }
    if !has("Showing") {
        out.push("offscreen");
    }
    if has("Iconified") {
        out.push("minimized");
    }
    for (state, word) in [
        ("Focused", "focused"),
        ("Active", "active"),
        ("Checked", "checked"),
        ("Pressed", "pressed"),
        ("Selected", "selected"),
        ("Expanded", "expanded"),
        ("Collapsed", "collapsed"),
        ("Editable", "editable"),
        ("Modal", "modal"),
        ("Busy", "busy"),
        ("Required", "required"),
    ] {
        if has(state) {
            out.push(word);
        }
    }
    if is_password(role_name) {
        out.push("password");
    }
    out.into_iter().map(String::from).collect()
}

/// A password field: its content is never read.
pub fn is_password(role_name: &str) -> bool {
    role_name.trim().eq_ignore_ascii_case("password text")
}

/// At most [`MAX_TEXT_CHARS`] characters; an empty text is `None`.
pub fn limit_text(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(MAX_TEXT_CHARS).collect();
    Some(if chars.next().is_some() {
        format!("{kept}…")
    } else {
        kept
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_is_kept_as_atspi_names_it_and_an_empty_one_is_unknown() {
        assert_eq!(role("push button"), "push button");
        assert_eq!(role(" Frame "), "frame");
        assert_eq!(role(""), "unknown");
    }

    #[test]
    fn an_element_that_cannot_respond_or_is_not_on_screen_says_so() {
        let ok = states(
            &["Sensitive", "Enabled", "Showing", "Visible"],
            "push button",
        );
        assert!(ok.is_empty(), "{ok:?}");
        assert_eq!(states(&["Showing"], "push button"), ["disabled"]);
        assert_eq!(states(&["Enabled"], "label"), ["offscreen"]);
        assert_eq!(
            states(&["Visible", "Iconified"], "frame"),
            ["disabled", "offscreen", "minimized"]
        );
    }

    #[test]
    fn what_an_element_is_comes_out_in_the_shared_words() {
        let all = states(
            &[
                "Sensitive",
                "Showing",
                "Focused",
                "Active",
                "Checked",
                "Selected",
                "Expanded",
                "Editable",
                "Modal",
            ],
            "check box",
        );
        assert_eq!(
            all,
            ["focused", "active", "checked", "selected", "expanded", "editable", "modal"]
        );
        assert_eq!(
            states(
                &["Sensitive", "Showing", "Collapsed", "Pressed"],
                "toggle button"
            ),
            ["pressed", "collapsed"]
        );
    }

    #[test]
    fn a_password_field_is_marked_and_its_role_is_recognised_in_any_case() {
        assert!(is_password("password text"));
        assert!(is_password("Password Text"));
        assert!(!is_password("text"));
        assert!(
            states(&["Sensitive", "Showing", "Editable"], "password text")
                .contains(&"password".to_string())
        );
    }

    #[test]
    fn long_text_is_cut_and_empty_text_is_nothing() {
        assert_eq!(limit_text(""), None);
        assert_eq!(limit_text("abc").as_deref(), Some("abc"));
        let long = "あ".repeat(MAX_TEXT_CHARS + 3);
        let cut = limit_text(&long).unwrap();
        assert_eq!(cut.chars().count(), MAX_TEXT_CHARS + 1);
        assert!(cut.ends_with('…'));
    }
}
