//! INI-конфигурация: %APPDATA%\OpenHRC\config.ini

use std::path::{Path, PathBuf};

use crate::display::DisplayMode;

#[derive(Clone, Debug, PartialEq)]
pub enum MonitorSel {
    Primary,
    All,
    /// Короткое имя монитора без префикса \\.\, например "DISPLAY2".
    Device(String),
}

impl MonitorSel {
    pub fn parse(s: &str) -> Self {
        let t = s.trim();
        match t.to_ascii_lowercase().as_str() {
            "primary" | "основной" => MonitorSel::Primary,
            "all" | "все" => MonitorSel::All,
            _ => MonitorSel::Device(t.trim_start_matches("\\\\.\\").to_string()),
        }
    }

    /// Строка для записи в INI.
    pub fn as_str(&self) -> String {
        match self {
            MonitorSel::Primary => "primary".into(),
            MonitorSel::All => "all".into(),
            MonitorSel::Device(d) => d.clone(),
        }
    }

    /// Человекочитаемая метка для UI.
    pub fn label(&self) -> String {
        match self {
            MonitorSel::Primary => "Основной".into(),
            MonitorSel::All => "Все мониторы".into(),
            MonitorSel::Device(d) => d.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Preset {
    pub hotkey: String,
    pub monitor: MonitorSel,
    pub mode: DisplayMode,
    pub toggle: bool,
}

impl Preset {
    pub fn blank(default_mode: DisplayMode) -> Self {
        Preset { hotkey: String::new(), monitor: MonitorSel::Primary, mode: default_mode, toggle: true }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub enabled: bool,
    pub autostart: bool,
    pub reload_hotkey: String,
    pub presets: Vec<Preset>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            autostart: false,
            reload_hotkey: "Ctrl+Alt+R".into(),
            presets: vec![Preset {
                hotkey: "Ctrl+Alt+1".into(),
                monitor: MonitorSel::Primary,
                mode: DisplayMode { width: 1920, height: 1080, refresh: 60 },
                toggle: true,
            }],
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("OpenHRC")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.ini")
}

/// Переносит config.ini из старых папок `%APPDATA%\HotResX` и `ResHotkeys`.
fn migrate_from_old_name(path: &Path) {
    let Some(dir) = path.parent().and_then(|p| p.parent()) else { return };
    for old_name in ["HotResX", "ResHotkeys"] {
        let old = dir.join(old_name).join("config.ini");
        if old.exists() {
            let _ = std::fs::copy(old, path);
            break;
        }
    }
}

/// Загружает конфиг; если файла нет — создаёт дефолтный.
/// Ошибки формата отдельных пресетов не фаталятся: некорректные пропускаются.
pub fn load(path: &Path) -> Config {
    if !path.exists() {
        // после переименования переносим старый конфиг HotResX / ResHotkeys → OpenHRC
        migrate_from_old_name(path);
        let cfg = Config::default();
        let _ = save(path, &cfg);
        return cfg;
    }
    let ini = match ini::Ini::load_from_file(path) {
        Ok(ini) => ini,
        Err(e) => {
            eprintln!("config.ini не читается ({e}), использую настройки по умолчанию");
            return Config::default();
        }
    };

    let mut cfg = Config::default();
    cfg.presets.clear();

    cfg.enabled = bool_of(ini.get_from(Some("general"), "enabled"), cfg.enabled);
    cfg.autostart = bool_of(ini.get_from(Some("general"), "autostart"), cfg.autostart);
    if let Some(hk) = ini.get_from(Some("general"), "reload_hotkey") {
        if !hk.trim().is_empty() {
            cfg.reload_hotkey = hk.trim().to_string();
        }
    }

    for n in 1..=1024u32 {
        let sec = format!("preset.{n}");
        let Some(hotkey) = ini.get_from(Some(sec.as_str()), "hotkey") else {
            continue; // секции нет — пропускаем (пропуски в нумерации допустимы)
        };
        let Some(width) = ini.get_from(Some(sec.as_str()), "width").and_then(|v| v.trim().parse().ok()) else {
            eprintln!("[{sec}] пропущен: нет width");
            continue;
        };
        let Some(height) = ini.get_from(Some(sec.as_str()), "height").and_then(|v| v.trim().parse().ok()) else {
            eprintln!("[{sec}] пропущен: нет height");
            continue;
        };
        let Some(refresh) = ini.get_from(Some(sec.as_str()), "refresh").and_then(|v| v.trim().parse().ok()) else {
            eprintln!("[{sec}] пропущен: нет refresh");
            continue;
        };
        cfg.presets.push(Preset {
            hotkey: hotkey.trim().to_string(),
            monitor: MonitorSel::parse(ini.get_from(Some(sec.as_str()), "monitor").unwrap_or("primary")),
            mode: DisplayMode { width, height, refresh },
            toggle: bool_of(ini.get_from(Some(sec.as_str()), "toggle"), false),
        });
    }
    cfg
}

fn bool_of(v: Option<&str>, default: bool) -> bool {
    match v.map(|s| s.trim().to_ascii_lowercase()) {
        Some(ref s) if s == "true" || s == "1" || s == "yes" || s == "да" => true,
        Some(ref s) if s == "false" || s == "0" || s == "no" || s == "нет" => false,
        _ => default,
    }
}

pub fn save(path: &Path, cfg: &Config) -> Result<(), String> {
    let mut ini = ini::Ini::new();
    ini.with_section(Some("general"))
        .set("enabled", cfg.enabled.to_string())
        .set("autostart", cfg.autostart.to_string())
        .set("reload_hotkey", cfg.reload_hotkey.clone());
    for (i, p) in cfg.presets.iter().enumerate() {
        let sec = format!("preset.{}", i + 1);
        ini.with_section(Some(sec.as_str()))
            .set("hotkey", p.hotkey.clone())
            .set("monitor", p.monitor.as_str())
            .set("width", p.mode.width.to_string())
            .set("height", p.mode.height.to_string())
            .set("refresh", p.mode.refresh.to_string())
            .set("toggle", p.toggle.to_string());
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    ini.write_to_file(path).map_err(|e| e.to_string())
}
