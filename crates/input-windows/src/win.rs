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

use crate::plan::Event;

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

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 256];
    let len =
        unsafe { GetClassNameW(window, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..len])
}

fn process_path(pid: u32) -> Option<String> {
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
