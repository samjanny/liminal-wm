//! Shell-mode duties (when Liminal *is* the session's shell) and the appbar
//! protocol used in preview mode (when Explorer is the shell).
//!
//! API status (see docs/RESEARCH.md):
//! * documented: SystemParametersInfo(SPI_SETWORKAREA / SPI_SETMINIMIZEDMETRICS),
//!   SHAppBarMessage, ExitWindowsEx, LockWorkStation, runonce /AlternateShellStartup;
//! * undocumented user32 exports, resolved at run time so that their absence
//!   only disables a feature: SetShellWindow, SetTaskmanWindow;
//! * undocumented named events: ShellDesktopSwitchEvent, msgina: ShellReadyEvent.

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Edge;
use crate::win::wide;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    SignOut,
    Restart,
    Shutdown,
}

/// Proof that this process changed session settings (minimized-window
/// arrangement, work area) and must reset them on a clean exit.
///
/// Nothing is saved for later "restore": after a crash and an automatic
/// restart, the values a new instance would read are the ones the crashed
/// instance had set. `reset_session_settings` instead writes the values that
/// are right for a session without a shell; a shell started afterwards
/// (Explorer, or Liminal again) applies its own.
#[derive(Debug)]
pub struct ShellSession(());

type HwndFn = unsafe extern "system" fn(HWND) -> windows::core::BOOL;

fn user32_fn(name: &[u8]) -> Option<HwndFn> {
    debug_assert_eq!(name.last(), Some(&0));
    // SAFETY: user32 is always loaded in a GUI process; the transmute matches
    // the export's signature BOOL WINAPI f(HWND) (ReactOS/Wine headers).
    unsafe {
        let m = GetModuleHandleW(windows::core::w!("user32.dll")).ok()?;
        let p = GetProcAddress(m, PCSTR(name.as_ptr()))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, HwndFn>(p))
    }
}

/// Is another shell already running in this session? (`--shell` refuses then.)
pub fn other_shell_running() -> Option<String> {
    // SAFETY: plain queries.
    unsafe {
        let sw = GetShellWindow();
        if !sw.is_invalid() {
            return Some(format!("shell window '{}' exists", crate::tasks::class_of(sw)));
        }
        if let Ok(t) = FindWindowW(windows::core::w!("Shell_TrayWnd"), PCWSTR::null()) {
            if !t.is_invalid() {
                return Some("Explorer taskbar (Shell_TrayWnd) exists".into());
            }
        }
    }
    None
}

pub fn become_shell(desktop: HWND, taskbar: HWND, set_shell_window: bool, win_key_opens_launcher: bool) -> ShellSession {
    // SAFETY: documented calls with stack-allocated structs of the right size;
    // the undocumented exports are called with our own window handles.
    unsafe {
        // Be notified of shutdown after normal applications (lowest app level).
        let _ = SetProcessShutdownParameters(0x100, 0);

        let mut mm = MINIMIZEDMETRICS { cbSize: std::mem::size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, mm.cbSize, Some(&mut mm as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        // Hide minimised windows off-screen instead of the Windows 3.x icon row.
        // Not persisted (fWinIni = 0). Must precede RegisterShellHookWindow.
        mm.iArrange = MINIMIZEDMETRICS_ARRANGE(mm.iArrange.0 | ARW_HIDE);
        let r = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, Some(&mut mm as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        crate::log!("ARW_HIDE: {:?}", r.is_ok());

        if set_shell_window {
            match user32_fn(b"SetShellWindow\0") {
                Some(f) => crate::log!("SetShellWindow: {}", f(desktop).as_bool()),
                None => crate::log!("SetShellWindow export not found"),
            }
        }
        if win_key_opens_launcher {
            // The taskman window receives WM_SYSCOMMAND/SC_TASKLIST and
            // HSHELL_TASKMAN for the Windows key and Ctrl+Esc.
            match user32_fn(b"SetTaskmanWindow\0") {
                Some(f) => crate::log!("SetTaskmanWindow: {}", f(taskbar).as_bool()),
                None => crate::log!("SetTaskmanWindow export not found"),
            }
        }
        ShellSession(())
    }
}

pub fn set_work_area(r: RECT) {
    let mut r = r;
    // SAFETY: valid RECT; not persisted, broadcast so maximised windows adapt.
    let res = unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), SPIF_SENDCHANGE) };
    crate::log!("work area {:?}: {:?}", r, res.is_ok());
}

