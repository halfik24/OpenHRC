//! OpenHRC — открытый аналог HotKey Resolution Changer (HRC).
//!
//! Переключение разрешения монитора(ов) глобальными хоткеями. Ключевая
//! политика: применяется ТОЛЬКО точный режим из raw-списка драйвера
//! (ширина × высота × частота). Если точного совпадения нет — ничего
//! не меняется и показывается ошибка; после применения фактический режим
//! перечитывается и сверяется.

mod capture;
mod config;
mod display;
mod hotkeys;
mod tray;
mod ui_glue;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use slint::ComponentHandle;

use windows::Win32::Graphics::Gdi::DEVMODEW;
use windows::Win32::UI::Shell::NOTIFYICONDATAW;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PostMessageW, MB_ICONINFORMATION, MB_ICONWARNING, MB_SETFOREGROUND,
};

use ui_glue::{PresetRow, UiHolder};

// ---- Win32 константы, общие для модулей ----
/// WM_APP + 1: команды UI → фоновый поток (wparam = CMD_*)
pub const WM_APP_CMD: u32 = 0x8001;
pub const CMD_RELOAD: usize = 1;
pub const CMD_QUIT: usize = 2;
pub const CMD_CAPTURE_START: usize = 3;
pub const CMD_CAPTURE_STOP: usize = 4;

/// Callback-сообщение иконки трея.
pub const WM_TRAY: u32 = 0x0400 + 1; // WM_USER + 1

/// Базовый id пунктов меню трея для пресетов.
pub const MI_PRESET_BASE: u32 = 1000;
pub const MI_TOGGLE_ENABLED: u32 = 1;
pub const MI_SETTINGS: u32 = 2;
pub const MI_RELOAD: u32 = 3;
pub const MI_QUIT: u32 = 4;

// ---- общее состояние ----

pub struct SharedState {
    pub config: config::Config,
    pub cfg_path: PathBuf,
    /// Зарегистрированные id хоткеев (на фоновом потоке).
    pub registered: Vec<i32>,
    /// idx пресета → снимок режимов для toggle-возврата.
    pub toggle_state: HashMap<usize, Vec<(String, DEVMODEW)>>,
    /// HWND скрытого окна фонового потока (0, пока не создано).
    pub hwnd: isize,
    pub tray_nid: Option<NOTIFYICONDATAW>,
    /// Weak на окно настроек (для обновления из фонового потока).
    pub ui: UiHolder,
}

pub type Shared = Arc<Mutex<SharedState>>;

// HWND внутри NOTIFYICONDATAW — это просто непрозрачный указатель-значение,
// мы никогда его не разыменовываем, так что перенос между потоками безопасен.
unsafe impl Send for SharedState {}

// ---- применение пресетов (общее для хоткея и UI) ----

/// Применяет пресет idx (или возвращает прежний режим, если это toggle-повтор).
/// Возвращает (текст результата, успех). Не трогает UI/balloon — решает вызывающий.
pub fn apply_preset_idx(shared: &Shared, idx: usize) -> (String, bool) {
    let preset = { shared.lock().unwrap().config.presets.get(idx).cloned() };
    let Some(preset) = preset else {
        return ("пресет не найден".into(), false);
    };

    let monitors = display::list_monitors();
    let devices = display::resolve_devices(&preset.monitor.as_str(), &monitors);
    if devices.is_empty() {
        return (
            format!("монитор «{}» не найден — пресет не применён", preset.monitor.as_str()),
            false,
        );
    }

    let toggling = preset.toggle && { shared.lock().unwrap().toggle_state.contains_key(&idx) };

    if toggling {
        let snap = shared.lock().unwrap().toggle_state.remove(&idx).unwrap();
        match display::restore_modes(&snap) {
            Ok(()) => (format!("возвращён прежний режим (после {})", preset.mode), true),
            Err(errs) => (fmt_errors(&errs), false),
        }
    } else {
        // снимок берём ДО применения — иначе toggle вернёт уже новый режим
        let snap = if preset.toggle {
            Some(display::capture_modes(&devices))
        } else {
            None
        };
        match display::apply_exact(&devices, preset.mode) {
            Ok(()) => {
                if let Some(snap) = snap {
                    shared.lock().unwrap().toggle_state.insert(idx, snap);
                }
                (format!("применено {} → {}", devices.join(", "), preset.mode), true)
            }
            Err(errs) => (fmt_errors(&errs), false),
        }
    }
}

fn fmt_errors(errs: &[display::ApplyError]) -> String {
    errs.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("; ")
}

// ---- мостик UI ← фоновый поток ----

