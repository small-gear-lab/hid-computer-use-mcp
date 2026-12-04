//! The decisions behind `input tree` (the accessibility backend's Windows helper): names for UI
//! Automation control types, which element counts as the one asked for, how a tree is cut off. The
//! calls into UI Automation are in `uia`; everything here is plain data and is tested on any system.

use computer_use_core::{Rect, UiNode, UiTree};

/// The longest value or name copied into the tree, in characters. A text field can hold a whole
/// document, and the model needs to recognise an element, not read the file through it.
pub const MAX_TEXT_CHARS: usize = 200;

/// The deepest level read below the starting element. Real UIs stay well under it; it bounds the
/// recursion and a tree that is cyclic through a misbehaving provider.
pub const MAX_DEPTH: u32 = 40;

/// The longest the walk may take; what was read until then is returned, marked truncated.
pub const WALK_BUDGET_SECS: u64 = 20;

/// The role name for a UI Automation control type id (`UIA_*ControlTypeId`, 50000..=50040).
pub fn role_name(control_type: i32) -> String {
    let name = match control_type {
        50000 => "button",
        50001 => "calendar",
        50002 => "check box",
        50003 => "combo box",
        50004 => "edit",
        50005 => "hyperlink",
        50006 => "image",
        50007 => "list item",
        50008 => "list",
        50009 => "menu",
        50010 => "menu bar",
        50011 => "menu item",
        50012 => "progress bar",
        50013 => "radio button",
        50014 => "scroll bar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "status bar",
        50018 => "tab",
        50019 => "tab item",
        50020 => "text",
        50021 => "tool bar",
        50022 => "tool tip",
        50023 => "tree",
        50024 => "tree item",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "data grid",
        50029 => "data item",
        50030 => "document",
        50031 => "split button",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "header item",
        50036 => "table",
        50037 => "title bar",
        50038 => "separator",
        50039 => "semantic zoom",
        50040 => "app bar",
        other => return format!("control({other})"),
    };
    name.to_string()
}

/// A position from UI Automation's bounding rectangle (physical pixels, edges). `None` for an
/// empty or inverted one: UI Automation answers all zeros for an element without a position.
pub fn rect_from_edges(left: i32, top: i32, right: i32, bottom: i32) -> Option<Rect> {
    let width = i64::from(right) - i64::from(left);
    let height = i64::from(bottom) - i64::from(top);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
    })
}

/// The top-level windows the Windows shell itself owns: the taskbar (also on a second monitor), the
/// desktop, and the window behind the desktop icons. They belong to `explorer.exe`, like every
/// File Explorer window.
pub fn is_shell_surface(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Progman" | "WorkerW"
    )
}

