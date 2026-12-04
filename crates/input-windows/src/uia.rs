//! Reads the UI Automation tree for `input tree` (the accessibility backend's Windows helper).
//!
//! What was checked against Microsoft's documentation, and what was not:
//!
//! - Control type ids, pattern ids and the `IsPassword` / `IsOffscreen` / `IsEnabled` /
//!   `HasKeyboardFocus` properties: the ids in `tree::role_name` match the documented tables.
//! - `CurrentBoundingRectangle` is in physical screen pixels (an empty rectangle means nothing is
//!   displayed). That needs this process to be DPI aware, which `win::init` does (per monitor, v2).
//!   The documentation says nothing about mixed-DPI setups, so positions there are unverified.
//! - A client that is not elevated cannot read the UI Automation tree of an elevated window (UIPI),
//!   so that is reported as an error instead of an empty tree.
//! - Reading the value of a password field "may cause an error" (the `IsPassword` property page),
//!   so the value of such an element is never read.
//! - The documentation does not say whether a missing child, sibling or pattern is `S_OK` with a
//!   null pointer or an error; windows-rs turns a null pointer into an error, so both read as "none".
//! - `IsOffscreen` says an element is not on the screen, not that another window is on top of it
//!   (measured: the text area of a Notepad window under a terminal was not `offscreen`). So each
//!   element whose centre is under a window other than the one being read gets the state `covered`
//!   (`win::is_covered`), and `click` by element refuses it.
//!
//! Run on a real Windows session (Notepad, Explorer, Settings, Calculator): see issues #34 and #39.

use std::cell::Cell;
use std::time::{Duration, Instant};

use computer_use_core::{UiNode, UiTree};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationSelectionItemPattern,
    IUIAutomationTogglePattern, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    ToggleState_Indeterminate, ToggleState_Off, ToggleState_On, UIA_ExpandCollapsePatternId,
    UIA_InvokePatternId, UIA_ScrollPatternId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
    UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use crate::tree::{self, Builder, Patterns};
use crate::win;

struct Reader {
    uia: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    deadline: Instant,
    /// The top-level window being read (`0` until it is found, or when it has no window handle:
    /// then nothing is marked `covered`).
    top_level: Cell<usize>,
}

/// The tree of the foreground application, or of the top-level window that `app` names.
pub fn read(app: Option<&str>, max_nodes: usize) -> Result<UiTree, String> {
    unsafe {
        // Already initialised on this thread is fine (S_FALSE); a different mode is reported by the
        // first call that needs COM, so the result is not checked here.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("cannot start UI Automation: {e}"))?;
        let walker = uia
            .ControlViewWalker()
            .map_err(|e| format!("cannot get the control view walker: {e}"))?;
        let reader = Reader {
            uia,
            walker,
            deadline: Instant::now() + Duration::from_secs(tree::WALK_BUDGET_SECS),
            top_level: Cell::new(0),
        };
        let root = match app {
            Some(name) => reader.find_window(name)?,
            None => reader.foreground_window()?,
        };
        reader.refuse_elevated(&root)?;
        let handle = root
            .CurrentNativeWindowHandle()
            .map(|h| h.0 as usize)
            .unwrap_or(0);
        if handle != 0 {
            reader.top_level.set(win::top_level_of(handle));
        }
        let mut builder = Builder::new(max_nodes);
        reader.walk(&root, None, 0, &mut builder);
        Ok(builder.finish())
    }
}

impl Reader {
    unsafe fn foreground_window(&self) -> Result<IUIAutomationElement, String> {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() {
            return Err("no window has the focus (the lock screen, or a switching desktop)".into());
        }
        self.uia
            .ElementFromHandle(hwnd)
            .map_err(|e| format!("cannot read the focused window: {e}"))
    }

    /// The first top-level window whose title or executable name contains `name`.
    unsafe fn find_window(&self, name: &str) -> Result<IUIAutomationElement, String> {
        let desktop = self
            .uia
            .GetRootElement()
            .map_err(|e| format!("cannot read the desktop: {e}"))?;
        let mut next = self.walker.GetFirstChildElement(&desktop).ok();
        while let Some(window) = next {
            let title = window
                .CurrentName()
                .map(|n| n.to_string())
                .unwrap_or_default();
            let path = window
                .CurrentProcessId()
                .ok()
                .and_then(|pid| win::process_path(pid as u32));
            let class = window
                .CurrentClassName()
                .map(|c| c.to_string())
                .unwrap_or_default();
            if tree::app_matches(name, &title, path.as_deref(), &class) {
                return Ok(window);
            }
            next = self.walker.GetNextSiblingElement(&window).ok();
        }
        Err(format!(
            "no top-level window matches {name:?} (by title or executable name)"
        ))
    }

    /// Where a top-level window is drawn, by its window handle: the same rectangle `input windows`
    /// gives. UI Automation's bounding rectangle of the same window includes the invisible resize
    /// border (measured: 7 px on the left, right and bottom of Notepad), so without this the two
    /// tools would place one window differently. `None` for an element that has no window handle.
    unsafe fn frame_bounds(element: &IUIAutomationElement) -> Option<computer_use_core::Rect> {
        let raw = element.CurrentNativeWindowHandle().ok()?.0 as usize;
        if raw == 0 {
            return None;
        }
        win::window_bounds(raw as windows_sys::Win32::Foundation::HWND)
    }

