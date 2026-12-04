//! The thin layer that talks to Windows. All decisions are made in `plan`.

use std::mem::size_of;

use computer_use_core::{MouseButton, Point, Rect};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HWND, POINT};
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, SendMessageTimeoutW,
    GUITHREADINFO, SMTO_ABORTIFHUNG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, WM_IME_CONTROL,
};

use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Threading::OpenProcessToken;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, WindowFromPoint, GA_ROOT};

use windows_sys::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, GWL_EXSTYLE,
    GW_OWNER,
};

use crate::plan::Event;
use crate::toplevel::{self, Facts};

/// Makes coordinates physical pixels on every monitor, whatever its scaling.
pub fn init() {
    // Fails harmlessly if the awareness was already set.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn virtual_desktop() -> Rect {
    unsafe {
        Rect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32,
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32,
        }
    }
}

pub fn cursor() -> Result<Point, String> {
    let mut p = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut p) } == 0 {
        return Err(format!("GetCursorPos failed (error {})", unsafe {
            GetLastError()
        }));
    }
    Ok(Point { x: p.x, y: p.y })
}

fn mouse(flags: u32, data: i32, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn keyboard(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn to_input(event: Event) -> INPUT {
    match event {
        Event::MoveAbsolute { x, y } => mouse(
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
            0,
            x as i32,
            y as i32,
        ),
        Event::Button { button, down } => {
            let flag = match (button, down) {
                (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            };
            mouse(flag, 0, 0, 0)
        }
        Event::WheelVertical(delta) => mouse(MOUSEEVENTF_WHEEL, delta, 0, 0),
        Event::WheelHorizontal(delta) => mouse(MOUSEEVENTF_HWHEEL, delta, 0, 0),
        Event::Key { vk, extended, down } => {
            let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
            let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            keyboard(vk, scan, flags)
        }
        Event::Unicode { unit, down } => keyboard(
            0,
            unit,
            KEYEVENTF_UNICODE | if down { 0 } else { KEYEVENTF_KEYUP },
        ),
    }
}

pub fn send(events: &[Event]) -> Result<(), String> {
    if events.is_empty() {
        return Ok(());
    }
    let inputs: Vec<INPUT> = events.iter().copied().map(to_input).collect();
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if sent as usize != inputs.len() {
        return Err(format!(
            "SendInput sent {sent} of {} events (error {}); the input may be blocked, e.g. by an elevated window",
            inputs.len(),
            unsafe { GetLastError() }
        ));
    }
    Ok(())
}

/// What is known about the window that has the keyboard focus.
pub struct Foreground {
    pub pid: u32,
    /// Full path of the executable, `None` if it cannot be read (an elevated process, for example).
    pub path: Option<String>,
    pub title: String,
    /// The process runs with administrator rights (`None` when that cannot be told).
    pub elevated: Option<bool>,
}

/// The foreground window, or `None` when there is none (the lock screen, a switching desktop).
pub fn foreground() -> Option<Foreground> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);

        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..copied]);

        Some(Foreground {
            pid,
            path: process_path(pid),
            elevated: process_elevation(pid),
            title,
        })
    }
}

/// The input method editor's state for the window that has the keyboard focus.
pub struct Ime {
    /// The IME is on (typing makes Japanese, not Latin letters).
    pub open: bool,
    /// The IME's conversion mode bits (`IME_CMODE_*`: 0x1 native, 0x2 katakana, 0x8 full shape, ...);
    /// `None` when the state came from the taskbar indicator, which has no such bits.
    pub conversion: Option<u32>,
    /// Where the state came from: "imm" (the classic IME interface) or "indicator" (the taskbar's picture).
    pub source: &'static str,
}

/// `WM_IME_CONTROL` requests (`IMC_*`).
const IMC_GETCONVERSIONMODE: usize = 0x0001;
const IMC_GETOPENSTATUS: usize = 0x0005;

