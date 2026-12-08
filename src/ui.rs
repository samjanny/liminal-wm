//! Context menus and message boxes (plain USER32, no common controls).
//! All functions here run modal loops: call them only from effects, never
//! while the application state is borrowed.

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, Effect, Mode};
use crate::launch::ExecRequest;
use crate::shell::PowerAction;
use crate::tasks::{hwnd, Hwnd};
use crate::win::{self, wide};

enum Entry<'a> {
    Item(u32, &'a str, bool), // id, label, enabled
    Separator,
}

fn track(owner: HWND, entries: &[Entry], pt: POINT) -> u32 {
    // SAFETY: menu created, tracked and destroyed here; label buffers outlive AppendMenuW.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for e in entries {
            match e {
                Entry::Item(id, label, enabled) => {
                    let w = wide(label);
                    let flags = if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
                    let _ = AppendMenuW(menu, flags, *id as usize, PCWSTR(w.as_ptr()));
                }
                Entry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
            }
        }
        // Required so the menu closes when the user clicks elsewhere (KB135788).
        let _ = SetForegroundWindow(owner);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, pt.x, pt.y, None, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        id.0 as u32
    }
}

pub fn error_box(msg: &str) {
    message(msg, MB_ICONERROR | MB_OK);
}

pub fn info_box(msg: &str) {
    message(msg, MB_ICONINFORMATION | MB_OK);
}

pub fn confirm(msg: &str) -> bool {
    message(msg, MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) == IDYES
}

fn message(msg: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = wide(msg);
    // SAFETY: NUL-terminated buffers that outlive the call.
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), windows::core::w!("Liminal"), style | MB_SETFOREGROUND | MB_TOPMOST) }
}

const ID_LAUNCHER: u32 = 1;
const ID_RUN: u32 = 2;
const ID_TASKMGR: u32 = 3;
const ID_FILES: u32 = 4;
const ID_TERMINAL: u32 = 5;
const ID_SETTINGS: u32 = 6;
const ID_EDIT_CONFIG: u32 = 10;
const ID_RELOAD: u32 = 11;
const ID_LOCK: u32 = 20;
const ID_SIGNOUT: u32 = 21;
const ID_RESTART: u32 = 22;
const ID_SHUTDOWN: u32 = 23;
const ID_RESTART_SHELL: u32 = 30;
const ID_EXIT: u32 = 31;

fn exec(file: &str, params: &str) -> Effect {
    Effect::Launch(ExecRequest { file: file.into(), params: params.into(), verb: None })
}

