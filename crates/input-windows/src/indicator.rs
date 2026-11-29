//! Reads the IME on/off state from the taskbar's input indicator, the `A` / `あ` button by the clock.
//!
//! Some windows take their text input through TSF only (the text box of the new Windows Notepad, a
//! `RichEditD2DPT`): the classic IME interface that `win::ime` asks does not know their state and answers
//! "off" whatever it is, and TSF keeps the state per thread, out of reach of another process. The system
//! draws the indicator from the real state of the foreground window, so its picture is what an outside
//! program can read. UI Automation finds the icon but gives no text for it (it is an image), so the picture
//! itself is read: `plan::indicator_state` tells `A` from `あ` by its shape.
//!
//! Finding the icon takes UI Automation 90-155 ms (measured), copying its pixels 4-8 ms. The icon stays
//! where it is until the taskbar changes, so where it was found is kept in a small file in the temp
//! directory, keyed by the screen size, and the next read only copies the pixels. A cached position that no
//! longer shows a letter is found again.

use std::path::PathBuf;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Children, TreeScope_Descendants,
    UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// What the indicator button is called (lower case), in the languages that have been seen: Japanese
/// ("トレイ入力インジケーター …") and English ("Tray Input Indicator …"). Another language is not found,
/// and the answer is then "unknown".
const BUTTON_NAMES: &[&str] = &["入力インジケーター", "input indicator"];

/// The icon's rectangle in physical pixels, found with UI Automation.
unsafe fn find_icon() -> Option<RECT> {
    // COM is needed only here: reading the pixels at a remembered position does not use it
    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let root = uia.GetRootElement().ok()?;
    let tray_class = uia
        .CreatePropertyCondition(UIA_ClassNamePropertyId, &VARIANT::from("Shell_TrayWnd"))
        .ok()?;
    let tray = root.FindFirst(TreeScope_Children, &tray_class).ok()?;
    let button_id = uia
        .CreatePropertyCondition(UIA_AutomationIdPropertyId, &VARIANT::from("SystemTrayIcon"))
        .ok()?;
    let buttons = tray.FindAll(TreeScope_Descendants, &button_id).ok()?;
    for i in 0..buttons.Length().ok()? {
        let button = buttons.GetElement(i).ok()?;
        let name = button.CurrentName().ok()?.to_string().to_lowercase();
        if BUTTON_NAMES.iter().any(|known| name.contains(known)) {
            let any = uia.CreateTrueCondition().ok()?;
            let icon = button.FindFirst(TreeScope_Children, &any).ok()?;
            return icon.CurrentBoundingRectangle().ok();
        }
    }
    None
}

/// A grey-scale copy of the screen inside `rect`: the pixels, the width and the height.
unsafe fn grab(rect: &RECT) -> Option<(Vec<u8>, usize, usize)> {
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    if width <= 0 || height <= 0 || width > 128 || height > 128 {
        return None;
    }
    let screen = GetDC(None);
    if screen.is_invalid() {
        return None;
    }
    let memory = CreateCompatibleDC(Some(screen));
    let bitmap = CreateCompatibleBitmap(screen, width, height);
    let previous = SelectObject(memory, bitmap.into());
    let copied = BitBlt(
        memory,
        0,
        0,
        width,
        height,
        Some(screen),
        rect.left,
        rect.top,
        SRCCOPY,
    )
    .is_ok();
    let mut info = BITMAPINFO::default();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = width;
    info.bmiHeader.biHeight = -height; // top-down
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    let lines = GetDIBits(
        memory,
        bitmap,
        0,
        height as u32,
        Some(bgra.as_mut_ptr().cast()),
        &mut info,
        DIB_RGB_COLORS,
    );
    SelectObject(memory, previous);
    let _ = DeleteObject(bitmap.into());
    let _ = DeleteDC(memory);
    ReleaseDC(None, screen);
    if !copied || lines != height {
        return None;
    }
    let (pixels, _) = bgra.as_chunks::<4>();
    let gray = pixels
        .iter()
        .map(|p| {
            ((u32::from(p[0]) * 114 + u32::from(p[1]) * 587 + u32::from(p[2]) * 299) / 1000) as u8
        })
        .collect();
    Some((gray, width as usize, height as usize))
}

fn cache_path() -> PathBuf {
    std::env::temp_dir().join("hid-computer-use-ime-indicator.txt")
}

/// What the cached position is valid for: the primary screen's size.
fn screen_key() -> String {
    unsafe {
        format!(
            "{}x{}",
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN)
        )
    }
}

fn load_position() -> Option<RECT> {
    let text = std::fs::read_to_string(cache_path()).ok()?;
    let mut parts = text.split_whitespace();
    if parts.next()? != screen_key() {
        return None;
    }
    let mut number = || parts.next()?.parse::<i32>().ok();
    Some(RECT {
        left: number()?,
        top: number()?,
        right: number()?,
        bottom: number()?,
    })
}

fn store_position(rect: &RECT) {
    // A failure only costs the next read a search.
    let _ = std::fs::write(
        cache_path(),
        format!(
            "{} {} {} {} {}",
            screen_key(),
            rect.left,
            rect.top,
            rect.right,
            rect.bottom
        ),
    );
}

unsafe fn read(rect: &RECT) -> Option<bool> {
    let (gray, width, height) = grab(rect)?;
    crate::plan::indicator_state(&gray, width, height)
}

/// Whether the IME is on, read from the indicator's picture: `None` when the indicator cannot be found
/// (hidden, another language, another taskbar layout) or does not show a letter that is told apart.
pub fn open() -> Option<bool> {
    unsafe {
        if let Some(rect) = load_position() {
            if let Some(state) = read(&rect) {
                return Some(state);
            }
        }
        let rect = find_icon()?;
        store_position(&rect);
        read(&rect)
    }
}
