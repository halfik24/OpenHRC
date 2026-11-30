<p align="center">
  <img width="150" height="150" alt="OpenHRC" src="https://github.com/user-attachments/assets/1e0ab213-beda-4ca7-a5b0-cc4c4304b189" />
</p>

<h1 align="center">OpenHRC</h1>

<p align="center">
  <b>Open Hotkey Resolution Changer</b>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Platform-Windows-555555?style=flat-square" alt="Platform">
  <img src="https://img.shields.io/badge/Language-Rust-555555?style=flat-square" alt="Language">
  <img src="https://img.shields.io/badge/GUI-Slint-555555?style=flat-square" alt="GUI">
  <img src="https://img.shields.io/badge/License-GPL--3.0-555555?style=flat-square" alt="License">
</p>

<p align="center">
  <a href="README.md">Русский</a> | <b>English</b>
</p>

A modern, open-source alternative to **HotKey Resolution Changer (HRC)** for Windows, allowing users to instantly switch display resolutions and refresh rates using global hotkeys.

Written in Rust using Slint and native WinAPI. Configuration is stored in a simple INI file.

<details>
<summary><b>Screenshot</b></summary>

<p align="center">
  <img width="902" height="445" alt="OpenHRC Screenshot" src="https://github.com/user-attachments/assets/5dc101c6-4e27-4412-9211-8bb601137e12" />
</p>

</details>

## Core Policy — Exact Mode Only

OpenHRC retrieves the complete raw list of display modes exposed by the driver using `EnumDisplaySettingsEx` with the `EDS_RAWMODE` flag.

The application applies only exact matches of the requested parameters: width × height × refresh rate.

- If the requested mode is unavailable, the display resolution remains unchanged.
- The actual display mode is verified after switching.
- If the applied mode does not match the requested mode, an error notification is displayed.
- No automatic fallback to the closest available mode.

## Features

- Global hotkeys.
- Display resolution and refresh rate switching.
- Multi-monitor support.
- Customizable presets.
- Toggle mode — restore the previous display mode by pressing the same hotkey again.
- Complete list of driver-supported display modes.
- Graphical user interface powered by Slint.
- Direct hotkey recording from the keyboard.
- Hotkey conflict detection.
- System tray integration.
- Success and error notifications.
- Automatic startup with Windows.
- Configuration reloading without restarting.
- Command-line interface (CLI).
- Single-instance enforcement.

## Documentation

<details>
<summary><b>Technology Stack</b></summary>

| Component | Technology |
|---|---|
| Language | Rust |
| GUI | Slint |
| System API | WinAPI / windows crate |
| Configuration | INI |
| Platform | Windows |
| License | GPL-3.0 |

</details>

<details>
<summary><b>Building from Source</b></summary>

### Requirements

- Rust.
- Windows.
- GNU or MSVC toolchain.

By default, the project uses the
`stable-x86_64-pc-windows-gnu` toolchain specified in
`rust-toolchain.toml`.

Visual Studio Build Tools are required when using
the MSVC toolchain.

### Build

```sh
cargo build --release
```

The resulting executable:

```text
target/release/openhrc.exe
```

> If the project path contains non-ASCII characters (for example Cyrillic),
> the MinGW linker may fail to find object files. Build into an ASCII path:
>
> ```sh
> set CARGO_TARGET_DIR=C:\temp\openhrc-target
> cargo build --release
> ```

</details>

<details>
<summary><b>Usage and Configuration</b></summary>

When launched without arguments, OpenHRC minimizes
to the system tray.

The settings window can be opened through the tray
context menu or by double-clicking the tray icon. Closing the window
(X / Alt+F4) only hides it: the tray icon stays and the hotkeys keep
working. Use "Exit" in the tray menu to quit the application.

The configuration file is automatically created
on the first launch:

```text
%APPDATA%\OpenHRC\config.ini
```

An example configuration is available in
`config.example.ini`.

```ini
[general]
enabled = true
autostart = false
reload_hotkey = Ctrl+Alt+R

[preset.1]
hotkey = Ctrl+Alt+1
monitor = primary
width = 1920
height = 1080
refresh = 60
toggle = true
```

### General Settings

| Parameter | Description |
|---|---|
| `enabled` | Enable global hotkeys |
| `autostart` | Automatically start with Windows |
| `reload_hotkey` | Configuration reload hotkey |

### Preset Settings