pub fn collect_rows(shared: &Shared) -> Vec<PresetRow> {
    let s = shared.lock().unwrap();
    s.config
        .presets
        .iter()
        .enumerate()
        .map(|(i, p)| PresetRow {
            idx: i as i32,
            hotkey: p.hotkey.clone().into(),
            monitor: p.monitor.label().into(),
            mode: p.mode.to_string().into(),
            toggle: p.toggle,
            pending: p.toggle && s.toggle_state.contains_key(&i),
        })
        .collect()
}

/// Обновляет список пресетов (и опционально статус) в окне настроек.
/// Безопасно вызывать с любого потока.
pub fn ui_refresh(shared: &Shared, status: Option<String>) {
    let rows = collect_rows(shared);
    let weak = { shared.lock().unwrap().ui.lock().unwrap().clone() };
    if let Some(weak) = weak {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(win) = weak.upgrade() {
                ui_glue::apply_ui_update(&win, rows, status);
            }
        });
    }
}

/// Показать окно настроек (из трея).
pub fn show_settings_window(shared: &Shared) {
    let weak = { shared.lock().unwrap().ui.lock().unwrap().clone() };
    if let Some(weak) = weak {
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(win) = weak.upgrade() {
                let _ = win.show();
            }
        });
    }
}

/// Отправляет команду фоновому потоку (снять/вернуть глобальные хоткеи).
pub fn post_cmd(shared: &Shared, cmd: usize) {
    let hwnd = { shared.lock().unwrap().hwnd };
    if hwnd != 0 {
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            let _ = PostMessageW(HWND(hwnd as _), WM_APP_CMD, WPARAM(cmd), LPARAM(0));
        }
    }
}

/// Отправляет команду фоновому потоку (перечитать конфиг).
pub fn post_reload(shared: &Shared) {
    let hwnd = { shared.lock().unwrap().hwnd };
    if hwnd != 0 {
        unsafe {
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                HWND(hwnd as _),
                WM_APP_CMD,
                WPARAM(CMD_RELOAD),
                LPARAM(0),
            );
        }
    }
}

// ---- автозапуск ----

pub fn set_autostart_registry(enable: bool) {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};
    use winreg::RegKey;
    let hk = RegKey::predef(HKEY_CURRENT_USER);
    let run_path = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let Ok(run) = hk.open_subkey_with_flags(run_path, KEY_SET_VALUE | KEY_QUERY_VALUE) else {
        eprintln!("не удалось открыть HKCU\\{run_path}");
        return;
    };
    if enable {
        let exe = std::env::current_exe().map(|p| format!("\"{}\"", p.display())).unwrap_or_default();
        if let Err(e) = run.set_value("OpenHRC", &exe) {
            eprintln!("не удалось записать автозапуск: {e}");
        }
    } else {
        let _ = run.delete_value("OpenHRC");
    }
}

// ---- single instance ----

fn single_instance() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, MUTEX_MODIFY_STATE};
    let name: Vec<u16> = "OpenHRC_SingleInstance".encode_utf16().chain([0]).collect();
    unsafe {
        // существующий мьютекс = уже запущено
        if OpenMutexW(MUTEX_MODIFY_STATE, false, PCWSTR::from_raw(name.as_ptr())).is_ok() {
            return false;
        }
        let _ = CreateMutexW(None, false, PCWSTR::from_raw(name.as_ptr()));
    }
    true
}

fn msgbox(text: &str, warning: bool) {
    use windows::Win32::Foundation::HWND;
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let title: Vec<u16> = "OpenHRC".encode_utf16().chain([0]).collect();
    unsafe {
        use windows::core::PCWSTR;
        let style = if warning { MB_ICONWARNING } else { MB_ICONINFORMATION } | MB_SETFOREGROUND;
        MessageBoxW(
            HWND::default(),
            PCWSTR::from_raw(text.as_ptr()),
            PCWSTR::from_raw(title.as_ptr()),
            style,
        );
    }
}

// ---- CLI (для проверки без GUI) ----

fn parse_mode_str(s: &str) -> Result<display::DisplayMode, String> {
    let (wh, refresh) = s
        .trim()
        .split_once('@')
        .ok_or_else(|| "нужен формат ШИРИНАxВЫСОТА@ЧАСТОТА, например 1920x1080@60".to_string())?;
    let (w, h) = wh
        .split_once(['x', 'X', '×'])
        .ok_or_else(|| "нужен формат ШИРИНАxВЫСОТА@ЧАСТОТА".to_string())?;
    let w: u32 = w.trim().parse().map_err(|_| format!("ширина «{w}» не число"))?;
    let h: u32 = h.trim().parse().map_err(|_| format!("высота «{h}» не число"))?;
    let refresh: u32 = refresh.trim().parse().map_err(|_| format!("частота «{refresh}» не число"))?;
    Ok(display::DisplayMode { width: w, height: h, refresh })
}

