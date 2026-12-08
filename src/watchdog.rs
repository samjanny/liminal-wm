//! Minimal crash-recovery supervisor for shell mode.
//!
//! `liminal.exe --shell` (the program winlogon starts) runs this loop and
//! starts the real shell as a child (`--shell --no-watchdog`). It owns one
//! hidden window (to learn about logoff), no timers, no threads, and sleeps in
//! MsgWaitForMultipleObjectsEx on the child's process handle: zero CPU while
//! the shell runs. Measured cost in docs/BENCHMARKS.md.
//!
//! Child exit codes:
//! * 0 / 1 (deliberate exit), 4 (already running), 5 (refused): stop supervising;
//! * 3 (restart requested): restart immediately, without startup apps;
//! * 6 (window creation failed): start the fallback at once;
//! * anything else (crash, kill): restart after a short delay; after
//!   `MAX_CRASHES` within `CRASH_WINDOW`, start the fallback (Explorer by
//!   default) and stop.
//!
//! The watchdog itself exits with 1, which winlogon's AutoRestartShell
//! treats as a deliberate exit (any other code makes winlogon relaunch the shell).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app;
use crate::win::quote_arg;

static ENDING: AtomicBool = AtomicBool::new(false);
const MAX_CRASHES: usize = 3;
const CRASH_WINDOW: Duration = Duration::from_secs(60);
const RESTART_DELAY: Duration = Duration::from_millis(1500);

pub const EXIT_WATCHDOG: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Stop,
    RestartNow,
    RestartLater,
    Fallback,
}

/// Pure policy, unit-tested. `recent_crashes` includes the current one.
pub fn decide(exit_code: u32, recent_crashes: usize, session_ending: bool) -> Decision {
    if session_ending {
        return Decision::Stop;
    }
    match exit_code as i32 {
        0 | 1 | app::EXIT_ALREADY_RUNNING | app::EXIT_REFUSED => Decision::Stop,
        app::EXIT_RESTART => Decision::RestartNow,
        app::EXIT_INIT_FAILED => Decision::Fallback,
        _ if recent_crashes >= MAX_CRASHES => Decision::Fallback,
        _ => Decision::RestartLater,
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_QUERYENDSESSION => {
            ENDING.store(true, Ordering::Release);
            LRESULT(1)
        }
        WM_ENDSESSION => {
            if wp.0 != 0 {
                ENDING.store(true, Ordering::Release);
            } else {
                ENDING.store(false, Ordering::Release); // logoff cancelled
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub fn run(forward_args: &[String], fallback: &str) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return EXIT_WATCHDOG };
    // SAFETY: window class registration and a hidden top-level window (a
    // message-only window would not receive WM_QUERYENDSESSION broadcasts).
    unsafe {
        let _ = SetProcessShutdownParameters(0x100, 0);
        let hinst: HINSTANCE = GetModuleHandleW(None).map(Into::into).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: windows::core::w!("LiminalWatchdog"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let _ = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            windows::core::w!("LiminalWatchdog"),
            windows::core::w!("Liminal Watchdog"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        );
    }
    let base = format!("{} --shell --no-watchdog --supervised", quote_arg(&exe.to_string_lossy()));
    let extra: String = forward_args.iter().map(|a| format!(" {}", quote_arg(a))).collect();
    let mut crashes: Vec<Instant> = Vec::new();
    let mut first = true;
    loop {
        let cmd = format!("{base}{extra}{}", if first { "" } else { " --no-startup-apps" });
        first = false;
        crate::log!("watchdog: starting {cmd}");
        let child = match crate::launch::spawn(&cmd, PROCESS_CREATION_FLAGS(0), true) {
            Ok(Some(h)) => h,
            _ => {
                crate::log!("watchdog: cannot start the shell; starting fallback");
                start_fallback(fallback);
                return EXIT_WATCHDOG;
            }
        };
        let Some(code) = wait_child(child.0) else {
            // Cannot wait on the child: stop supervising, leave it running.
            crate::log!("watchdog: wait failed; no longer supervising");
            return EXIT_WATCHDOG;
        };
        drop(child);
        let ending = ENDING.load(Ordering::Acquire);
        let now = Instant::now();
        crashes.retain(|t| now.duration_since(*t) < CRASH_WINDOW);
        let is_crash = !matches!(code as i32, 0 | 1 | 3 | 4 | 5 | 6);
        if is_crash {
            crashes.push(now);
        }
        let d = decide(code, crashes.len(), ending);
        crate::log!("watchdog: child exited with {code:#x}, ending={ending}, decision {d:?}");
        match d {
            Decision::Stop => {
                // Exit code 1 is also what Task Manager "End task" and
                // `taskkill /f` produce: the shell may not have cleaned up.
                // Other stop codes mean another shell or instance is running,
                // whose settings must not be touched.
                if code == 1 && !ending {
                    crate::shell::reset_session_settings();
                }
                return EXIT_WATCHDOG;
            }
            Decision::RestartNow => {}
            Decision::RestartLater => {
                if !sleep_pumping(RESTART_DELAY) {
                    return EXIT_WATCHDOG;
                }
            }
            Decision::Fallback => {
                crate::shell::reset_session_settings();
                start_fallback(fallback);
                return EXIT_WATCHDOG;
            }
        }
    }
}

/// Waits for the child while pumping messages (so logoff is noticed).
/// None if the wait itself fails (it would otherwise spin).
fn wait_child(h: HANDLE) -> Option<u32> {
    let handles = [h];
    loop {
        // SAFETY: valid process handle owned by the caller.
        let r = unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if r == WAIT_OBJECT_0 {
            let mut code = 0u32;
            // SAFETY: valid process handle.
            unsafe {
                let _ = GetExitCodeProcess(h, &mut code);
            }
            return Some(code);
        }
        if r == WAIT_FAILED {
            return None;
        }
        pump();
    }
}

/// Sleeps while still handling messages; false if the session is ending.
fn sleep_pumping(d: Duration) -> bool {
    let deadline = Instant::now() + d;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return !ENDING.load(Ordering::Acquire);
        }
        // SAFETY: no handles, just a timed message wait.
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, left.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
        pump();
        if ENDING.load(Ordering::Acquire) {
            return false;
        }
    }
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: standard message pump.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn start_fallback(cmd: &str) {
    if cmd.trim().is_empty() {
        return;
    }
    let r = crate::launch::spawn(cmd, PROCESS_CREATION_FLAGS(0), false);
    crate::log!("watchdog: fallback {cmd:?} -> {:?}", r.is_ok());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy() {
        assert_eq!(decide(0, 0, false), Decision::Stop);
        assert_eq!(decide(1, 0, false), Decision::Stop);
        assert_eq!(decide(3, 0, false), Decision::RestartNow);
        assert_eq!(decide(0xC000_0005, 1, false), Decision::RestartLater);
        assert_eq!(decide(0xC000_0409, 2, false), Decision::RestartLater);
        assert_eq!(decide(0xC000_0409, 3, false), Decision::Fallback);
        assert_eq!(decide(0xC000_0005, 1, true), Decision::Stop);
        assert_eq!(decide(3, 0, true), Decision::Stop);
        assert_eq!(decide(4, 0, false), Decision::Stop);
        assert_eq!(decide(6, 0, false), Decision::Fallback);
    }
}