/// The IME state of the foreground window, asked of the window's default IME window, which works from
/// another process. `None` when there is no foreground window, it has no IME, or the IME does not answer
/// (some modern apps keep their own state and leave this window silent). Also `None` when the window that
/// has the keyboard focus is of a kind that takes its input through TSF only (`plan::ime_unreadable`): the
/// classic interface answers "off" for those whatever the IME is doing, which is worse than no answer.
pub fn ime() -> Option<Ime> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        let focus = if GetGUIThreadInfo(thread, &mut info) != 0 {
            info.hwndFocus
        } else {
            std::ptr::null_mut()
        };
        for window in [hwnd, focus] {
            if !window.is_null() && crate::plan::ime_unreadable(&class_name(window)) {
                return crate::indicator::open().map(|open| Ime {
                    open,
                    conversion: None,
                    source: "indicator",
                });
            }
        }
        let ime_window = ImmGetDefaultIMEWnd(hwnd);
        if ime_window.is_null() {
            return None;
        }
        let ask = |request: usize| -> Option<usize> {
            let mut answer = 0usize;
            let sent = SendMessageTimeoutW(
                ime_window,
                WM_IME_CONTROL,
                request,
                0,
                SMTO_ABORTIFHUNG,
                300,
                &mut answer,
            );
            (sent != 0).then_some(answer)
        };
        Some(Ime {
            open: ask(IMC_GETOPENSTATUS)? != 0,
            conversion: Some(ask(IMC_GETCONVERSIONMODE)? as u32),
            source: "imm",
        })
    }
}

/// A top-level window, as `input windows` prints it.
pub struct TopLevel {
    pub id: u64,
    pub pid: u32,
    pub title: String,
    pub path: Option<String>,
    pub class: String,
    /// Where it is, in desktop pixels; `None` when neither rectangle could be read, and for a
    /// minimized window (it is not anywhere on screen).
    pub bounds: Option<Rect>,
    pub focused: bool,
    pub minimized: bool,
    pub elevated: Option<bool>,
}

unsafe extern "system" fn collect(window: HWND, list: isize) -> i32 {
    // SAFETY: `list` is the `&mut Vec<HWND>` that `top_level_windows` passed in.
    let list = &mut *(list as *mut Vec<HWND>);
    list.push(window);
    1 // TRUE: go on to the next window
}

fn window_title(window: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(window).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let copied = GetWindowTextW(window, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&buf[..copied])
    }
}

/// The window's rectangle in desktop pixels. The extended frame bounds are preferred (what is
/// drawn, without the invisible resize border `GetWindowRect` includes); the documentation does not
/// say whether they are physical pixels for a DPI-aware process or exclude that border, so this was
/// checked on a real session (a 125 % monitor above and to the right of a 100 % one): they are
/// physical pixels and lie on the visible frame. `GetWindowRect` is the fallback.
pub fn window_bounds(window: HWND) -> Option<Rect> {
    unsafe {
        let mut rect = std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>();
        let framed = DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut rect as *mut windows_sys::Win32::Foundation::RECT).cast(),
            std::mem::size_of::<windows_sys::Win32::Foundation::RECT>() as u32,
        ) == 0;
        if !framed && GetWindowRect(window, &mut rect) == 0 {
            return None;
        }
        let (width, height) = (
            i64::from(rect.right) - i64::from(rect.left),
            i64::from(rect.bottom) - i64::from(rect.top),
        );
        if width <= 0 || height <= 0 {
            return None;
        }
        Some(Rect {
            x: rect.left,
            y: rect.top,
            width: u32::try_from(width).ok()?,
            height: u32::try_from(height).ok()?,
        })
    }
}

/// The top-level window that `window` belongs to (itself, when it is one already). `0` when it
/// cannot be told.
pub fn top_level_of(window: usize) -> usize {
    unsafe { GetAncestor(window as HWND, GA_ROOT) as usize }
}

/// Whether the window shown at `point` (desktop pixels) belongs to another top-level window than
/// `top_level`, that is, whether something else is on top of that point. `None` when nothing can
/// be said (no window is found there).
///
/// `WindowFromPoint` does not return a hidden or disabled window, and it looks through a window
/// that is transparent to the mouse; both are right here: what it names is what a click would hit.
pub fn is_covered(point: Point, top_level: usize) -> Option<bool> {
    unsafe {
        let hit = WindowFromPoint(POINT {
            x: point.x,
            y: point.y,
        });
        if hit.is_null() {
            return None;
        }
        let root = GetAncestor(hit, GA_ROOT);
        if root.is_null() {
            return None;
        }
        Some(root as usize != top_level)
    }
}

