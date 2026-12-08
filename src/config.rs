//! Configuration: defaults, loading from a TOML file, validation.
//!
//! Lookup order (first existing file wins):
//! 1. `--config <path>`
//! 2. `liminal.toml` next to the executable (portable / sandbox use)
//! 3. `%APPDATA%\Liminal\config.toml`
//! 4. built-in defaults
//!
//! Unknown keys are reported as warnings (typos should not go unnoticed) but do
//! not prevent startup; invalid values fall back to the default with a warning.

use std::path::{Path, PathBuf};

use crate::toml_lite::{self, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }

    /// Parses `#rrggbb` or `#rgb`.
    pub fn parse(s: &str) -> Option<Color> {
        let hex = s.trim().strip_prefix('#')?;
        let v = |i: usize, n: usize| u8::from_str_radix(hex.get(i..i + n)?, 16).ok();
        match hex.len() {
            6 => Some(Color { r: v(0, 2)?, g: v(2, 2)?, b: v(4, 2)? }),
            3 => Some(Color { r: v(0, 1)? * 17, g: v(1, 1)? * 17, b: v(2, 1)? * 17 }),
            _ => None,
        }
    }

    /// GDI COLORREF layout: 0x00BBGGRR.
    pub fn colorref(self) -> u32 {
        (self.b as u32) << 16 | (self.g as u32) << 8 | self.r as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    pub fn is_horizontal(self) -> bool {
        matches!(self, Edge::Bottom | Edge::Top)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wallpaper {
    /// Solid background colour only.
    None,
    /// The wallpaper already loaded by the system (PaintDesktop): no extra memory in our process.
    System,
    /// An image file (BMP/JPEG/PNG/...) decoded once with WIC.
    File(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallpaperMode {
    Fill,
    Fit,
    Stretch,
    Center,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub modifiers: u32, // MOD_* flags
    pub vk: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    // [desktop]
    pub desktop_background: Color,
    pub wallpaper: Wallpaper,
    pub wallpaper_mode: WallpaperMode,
    // [taskbar]
    pub taskbar_position: Edge,
    pub taskbar_size: i32,
    pub taskbar_background: Color,
    pub taskbar_foreground: Color,
    pub taskbar_button: Color,
    pub taskbar_active: Color,
    pub taskbar_accent: Color,
    pub taskbar_flash: Color,
    pub taskbar_button_max_width: i32,
    pub show_memory: bool,
    // [font]
    pub font_family: String,
    pub font_size: i32,
    // [clock]
    pub clock_format: String,
    // [launcher]
    pub launcher_hotkey: Option<Hotkey>,
    pub launcher_max_results: usize,
    pub launcher_include_packaged_apps: bool,
    // [shell]
    pub shell_run_startup_apps: bool,
    pub shell_win_key_opens_launcher: bool,
    pub shell_fallback: String,
    pub shell_set_shell_window: bool,
    // [debug]
    pub log_file: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            desktop_background: Color::rgb(0x2b, 0x2d, 0x31),
            wallpaper: Wallpaper::None,
            wallpaper_mode: WallpaperMode::Fill,
            taskbar_position: Edge::Bottom,
            taskbar_size: 30,
            taskbar_background: Color::rgb(0x1b, 0x1c, 0x1f),
            taskbar_foreground: Color::rgb(0xd4, 0xd4, 0xd4),
            taskbar_button: Color::rgb(0x26, 0x27, 0x2b),
            taskbar_active: Color::rgb(0x3a, 0x3d, 0x45),
            taskbar_accent: Color::rgb(0x7a, 0x9c, 0xc6),
            taskbar_flash: Color::rgb(0xc6, 0x8a, 0x3c),
            taskbar_button_max_width: 220,
            show_memory: true,
            font_family: "Segoe UI".into(),
            font_size: 9,
            clock_format: "%H:%M".into(),
            launcher_hotkey: parse_hotkey("Alt+F1"),
            launcher_max_results: 10,
            launcher_include_packaged_apps: true,
            shell_run_startup_apps: true,
            shell_win_key_opens_launcher: true,
            shell_fallback: "explorer.exe".into(),
            shell_set_shell_window: true,
            log_file: None,
        }
    }
}

/// Result of loading: the config plus human-readable warnings.
pub struct Loaded {
    pub config: Config,
    pub source: Option<PathBuf>,
    pub warnings: Vec<String>,
}

pub fn default_user_config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Liminal").join("config.toml"))
}

pub fn find_config(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return Some(p.to_path_buf());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let p = dir.join("liminal.toml");
        if p.is_file() {
            return Some(p);
        }
    }
    default_user_config_path().filter(|p| p.is_file())
}