/// Whether a top-level window is the one `--app` asks for: its title or the file name of its
/// executable contains the text, ignoring case.
///
/// A shell surface (the taskbar, the desktop) is found by its title only. By the executable name
/// `--app explorer` would stop at the taskbar, the first `explorer.exe` window in UI Automation's
/// order, and never reach the File Explorer window a person means (measured on a real session:
/// the tree it returned was the taskbar's 20 nodes).
pub fn app_matches(needle: &str, title: &str, exe_path: Option<&str>, class: &str) -> bool {
    let needle = needle.to_lowercase();
    if needle.is_empty() {
        return false;
    }
    if title.to_lowercase().contains(&needle) {
        return true;
    }
    if is_shell_surface(class) {
        return false;
    }
    let exe_name = exe_path
        .and_then(|p| p.rsplit(['\\', '/']).next())
        .unwrap_or_default();
    exe_name.to_lowercase().contains(&needle)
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

/// What an element offers, from the UI Automation patterns it supports.
#[derive(Clone, Copy, Debug, Default)]
pub struct Patterns {
    pub invoke: bool,
    pub toggle: bool,
    pub expand_collapse: bool,
    pub selection_item: bool,
    pub scroll: bool,
    /// A value pattern that is not read-only.
    pub settable_value: bool,
}

pub fn action_names(p: Patterns) -> Vec<String> {
    [
        (p.invoke, "invoke"),
        (p.toggle, "toggle"),
        (p.expand_collapse, "expand_collapse"),
        (p.selection_item, "select"),
        (p.scroll, "scroll"),
        (p.settable_value, "set_value"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name.to_string())
    .collect()
}

/// Collects nodes in tree order, parents before children, and stops at `max_nodes`.
pub struct Builder {
    nodes: Vec<UiNode>,
    max_nodes: usize,
    truncated: bool,
}

impl Builder {
    pub fn new(max_nodes: usize) -> Self {
        Self {
            nodes: Vec::new(),
            max_nodes,
            truncated: false,
        }
    }

    pub fn is_full(&self) -> bool {
        self.nodes.len() >= self.max_nodes
    }

    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    /// Adds a node and returns its index, or `None` (and marks the tree truncated) when full.
    pub fn push(&mut self, mut node: UiNode) -> Option<u32> {
        if self.is_full() {
            self.truncated = true;
            return None;
        }
        let index = self.nodes.len() as u32;
        node.index = index;
        self.nodes.push(node);
        Some(index)
    }

    pub fn finish(self) -> UiTree {
        UiTree {
            nodes: self.nodes,
            truncated: self.truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(depth: u32, parent: Option<u32>) -> UiNode {
        UiNode {
            index: 999,
            parent,
            depth,
            role: "button".into(),
            name: None,
            description: None,
            value: None,
            states: vec![],
            actions: vec![],
            bounds: None,
        }
    }

    #[test]
    fn roles_have_names_and_an_unknown_one_says_its_number() {
        assert_eq!(role_name(50000), "button");
        assert_eq!(role_name(50032), "window");
        assert_eq!(role_name(50040), "app bar");
        assert_eq!(role_name(49999), "control(49999)");
        assert_eq!(role_name(50041), "control(50041)");
    }

    #[test]
    fn an_empty_or_inverted_rectangle_is_no_position() {
        assert_eq!(rect_from_edges(0, 0, 0, 0), None);
        assert_eq!(rect_from_edges(10, 10, 10, 50), None);
        assert_eq!(rect_from_edges(50, 10, 10, 50), None);
        assert_eq!(
            rect_from_edges(-100, -20, 300, 30),
            Some(Rect {
                x: -100,
                y: -20,
                width: 400,
                height: 50
            })
        );
        // the widest possible rectangle fits a u32 exactly and does not overflow
        assert_eq!(
            rect_from_edges(i32::MIN, 0, i32::MAX, 1).map(|r| r.width),
            Some(u32::MAX)
        );
    }

    #[test]
    fn an_app_is_found_by_its_title_or_its_executable_name() {
        let exe = Some(r"C:\Windows\System32\notepad.exe");
        assert!(app_matches("NOTE", "Untitled - Notepad", exe, "Notepad"));
        assert!(app_matches("notepad", "Something else", exe, "Notepad"));
        assert!(
            !app_matches("System32", "Something else", exe, "Notepad"),
            "the directory is not the app"
        );
        assert!(!app_matches("calc", "Untitled", exe, "Notepad"));
        assert!(
            !app_matches("", "Untitled", exe, "Notepad"),
            "an empty name matches nothing"
        );
        assert!(app_matches("x", "x", None, "Notepad"));
    }

    #[test]
    fn the_taskbar_is_not_the_explorer_window_but_is_still_found_by_its_title() {
        let exe = Some(r"C:\Windows\explorer.exe");
        // measured: `--app explorer` read the taskbar, because it is an explorer.exe window too
        assert!(!app_matches("explorer", "", exe, "Shell_TrayWnd"));
        assert!(!app_matches("explorer", "", exe, "Shell_SecondaryTrayWnd"));
        assert!(!app_matches("explorer", "", exe, "Progman"));
        assert!(!app_matches("explorer", "", exe, "WorkerW"));
        // the File Explorer window of the same executable is found
        assert!(app_matches("explorer", "Home", exe, "CabinetWClass"));
        // a shell surface can still be asked for by what it is called
        assert!(app_matches("taskbar", "Taskbar", exe, "Shell_TrayWnd"));
        assert!(is_shell_surface("Progman") && !is_shell_surface("CabinetWClass"));
    }

    #[test]
    fn long_text_is_cut_and_empty_text_is_nothing() {
        assert_eq!(limit_text(""), None);
        assert_eq!(limit_text("abc").as_deref(), Some("abc"));
        let long = "あ".repeat(MAX_TEXT_CHARS + 5);
        let cut = limit_text(&long).unwrap();
        assert_eq!(cut.chars().count(), MAX_TEXT_CHARS + 1);
        assert!(cut.ends_with('…'));
        let exact = "a".repeat(MAX_TEXT_CHARS);
        assert_eq!(limit_text(&exact).unwrap(), exact);
    }

    #[test]
    fn actions_follow_the_patterns() {
        assert!(action_names(Patterns::default()).is_empty());
        let all = action_names(Patterns {
            invoke: true,
            toggle: true,
            expand_collapse: true,
            selection_item: true,
            scroll: true,
            settable_value: true,
        });
        assert_eq!(
            all,
            [
                "invoke",
                "toggle",
                "expand_collapse",
                "select",
                "scroll",
                "set_value"
            ]
        );
    }

    #[test]
    fn the_builder_numbers_nodes_and_marks_the_tree_truncated_when_full() {
        let mut b = Builder::new(2);
        assert_eq!(b.push(node(0, None)), Some(0));
        assert_eq!(b.push(node(1, Some(0))), Some(1));
        assert!(b.is_full());
        assert_eq!(b.push(node(1, Some(0))), None);
        let tree = b.finish();
        assert!(tree.truncated);
        assert_eq!(tree.nodes.len(), 2);
        // and it is the shape the server's validation accepts
        tree.validate().unwrap();
    }

    #[test]
    fn a_tree_that_fits_is_not_truncated() {
        let mut b = Builder::new(5);
        b.push(node(0, None));
        let tree = b.finish();
        assert!(!tree.truncated);
    }
}
