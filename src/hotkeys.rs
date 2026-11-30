//! Глобальные хоткеи (RegisterHotKey) и фоновый поток с message pump,
//! владеющий скрытым окном, хоткеями и иконкой трея.


use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
    MOD_NOREPEAT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, GetWindowLongPtrW,
    PostQuitMessage, RegisterClassW, SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, HMENU,
    HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW, WM_DESTROY, WM_HOTKEY,
};

use crate::tray;
use crate::{
    Shared, CMD_CAPTURE_START, CMD_CAPTURE_STOP, CMD_QUIT, CMD_RELOAD, MI_PRESET_BASE, MI_QUIT,
    MI_RELOAD, MI_SETTINGS, MI_TOGGLE_ENABLED, WM_APP_CMD, WM_TRAY,
};

/// Идентификатор хоткея перечитывания конфига (диапазон RegisterHotKey: 0..=0xBFFF).
pub const RELOAD_ID: i32 = 0xBFFF;

// ---------------------------------------------------------------------------
// Парсер хоткеев
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct HotkeySpec {
    pub mods: HOT_KEY_MODIFIERS,
    pub vk: u32,
}

/// Парсит «Ctrl+Alt+1», «Ctrl+Shift+F5», «Win+KP1» и т.п.
/// Требует минимум один модификатор и ровно одну основную клавишу.
pub fn parse_hotkey(s: &str) -> Result<HotkeySpec, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("пустое сочетание клавиш".into());
    }
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key: Option<u32> = None;
    for part in s.split('+') {
        let t = part.trim().to_ascii_uppercase();
        if t.is_empty() {
            return Err(format!("лишний '+' в «{s}»"));
        }
        match t.as_str() {
            "CTRL" | "CONTROL" | "STRG" => mods |= MOD_CONTROL,
            "ALT" => mods |= MOD_ALT,
            "SHIFT" => mods |= MOD_SHIFT,
            "WIN" | "META" | "SUPER" => mods |= MOD_WIN,
            _ => {
                if key.is_some() {
                    return Err(format!("больше одной основной клавиши в «{s}»"));
                }
                key = Some(vk_from_name(&t).ok_or_else(|| format!("неизвестная клавиша «{t}»"))?);
            }
        }
    }
    let vk = key.ok_or_else(|| "нужна основная клавиша, например «Ctrl+Alt+1»".to_string())?;
    if mods == HOT_KEY_MODIFIERS(0) {
        return Err("нужен хотя бы один модификатор (Ctrl/Alt/Shift/Win), чтобы не перехватывать одиночные клавиши".into());
    }
    Ok(HotkeySpec { mods: mods | MOD_NOREPEAT, vk })
}

/// Строка хоткея из битов модификаторов (MOD_*) и VK-кода — обратное к
/// `parse_hotkey`. Используется записью сочетания с клавиатуры.
pub fn text_from_parts(mods: u32, vk: u32) -> String {
    let mut s = String::new();
    if mods & MOD_CONTROL.0 != 0 {
        s.push_str("Ctrl+");
    }
    if mods & MOD_ALT.0 != 0 {
        s.push_str("Alt+");
    }
    if mods & MOD_SHIFT.0 != 0 {
        s.push_str("Shift+");
    }
    if mods & MOD_WIN.0 != 0 {
        s.push_str("Win+");
    }
    s.push_str(&vk_name(vk));
    s
}

/// Проверка занятости: временная регистрация с NULL-окном на текущем потоке.
/// Вернёт false и если хоткей занят другой программой, и если занят нами самими.
pub fn hotkey_available(spec: &HotkeySpec) -> bool {
    const TEST_ID: i32 = 0x7FFF;
    unsafe {
        if RegisterHotKey(HWND::default(), TEST_ID, spec.mods, spec.vk).is_ok() {
            let _ = UnregisterHotKey(HWND::default(), TEST_ID);
            true
        } else {
            false
        }
    }
}

