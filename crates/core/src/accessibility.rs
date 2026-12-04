//! The accessibility backend: what the target's UI says about itself (roles, names, states,
//! actions and where each element is), read from the platform's accessibility API (AT-SPI on
//! Linux, UI Automation on Windows).
//!
//! It is the third pillar next to [`crate::CaptureBackend`] (what the screen looks like) and
//! [`crate::InputBackend`] (how input gets there). It only *reads*: an element's bounds are
//! turned into a desktop position, and a click still goes out through the input backend, so
//! every safeguard around input applies to it as before.
//!
//! Bounds are **desktop pixels** (the same space as [`crate::Monitor::rect`]). A helper that
//! reads window-relative coordinates must add the window's position before it answers.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::geometry::{Point, Rect};

/// One element of the UI tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UiNode {
    /// Position in [`UiTree::nodes`]. Stable only within one snapshot.
    pub index: u32,
    /// `index` of the parent; `None` for a root.
    #[serde(default)]
    pub parent: Option<u32>,
    #[serde(default)]
    pub depth: u32,
    /// The platform's role name, lower case where the platform allows (`push button`, `Button`).
    pub role: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// The current value or text, when the element has one and it is safe to show.
    #[serde(default)]
    pub value: Option<String>,
    /// `focused`, `checked`, `disabled`, ... as the platform names them.
    #[serde(default)]
    pub states: Vec<String>,
    /// Names of the actions the element offers (`click`, `press`, `toggle`).
    #[serde(default)]
    pub actions: Vec<String>,
    /// Where the element is, in desktop pixels; `None` when it has no position.
    #[serde(default)]
    pub bounds: Option<Rect>,
}

impl UiNode {
    /// The centre of the element, if it has a non-empty position.
    pub fn center(&self) -> Option<Point> {
        let b = self.bounds?;
        if b.width == 0 || b.height == 0 {
            return None;
        }
        Some(Point {
            x: (i64::from(b.x) + i64::from(b.width) / 2) as i32,
            y: (i64::from(b.y) + i64::from(b.height) / 2) as i32,
        })
    }

    /// Whether the platform reports the element as disabled or not showing, or the helper found
    /// another window on top of it (`covered`, see [`UiNode::is_covered`]).
    pub fn is_unavailable(&self) -> bool {
        self.states.iter().any(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "disabled" | "offscreen" | "hidden" | "covered"
            )
        })
    }

    /// The helper found that the window shown at the element's centre (where `click` clicks) is
    /// another window than the element's own, so a click would go to that window. The accessibility
    /// APIs do not say this themselves: `offscreen` only means "not on the screen", not "under
    /// another window". Only the Windows helper (`input.exe tree`) sets it so far.
    pub fn is_covered(&self) -> bool {
        self.states
            .iter()
            .any(|s| s.eq_ignore_ascii_case("covered"))
    }
}

/// A snapshot of (part of) the UI tree, in tree order, parents before children.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiTree {
    pub nodes: Vec<UiNode>,
    /// The tree had more nodes than were read (`max_nodes`, a depth or time limit).
    #[serde(default)]
    pub truncated: bool,
}

impl UiTree {
    /// Checks the shape a backend must deliver: `nodes[i].index == i` and every parent comes
    /// before its child. A broken tree would make `element_index` name the wrong element, so
    /// it is an error rather than something to repair.
    pub fn validate(&self) -> Result<()> {
        for (i, node) in self.nodes.iter().enumerate() {
            if node.index as usize != i {
                return Err(Error::Backend(format!(
                    "the accessibility tree is malformed: node {i} has index {}",
                    node.index
                )));
            }
            if node.parent.is_some_and(|p| p as usize >= i) {
                return Err(Error::Backend(format!(
                    "the accessibility tree is malformed: node {i} has parent {} that does not come before it",
                    node.parent.unwrap_or_default()
                )));
            }
        }
        Ok(())
    }
}

/// What to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiRequest {
    /// Only the application or window whose name contains this (case-insensitive). `None`
    /// means the application that has the focus.
    pub app: Option<String>,
    /// Stop after this many nodes and mark the tree truncated.
    pub max_nodes: usize,
}

/// Reads the UI tree of the target machine. Implementations may block; the server calls them
/// from a blocking task.
pub trait AccessibilityBackend: Send + Sync {
    fn snapshot(&self, request: &UiRequest) -> Result<UiTree>;
}