pub fn desktop_menu(pt: POINT) {
    let Some((owner, mode, hk)) = app::with(|a| {
        (a.desktop.hwnd, a.mode, a.cfg.launcher_hotkey.as_ref().map(|h| h.text.clone()).unwrap_or_default())
    }) else {
        return;
    };
    let launcher_label = if hk.is_empty() { "Launcher".to_string() } else { format!("Launcher\t{hk}") };
    let mut entries = vec![
        Entry::Item(ID_LAUNCHER, &launcher_label, true),
        Entry::Item(ID_RUN, "Run command...", true),
        Entry::Separator,
        Entry::Item(ID_TERMINAL, "Command prompt", true),
        Entry::Item(ID_FILES, "Files (File Explorer)", true),
        Entry::Item(ID_TASKMGR, "Task Manager", true),
        Entry::Item(ID_SETTINGS, "Windows Settings", true),
        Entry::Separator,
        Entry::Item(ID_EDIT_CONFIG, "Edit configuration", true),
        Entry::Item(ID_RELOAD, "Reload configuration", true),
        Entry::Separator,
    ];
    if mode == Mode::Shell {
        entries.extend([
            Entry::Item(ID_LOCK, "Lock", true),
            Entry::Item(ID_SIGNOUT, "Sign out...", true),
            Entry::Item(ID_RESTART, "Restart...", true),
            Entry::Item(ID_SHUTDOWN, "Shut down...", true),
            Entry::Separator,
            Entry::Item(ID_RESTART_SHELL, "Restart Liminal", true),
            Entry::Item(ID_EXIT, "Exit Liminal...", true),
        ]);
    } else {
        entries.extend([Entry::Item(ID_RESTART_SHELL, "Restart Liminal", true), Entry::Item(ID_EXIT, "Exit Liminal (preview)", true)]);
    }
    let id = track(owner, &entries, pt);
    let effect = match id {
        ID_LAUNCHER => Some(Effect::ShowLauncher { command: false }),
        ID_RUN => Some(Effect::ShowLauncher { command: true }),
        ID_TERMINAL => Some(exec("cmd.exe", "")),
        // Always with a folder: explorer.exe without arguments in a session
        // without a shell window can start the whole Explorer shell.
        ID_FILES => Some(exec("explorer.exe", &win::quote_arg(&std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into())))),
        ID_TASKMGR => Some(exec("taskmgr.exe", "")),
        ID_SETTINGS => Some(exec("ms-settings:", "")),
        ID_EDIT_CONFIG => edit_config_effect(),
        ID_RELOAD => Some(Effect::Reload),
        ID_LOCK => Some(Effect::Power(PowerAction::Lock)),
        ID_SIGNOUT => Some(Effect::Power(PowerAction::SignOut)),
        ID_RESTART => Some(Effect::Power(PowerAction::Restart)),
        ID_SHUTDOWN => Some(Effect::Power(PowerAction::Shutdown)),
        ID_RESTART_SHELL => Some(Effect::Quit(app::EXIT_RESTART)),
        ID_EXIT => {
            if mode == Mode::Preview || confirm("Exit Liminal?\n\nThis session will have no shell until you sign out or start one (Ctrl+Alt+Del > Task Manager > Run new task).") {
                Some(Effect::Quit(if mode == Mode::Shell { app::EXIT_SHELL_QUIT } else { app::EXIT_OK }))
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(e) = effect {
        app::post(e);
    }
}

/// Opens the configuration file in Notepad, creating it from the bundled
/// sample on first use (in %APPDATA%\Liminal).
fn edit_config_effect() -> Option<Effect> {
    let path = app::with(|a| a.opts.config_path.clone()).flatten().or_else(|| crate::config::find_config(None)).or_else(|| {
        let p = crate::config::default_user_config_path()?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).ok()?;
        }
        std::fs::write(&p, crate::SAMPLE_CONFIG).ok()?;
        Some(p)
    })?;
    Some(exec("notepad.exe", &crate::win::quote_arg(&path.to_string_lossy())))
}

pub fn task_menu(h: Hwnd, pt: POINT) {
    let Some(owner) = app::with(|a| a.taskbar.hwnd) else { return };
    let w = hwnd(h);
    // SAFETY: state queries on another app's window.
    let (iconic, zoomed) = unsafe { (IsIconic(w).as_bool(), IsZoomed(w).as_bool()) };
    let entries = [
        Entry::Item(1, "Restore", iconic || zoomed),
        Entry::Item(2, "Minimize", !iconic),
        Entry::Item(3, "Maximize", !zoomed),
        Entry::Separator,
        Entry::Item(4, "Close", true),
    ];
    let e = match track(owner, &entries, pt) {
        1 => Some(Effect::Restore(h)),
        2 => Some(Effect::Minimize(h)),
        3 => Some(Effect::Maximize(h)),
        4 => Some(Effect::Close(h)),
        _ => None,
    };
    if let Some(e) = e {
        app::post(e);
    }
}

pub fn overflow_menu(pt: POINT) {
    let Some((owner, hidden)) = app::with(|a| {
        let skip = a.taskbar.visible_tasks;
        let hidden: Vec<(Hwnd, String)> = a.tasks.items.iter().skip(skip).map(|t| (t.hwnd, t.title.clone())).collect();
        (a.taskbar.hwnd, hidden)
    }) else {
        return;
    };
    let labels: Vec<String> = hidden.iter().map(|(_, t)| if t.is_empty() { "(untitled)".into() } else { t.replace('&', "&&") }).collect();
    let entries: Vec<Entry> = labels.iter().enumerate().map(|(i, l)| Entry::Item(i as u32 + 1, l, true)).collect();
    let id = track(owner, &entries, pt);
    if id > 0 {
        if let Some((h, _)) = hidden.get(id as usize - 1) {
            app::post(Effect::TaskClick(*h));
        }
    }
}
