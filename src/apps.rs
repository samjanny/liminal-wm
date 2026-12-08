//! Application discovery for the launcher.
//!
//! Two sources, no resident indexer:
//! 1. **AppsFolder cache** (preferred): written by the short-lived
//!    `--list-apps` helper (see launch.rs) to `%LOCALAPPDATA%\Liminal\apps.tsv`.
//!    It mirrors the Start menu's "All apps", including packaged (Store/MSIX)
//!    apps and localised names. Refreshed when the launcher opens and the
//!    cache is older than `REFRESH_AFTER`.
//! 2. **Start Menu folders** (fallback, in-process, no COM): `.lnk`, `.url`,
//!    `.appref-ms` files under the user and common Programs folders.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::launch::APPS_FOLDER_PREFIX;

pub const REFRESH_AFTER: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub name: String,
    /// What the exec helper receives as its file argument.
    pub target: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    None,
    StartMenu,
    AppsFolder,
}

pub fn cache_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Liminal").join("apps.tsv"))
}

pub fn cache_age(path: &Path) -> Option<Duration> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(m).ok()
}

/// Parses the helper output. Lines are `name<TAB>parsing-name`.
pub fn parse_cache(text: &str, include_packaged: bool) -> Vec<AppEntry> {
    let mut v: Vec<AppEntry> = text
        .lines()
        .filter_map(|l| {
            let (name, parsing) = l.split_once('\t')?;
            let (name, parsing) = (name.trim(), parsing.trim());
            if name.is_empty() || parsing.is_empty() {
                return None;
            }
            // Packaged apps are identified by an AUMID ("Family!App").
            if !include_packaged && parsing.contains('!') && !parsing.contains('\\') {
                return None;
            }
            Some(AppEntry { name: name.to_string(), target: format!("{APPS_FOLDER_PREFIX}{parsing}") })
        })
        .collect();
    dedup(&mut v);
    v
}

pub fn load_cache(path: &Path, include_packaged: bool) -> Option<Vec<AppEntry>> {
    let bytes = std::fs::read(path).ok()?;
    let v = parse_cache(&String::from_utf8_lossy(&bytes), include_packaged);
    (!v.is_empty()).then_some(v)
}

fn dedup(v: &mut Vec<AppEntry>) {
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.target.cmp(&b.target)));
    v.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name) && a.target == b.target);
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: the returned buffer is freed exactly once with CoTaskMemFree.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

pub fn start_menu_dirs() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_Programs};
    [known_folder(&FOLDERID_Programs), known_folder(&FOLDERID_CommonPrograms)]
        .into_iter()
        .flatten()
        .collect()
}

/// Recursively collects shortcuts (bounded depth, no symlink following).
pub fn scan_dirs(dirs: &[PathBuf]) -> Vec<AppEntry> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<AppEntry>) {
        if depth > 6 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                walk(&path, depth + 1, out);
            } else if ft.is_file() {
                let ext = path.extension().and_then(|x| x.to_str()).map(str::to_ascii_lowercase);
                if matches!(ext.as_deref(), Some("lnk" | "url" | "appref-ms")) {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        out.push(AppEntry { name: stem.to_string(), target: path.to_string_lossy().into_owned() });
                    }
                }
            }
        }
    }
    let mut v = Vec::new();
    for d in dirs {
        walk(d, 0, &mut v);
    }
    // Same name in user and common folders: keep one.
    v.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    v.dedup_by(|a, b| a.name.to_lowercase() == b.name.to_lowercase());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_parsing() {
        let text = "Notepad\tMicrosoft.WindowsNotepad_8wekyb3d8bbwe!App\n\
                    Command Prompt\t{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\cmd.exe\n\
                    \tbroken\n\
                    no tab\n\
                    Calculator\tMicrosoft.WindowsCalculator_8wekyb3d8bbwe!App\r\n\
                    command prompt\t{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\cmd.exe\n";
        let v = parse_cache(text, true);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Calculator", "Command Prompt", "Notepad"]);
        assert_eq!(v[2].target, "shell:AppsFolder\\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App");
        let v = parse_cache(text, false);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].name, "Command Prompt");
    }

    #[test]
    fn scan_finds_shortcuts_recursively() {
        let base = std::env::temp_dir().join(format!("liminal-scan-{}", std::process::id()));
        let sub = base.join("Sub Folder");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(base.join("App One.lnk"), b"x").unwrap();
        std::fs::write(sub.join("Città.url"), b"x").unwrap();
        std::fs::write(sub.join("readme.txt"), b"x").unwrap();
        std::fs::write(sub.join("desktop.ini"), b"x").unwrap();
        let v = scan_dirs(&[base.clone(), base.clone()]);
        std::fs::remove_dir_all(&base).unwrap();
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["App One", "Città"]);
    }
}