fn vk_from_name(t: &str) -> Option<u32> {
    let b = t.as_bytes();
    if b.len() == 1 {
        let c = b[0].to_ascii_uppercase();
        if c.is_ascii_alphanumeric() {
            return Some(c as u32);
        }
    } else if let Some(rest) = t.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    match t {
        "SPACE" | "ПРОБЕЛ" => Some(0x20),
        "ENTER" | "RETURN" => Some(0x0D),
        "ESC" | "ESCAPE" => Some(0x1B),
        "TAB" => Some(0x09),
        "BACKSPACE" | "BACK" => Some(0x08),
        "DELETE" | "DEL" => Some(0x2E),
        "INSERT" | "INS" => Some(0x2D),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PGUP" | "PAGEUP" => Some(0x21),
        "PGDN" | "PAGEDOWN" => Some(0x22),
        "LEFT" => Some(0x25),
        "UP" => Some(0x26),
        "RIGHT" => Some(0x27),
        "DOWN" => Some(0x28),
        "PLUS" | "ADD" => Some(0xBB),
        "MINUS" | "SUBTRACT" => Some(0xBD),
        "COMMA" => Some(0xBC),
        "PERIOD" | "DOT" => Some(0xBE),
        "SLASH" => Some(0xBF),
        "SEMICOLON" => Some(0xBA),
        "BACKQUOTE" | "GRAVE" | "TILDE" | "`" => Some(0xC0),
        "[" | "LBRACKET" => Some(0xDB),
        "\\" | "BACKSLASH" => Some(0xDC),
        "]" | "RBRACKET" => Some(0xDD),
        "'" | "QUOTE" => Some(0xDE),
        "KP0" | "NUM0" => Some(0x60),
        "KP1" | "NUM1" => Some(0x61),
        "KP2" | "NUM2" => Some(0x62),
        "KP3" | "NUM3" => Some(0x63),
        "KP4" | "NUM4" => Some(0x64),
        "KP5" | "NUM5" => Some(0x65),
        "KP6" | "NUM6" => Some(0x66),
        "KP7" | "NUM7" => Some(0x67),
        "KP8" | "NUM8" => Some(0x68),
        "KP9" | "NUM9" => Some(0x69),
        "KPMULT" | "NUMMULT" | "NUMSTAR" => Some(0x6A),
        "KPADD" | "NUMADD" => Some(0x6B),
        "KPSUB" | "NUMSUB" | "NUMMINUS" => Some(0x6D),
        "KPDOT" | "NUMDOT" | "NUMDEL" => Some(0x6E),
        _ => None,
    }
}

/// Человекочитаемое имя VK-кода (для статуса и balloon).
pub fn vk_name(vk: u32) -> String {
    match vk {
        0x20 => "Space".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x09 => "Tab".into(),
        0x08 => "Backspace".into(),
        0x2E => "Del".into(),
        0x2D => "Ins".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x60..=0x69 => format!("KP{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0xBB => "Plus".into(),
        0xBD => "Minus".into(),
        0xBC => "Comma".into(),
        0xBE => "Period".into(),
        0xBF => "Slash".into(),
        0xBA => "Semicolon".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        other => format!("VK_{other:02X}"),
    }
}

// ---------------------------------------------------------------------------
// Фоновый поток: скрытое окно + RegisterHotKey + трей + цикл сообщений
// ---------------------------------------------------------------------------

pub fn run_message_loop(shared: Shared) {
    unsafe {
        let hinstance = match GetModuleHandleW(PCWSTR::null()) {
            Ok(h) => h,
            Err(_) => return,
        };
        let class_name: Vec<u16> = "OpenHRCHost".encode_utf16().chain([0]).collect();

        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = hinstance.into();
        wc.lpszClassName = PCWSTR::from_raw(class_name.as_ptr());
        if RegisterClassW(&wc) == 0 {
            eprintln!("RegisterClassW failed: {}", std::io::Error::last_os_error());
            return;
        }

        let hinstance: HINSTANCE = hinstance.into();

        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR::from_raw(class_name.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            HMENU::default(),
            hinstance,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("CreateWindowExW failed: {e}");
                return;
            }
        };

        // Box<Shared> в GWLP_USERDATA: wnd_proc достаёт его обратно.
        // Важно: Arc::into_raw даёт указатель на Mutex<SharedState>, а не на Arc,
        // поэтому в окно кладём именно Box<Arc<..>> и освобождаем его в WM_DESTROY.
        let ctx_ptr = Box::into_raw(Box::new(shared.clone())) as isize;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr);

        // трей
        let nid = tray::add_tray(hwnd);
        {
            let mut s = shared.lock().unwrap();
            s.hwnd = hwnd.0 as isize;
            s.tray_nid = Some(nid);
        }

        let warnings = register_all(&shared);
        if !warnings.is_empty() {
            tray::show_balloon(&shared, "OpenHRC", &warnings.join("\n"), true);
        }

        // цикл сообщений
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, HWND::default(), 0, 0);
            if r.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Снимает все наши хоткеи (на время записи сочетания в UI).
