//! Перечисление и точное применение видеорежимов через WinAPI.
//!
//! Политика «только точный режим»: режим ищется в полном raw-списке драйвера
//! (`EnumDisplaySettingsEx` с флагом `EDS_RAWMODE` — список заметно шире
//! стандартного). Если точного совпадения ширина×высота×частота нет —
//! ничего не применяется, возвращается ошибка. Никакого подбора «ближайшего»
//! режима. После применения текущий режим перечитывается и сверяется с
//! запрошенным, расхождение тоже возвращается как ошибка.

use std::collections::HashMap;

use windows::core::PCWSTR;
use windows::Win32::Foundation::POINTL;
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsExW, CDS_NORESET,
    CDS_TYPE, CDS_UPDATEREGISTRY, DEVMODEW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE,
    DISPLAY_DEVICE_PRIMARY_DEVICE, DM_POSITION, EDS_RAWMODE, ENUM_CURRENT_SETTINGS,
    ENUM_DISPLAY_SETTINGS_FLAGS, ENUM_DISPLAY_SETTINGS_MODE,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}

impl std::fmt::Display for DisplayMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} @ {} Hz", self.width, self.height, self.refresh)
    }
}

/// Режим из raw-перечисления вместе с полным DEVMODEW — применяем «как сообщил
/// драйвер», включая битовую глубину и флаги (interlaced и т.п.).
#[derive(Clone)]
pub struct ModeEntry {
    pub mode: DisplayMode,
    pub devmode: DEVMODEW,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub device_name: String,
    pub is_primary: bool,
    pub current: DisplayMode,
}

#[derive(Debug)]
pub enum ApplyError {
    /// Точного режима нет в raw-списке драйвера — применять нечего.
    ModeNotSupported { device: String, want: DisplayMode },
    /// ChangeDisplaySettingsEx вернул ошибку.
    ApiFailed { device: String, code: i32 },
    /// После применения фактический режим отличается от запрошенного.
    VerifyMismatch { device: String, want: DisplayMode, got: DisplayMode },
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::ModeNotSupported { device, want } => {
                write!(f, "{device}: режим {want} отсутствует в списке драйвера — НЕ применяю")
            }
            ApplyError::ApiFailed { device, code } => {
                write!(f, "{device}: драйвер отказал (код {code}: {})", disp_change_text(*code))
            }
            ApplyError::VerifyMismatch { device, want, got } => {
                write!(f, "{device}: после применения фактический режим {got}, а не {want}")
            }
        }
    }
}

fn disp_change_text(rc: i32) -> &'static str {
    match rc {
        0 => "успех",
        1 => "требуется перезагрузка",
        -1 => "ошибка видеодрайвера",
        -2 => "режим не поддерживается",
        -3 => "не сохранено в реестре",
        -4 => "недопустимые флаги",
        -5 => "недопустимые параметры",
        -6 => "конфликт dual-view",
        _ => "неизвестный код",
    }
}

/// PCWSTR из &'static-строки с нуль-терминатором.
fn pw(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn utf16s(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn new_devmode() -> DEVMODEW {
    let mut dm = DEVMODEW::default();
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    dm
}

// --- доступ к union DEVMODEW (позиция и флаги) в одном месте ---
// DEVMODEW.Anonymous1: DEVMODEW_0 = union { Anonymous1: printer-поля, Anonymous2: { dmPosition, ... } }
// DEVMODEW.Anonymous2: DEVMODEW_1 = union { dmDisplayFlags, dmNup }

fn get_position(dm: &DEVMODEW) -> POINTL {
    unsafe { dm.Anonymous1.Anonymous2.dmPosition }
}

fn set_position(dm: &mut DEVMODEW, pos: POINTL) {
    // запись в union-поле безопасна (unsafe нужен только на чтение)
    dm.Anonymous1.Anonymous2.dmPosition = pos;
    dm.dmFields |= DM_POSITION;
}

fn get_display_flags(dm: &DEVMODEW) -> u32 {
    unsafe { dm.Anonymous2.dmDisplayFlags }
}

// --- перечисление ---

pub fn list_monitors() -> Vec<Monitor> {
    let mut out = Vec::new();
    for i in 0..64u32 {
        let mut dd = DISPLAY_DEVICEW::default();
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut dd, 0) };
        if !ok.as_bool() {
            break;
        }
        let flags = dd.StateFlags;
        if flags & DISPLAY_DEVICE_ACTIVE == 0 {
            continue;
        }
        let name = utf16s(&dd.DeviceName);
        if name.is_empty() {
            continue;
        }
        let current = current_mode(&name).unwrap_or(DisplayMode { width: 0, height: 0, refresh: 0 });
        out.push(Monitor {
            device_name: name,
            is_primary: flags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0,
            current,
        });
    }
    out
}