pub fn load(explicit: Option<&Path>) -> Loaded {
    let mut warnings = Vec::new();
    let Some(path) = find_config(explicit) else {
        return Loaded { config: Config::default(), source: None, warnings };
    };
    match std::fs::read(&path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            let (config, mut w) = from_str(&text);
            warnings.append(&mut w);
            Loaded { config, source: Some(path), warnings }
        }
        Err(e) => {
            warnings.push(format!("cannot read {}: {e}; using defaults", path.display()));
            Loaded { config: Config::default(), source: None, warnings }
        }
    }
}

/// Parses configuration text. Never fails: problems become warnings.
pub fn from_str(text: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let mut w = Vec::new();
    let doc = match toml_lite::parse(text) {
        Ok(d) => d,
        Err(e) => {
            w.push(format!("config syntax error at {e}; using defaults"));
            return (c, w);
        }
    };
    for (key, value) in &doc {
        let k = key.as_str();
        let res: Result<(), String> = (|| {
            match k {
                "desktop.background" => c.desktop_background = color(value)?,
                "desktop.wallpaper" => {
                    let s = string(value)?;
                    c.wallpaper = match s.trim() {
                        "" | "none" => Wallpaper::None,
                        "system" => Wallpaper::System,
                        p => Wallpaper::File(PathBuf::from(expand_env(p))),
                    }
                }
                "desktop.wallpaper_mode" => {
                    c.wallpaper_mode = match string(value)?.as_str() {
                        "fill" => WallpaperMode::Fill,
                        "fit" => WallpaperMode::Fit,
                        "stretch" => WallpaperMode::Stretch,
                        "center" => WallpaperMode::Center,
                        o => return Err(format!("unknown mode {o:?} (fill|fit|stretch|center)")),
                    }
                }
                "taskbar.position" => {
                    c.taskbar_position = match string(value)?.as_str() {
                        "bottom" => Edge::Bottom,
                        "top" => Edge::Top,
                        "left" => Edge::Left,
                        "right" => Edge::Right,
                        o => return Err(format!("unknown position {o:?} (bottom|top|left|right)")),
                    }
                }
                "taskbar.size" => c.taskbar_size = int_in(value, 16, 400)? as i32,
                "taskbar.background" => c.taskbar_background = color(value)?,
                "taskbar.foreground" => c.taskbar_foreground = color(value)?,
                "taskbar.button" => c.taskbar_button = color(value)?,
                "taskbar.active" => c.taskbar_active = color(value)?,
                "taskbar.accent" => c.taskbar_accent = color(value)?,
                "taskbar.flash" => c.taskbar_flash = color(value)?,
                "taskbar.button_max_width" => c.taskbar_button_max_width = int_in(value, 40, 1000)? as i32,
                "taskbar.show_memory" => c.show_memory = boolean(value)?,
                "font.family" => {
                    let s = string(value)?;
                    if s.is_empty() || s.encode_utf16().count() >= 32 {
                        return Err("font family must be 1..31 UTF-16 units (LOGFONT limit)".into());
                    }
                    c.font_family = s
                }
                "font.size" => c.font_size = int_in(value, 5, 48)? as i32,
                "clock.format" => {
                    let s = string(value)?;
                    crate::clock::validate_format(&s)?;
                    c.clock_format = s
                }
                "launcher.hotkey" => {
                    let s = string(value)?;
                    c.launcher_hotkey = if s.is_empty() || s == "none" {
                        None
                    } else {
                        Some(parse_hotkey(&s).ok_or_else(|| format!("invalid hotkey {s:?}"))?)
                    }
                }
                "launcher.max_results" => c.launcher_max_results = int_in(value, 1, 30)? as usize,
                "launcher.include_packaged_apps" => c.launcher_include_packaged_apps = boolean(value)?,
                "shell.run_startup_apps" => c.shell_run_startup_apps = boolean(value)?,
                "shell.win_key_opens_launcher" => c.shell_win_key_opens_launcher = boolean(value)?,
                "shell.fallback" => c.shell_fallback = string(value)?,
                "shell.set_shell_window" => c.shell_set_shell_window = boolean(value)?,
                "debug.log_file" => {
                    let s = string(value)?;
                    c.log_file = if s.is_empty() { None } else { Some(PathBuf::from(expand_env(&s))) }
                }
                _ => return Err("unknown key (ignored)".into()),
            }
            Ok(())
        })();
        if let Err(e) = res {
            w.push(format!("{k}: {e}"));
        }
    }
    (c, w)
}

fn string(v: &Value) -> Result<String, String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        _ => Err("expected a string".into()),
    }
}

fn boolean(v: &Value) -> Result<bool, String> {
    match v {
        Value::Boolean(b) => Ok(*b),
        _ => Err("expected true or false".into()),
    }
}

fn int_in(v: &Value, lo: i64, hi: i64) -> Result<i64, String> {
    match v {
        Value::Integer(i) if (lo..=hi).contains(i) => Ok(*i),
        Value::Integer(i) => Err(format!("{i} out of range {lo}..={hi}")),
        _ => Err("expected an integer".into()),
    }
}

