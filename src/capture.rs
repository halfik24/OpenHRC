//! Запись сочетания клавиш для поля хоткея.
//!
//! Состояние клавиш опрашивается таймером Slint через `GetAsyncKeyState`,
//! а не через WH_KEYBOARD_LL. Опрос читает физическое состояние клавиатуры:
//! на него не влияют чужие хуки, фокус окна и права другого процесса.
//! Клавиши не глушатся — во время записи клавиатура работает обычно.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RWIN,
    VK_SHIFT, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN,
};

use crate::hotkeys::text_from_parts;
use crate::ui_glue::SettingsWindow;

struct Guard {
    shared: crate::Shared,
    /// Таймер живёт, пока активна запись; при удалении останавливается.
    _timer: slint::Timer,
}

thread_local! {
    static GUARD: RefCell<Option<Guard>> = const { RefCell::new(None) };
    /// Предыдущее состояние клавиш, чтобы ловить только новые нажатия.
    static PREV: Cell<[bool; 256]> = const { Cell::new([false; 256]) };
    static LAST_HINT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Начинает запись сочетания. Вызывать только с UI-потока.
pub fn start(shared: crate::Shared, weak: slint::Weak<SettingsWindow>) {
    stop();
    init_prev();

    let timer = slint::Timer::default();
    let w = weak.clone();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(16), move || {
        poll(&w);
    });
    GUARD.with(|g| {
        *g.borrow_mut() = Some(Guard { shared: shared.clone(), _timer: timer });
    });
    // на время записи снимаем собственные хоткеи, чтобы Windows не забрала
    // комбинацию раньше, чем её увидит поле
    crate::post_cmd(&shared, crate::CMD_CAPTURE_START);
}

/// Снимает запись и возвращает хоткеи приложения. Безопасно в любой момент.
pub fn stop() {
    let guard = GUARD.with(|g| g.borrow_mut().take());
    if let Some(guard) = guard {
        crate::post_cmd(&guard.shared, crate::CMD_CAPTURE_STOP);
    }
}

fn poll(weak: &slint::Weak<SettingsWindow>) {
    let mods = current_mods();

    let mut action: Option<Option<String>> = None; // None=отмена, Some("")=очистить, Some(text)=записать
    let mut hint_text: Option<&'static str> = None;

    for_each_candidate(|vk| {
        if action.is_some() || hint_text.is_some() {
            return;
        }
        let down = is_down(vk);
        let was_down = PREV.with(|p| {
            let mut state = p.get();
            let old = state[vk as usize];
            state[vk as usize] = down;
            p.set(state);
            old
        });
        if !down || was_down {
            return;
        }

        if vk == VK_ESCAPE.0 as u32 && mods == 0 {
            action = Some(None);
        } else if (vk == VK_BACK.0 as u32 || vk == VK_DELETE.0 as u32) && mods == 0 {
            action = Some(Some(String::new()));
        } else if mods == 0 {
            hint_text = Some("Нужен модификатор: Ctrl / Alt / Shift / Win + клавиша. Esc — отмена.");
        } else {
            action = Some(Some(text_from_parts(mods, vk)));
        }
    });

    if let Some(text) = action {
        finish(text, weak);
    } else if let Some(message) = hint_text {
        let now = Instant::now();
        let due = LAST_HINT.with(|h| {
            let send = h.get().map_or(true, |t| now.duration_since(t) > Duration::from_secs(1));
            if send {
                h.set(Some(now));
            }
            send
        });
        if due {
            show_status(weak, message, true);
        }
    }
}

/// Завершает запись: снимает опрос и обновляет поле/статус на UI-потоке.
fn finish(text: Option<String>, weak: &slint::Weak<SettingsWindow>) {
    let weak = weak.clone();
    stop();
    let _ = slint::invoke_from_event_loop(move || {
        let Some(win) = weak.upgrade() else { return };
        win.set_capturing(false);
        match text {
            Some(text) => {
                crate::ui_glue::set_hotkey_display(&win, &text);
                crate::ui_glue::apply_hotkey_check(&win);
                if win.get_hotkey_ok() {
                    win.set_hotkey_ok(true);
                    win.set_hotkey_status(
                        format!("✓ Записано «{text}» — нажмите «Сохранить пресет».").into(),
                    );
                }
            }
            None => {
                win.set_hotkey_ok(true);
                win.set_hotkey_status("Запись хоткея отменена.".into());
            }
        }
    });
}

fn show_status(weak: &slint::Weak<SettingsWindow>, text: &str, ok: bool) {
    let weak = weak.clone();
    let text = text.to_string();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(win) = weak.upgrade() {
            win.set_hotkey_ok(ok);
            win.set_hotkey_status(text.into());
        }
    });
}

fn init_prev() {
    PREV.with(|p| {
        let mut state = p.get();
        for_each_candidate(|vk| {
            state[vk as usize] = is_down(vk);
        });
        p.set(state);
    });
}

fn is_down(vk: u32) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn current_mods() -> u32 {
    let mut m = 0u32;
    if is_down(VK_CONTROL.0 as u32) {
        m |= MOD_CONTROL.0;
    }
    if is_down(VK_MENU.0 as u32) {
        m |= MOD_ALT.0;
    }
    if is_down(VK_SHIFT.0 as u32) {
        m |= MOD_SHIFT.0;
    }
    if is_down(VK_LWIN.0 as u32) || is_down(VK_RWIN.0 as u32) {
        m |= MOD_WIN.0;
    }
    m
}

/// Клавиши, которые имеет смысл записывать (без самих модификаторов).
fn for_each_candidate(mut f: impl FnMut(u32)) {
    for vk in [0x08u32, 0x09, 0x0D, 0x1B, 0x20, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28] {
        f(vk);
    }
    for vk in 0x30..=0x39 {
        f(vk);
    }
    for vk in 0x41..=0x5A {
        f(vk);
    }
    for vk in 0x60..=0x6F {
        f(vk);
    }
    for vk in 0x70..=0x87 {
        f(vk);
    }
    for vk in 0xBA..=0xDE {
        f(vk);
    }
}