    /// An elevated window cannot be read from a process that is not elevated (UIPI): say so rather
    /// than return a tree that is empty or has only the window's frame.
    unsafe fn refuse_elevated(&self, root: &IUIAutomationElement) -> Result<(), String> {
        let Ok(pid) = root.CurrentProcessId() else {
            return Ok(());
        };
        let target = win::process_elevation(pid as u32);
        let own = win::process_elevation(std::process::id());
        if target == Some(true) && own != Some(true) {
            return Err(
                "that window belongs to an elevated (administrator) process, which a process that is not \
                 elevated cannot read through UI Automation; run the helper elevated, or use the screenshot"
                    .into(),
            );
        }
        Ok(())
    }

    /// Reads `element` and, depth first, its children. Parents come before their children.
    unsafe fn walk(
        &self,
        element: &IUIAutomationElement,
        parent: Option<u32>,
        depth: u32,
        out: &mut Builder,
    ) {
        if Instant::now() >= self.deadline {
            out.mark_truncated();
            return;
        }
        let Some(index) = out.push(self.node(element, parent, depth)) else {
            return;
        };
        if depth >= tree::MAX_DEPTH {
            // Whether it has children is not looked at: a deeper tree is cut, so say so.
            if self.walker.GetFirstChildElement(element).is_ok() {
                out.mark_truncated();
            }
            return;
        }
        let mut child = self.walker.GetFirstChildElement(element).ok();
        while let Some(current) = child {
            if out.is_full() || Instant::now() >= self.deadline {
                out.mark_truncated();
                return;
            }
            self.walk(&current, Some(index), depth + 1, out);
            child = self.walker.GetNextSiblingElement(&current).ok();
        }
    }

    unsafe fn node(
        &self,
        element: &IUIAutomationElement,
        parent: Option<u32>,
        depth: u32,
    ) -> UiNode {
        let control_type = element.CurrentControlType().map(|t| t.0).unwrap_or(0);
        let name = element
            .CurrentName()
            .ok()
            .and_then(|n| tree::limit_text(&n.to_string()));
        // The window the tree starts at is placed as `input windows` places it (what is drawn); the
        // elements below it use UI Automation's own rectangle.
        let bounds = if depth == 0 {
            Self::frame_bounds(element)
        } else {
            None
        }
        .or_else(|| {
            element
                .CurrentBoundingRectangle()
                .ok()
                .and_then(|r| tree::rect_from_edges(r.left, r.top, r.right, r.bottom))
        });

        let mut states = Vec::new();
        if element.CurrentIsEnabled().is_ok_and(|b| !b.as_bool()) {
            states.push("disabled".to_string());
        }
        if element.CurrentIsOffscreen().is_ok_and(|b| b.as_bool()) {
            states.push("offscreen".to_string());
        }
        if element.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()) {
            states.push("focused".to_string());
        }
        // Unknown counts as a password: its value is never read then.
        let password = element
            .CurrentIsPassword()
            .map(|b| b.as_bool())
            .unwrap_or(true);
        if password {
            states.push("password".to_string());
        }

        // A pattern that is not supported is an error or a null pointer, both read as `Err`.
        let has = |id| element.GetCurrentPattern(id).is_ok();
        let toggle = element
            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
            .ok();
        if let Some(state) = toggle.as_ref().and_then(|t| t.CurrentToggleState().ok()) {
            let label = if state == ToggleState_On {
                "checked"
            } else if state == ToggleState_Off {
                "unchecked"
            } else if state == ToggleState_Indeterminate {
                "indeterminate"
            } else {
                "toggle unknown"
            };
            states.push(label.to_string());
        }
        let selection = element
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
            .ok();
        if selection
            .as_ref()
            .and_then(|s| s.CurrentIsSelected().ok())
            .is_some_and(|b| b.as_bool())
        {
            states.push("selected".to_string());
        }
        let value_pattern = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok();
        let settable_value = value_pattern
            .as_ref()
            .and_then(|v| v.CurrentIsReadOnly().ok())
            .is_some_and(|read_only| !read_only.as_bool());
        let value = if password {
            None
        } else {
            value_pattern
                .as_ref()
                .and_then(|v| v.CurrentValue().ok())
                .and_then(|v| tree::limit_text(&v.to_string()))
        };

        let mut node = UiNode {
            index: 0, // set by the builder
            parent,
            depth,
            role: tree::role_name(control_type),
            name,
            description: None,
            value,
            states,
            actions: tree::action_names(Patterns {
                invoke: has(UIA_InvokePatternId),
                toggle: toggle.is_some(),
                expand_collapse: has(UIA_ExpandCollapsePatternId),
                selection_item: selection.is_some(),
                scroll: has(UIA_ScrollPatternId),
                settable_value,
            }),
            bounds,
        };
        // Only an element that is on the screen and has a position can be under another window.
        let top_level = self.top_level.get();
        if top_level != 0 && !node.is_unavailable() {
            if let Some(centre) = node.center() {
                if win::is_covered(centre, top_level) == Some(true) {
                    node.states.push("covered".to_string());
                }
            }
        }
        node
    }
}
