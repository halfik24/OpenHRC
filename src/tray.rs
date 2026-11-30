//! Иконка в трее, контекстное меню и balloon-уведомления через WinAPI
//! (Shell_NotifyIcon + TrackPopupMenu). Создаётся на фоновом потоке с message
//! pump — иконка и меню живут в том же потоке, что и их сообщения.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NOTIFYICONDATAW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIIF_ERROR, NIIF_NONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, LoadImageW, MENU_ITEM_FLAGS,
    PostMessageW, SetForegroundWindow, TrackPopupMenu, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON,
    LR_DEFAULTSIZE, LR_SHARED, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_NULL,
};

use crate::{Shared, WM_TRAY};

/// Добавляет иконку в трей. Вызывается на фоновом потоке.
pub fn add_tray(hwnd: windows::Win32::Foundation::HWND) -> NOTIFYICONDATAW {
    unsafe {
        // иконка из RT_ICON ресурса id=1 (встроен при сборке), fallback — системная
        let hicon = {
            let module = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            let resource = PCWSTR(1usize as *const u16);
            match LoadImageW(module, resource, IMAGE_ICON, 0, 0, LR_DEFAULTSIZE | LR_SHARED) {
                Ok(image) => HICON(image.0),
                Err(_) => LoadIconW(HINSTANCE::default(), IDI_APPLICATION).unwrap_or_default(),
            }
        };
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = hicon;
        set_fixed_str(&mut nid.szTip, "OpenHRC");
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        nid
    }
}

pub fn remove(shared: &Shared) {
    let nid = { shared.lock().unwrap().tray_nid.take() };
    if let Some(nid) = nid {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }
}

/// Balloon-уведомление у иконки в трее.
pub fn show_balloon(shared: &Shared, title: &str, text: &str, is_error: bool) {
    let nid = { shared.lock().unwrap().tray_nid.clone() };
    let Some(mut nid) = nid else { return };
    unsafe {
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = if is_error { NIIF_ERROR } else { NIIF_NONE };
        set_fixed_str(&mut nid.szInfoTitle, title);
        set_fixed_str(&mut nid.szInfo, text);
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Показывает контекстное меню, возвращает id выбранного пункта (0 = отмена).
pub fn show_menu(hwnd: windows::Win32::Foundation::HWND, items: &[(u32, bool, String)]) -> u32 {
    unsafe {
        let menu: HMENU = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return 0,
        };
        for (id, checked, label) in items {
            if *id == 0 {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let flags = if *checked { MF_CHECKED } else { MENU_ITEM_FLAGS(0) } | MF_STRING;
                let text: Vec<u16> = label.encode_utf16().chain([0]).collect();
                let _ = AppendMenuW(menu, flags, *id as usize, PCWSTR::from_raw(text.as_ptr()));
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // стандартный трюк: foreground, чтобы меню закрылось по клику мимо
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);
        // MSDN: нужно, чтобы меню корректно закрылось
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), windows::Win32::Foundation::LPARAM(0));
        // при TPM_RETURNCMD BOOL содержит id команды
        if cmd.0 <= 0 {
            0
        } else {
            cmd.0 as u32
        }
    }
}

/// Пишет UTF-16 строку в фиксированный массив NOTIFYICONDATAW (с нуль-терминатором).
fn set_fixed_str<const N: usize>(buf: &mut [u16; N], s: &str) {
    for (i, c) in s.encode_utf16().take(N - 1).enumerate() {
        buf[i] = c;
    }
    for b in buf.iter_mut().skip(s.encode_utf16().take(N - 1).count()) {
        *b = 0;
    }
}