fn color(v: &Value) -> Result<Color, String> {
    let s = string(v)?;
    Color::parse(&s).ok_or_else(|| format!("invalid colour {s:?} (use \"#rrggbb\")"))
}

/// Expands `%VAR%` references using the process environment.
/// Unknown variables are left untouched, like cmd.exe.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

// Modifier flags, identical to the Win32 MOD_* values.
pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

/// Parses "Ctrl+Alt+Space", "Win+R", "Alt+F1"... into MOD_* flags + virtual key.
pub fn parse_hotkey(s: &str) -> Option<Hotkey> {
    let mut mods = 0u32;
    let mut vk = None;
    for part in s.split('+').map(str::trim) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" => mods |= MOD_WIN,
            key => {
                if vk.is_some() {
                    return None;
                }
                vk = Some(key_to_vk(key)?);
            }
        }
    }
    Some(Hotkey { modifiers: mods, vk: vk?, text: s.to_string() })
}

fn key_to_vk(k: &str) -> Option<u32> {
    let b = k.as_bytes();
    if b.len() == 1 && (b[0].is_ascii_alphanumeric()) {
        return Some(b[0].to_ascii_uppercase() as u32);
    }
    if let Some(n) = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    Some(match k {
        "space" => 0x20,
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "backspace" => 0x08,
        "home" => 0x24,
        "end" => 0x23,
        "insert" => 0x2D,
        "delete" => 0x2E,
        "pause" => 0x13,
        "`" | "backtick" => 0xC0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(Color::parse("#102030"), Some(Color::rgb(0x10, 0x20, 0x30)));
        assert_eq!(Color::parse("#fff"), Some(Color::rgb(255, 255, 255)));
        assert_eq!(Color::parse("102030"), None);
        assert_eq!(Color::parse("#12345"), None);
        assert_eq!(Color::parse("#zzzzzz"), None);
        assert_eq!(Color::rgb(0x11, 0x22, 0x33).colorref(), 0x00332211);
    }

    #[test]
    fn hotkeys() {
        let h = parse_hotkey("Alt+F1").unwrap();
        assert_eq!((h.modifiers, h.vk), (MOD_ALT, 0x70));
        let h = parse_hotkey("ctrl + shift + space").unwrap();
        assert_eq!((h.modifiers, h.vk), (MOD_CONTROL | MOD_SHIFT, 0x20));
        let h = parse_hotkey("Win+r").unwrap();
        assert_eq!((h.modifiers, h.vk), (MOD_WIN, b'R' as u32));
        assert!(parse_hotkey("Alt").is_none());
        assert!(parse_hotkey("Alt+A+B").is_none());
        assert!(parse_hotkey("Alt+F25").is_none());
    }

    #[test]
    fn full_config_and_warnings() {
        let (c, w) = from_str(
            r##"
[desktop]
background = "#000000"
wallpaper = "system"
[taskbar]
position = "top"
size = 40
show_memory = false
bogus = 1
[font]
family = "Consolas"
size = 11
[clock]
format = "%a %d %H:%M:%S"
[launcher]
hotkey = "Ctrl+Space"
"##,
        );
        assert_eq!(c.desktop_background, Color::rgb(0, 0, 0));
        assert_eq!(c.wallpaper, Wallpaper::System);
        assert_eq!(c.taskbar_position, Edge::Top);
        assert_eq!(c.taskbar_size, 40);
        assert!(!c.show_memory);
        assert_eq!(c.font_family, "Consolas");
        assert_eq!(c.font_size, 11);
        assert_eq!(c.clock_format, "%a %d %H:%M:%S");
        assert_eq!(c.launcher_hotkey.as_ref().unwrap().vk, 0x20);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("taskbar.bogus"));
    }

    #[test]
    fn invalid_values_fall_back() {
        let (c, w) = from_str("[taskbar]\nsize = 2\nposition = \"middle\"\nbackground = \"red\"\n[clock]\nformat = \"%Q\"\n");
        assert_eq!(c.taskbar_size, Config::default().taskbar_size);
        assert_eq!(c.taskbar_position, Edge::Bottom);
        assert_eq!(w.len(), 4, "{w:?}");
    }

    #[test]
    fn syntax_error_gives_defaults() {
        let (c, w) = from_str("[taskbar\n");
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn env_expansion() {
        std::env::set_var("LIMINAL_TEST_VAR", "X Y");
        assert_eq!(expand_env("a%LIMINAL_TEST_VAR%b"), "aX Yb");
        assert_eq!(expand_env("%NOPE_NOT_SET_123%\\x"), "%NOPE_NOT_SET_123%\\x");
        assert_eq!(expand_env("100%"), "100%");
        assert_eq!(expand_env("%%"), "%%");
    }

    #[test]
    fn sample_config_file_is_valid() {
        let text = include_str!("../config/liminal.toml");
        let (_, w) = from_str(text);
        assert!(w.is_empty(), "sample config has warnings: {w:?}");
    }
}
