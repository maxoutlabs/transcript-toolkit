//! The notification-area icon and the "start with Windows" switch.

use std::ptr::null;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 30;
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE: &str = "TranscriptToolkit";
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    let mut i = 0;
    for u in s.encode_utf16().take(n) {
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

unsafe fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}

pub unsafe fn add(hwnd: HWND, icon: HICON, tip: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon;
    copy_into(&mut d.szTip, tip);
    if Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
        Shell_NotifyIconW(NIM_ADD, &d);
    }
}

pub unsafe fn remove(hwnd: HWND) {
    let d = data(hwnd);
    Shell_NotifyIconW(NIM_DELETE, &d);
}

/// Shows a notification from the tray icon. Windows turns it into a toast.
pub unsafe fn balloon(hwnd: HWND, title: &str, text: &str) {
    let mut d = data(hwnd);
    d.uFlags = NIF_INFO;
    copy_into(&mut d.szInfoTitle, title);
    copy_into(&mut d.szInfo, text);
    d.dwInfoFlags = NIIF_INFO;
    Shell_NotifyIconW(NIM_MODIFY, &d);
}

/// True when the tray message means "open the window".
pub fn wants_open(lp: LPARAM) -> bool {
    let m = (lp & 0xffff) as u32;
    m == WM_LBUTTONUP || m == WM_LBUTTONDBLCLK || m == NIN_BALLOONUSERCLICK
}

pub fn wants_menu(lp: LPARAM) -> bool {
    let m = (lp & 0xffff) as u32;
    m == WM_RBUTTONUP || m == WM_CONTEXTMENU
}

pub fn balloon_clicked(lp: LPARAM) -> bool {
    (lp & 0xffff) as u32 == NIN_BALLOONUSERCLICK
}

/// Add this to a menu item id to show it greyed out.
pub const DISABLED: u32 = 10_000;

/// Pops up a menu at the cursor and returns the chosen id, or 0.
pub unsafe fn menu(hwnd: HWND, items: &[(u32, &str, bool)], from_tray: bool) -> u32 {
    let m = CreatePopupMenu();
    for &(id, text, checked) in items {
        if id == 0 {
            AppendMenuW(m, MF_SEPARATOR, 0, null());
        } else {
            let t = w(text);
            AppendMenuW(
                m,
                MF_STRING | if checked { MF_CHECKED } else { 0 } | if id >= DISABLED { MF_GRAYED } else { 0 },
                (id % DISABLED) as usize,
                t.as_ptr(),
            );
        }
    }
    if from_tray {
        SetMenuDefaultItem(m, items[0].0, 0);
    }
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | if from_tray { TPM_BOTTOMALIGN } else { 0 }, p.x, p.y, 0, hwnd, null());
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(m);
    r as u32
}

/// Adds or removes the HKCU Run entry. It starts the app with --tray, so it opens quietly in the notification area.
pub fn set_autostart(on: bool) -> bool {
    unsafe {
        let key = w(RUN_KEY);
        let name = w(VALUE);
        if !on {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
            return r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND;
        }
        let Ok(exe) = std::env::current_exe() else { return false };
        let cmd = w(&format!("\"{}\" --tray", exe.display()));
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, cmd.as_ptr() as *const _, (cmd.len() * 2) as u32)
            == ERROR_SUCCESS
    }
}

/// Whether the Run entry exists and points at this exe.
pub fn autostart_points_here() -> bool {
    unsafe {
        let key = w(RUN_KEY);
        let name = w(VALUE);
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut_u32(),
            buf.as_mut_ptr() as *mut _,
            &mut size,
        );
        if r != ERROR_SUCCESS {
            return false;
        }
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let v = String::from_utf16_lossy(&buf[..n]).to_lowercase();
        std::env::current_exe().is_ok_and(|e| v.contains(&e.display().to_string().to_lowercase()))
    }
}

fn null_mut_u32() -> *mut u32 {
    std::ptr::null_mut()
}