| Parameter | Description |
|---|---|
| `hotkey` | Preset hotkey |
| `monitor` | Target monitor |
| `width` | Display width |
| `height` | Display height |
| `refresh` | Refresh rate in Hz |
| `toggle` | Restore the previous display mode |

### Monitor Selection

| Value | Description |
|---|---|
| `primary` | Primary monitor |
| `all` | All monitors |
| `DISPLAY1` | Specific monitor |
| `DISPLAY2` | Specific monitor |

Monitor names must be specified without the `\\.\` prefix.

When `all` is selected, the application displays only
the modes supported by every connected monitor.

Changes made through the graphical interface are
automatically saved and applied.

After manually editing the configuration file, use
`Ctrl+Alt+R` or the corresponding system tray menu item.

</details>

<details>
<summary><b>Hotkeys</b></summary>

Each hotkey combination must contain at least one modifier.

### Modifiers

- `Ctrl`
- `Alt`
- `Shift`
- `Win`

### Supported Keys

| Category | Keys |
|---|---|
| Letters | `A`–`Z` |
| Numbers | `0`–`9` |
| Function keys | `F1`–`F24` |
| Numpad | `KP0`–`KP9` |
| Navigation | Arrow keys, `Home`, `End`, `PgUp`, `PgDn` |
| Special keys | `Space`, `Enter`, `Esc`, `Tab`, `Backspace`, `Delete`, `Insert` |
| Symbols | `Plus`, `Minus`, and others |

### Recording a Hotkey

1. Click the hotkey input field.
2. Wait for the keyboard recording indicator.
3. Press the desired key combination.
4. The application automatically checks its availability.

While recording, OpenHRC temporarily unregisters its own
global hotkeys to prevent Windows from intercepting the
combination before it can be recorded.

Global hotkeys are registered again immediately after recording.

- `Esc` — cancel recording.
- `Backspace` / `Delete` — clear the hotkey.

Presets without assigned hotkeys remain accessible
through the system tray menu.

</details>

<details>
<summary><b>Toggle Mode</b></summary>

Toggle mode allows users to restore the previous display
resolution and refresh rate by pressing the same hotkey again.

1. The first press saves the current display mode and applies the preset.
2. The second press restores the previously saved display mode.

Presets awaiting restoration are marked in the graphical
interface and system tray menu.

</details>

<details>
<summary><b>System Tray</b></summary>

The system tray context menu allows users to:

- Apply presets using the mouse.
- Enable or disable global hotkeys.
- Open the settings window.
- Reload the configuration.
- Exit the application.

Double-clicking the tray icon opens the settings window.

After each display mode change, a balloon notification
indicates whether the operation succeeded or failed.

Automatic startup is implemented through `HKCU\...\Run`.

All registered global hotkeys are released when the
application exits.

</details>

<details>
<summary><b>Command-Line Interface (CLI)</b></summary>

### List Monitors

```sh
openhrc.exe --list
```

### List Raw Display Modes

```sh
openhrc.exe --list modes
```

### Apply a Display Mode

```sh
openhrc.exe --apply primary 1920x1080@60
```

### Apply a Mode to a Specific Monitor

```sh
openhrc.exe --apply DISPLAY2 1080x1920@60
```

### Check Hotkey Availability

```sh
openhrc.exe --check-hotkey Ctrl+Alt+7
```

The `--apply` command returns exit code `0` only when
the requested display mode has been successfully applied
and the actual parameters exactly match the requested ones.

</details>

<details>
<summary><b>Limitations and Notes</b></summary>

- Custom resolutions that are not exposed in the driver's
  raw mode list cannot be created by OpenHRC.
- NVAPI and EDID overrides are outside the scope of this project.
- The configuration reload hotkey remains active even when
  other global hotkeys are disabled.
- If multiple presets use the same hotkey, only the first
  preset is registered. An error notification is displayed
  for subsequent conflicting presets.
- A console window may briefly appear during startup before
  being automatically detached using `FreeConsole`.

</details>

<details>
<summary><b>License</b></summary>

This project is distributed under the
**GNU General Public License v3.0**.

You are free to use, study, modify, and redistribute
the software under the terms of this license.

See the [LICENSE](LICENSE) file for more information.

</details>

---

<p align="center">
  <b>OpenHRC</b> — Your resolution. Your hotkeys.
</p>

<p align="center">
  An independent open-source project, not affiliated
  with the original HRC developers.
</p>