/// Puts the session settings a shell changes back to the values a session
/// without a shell needs: minimized windows arranged as an icon row (no
/// ARW_HIDE: without a taskbar a hidden minimized window is unreachable) and
/// the whole primary monitor as work area. Not persisted. Idempotent; used on
/// a clean exit and by the watchdog when the shell ended without cleaning up.
/// Must not be called while another shell is running.
pub fn reset_session_settings() {
    let mut mm = MINIMIZEDMETRICS { cbSize: std::mem::size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
    let mut work = crate::win::primary_monitor().rect;
    // SAFETY: documented calls with stack-allocated structs of the right size.
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, mm.cbSize, Some(&mut mm as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        mm.iArrange = MINIMIZEDMETRICS_ARRANGE(mm.iArrange.0 & !ARW_HIDE);
        let _ = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, Some(&mut mm as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SPIF_SENDCHANGE);
    }
    crate::log!("session settings reset (no ARW_HIDE, work area {work:?})");
}

/// Tells winlogon/userinit that the desktop is ready (ends the Welcome
/// screen early instead of after its ~30 s timeout). Harmless if absent.
pub fn signal_shell_ready() {
    for name in ["ShellDesktopSwitchEvent", "msgina: ShellReadyEvent", "Global\\msgina: ShellReadyEvent"] {
        let w = wide(name);
        // SAFETY: opening/setting/closing a named event we do not own.
        unsafe {
            match OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(w.as_ptr())) {
                Ok(h) => {
                    let ok = SetEvent(h).is_ok();
                    let _ = CloseHandle(h);
                    crate::log!("ready event {name:?}: set {ok}");
                }
                Err(_) => crate::log!("ready event {name:?}: not present"),
            }
        }
    }
}

/// Runs the session's startup programs once, using Windows' own runner for
/// non-Explorer shells (`runonce.exe /AlternateShellStartup`, KB 951048):
/// Run/RunOnce keys and Startup folders, honouring Task Manager's
/// enable/disable state, guarded by Windows against running twice per session.
pub fn run_startup_apps_if_needed() {
    let Some(go) = crate::app::with(|a| a.mode == crate::app::Mode::Shell && a.opts.run_startup_apps && a.cfg.shell_run_startup_apps) else {
        return;
    };
    if !go {
        crate::log!("startup apps: skipped");
        return;
    }
    let sysdir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let cmd = format!("\"{sysdir}\\System32\\runonce.exe\" /AlternateShellStartup");
    let r = crate::launch::spawn(&cmd, PROCESS_CREATION_FLAGS(0), false);
    crate::log!("startup apps: {cmd} -> {:?}", r.is_ok());
}

// ---------------------------------------------------------------- appbar (preview)

fn abd(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() }
}

pub fn appbar_register(hwnd: HWND, callback: u32) {
    let mut d = abd(hwnd);
    d.uCallbackMessage = callback;
    // SAFETY: valid APPBARDATA.
    let r = unsafe { SHAppBarMessage(ABM_NEW, &mut d) };
    crate::log!("appbar registered: {r}");
}

/// Negotiates the bar rectangle with the appbar server (Explorer).
pub fn appbar_set_pos(hwnd: HWND, edge: Edge, desired: RECT, thick: i32) -> RECT {
    let mut d = abd(hwnd);
    d.uEdge = match edge {
        Edge::Left => ABE_LEFT,
        Edge::Top => ABE_TOP,
        Edge::Right => ABE_RIGHT,
        Edge::Bottom => ABE_BOTTOM,
    };
    d.rc = desired;
    // SAFETY: valid APPBARDATA.
    unsafe {
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        match edge {
            Edge::Bottom => d.rc.top = d.rc.bottom - thick,
            Edge::Top => d.rc.bottom = d.rc.top + thick,
            Edge::Left => d.rc.right = d.rc.left + thick,
            Edge::Right => d.rc.left = d.rc.right - thick,
        }
        SHAppBarMessage(ABM_SETPOS, &mut d);
    }
    d.rc
}

pub fn appbar_remove(hwnd: HWND) {
    let mut d = abd(hwnd);
    // SAFETY: valid APPBARDATA.
    unsafe {
        SHAppBarMessage(ABM_REMOVE, &mut d);
    }
    crate::log!("appbar removed");
}

// ---------------------------------------------------------------- power

fn enable_shutdown_privilege() -> bool {
    // SAFETY: token opened and closed here; TOKEN_PRIVILEGES on the stack.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let _guard = crate::win::Handle(token);
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid).is_err() {
            return false;
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None).is_ok() && GetLastError() == ERROR_SUCCESS
    }
}

pub fn power(action: PowerAction) {
    let reason = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_MINOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
    // SAFETY: documented session/power APIs.
    unsafe {
        match action {
            PowerAction::Lock => {
                let _ = LockWorkStation();
            }
            PowerAction::SignOut => {
                if crate::ui::confirm("Sign out now?") {
                    let _ = ExitWindowsEx(EWX_LOGOFF, reason);
                }
            }
            PowerAction::Restart => {
                if crate::ui::confirm("Restart the computer now?") {
                    enable_shutdown_privilege();
                    let _ = ExitWindowsEx(EWX_REBOOT, reason);
                }
            }
            PowerAction::Shutdown => {
                if crate::ui::confirm("Shut down the computer now?") {
                    enable_shutdown_privilege();
                    let _ = ExitWindowsEx(EWX_POWEROFF, reason);
                }
            }
        }
    }
}