pub fn unregister_all(shared: &Shared) {
    let (hwnd, ids) = {
        let mut s = shared.lock().unwrap();
        (HWND(s.hwnd as _), std::mem::take(&mut s.registered))
    };
    unsafe {
        for id in ids {
            let _ = UnregisterHotKey(hwnd, id);
        }
    }
}

/// Регистрирует хоткеи всех пресетов (+ хоткей reload). Должно вызываться
/// только на фоновом потоке (потоке регистрации).
pub fn register_all(shared: &Shared) -> Vec<String> {
    let mut warnings = Vec::new();
    let (presets, enabled, reload_hotkey, old_ids) = {
        let mut s = shared.lock().unwrap();
        (
            s.config.presets.clone(),
            s.config.enabled,
            s.config.reload_hotkey.clone(),
            std::mem::take(&mut s.registered),
        )
    };

    unsafe {
        let hwnd = {
            let s = shared.lock().unwrap();
            HWND(s.hwnd as _)
        };
        for id in old_ids {
            let _ = UnregisterHotKey(hwnd, id);
        }

        if enabled {
            for (i, p) in presets.iter().enumerate() {
                if p.hotkey.trim().is_empty() {
                    continue;
                }
                match parse_hotkey(&p.hotkey) {
                    Ok(spec) => {
                        let id = (i + 1) as i32;
                        if RegisterHotKey(hwnd, id, spec.mods, spec.vk).is_ok() {
                            shared.lock().unwrap().registered.push(id);
                        } else {
                            warnings.push(format!("хоткей «{}» уже занят другой программой", p.hotkey));
                        }
                    }
                    Err(e) => warnings.push(format!("пресет {}: {e}", i + 1)),
                }
            }
        }

        match parse_hotkey(&reload_hotkey) {
            Ok(spec) => {
                if RegisterHotKey(hwnd, RELOAD_ID, spec.mods, spec.vk).is_ok() {
                    shared.lock().unwrap().registered.push(RELOAD_ID);
                } else {
                    warnings.push(format!("хоткей перечитывания «{reload_hotkey}» занят другой программой"));
                }
            }
            Err(e) => warnings.push(format!("reload_hotkey: {e}")),
        }
    }
    warnings
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let arc_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Shared;
    if arc_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let shared: &Shared = &*arc_ptr;

    match msg {
        WM_TRAY => {
            let mouse = (lparam.0 & 0xFFFF) as u32;
            handle_tray_event(shared, hwnd, mouse);
            LRESULT(0)
        }
        WM_HOTKEY => {
            handle_hotkey(shared, wparam.0 as i32);
            LRESULT(0)
        }
        WM_APP_CMD => {
            match wparam.0 {
                CMD_RELOAD => {
                    let (text, ok) = reload_from_disk(shared);
                    tray::show_balloon(shared, "OpenHRC", &text, !ok);
                    crate::ui_refresh(shared, None);
                }
                CMD_QUIT => quit(shared, hwnd),
                CMD_CAPTURE_START => unregister_all(shared),
                CMD_CAPTURE_STOP => {
                    let warnings = register_all(shared);
                    if !warnings.is_empty() {
                        tray::show_balloon(shared, "OpenHRC", &warnings.join("\n"), true);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            // освобождаем Box<Shared>, положенный в GWLP_USERDATA
            let ctx = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
            if !ctx.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ctx));
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_tray_event(shared: &Shared, hwnd: HWND, mouse: u32) {
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_LBUTTONDBLCLK: u32 = 0x0203;
    match mouse {
        WM_RBUTTONUP => {
            let items = {
                let s = shared.lock().unwrap();
                let mut items: Vec<(u32, bool, String)> = Vec::new();
                for (i, p) in s.config.presets.iter().enumerate() {
                    let pending = p.toggle && s.toggle_state.contains_key(&i);
                    let mark = if pending { "  ↩" } else { "" };
                    items.push((
                        MI_PRESET_BASE + i as u32,
                        false,
                        format!("{} → {}{}  ({})", p.monitor.label(), p.mode, mark, p.hotkey),
                    ));
                }
                if !items.is_empty() {
                    items.push((0, false, "-".into()));
                }
                items.push((MI_TOGGLE_ENABLED, s.config.enabled, "Хоткеи включены".into()));
                items.push((MI_SETTINGS, false, "Настройки…".into()));
                items.push((MI_RELOAD, false, "Перечитать config.ini".into()));
                items.push((0, false, "-".into()));
                items.push((MI_QUIT, false, "Выход".into()));
                items
            };
            match tray::show_menu(hwnd, &items) {
                MI_SETTINGS => crate::show_settings_window(shared),
                MI_RELOAD => {
                    let (text, ok) = reload_from_disk(shared);
                    tray::show_balloon(shared, "OpenHRC", &text, !ok);
                    crate::ui_refresh(shared, None);
                }
                MI_TOGGLE_ENABLED => {
                    {
                        let mut s = shared.lock().unwrap();
                        s.config.enabled = !s.config.enabled;
                        let _ = crate::config::save(&s.cfg_path, &s.config);
                    }
                    let warnings = register_all(shared);
                    if !warnings.is_empty() {
                        tray::show_balloon(shared, "OpenHRC", &warnings.join("\n"), true);
                    }
                    crate::ui_refresh(shared, Some("переключено из трея".into()));
                }
                MI_QUIT => quit(shared, hwnd),
                id if id >= MI_PRESET_BASE => {
                    let idx = (id - MI_PRESET_BASE) as usize;
                    let known = {
                        let s = shared.lock().unwrap();
                        idx < s.config.presets.len()
                    };
                    if known {
                        apply_and_notify(shared, idx);
                    }
                }
                _ => {}
            }
        }
        WM_LBUTTONDBLCLK => crate::show_settings_window(shared),
        _ => {}
    }
}

fn handle_hotkey(shared: &Shared, id: i32) {
    if id == RELOAD_ID {
        let (text, ok) = reload_from_disk(shared);
        tray::show_balloon(shared, "OpenHRC", &text, !ok);
        crate::ui_refresh(shared, None);
        return;
    }
    if id >= 1 {
        let idx = (id - 1) as usize;
        let known = {
            let s = shared.lock().unwrap();
            idx < s.config.presets.len()
        };
        if known {
            apply_and_notify(shared, idx);
        }
    }
}

/// Применяет пресет idx, показывает balloon и обновляет UI.
fn apply_and_notify(shared: &Shared, idx: usize) {
    let (text, ok) = crate::apply_preset_idx(shared, idx);
    tray::show_balloon(shared, "OpenHRC", &text, !ok);
    crate::ui_refresh(shared, Some(text));
}

fn reload_from_disk(shared: &Shared) -> (String, bool) {
    let path = {
        let s = shared.lock().unwrap();
        s.cfg_path.clone()
    };
    let cfg = crate::config::load(&path);
    let n = cfg.presets.len();
    {
        let mut s = shared.lock().unwrap();
        s.config = cfg;
        s.toggle_state.clear();
    }
    let warnings = register_all(shared);
    if warnings.is_empty() {
        (format!("config.ini перечитан: {n} пресет(ов)"), true)
    } else {
        (format!("config.ini перечитан ({n} пресет(ов)):\n{}", warnings.join("\n")), false)
    }
}

fn quit(shared: &Shared, hwnd: HWND) {
    let ids = {
        let mut s = shared.lock().unwrap();
        std::mem::take(&mut s.registered)
    };
    unsafe {
        for id in ids {
            let _ = UnregisterHotKey(hwnd, id);
        }
        tray::remove(shared);
        let _ = DestroyWindow(hwnd);
    }
    let _ = slint::quit_event_loop();
}