/// Текущий режим монитора (по факту, не из реестра).
pub fn current_mode(device: &str) -> Option<DisplayMode> {
    current_devmode(device).map(|dm| DisplayMode {
        width: dm.dmPelsWidth,
        height: dm.dmPelsHeight,
        refresh: dm.dmDisplayFrequency,
    })
}

fn current_devmode(device: &str) -> Option<DEVMODEW> {
    let name = pw(device);
    let mut dm = new_devmode();
    let ok = unsafe {
        EnumDisplaySettingsExW(
            PCWSTR(name.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
    };
    ok.as_bool().then_some(dm)
}

/// Полный raw-список режимов драйвера для монитора, уникальных по W×H@Hz.
/// При дублях предпочитается режим без флагов (не interlaced) и с 32 bpp.
pub fn enum_modes(device: &str) -> Vec<ModeEntry> {
    let name = pw(device);
    // ключ → (вход, score): score выше у «чистого» режима (без флагов, 32 bpp)
    let mut best: HashMap<(u32, u32, u32), (ModeEntry, u8)> = HashMap::new();
    for idx in 0u32..4096 {
        let mut dm = new_devmode();
        let ok = unsafe {
            EnumDisplaySettingsExW(
                PCWSTR(name.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(idx),
                &mut dm,
                EDS_RAWMODE,
            )
        };
        if !ok.as_bool() {
            break;
        }
        if dm.dmPelsWidth == 0 || dm.dmPelsHeight == 0 {
            continue;
        }
        let mode = DisplayMode {
            width: dm.dmPelsWidth,
            height: dm.dmPelsHeight,
            refresh: dm.dmDisplayFrequency,
        };
        let mut score: u8 = 0;
        if get_display_flags(&dm) == 0 {
            score += 1;
        }
        if dm.dmBitsPerPel == 32 {
            score += 1;
        }
        let entry = (ModeEntry { mode, devmode: dm }, score);
        match best.get(&mode_key(&mode)) {
            Some((_, old)) if *old >= score => {}
            _ => {
                best.insert(mode_key(&mode), entry);
            }
        }
    }
    let mut v: Vec<ModeEntry> = best.into_values().map(|(e, _)| e).collect();
    // сортировка: по убыванию площади, затем частоты
    v.sort_by_key(|e| (std::cmp::Reverse(e.mode.width as u64 * e.mode.height as u64), std::cmp::Reverse(e.mode.refresh)));
    v
}

fn mode_key(m: &DisplayMode) -> (u32, u32, u32) {
    (m.width, m.height, m.refresh)
}

pub fn find_exact_mode(device: &str, want: DisplayMode) -> Option<DEVMODEW> {
    enum_modes(device)
        .into_iter()
        .find(|e| e.mode == want)
        .map(|e| e.devmode)
}

// --- применение ---

/// Применяет ТОЛЬКО точный режим к каждому из устройств и проверяет результат.
/// Устройства, для которых точного режима нет, блокируют всё применение
/// (ничего не меняется, чтобы не получить «половину» переключения).
pub fn apply_exact(devices: &[String], want: DisplayMode) -> Result<(), Vec<ApplyError>> {
    let mut plan: Vec<(String, DEVMODEW)> = Vec::new();
    let mut errs: Vec<ApplyError> = Vec::new();
    for d in devices {
        match find_exact_mode(d, want) {
            Some(dm) => plan.push((d.clone(), dm)),
            None => errs.push(ApplyError::ModeNotSupported { device: d.clone(), want }),
        }
    }
    if !errs.is_empty() {
        return Err(errs);
    }
    apply_devmodes(&mut plan, want)?;
    // верификация фактического результата
    let mism: Vec<ApplyError> = devices
        .iter()
        .filter_map(|d| match current_mode(d) {
            Some(cur) if cur == want => None,
            Some(cur) => Some(ApplyError::VerifyMismatch { device: d.clone(), want, got: cur }),
            None => Some(ApplyError::VerifyMismatch {
                device: d.clone(),
                want,
                got: DisplayMode { width: 0, height: 0, refresh: 0 },
            }),
        })
        .collect();
    if mism.is_empty() {
        Ok(())
    } else {
        Err(mism)
    }
}

fn apply_devmodes(plan: &mut [(String, DEVMODEW)], _want: DisplayMode) -> Result<(), Vec<ApplyError>> {
    let multi = plan.len() > 1;
    let mut errs = Vec::new();
    for (device, dm) in plan.iter_mut() {
        // позицию берём из текущего режима, чтобы не сломать раскладку мониторов
        if let Some(cur) = current_devmode(device) {
            set_position(dm, get_position(&cur));
        }
        let flags = if multi {
            CDS_TYPE(CDS_UPDATEREGISTRY.0 | CDS_NORESET.0)
        } else {
            CDS_UPDATEREGISTRY
        };
        let name = pw(device);
        let rc = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR(name.as_ptr()),
                Some(dm as *const DEVMODEW),
                windows::Win32::Foundation::HWND::default(),
                flags,
                None,
            )
        };
        if rc.0 != 0 {
            errs.push(ApplyError::ApiFailed { device: device.clone(), code: rc.0 });
        }
    }
    if errs.is_empty() && multi {
        // коммит мульти-мониторного изменения: NULL-устройство, NULL-devmode
        let rc = unsafe {
            ChangeDisplaySettingsExW(
                PCWSTR::null(),
                None,
                windows::Win32::Foundation::HWND::default(),
                CDS_TYPE(0),
                None,
            )
        };
        if rc.0 != 0 {
            errs.push(ApplyError::ApiFailed { device: "<commit>".into(), code: rc.0 });
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

/// Снимок текущих режимов устройств (для toggle-возврата).
pub fn capture_modes(devices: &[String]) -> Vec<(String, DEVMODEW)> {
    devices
        .iter()
        .filter_map(|d| current_devmode(d).map(|dm| (d.clone(), dm)))
        .collect()
}

/// Возвращает сохранённые режимы (toggle) и проверяет фактический результат.
pub fn restore_modes(snapshot: &[(String, DEVMODEW)]) -> Result<(), Vec<ApplyError>> {
    let mut plan: Vec<(String, DEVMODEW)> = snapshot.to_vec();
    let wants: Vec<(String, DisplayMode)> = snapshot
        .iter()
        .map(|(d, dm)| {
            (
                d.clone(),
                DisplayMode { width: dm.dmPelsWidth, height: dm.dmPelsHeight, refresh: dm.dmDisplayFrequency },
            )
        })
        .collect();
    apply_devmodes(&mut plan, wants.first().map(|w| w.1).unwrap_or(DisplayMode { width: 0, height: 0, refresh: 0 }))?;
    let mut errs = Vec::new();
    for (d, want) in &wants {
        match current_mode(d) {
            Some(cur) if cur == *want => {}
            Some(cur) => errs.push(ApplyError::VerifyMismatch { device: d.clone(), want: *want, got: cur }),
            None => errs.push(ApplyError::VerifyMismatch {
                device: d.clone(),
                want: *want,
                got: DisplayMode { width: 0, height: 0, refresh: 0 },
            }),
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

// --- выбор устройств по строке монитора из пресета ---

/// sel: "primary" | "all" | имя монитора ("DISPLAY2" или "\\.\DISPLAY2").
pub fn resolve_devices(sel: &str, monitors: &[Monitor]) -> Vec<String> {
    let sel = sel.trim();
    match sel.to_ascii_lowercase().as_str() {
        "primary" => monitors
            .iter()
            .filter(|m| m.is_primary)
            .map(|m| m.device_name.clone())
            .collect(),
        "all" => monitors.iter().map(|m| m.device_name.clone()).collect(),
        other => {
            let short = other.trim_start_matches("\\\\.\\");
            monitors
                .iter()
                .filter(|m| {
                    let mshort = m.device_name.trim_start_matches("\\\\.\\");
                    mshort.eq_ignore_ascii_case(short)
                })
                .map(|m| m.device_name.clone())
                .collect()
        }
    }
}