/// The top-level windows a person would call windows, in the order `EnumWindows` gives them (the
/// documentation does not say that this is the z-order).
pub fn top_level_windows() -> Vec<TopLevel> {
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect), (&mut all as *mut Vec<HWND>) as isize);
    }
    let foreground = unsafe { GetForegroundWindow() };
    all.into_iter()
        .filter_map(|window| unsafe {
            let title = window_title(window);
            let mut cloaked = 0u32;
            // A failure (an old system without the attribute) leaves 0: not cloaked.
            DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            let class = class_name(window);
            let owned = !GetWindow(window, GW_OWNER).is_null();
            let facts = Facts {
                visible: IsWindowVisible(window) != 0,
                cloaked: cloaked != 0,
                ex_style: GetWindowLongW(window, GWL_EXSTYLE) as u32,
                has_title: !title.is_empty(),
                sub_surface: toplevel::is_wslg_sub_surface(&class, &title, owned),
            };
            if !toplevel::listed(facts) {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, &mut pid);
            let minimized = IsIconic(window) != 0;
            Some(TopLevel {
                id: window as usize as u64,
                pid,
                title,
                path: process_path(pid),
                class,
                bounds: toplevel::reported_bounds(minimized, window_bounds(window)),
                focused: window == foreground,
                minimized,
                elevated: process_elevation(pid),
            })
        })
        .collect()
}

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let len =
        unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..len])
}

pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Whether a process runs with administrator rights: `Some(true)` or `Some(false)`, `None` when that
/// cannot be told. A token that cannot be opened because access is denied counts as elevated: only a
/// process with higher rights than this one (or another user's) keeps its token from being read.
pub fn process_elevation(pid: u32) -> Option<bool> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut token = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let denied = opened == 0 && GetLastError() == ERROR_ACCESS_DENIED;
        CloseHandle(process);
        if opened == 0 {
            return denied.then_some(true);
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut length = 0u32;
        let got = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        );
        CloseHandle(token);
        (got != 0).then_some(elevation.TokenIsElevated != 0)
    }
}

/// Windows drops input that a process sends to a window of a process with higher rights (UIPI), and
/// `SendInput` does not say so: it reports success. This looks for that case before anything is sent and
/// returns what to tell the caller, or `None` when the input can go ahead. Keys go to the window that
/// has the focus; a button or the wheel goes to the window under the pointer.
pub fn unreachable_target(events: &[Event]) -> Option<String> {
    if process_elevation(std::process::id()) == Some(true) {
        return None; // this program has administrator rights itself
    }
    let keys = events
        .iter()
        .any(|e| matches!(e, Event::Key { .. } | Event::Unicode { .. }));
    let pointer = events.iter().any(|e| {
        matches!(
            e,
            Event::Button { .. } | Event::WheelVertical(_) | Event::WheelHorizontal(_)
        )
    });
    let advice =
        "Windows drops input sent from this program to it without an error, so nothing was sent. \
                  Input from the USB HID device reaches it: choose that input backend (`via`).";
    if keys {
        if let Some(window) = foreground() {
            if window.elevated == Some(true) {
                return Some(format!(
                    "the window that has the keyboard focus ({:?}) runs with administrator rights. {advice}",
                    window.title
                ));
            }
        }
    }
    if pointer {
        let at = cursor().ok()?;
        let window = unsafe { WindowFromPoint(POINT { x: at.x, y: at.y }) };
        if !window.is_null() {
            let top = unsafe { GetAncestor(window, GA_ROOT) };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(if top.is_null() { window } else { top }, &mut pid) };
            if process_elevation(pid) == Some(true) {
                return Some(format!(
                    "the window under the pointer runs with administrator rights. {advice}"
                ));
            }
        }
    }
    None
}