fn cli_list(with_modes: bool) {
    let monitors = display::list_monitors();
    if monitors.is_empty() {
        println!("активных мониторов не найдено");
        return;
    }
    for m in &monitors {
        let modes = display::enum_modes(&m.device_name);
        println!(
            "{}{} текущий: {}  (уникальных raw-режимов: {})",
            m.device_name,
            if m.is_primary { "  [primary]" } else { "" },
            m.current,
            modes.len()
        );
        if with_modes {
            for e in &modes {
                println!("    {}", e.mode);
            }
        }
    }
}

fn cli_apply(sel: &str, mode_str: &str) -> i32 {
    let mode = match parse_mode_str(mode_str) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let monitors = display::list_monitors();
    let devices = display::resolve_devices(sel, &monitors);
    if devices.is_empty() {
        eprintln!("монитор «{sel}» не найден. Доступно: primary, all, {:?}", monitors.iter().map(|m| m.device_name.clone()).collect::<Vec<_>>());
        return 2;
    }
    println!("→ {devices:?} {mode}");
    match display::apply_exact(&devices, mode) {
        Ok(()) => {
            println!("✓ применено и проверено: {}", mode);
            0
        }
        Err(errs) => {
            for e in &errs {
                eprintln!("✗ {e}");
            }
            1
        }
    }
}

fn cli_check(hk: &str) -> i32 {
    match hotkeys::parse_hotkey(hk) {
        Ok(spec) => {
            if hotkeys::hotkey_available(&spec) {
                println!("✓ хоткей «{hk}» свободен");
                0
            } else {
                println!("✗ хоткей «{hk}» занят");
                1
            }
        }
        Err(e) => {
            eprintln!("✗ {e}");
            2
        }
    }
}

fn print_help() {
    println!("OpenHRC — переключение разрешения по хоткеям (открытый аналог HRC)");
    println!();
    println!("Запуск без аргументов — GUI-приложение (трей + окно настроек).");
    println!("Флаги:");
    println!("  --list [modes]            перечислить мониторы и raw-режимы");
    println!("  --apply <монитор> <WxH@Hz> применить ТОЧНЫЙ режим и проверить");
    println!("                            монитор: primary | all | DISPLAY2");
    println!("  --check-hotkey <Ctrl+Alt+1> проверить парсер и занятость хоткея");
    println!("  --help                     эта справка");
    println!();
    println!("Конфиг: %APPDATA%\\OpenHRC\\config.ini (см. config.example.ini)");
}

// ---- запуск GUI ----

fn run_gui() {
    let cfg_path = config::config_path();
    let cfg = config::load(&cfg_path);
    set_autostart_registry(cfg.autostart); // синхронизация реестра с INI

    let shared: Shared = Arc::new(Mutex::new(SharedState {
        config: cfg,
        cfg_path,
        registered: Vec::new(),
        toggle_state: HashMap::new(),
        hwnd: 0,
        tray_nid: None,
        ui: Arc::new(Mutex::new(None)),
    }));

    // фоновый поток: хоткеи + трей + message pump
    {
        let bg = shared.clone();
        std::thread::Builder::new()
            .name("hotkeys-tray".into())
            .spawn(move || hotkeys::run_message_loop(bg))
            .expect("не удалось запустить фоновый поток");
    }
    // ждём создания скрытого окна/трея (до ~2 c)
    for _ in 0..100 {
        if shared.lock().unwrap().hwnd != 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    let (win, _holder) = ui_glue::setup(shared.clone());
    *shared.lock().unwrap().ui.lock().unwrap() = Some(win.as_weak());

    let _keep = win; // держим окно живым
    // Окно может закрываться — приложение продолжает жить в трее.
    // Цикл завершается только по команде «Выход» (slint::quit_event_loop).
    slint::run_event_loop_until_quit().unwrap();
}

// ---- точка входа ----

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        match args[0].as_str() {
            "--list" => cli_list(args.get(1).map(|s| s.as_str()) == Some("modes")),
            "--apply" => {
                let sel = args.get(1).map(|s| s.as_str()).unwrap_or("primary");
                let mode = args.get(2).map(|s| s.as_str()).unwrap_or("");
                std::process::exit(cli_apply(sel, mode));
            }
            "--check-hotkey" => {
                let hk = args.get(1).map(|s| s.as_str()).unwrap_or("");
                std::process::exit(cli_check(hk));
            }
            "--help" | "-h" => print_help(),
            "--license" => print!("{}", include_str!("../assets/OFL-Montserrat.txt")),
            other => {
                eprintln!("неизвестный аргумент «{other}»\n");
                print_help();
                std::process::exit(2);
            }
        }
        return;
    }

    if !single_instance() {
        msgbox("OpenHRC уже запущен (иконка в трее).", true);
        return;
    }

    // GUI-режим: прячем выделенную для нас консоль (CLI-флаги её не трогают)
    unsafe {
        use windows::Win32::System::Console::FreeConsole;
        let _ = FreeConsole();
    }

    run_gui();
}
