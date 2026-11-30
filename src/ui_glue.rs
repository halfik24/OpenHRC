//! Связка Slint-окна настроек с остальным приложением.
//! Все обращения к UI-модели — только на UI-потоке (внутри invoke_from_event_loop).

slint::include_modules!();

use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::config::{MonitorSel, Preset};
use crate::display::{self, DisplayMode};
use crate::hotkeys::{hotkey_available, parse_hotkey};
use crate::{collect_rows, post_reload, Shared};

pub type UiHolder = std::sync::Arc<std::sync::Mutex<Option<slint::Weak<SettingsWindow>>>>;

/// Создаёт окно настроек и подключает все колбэки. Окно остаётся скрытым —
/// показывается из трея («Настройки…») или двойным кликом по иконке.
pub fn setup(shared: Shared) -> (SettingsWindow, UiHolder) {
    let win = SettingsWindow::new().expect("не удалось создать окно настроек");

    let monitors = display::list_monitors();
    let labels: Vec<SharedString> =
        monitor_labels(&monitors).into_iter().map(Into::into).collect();
    win.set_monitors(ModelRc::from(Rc::new(VecModel::from(labels))));
    let modes = modes_for_sel(&MonitorSel::Primary, &monitors);
    set_modes(&win, &modes);
    if let Some(primary) = monitors.iter().find(|m| m.is_primary) {
        if let Some(i) = modes.iter().position(|m| *m == primary.current) {
            win.set_edit_mode(i as i32);
        }
    }

    refresh_rows_model(&win, collect_rows(&shared));

    let cfg = shared.lock().unwrap().config.clone();
    win.set_enabled(cfg.enabled);
    win.set_autostart(cfg.autostart);
    win.set_reload_hotkey(SharedString::from(cfg.reload_hotkey.clone()));
    // редактор сразу показывает первый пресет из конфига
    if let Some(p) = cfg.presets.first() {
        win.set_selected(0);
        set_hotkey_display(&win, &p.hotkey);
        let mi = monitor_index(&p.monitor, &monitors);
        win.set_edit_monitor(mi as i32);
        let modes = modes_for_sel(&p.monitor, &monitors);
        set_modes(&win, &modes);
        win.set_edit_mode(modes.iter().position(|m| *m == p.mode).unwrap_or(0) as i32);
        win.set_edit_toggle(p.toggle);
    }


    // --- колбэки ---
    // Slint-колбэки не дают доступ к окну напрямую, поэтому каждый обработчик
    // держит свой Weak, обновляемый извне через holder.
    let holder: UiHolder = std::sync::Arc::new(std::sync::Mutex::new(Some(win.as_weak())));

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_row_selected(move |idx| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            let idx = idx as usize;
            let preset = {
                let s = sh.lock().unwrap();
                s.config.presets.get(idx).cloned()
            };
            let Some(p) = preset else { return };
            let monitors = display::list_monitors();
            set_hotkey_display(&win, &p.hotkey);
            let mi = monitor_index(&p.monitor, &monitors);
            win.set_edit_monitor(mi as i32);
            let modes = modes_for_sel(&p.monitor, &monitors);
            set_modes(&win, &modes);
            let mo = modes.iter().position(|m| *m == p.mode).unwrap_or(0);
            win.set_edit_mode(mo as i32);
            win.set_edit_toggle(p.toggle);
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_add_preset(move || {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            let monitors = display::list_monitors();
            let default_mode = monitors
                .iter()
                .find(|m| m.is_primary)
                .map(|m| m.current)
                .unwrap_or(DisplayMode { width: 1920, height: 1080, refresh: 60 });
            let p = Preset::blank(default_mode);
            let idx = {
                let mut s = sh.lock().unwrap();
                s.config.presets.push(p);
                let idx = s.config.presets.len() - 1;
                let _ = crate::config::save(&s.cfg_path, &s.config);
                idx
            };
            post_reload(&sh);
            refresh_rows_model(&win, collect_rows(&sh));
            win.set_selected(idx as i32);
            let modes = modes_for_sel(&MonitorSel::Primary, &monitors);
            set_modes(&win, &modes);
            win.set_edit_mode(modes.iter().position(|m| *m == default_mode).unwrap_or(0) as i32);
            set_hotkey_display(&win, "");
            win.set_edit_toggle(true);
            win.set_status("Добавлен новый пресет — задайте хоткей и режим, затем «Сохранить пресет».".into());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_delete_preset(move |idx| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            stop_capture(&win);
            let idx = idx as usize;
            {
                let mut s = sh.lock().unwrap();
                s.toggle_state.remove(&idx);
                if idx < s.config.presets.len() {
                    s.config.presets.remove(idx);
                }
                let _ = crate::config::save(&s.cfg_path, &s.config);
            }
            post_reload(&sh);
            refresh_rows_model(&win, collect_rows(&sh));
            win.set_selected(-1);
            win.set_status("Пресет удалён.".into());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_save_preset(move || {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            stop_capture(&win);
            let hotkey = win.get_edit_hotkey().to_string();
            let mi = win.get_edit_monitor() as usize;
            let mo = win.get_edit_mode() as usize;
            let toggle = win.get_edit_toggle();
            let sel = win.get_selected();

            let monitors = display::list_monitors();
            let monitor = monitor_sel_from_index(mi, &monitors);
            let modes = modes_for_sel(&monitor, &monitors);
            let Some(mode) = modes.get(mo).copied() else {
                win.set_status("Выберите режим из списка.".into());
                return;
            };

            // валидация хоткея: пустой хоткей допустим (пресет без клавиши),
            // но непустой должен парситься
            if !hotkey.trim().is_empty() {
                if let Err(e) = parse_hotkey(&hotkey) {
                    win.set_hotkey_ok(false);
                    win.set_hotkey_status(e.into());
                    win.set_status("Хоткей некорректен — пресет не сохранён с ним как есть (не будет регистрироваться).".into());
                }
            }

            let preset = Preset { hotkey: hotkey.clone(), monitor: monitor.clone(), mode, toggle };
            let idx: usize = if sel >= 0 {
                let i = sel as usize;
                let mut s = sh.lock().unwrap();
                if i < s.config.presets.len() {
                    s.config.presets[i] = preset;
                } else {
                    s.config.presets.push(preset);
                }
                i.min(s.config.presets.len() - 1)
            } else {
                let mut s = sh.lock().unwrap();
                s.config.presets.push(preset);
                s.config.presets.len() - 1
            };
            {
                let s = sh.lock().unwrap();
                let _ = crate::config::save(&s.cfg_path, &s.config);
            }
            post_reload(&sh);
            refresh_rows_model(&win, collect_rows(&sh));
            win.set_selected(idx as i32);
            win.set_status(format!("Сохранено: пресет {} ({hotkey} → {mode})", idx + 1).into());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_apply_preset(move |idx| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            stop_capture(&win);
            let (text, ok) = crate::apply_preset_idx(&sh, idx as usize);
            win.set_status(format!("{} {}", if ok { "✓" } else { "✗" }, text).into());
            refresh_rows_model(&win, collect_rows(&sh));
        });
    }

    {
        let weak = holder.clone();
        win.on_monitor_changed(move |mi| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            let monitors = display::list_monitors();
            let sel = monitor_sel_from_index(mi as usize, &monitors);
            let modes = modes_for_sel(&sel, &monitors);
            set_modes(&win, &modes);
            win.set_edit_mode(0);
        });
    }

    {
        let weak = holder.clone();
        win.on_check_hotkey(move || {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            apply_hotkey_check(&win);
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_start_capture(move || {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            win.set_capturing(true);
            win.set_hotkey_ok(true);
            win.set_hotkey_status(
                "Слушаю клавиатуру: нажмите сочетание. Esc — отмена, Backspace/Delete — очистить."
                    .into(),
            );
            // на время записи снимаем собственные хоткеи, чтобы Windows не
            // забрала комбинацию раньше перехвата
            crate::post_cmd(&sh, crate::CMD_CAPTURE_START);
            crate::capture::start(sh.clone(), win.as_weak());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_toggle_enabled(move |b| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            {
                let mut s = sh.lock().unwrap();
                s.config.enabled = b;
                let _ = crate::config::save(&s.cfg_path, &s.config);
            }
            post_reload(&sh);
            win.set_status(if b { "Хоткеи включены." } else { "Хоткеи выключены." }.into());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_toggle_autostart(move |b| {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            {
                let mut s = sh.lock().unwrap();
                s.config.autostart = b;
                let _ = crate::config::save(&s.cfg_path, &s.config);
            }
            crate::set_autostart_registry(b);
            win.set_status(if b { "Автозапуск включён (HKCU Run)." } else { "Автозапуск выключен." }.into());
        });
    }

    {
        let sh = shared.clone();
        let weak = holder.clone();
        win.on_reload_config(move || {
            let Some(win) = weak.lock().unwrap().as_ref().and_then(|w| w.upgrade()) else { return };
            post_reload(&sh);
            let cfg = sh.lock().unwrap().config.clone();
            win.set_enabled(cfg.enabled);
            win.set_autostart(cfg.autostart);
            win.set_reload_hotkey(SharedString::from(cfg.reload_hotkey));
            win.set_status("Запрошено перечитывание config.ini (файл читается фоновым потоком).".into());
        });
    }

    (win, holder)
}

/// Обновляет модель пресетов и (опционально) строку статуса.
/// Вызывается на UI-потоке или через invoke_from_event_loop.
pub fn apply_ui_update(win: &SettingsWindow, rows: Vec<PresetRow>, status: Option<String>) {
    refresh_rows_model(win, rows);
    if let Some(st) = status {
        win.set_status(st.into());
    }
}

/// Записывает сочетание в редактор и обновляет плашки клавиш.
pub fn set_hotkey_display(win: &SettingsWindow, hotkey: &str) {
    win.set_edit_hotkey(hotkey.into());
    let parts: Vec<SharedString> = if hotkey.trim().is_empty() {
        Vec::new()
    } else {
        hotkey.split('+').map(|p| p.trim().into()).collect()
    };
    win.set_edit_hotkey_parts(ModelRc::from(Rc::new(VecModel::from(parts))));
}

/// Проверяет сочетание из поля: парсинг + занятость, обновляет статус под полем.
/// Вызывается кнопкой «Проверить» и после записи сочетания с клавиатуры.
pub fn apply_hotkey_check(win: &SettingsWindow) {
    let text = win.get_edit_hotkey().to_string();
    if text.trim().is_empty() {
        win.set_hotkey_ok(false);
        win.set_hotkey_status("Пустое сочетание — пресет без хоткея.".into());
        return;
    }
    match parse_hotkey(&text) {
        Ok(spec) => {
            if hotkey_available(&spec) {
                win.set_hotkey_ok(true);
                win.set_hotkey_status(format!("✓ «{}» свободен", spec_text(&spec)).into());
            } else {
                win.set_hotkey_ok(false);
                win.set_hotkey_status(
                    format!("✗ «{}» уже занят (нами или другой программой)", spec_text(&spec)).into(),
                );
            }
        }
        Err(e) => {
            win.set_hotkey_ok(false);
            win.set_hotkey_status(e.into());
        }
    }
}

/// Прерывает запись сочетания, если она шла (например, при сохранении пресета).
fn stop_capture(win: &SettingsWindow) {
    crate::capture::stop();
    win.set_capturing(false);
}

fn refresh_rows_model(win: &SettingsWindow, rows: Vec<PresetRow>) {
    win.set_presets(ModelRc::from(Rc::new(VecModel::from(rows))));
}

fn set_modes(win: &SettingsWindow, modes: &[DisplayMode]) {
    let labels: Vec<SharedString> =
        modes.iter().map(|m| SharedString::from(m.to_string())).collect();
    win.set_modes(ModelRc::from(Rc::new(VecModel::from(labels))));
}

// --- вспомогательные отображения индексов ---

pub fn monitor_labels(monitors: &[display::Monitor]) -> Vec<String> {
    let mut v = vec!["Основной монитор".to_string(), "Все мониторы".to_string()];
    for m in monitors {
        let mark = if m.is_primary { " [primary]" } else { "" };
        v.push(format!("{}{} — {}", m.device_name.trim_start_matches("\\\\.\\"), mark, m.current));
    }
    v
}

fn monitor_sel_from_index(i: usize, monitors: &[display::Monitor]) -> MonitorSel {
    match i {
        0 => MonitorSel::Primary,
        1 => MonitorSel::All,
        n => monitors
            .get(n - 2)
            .map(|m| MonitorSel::Device(m.device_name.trim_start_matches("\\\\.\\").to_string()))
            .unwrap_or(MonitorSel::Primary),
    }
}

fn monitor_index(sel: &MonitorSel, monitors: &[display::Monitor]) -> usize {
    match sel {
        MonitorSel::Primary => 0,
        MonitorSel::All => 1,
        MonitorSel::Device(d) => monitors
            .iter()
            .position(|m| m.device_name.trim_start_matches("\\\\.\\").eq_ignore_ascii_case(d))
            .map(|i| i + 2)
            .unwrap_or(0),
    }
}

/// Режимы для выбора в UI. Для «Все мониторы» — честное пересечение
/// (пресет применяется только точным совпадением на КАЖДОМ мониторе).
pub fn modes_for_sel(sel: &MonitorSel, monitors: &[display::Monitor]) -> Vec<DisplayMode> {
    match sel {
        MonitorSel::Primary => monitors
            .iter()
            .find(|m| m.is_primary)
            .map(|m| display::enum_modes(&m.device_name).into_iter().map(|e| e.mode).collect())
            .unwrap_or_default(),
        MonitorSel::All => {
            let mut lists: Vec<Vec<DisplayMode>> = monitors
                .iter()
                .map(|m| display::enum_modes(&m.device_name).into_iter().map(|e| e.mode).collect())
                .collect();
            if lists.is_empty() {
                return Vec::new();
            }
            let first = lists.remove(0);
            lists
                .into_iter()
                .fold(first, |acc, l| acc.into_iter().filter(|m| l.contains(m)).collect())
        }
        MonitorSel::Device(d) => monitors
            .iter()
            .find(|m| m.device_name.trim_start_matches("\\\\.\\").eq_ignore_ascii_case(d))
            .map(|m| display::enum_modes(&m.device_name).into_iter().map(|e| e.mode).collect())
            .unwrap_or_default(),
    }
}

fn spec_text(spec: &crate::hotkeys::HotkeySpec) -> String {
    crate::hotkeys::text_from_parts(spec.mods.0, spec.vk)
}


