//! Application state, event loop and effect execution.
//!
//! Threading: everything runs on one UI thread. There are no worker threads,
//! no timers except the clock, and no polling: the loop sleeps in
//! MsgWaitForMultipleObjectsEx until a window message, a WinEvent, a hotkey,
//! the clock timer or a helper-process exit wakes it.
//!
//! State access: `with(|app| ...)` borrows the single `App` mutably. Window
//! procedures only do short, non-reentrant work inside the borrow and queue
//! `Effect`s for anything that may synchronously send messages back to our
//! own windows (SetWindowPos, ShowWindow, SetForegroundWindow, menus, message
//! boxes). `flush()` runs the effects after the borrow is released. A
//! re-entrant `with` (which would be a bug) is refused and logged, never UB.

use std::cell::RefCell;
use std::path::PathBuf;

use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, UpdateWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{self, Config};
use crate::launch::ExecRequest;
use crate::tasks::{self, hwnd, raw, Hwnd, TaskList};
use crate::win;
use crate::{apps, desktop, launcher, log, shell, taskbar, ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Preview,
    Shell,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub mode: Mode,
    pub config_path: Option<PathBuf>,
    pub log_path: Option<PathBuf>,
    pub run_startup_apps: bool,
    /// Started by the watchdog: it handles EXIT_RESTART (otherwise we relaunch ourselves).
    pub supervised: bool,
}

/// Exit codes understood by the watchdog.
pub const EXIT_OK: i32 = 0;
/// Deliberate exit in shell mode: winlogon's AutoRestartShell does not
/// relaunch a shell that exits with 1 (see docs/RESEARCH.md).
pub const EXIT_SHELL_QUIT: i32 = 1;
pub const EXIT_RESTART: i32 = 3;
/// Window creation failed: the watchdog starts the fallback shell at once.
pub const EXIT_INIT_FAILED: i32 = 6;
pub const EXIT_ALREADY_RUNNING: i32 = 4;
pub const EXIT_REFUSED: i32 = 5;

// Internal messages (WM_APP range: never sent by the system).
pub const WM_APP_APPBAR: u32 = WM_APP + 1;
pub const WM_APP_STARTUP: u32 = WM_APP + 2;

pub const HOTKEY_LAUNCHER: i32 = 1;
pub const HOTKEY_RUN: i32 = 2;

pub const CMD_QUIT: usize = 1;
pub const CMD_TOGGLE_LAUNCHER: usize = 2;
pub const CMD_RELOAD: usize = 3;
pub const CMD_DUMP: usize = 4;
pub const CMD_RESTART: usize = 5;

#[derive(Debug, Clone)]
pub enum Effect {
    TaskClick(Hwnd),
    Activate(Hwnd),
    Minimize(Hwnd),
    Restore(Hwnd),
    Maximize(Hwnd),
    Close(Hwnd),
    ShowLauncher { command: bool },
    HideLauncher,
    ToggleLauncher,
    Launch(ExecRequest),
    DesktopMenu(POINT),
    TaskbarMenu(POINT),
    TaskMenu(Hwnd, POINT),
    OverflowMenu(POINT),
    PlaceTaskbar,
    TaskbarZOrder,
    PlaceDesktop,
    Reload,
    Quit(i32),
    Power(shell::PowerAction),
    Message(String),
}

pub struct App {
    pub mode: Mode,
    pub opts: Options,
    pub cfg: Config,
    pub own_pid: u32,
    pub msg_shellhook: u32,
    pub msg_command: u32,
    pub desktop: desktop::Desktop,
    pub taskbar: taskbar::Taskbar,
    pub launcher: launcher::Launcher,
    pub tasks: TaskList,
    pub apps: Vec<apps::AppEntry>,
    pub apps_lc: Vec<String>,
    pub apps_source: apps::Source,
    pub list_helper: Option<win::Handle>,
    /// When the last `--list-apps` helper was started: a helper that keeps
    /// failing is not restarted on every launcher open.
    pub list_helper_started: Option<std::time::Instant>,
    pub winevent_hooks: Vec<HWINEVENTHOOK>,
    pub shell_session: Option<shell::ShellSession>,
    pub effects: Vec<Effect>,
    pub exit_code: i32,
    /// Fullscreen window on the taskbar's monitor (0 = none).
    pub fullscreen: Hwnd,
    pub pending_replacement: Hwnd,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Diagnostics (only filled when the log is enabled): wakeups of the
    /// message loop, messages by id, WinEvents by id. Reported by `--dump`.
    static STATS: RefCell<Stats> = RefCell::new(Stats::default());
    /// Who currently holds the borrow (diagnostics for refused re-entry).
    static HOLDER: std::cell::Cell<Option<&'static std::panic::Location<'static>>> = const { std::cell::Cell::new(None) };
}

/// Runs `f` with the application state. Returns None before initialisation,
/// after shutdown, or on (refused) re-entrant access.
#[derive(Default)]
struct Stats {
    wakeups: u64,
    messages: std::collections::HashMap<(u32, isize), u64>,
    winevents: std::collections::HashMap<u32, u64>,
}

fn stat_message(m: &MSG) {
    if crate::log::enabled() {
        // Registered messages (SHELLHOOK, commands): key by wParam (the code).
        let key = if m.message >= 0xC000 || m.message == WM_TIMER || m.message == 0x118 { -(m.wParam.0 as isize) - 1 } else { m.hwnd.0 as isize };
        STATS.with(|s| *s.borrow_mut().messages.entry((m.message, key)).or_default() += 1);
    }
}

fn stats_report() -> String {
    STATS.with(|s| {
        let s = s.borrow();
        let mut m: Vec<_> = s.messages.iter().collect();
        m.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = m
            .iter()
            .take(8)
            .map(|((id, h), n)| match *h {
                0 => format!("{id:#x}@thread:{n}"),
                h if h < 0 => format!("{id:#x}/code{}:{n}", -h - 1),
                h => format!("{id:#x}@{}:{n}", tasks::class_of(hwnd(h))),
            })
            .collect();
        let mut w: Vec<_> = s.winevents.iter().collect();
        w.sort_by(|a, b| b.1.cmp(a.1));
        let we: Vec<String> = w.iter().map(|(id, n)| format!("{id:#x}:{n}")).collect();
        format!("wakeups={} messages=[{}] winevents=[{}]", s.wakeups, top.join(" "), we.join(" "))
    })
}

#[track_caller]
pub fn with<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    let caller = std::panic::Location::caller();
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut g) => {
            let prev = HOLDER.with(|h| h.replace(Some(caller)));
            let r = g.as_mut().map(f);
            HOLDER.with(|h| h.set(prev));
            r
        }
        Err(_) => {
            let holder = HOLDER.with(|h| h.get());
            crate::log!("BUG: re-entrant state access refused at {caller} (held by {holder:?})");
            None
        }
    })
}

pub fn post(e: Effect) {
    with(|a| a.effects.push(e));
}

/// Executes queued effects outside of any state borrow.
pub fn flush() {
    loop {
        let batch = with(|a| std::mem::take(&mut a.effects)).unwrap_or_default();
        if batch.is_empty() {
            break;
        }
        for e in batch {
            run_effect(e);
        }
    }
}

pub fn run(opts: Options) -> i32 {
    let loaded = config::load(opts.config_path.as_deref());
    let log_path = opts.log_path.clone().or_else(|| loaded.config.log_file.clone());
    if let Some(p) = &log_path {
        let _ = log::init(p);
    }
    crate::log!("liminal {} starting, mode {:?}, config {:?}", env!("CARGO_PKG_VERSION"), opts.mode, loaded.source);
    for w in &loaded.warnings {
        crate::log!("config warning: {w}");
    }

    // One Liminal per session.
    let _instance = match single_instance() {
        Ok(Some(h)) => h,
        Ok(None) => {
            crate::log!("another instance is running; exiting");
            return EXIT_ALREADY_RUNNING;
        }
        Err(e) => {
            crate::log!("cannot create the instance mutex: {e}");
            return EXIT_INIT_FAILED;
        }
    };

    // SAFETY: plain Win32 calls during single-threaded initialisation.
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }.map(Into::into).unwrap_or_default();
    let msg_shellhook = unsafe { RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) };
    let msg_command = unsafe { RegisterWindowMessageW(windows::core::w!("Liminal.Command")) };

    let cfg = loaded.config;
    let desk = match desktop::Desktop::create(hinst, &cfg, opts.mode) {
        Ok(d) => d,
        Err(e) => {
            ui::error_box(&format!("Cannot create the desktop window: {e}"));
            return EXIT_INIT_FAILED;
        }
    };
    let bar = match taskbar::Taskbar::create(hinst, &cfg) {
        Ok(t) => t,
        Err(e) => {
            ui::error_box(&format!("Cannot create the taskbar: {e}"));
            return EXIT_INIT_FAILED;
        }
    };
    let launch = match launcher::Launcher::create(hinst, &cfg) {
        Ok(l) => l,
        Err(e) => {
            ui::error_box(&format!("Cannot create the launcher: {e}"));
            return EXIT_INIT_FAILED;
        }
    };

    let app = App {
        mode: opts.mode,
        opts: opts.clone(),
        cfg,
        own_pid: std::process::id(),
        msg_shellhook,
        msg_command,
        desktop: desk,
        taskbar: bar,
        launcher: launch,
        tasks: TaskList::default(),
        apps: Vec::new(),
        apps_lc: Vec::new(),
        apps_source: apps::Source::None,
        list_helper: None,
        list_helper_started: None,
        winevent_hooks: Vec::new(),
        shell_session: None,
        effects: Vec::new(),
        exit_code: EXIT_OK,
        fullscreen: 0,
        pending_replacement: 0,
    };
    APP.with(|c| *c.borrow_mut() = Some(app));

    startup();
    let code = message_loop();
    shutdown();
    APP.with(|c| *c.borrow_mut() = None);
    crate::log!("exit code {code}");
    code
}

/// Ok(None): another instance holds the mutex. Err: the mutex could not be
/// created at all (reported as an initialisation failure, not as "running").
fn single_instance() -> windows::core::Result<Option<win::Handle>> {
    use windows::Win32::System::Threading::CreateMutexW;
    // SAFETY: plain call; the handle is owned by the returned guard.
    unsafe {
        let h = CreateMutexW(None, false, windows::core::w!("Local\\Liminal.WindowManager"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return Ok(None);
        }
        Ok(Some(win::Handle(h)))
    }
}

fn startup() {
    let (mode, taskbar_hwnd, desktop_hwnd) = with(|a| (a.mode, a.taskbar.hwnd, a.desktop.hwnd)).unwrap();

    // Desktop first (bottom of the z-order), then the taskbar.
    run_effect(Effect::PlaceDesktop);
    // SAFETY: our own windows.
    unsafe {
        let _ = ShowWindow(desktop_hwnd, SW_SHOWNOACTIVATE);
    }

    if mode == Mode::Shell {
        // Outside the borrow: SetShellWindow moves the desktop window, which
        // sends it messages synchronously.
        let (desk, bar, set_shell_window, win_key) =
            with(|a| (a.desktop.hwnd, a.taskbar.hwnd, a.cfg.shell_set_shell_window, a.cfg.shell_win_key_opens_launcher)).unwrap();
        let session = shell::become_shell(desk, bar, set_shell_window, win_key);
        with(|a| a.shell_session = Some(session));
    } else {
        with(|a| {
            shell::appbar_register(a.taskbar.hwnd, WM_APP_APPBAR);
            a.taskbar.appbar = true;
        });
    }
    run_effect(Effect::PlaceTaskbar);
    // SAFETY: our own window.
    unsafe {
        let _ = ShowWindow(taskbar_hwnd, SW_SHOWNOACTIVATE);
    }

    // Event sources. RegisterShellHookWindow: window create/destroy/activate/
    // title/flash/fullscreen notifications for top-level windows (documented).
    // SAFETY: our own window.
    let ok = unsafe { RegisterShellHookWindow(taskbar_hwnd) }.as_bool();
    crate::log!("RegisterShellHookWindow: {ok}");
    install_winevent_hooks();
    register_hotkeys();

    with(|a| {
        a.resync_tasks();
        // SAFETY: GetForegroundWindow has no preconditions.
        let fg = raw(unsafe { GetForegroundWindow() });
        a.tasks.set_active(fg);
        a.taskbar.update_status(&a.cfg);
        a.taskbar.schedule_clock(&a.cfg);
    });
    // Paint now (posted messages would otherwise be handled before WM_PAINT),
    // then signal readiness. The application list, needed only by the
    // launcher, is loaded after that.
    // SAFETY: our own windows; outside any state borrow.
    unsafe {
        let _ = UpdateWindow(desktop_hwnd);
        let _ = UpdateWindow(taskbar_hwnd);
    }
    if mode == Mode::Shell {
        shell::signal_shell_ready();
        // Startup apps once the shell is visible.
        // SAFETY: our own window.
        unsafe {
            let _ = PostMessageW(Some(taskbar_hwnd), WM_APP_STARTUP, WPARAM(0), LPARAM(0));
        }
    }
    flush();
    crate::log!("startup complete");
    with(|a| a.load_apps(false));
    flush();
}

fn install_winevent_hooks() {
    // Only low-volume events; never EVENT_OBJECT_LOCATIONCHANGE/NAMECHANGE ranges,
    // which fire for carets and controls of every application.
    let ranges = [
        (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
        (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
        (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    ];
    let mut hooks = Vec::new();
    for (lo, hi) in ranges {
        // SAFETY: out-of-context hook; the callback is a plain fn delivered on this thread.
        let h = unsafe {
            SetWinEventHook(lo, hi, None, Some(winevent_proc), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        };
        if h.is_invalid() {
            crate::log!("SetWinEventHook {lo:#x}-{hi:#x} failed");
        } else {
            hooks.push(h);
        }
    }
    with(|a| a.winevent_hooks = hooks);
}

fn register_hotkeys() {
    with(|a| {
        if let Some(hk) = &a.cfg.launcher_hotkey {
            // SAFETY: our own window.
            let r = unsafe {
                RegisterHotKey(Some(a.taskbar.hwnd), HOTKEY_LAUNCHER, HOT_KEY_MODIFIERS(hk.modifiers) | MOD_NOREPEAT, hk.vk)
            };
            crate::log!("hotkey {} -> {:?}", hk.text, r.is_ok());
        }
        if a.mode == Mode::Shell {
            // Win+R is free without Explorer.
            // SAFETY: our own window.
            let r = unsafe { RegisterHotKey(Some(a.taskbar.hwnd), HOTKEY_RUN, MOD_WIN | MOD_NOREPEAT, u32::from(b'R')) };
            crate::log!("hotkey Win+R -> {:?}", r.is_ok());
        }
    });
}

unsafe extern "system" fn winevent_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if crate::log::enabled() {
        STATS.with(|s| *s.borrow_mut().winevents.entry(event).or_default() += 1);
    }
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || h.is_invalid() {
        return;
    }
    match event {
        EVENT_SYSTEM_FOREGROUND => {
            with(|a| a.on_foreground(raw(h)));
        }
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => {
            with(|a| {
                let min = tasks::is_minimized(h);
                if let Some(t) = a.tasks.get_mut(raw(h)) {
                    if t.minimized != min {
                        t.minimized = min;
                        crate::log!("minimized {:#x} {min}", raw(h));
                        a.taskbar.invalidate();
                    }
                }
            });
        }
        EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED
            // Top-level windows only.
            // SAFETY: GetAncestor accepts any HWND.
            if unsafe { GetAncestor(h, GA_ROOT) } == h => {
                with(|a| a.resync_tasks());
            }
        _ => {}
    }
    flush();
}

fn message_loop() -> i32 {
    let mut msg = MSG::default();
    loop {
        let helper: Option<HANDLE> = with(|a| a.list_helper.as_ref().map(|h| h.0)).flatten();
        let handles: Vec<HANDLE> = helper.into_iter().collect();
        // SAFETY: handles are owned by App and stay open until we process their signal.
        let r = unsafe {
            MsgWaitForMultipleObjectsEx(
                if handles.is_empty() { None } else { Some(&handles) },
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if crate::log::enabled() {
            STATS.with(|s| s.borrow_mut().wakeups += 1);
        }
        if !handles.is_empty() && r.0 == WAIT_OBJECT_0.0 {
            with(|a| a.on_list_helper_exit());
            flush();
        }
        // SAFETY: standard message pump.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return msg.wParam.0 as i32;
                }
                stat_message(&msg);
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
                flush();
            }
        }
    }
}

fn shutdown() {
    // Calls that make Windows send messages back to our windows (appbar
    // removal, the work-area broadcast) run after the borrow ends.
    let (appbar, shell_session) = with(|a| {
        for h in a.winevent_hooks.drain(..) {
            // SAFETY: hooks we installed.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        // SAFETY: our own window/hotkeys.
        unsafe {
            let _ = UnregisterHotKey(Some(a.taskbar.hwnd), HOTKEY_LAUNCHER);
            let _ = UnregisterHotKey(Some(a.taskbar.hwnd), HOTKEY_RUN);
            let _ = DeregisterShellHookWindow(a.taskbar.hwnd);
        }
        let appbar = std::mem::replace(&mut a.taskbar.appbar, false).then_some(a.taskbar.hwnd);
        (appbar, a.shell_session.take())
    })
    .unwrap_or_default();
    if let Some(bar) = appbar {
        shell::appbar_remove(bar);
    }
    if shell_session.is_some() {
        shell::reset_session_settings();
    }
    let (d, t, l) = with(|a| (a.desktop.hwnd, a.taskbar.hwnd, a.launcher.hwnd)).unwrap();
    // SAFETY: our own windows; destruction runs WM_DESTROY handlers outside any borrow.
    unsafe {
        let _ = DestroyWindow(l);
        let _ = DestroyWindow(t);
        let _ = DestroyWindow(d);
    }
}

impl App {
    pub fn resync_tasks(&mut self) {
        let fresh = tasks::enumerate(self.own_pid);
        if self.tasks.sync(fresh) {
            self.request_icons();
            self.taskbar.invalidate();
            if log::enabled() {
                let list: Vec<String> = self
                    .tasks
                    .items
                    .iter()
                    .map(|t| format!("{:#x}{}{} {:?}", t.hwnd, if t.hwnd == self.tasks.active { "*" } else { "" }, if t.minimized { "_" } else { "" }, t.title))
                    .collect();
                crate::log!("tasks: {} [{}]", list.len(), list.join(", "));
            }
        }
    }

    /// Asks each new task window for its small icon asynchronously
    /// (SendMessageCallback: a hung application cannot block the shell).
    fn request_icons(&mut self) {
        for t in self.tasks.items.iter_mut().filter(|t| !t.icon_requested) {
            t.icon_requested = true;
            // SAFETY: async send; the callback receives our taskbar hwnd via dwData.
            let r = unsafe {
                SendMessageCallbackW(hwnd(t.hwnd), WM_GETICON, WPARAM(ICON_SMALL2 as usize), LPARAM(0), Some(icon_callback), self.taskbar.hwnd.0 as usize)
            };
            if r.is_err() {
                t.icon = taskbar::class_icon(hwnd(t.hwnd));
            }
        }
    }

    pub fn on_icon(&mut self, h: Hwnd, icon: isize) {
        let icon = if icon != 0 { icon } else { taskbar::class_icon(hwnd(h)) };
        if let Some(t) = self.tasks.get_mut(h) {
            if t.icon != icon {
                t.icon = icon;
                self.taskbar.invalidate();
            }
        }
    }

    pub fn on_foreground(&mut self, h: Hwnd) {
        if h != 0 && !self.tasks.contains(h) && !self.is_own_window(h) {
            // A window we have not seen (no shell-hook event yet): pick it up.
            self.resync_tasks();
        }
        if self.is_own_window(h) && h != self.desktop.hwnd.0 as Hwnd {
            // Taskbar/launcher/menus taking focus does not change the marker.
            return;
        }
        if self.tasks.set_active(h) {
            crate::log!("active {h:#x}");
            self.taskbar.invalidate();
        }
        self.check_fullscreen(h);
    }

    pub fn is_own_window(&self, h: Hwnd) -> bool {
        let mut pid = 0u32;
        // SAFETY: any HWND value is accepted.
        unsafe { GetWindowThreadProcessId(hwnd(h), Some(&mut pid)) };
        pid == self.own_pid
    }

    /// Topmost taskbar must not cover a fullscreen application on its monitor.
    pub fn check_fullscreen(&mut self, fg: Hwnd) {
        // No foreground window is a transient state while activation moves
        // (seen right after a fullscreen window takes the foreground): judge
        // the fullscreen window already known instead of dropping it.
        let fg = if fg == 0 { self.fullscreen } else { fg };
        let fs = fg != 0 && !self.is_own_window(fg) && is_fullscreen_on(hwnd(fg), self.taskbar.hwnd);
        // The effect runs later: it must use this window, not whatever is in
        // the foreground by then (activation can be refused and reverted).
        let now = if fs { fg } else { 0 };
        if now != self.fullscreen {
            self.fullscreen = now;
            crate::log!("fullscreen app on taskbar monitor: {fs} ({now:#x})");
            self.effects.push(Effect::TaskbarZOrder);
        }
    }

    pub fn on_shellhook(&mut self, code: u32, h: Hwnd) -> LRESULT {
        const HIGHBIT: u32 = 0x8000;
        match code & !HIGHBIT {
            HSHELL_WINDOWREPLACING => {
                // lParam = the window that is about to replace another one
                // (hung-app ghost); HSHELL_WINDOWREPLACED follows with the old one.
                self.pending_replacement = h;
            }
            HSHELL_WINDOWREPLACED => {
                let new = std::mem::take(&mut self.pending_replacement);
                if new != 0 && self.tasks.replace(h, new) {
                    self.request_icons();
                    self.taskbar.invalidate();
                }
                self.resync_tasks();
            }
            HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED => {
                self.resync_tasks();
            }
            HSHELL_WINDOWACTIVATED => {
                // Also re-checks fullscreen (not for our own windows: the
                // launcher opening over a fullscreen app must not raise the bar).
                self.on_foreground(h);
            }
            HSHELL_REDRAW => {
                if code & HIGHBIT != 0 {
                    // HSHELL_FLASH: window requests attention.
                    if h != self.tasks.active {
                        if let Some(t) = self.tasks.get_mut(h) {
                            t.flashing = true;
                        }
                    }
                } else if let Some(t) = self.tasks.get_mut(h) {
                    t.title = tasks::title_of(hwnd(h));
                    crate::log!("title {:#x} {:?}", h, t.title);
                    t.icon_requested = false;
                    self.request_icons();
                } else {
                    self.resync_tasks();
                }
                self.taskbar.invalidate();
            }
            HSHELL_TASKMAN => {
                // Ctrl+Esc / Windows key when we are the taskman window (shell mode).
                self.effects.push(Effect::ToggleLauncher);
                return LRESULT(1);
            }
            HSHELL_APPCOMMAND => {
                // Volume/media keys not handled by the focused app. Explorer
                // applies volume keys itself; Liminal does not (yet): logged
                // for the compatibility tests (docs/KNOWN_LIMITATIONS.md).
                crate::log!("appcommand {:#x}", (h >> 16) & 0x0fff);
            }
            other => crate::log!("shellhook code {other} ({h:#x})"),
        }
        LRESULT(0)
    }

    pub fn load_apps(&mut self, force_refresh: bool) {
        let include_packaged = self.cfg.launcher_include_packaged_apps;
        let cache = apps::cache_path();
        if self.apps_source != apps::Source::AppsFolder {
            if let Some(v) = cache.as_deref().and_then(|p| apps::load_cache(p, include_packaged)) {
                self.set_apps(v, apps::Source::AppsFolder);
            } else if self.apps_source == apps::Source::None {
                let v = apps::scan_dirs(&apps::start_menu_dirs());
                self.set_apps(v, apps::Source::StartMenu);
            }
        }
        let stale = cache
            .as_deref()
            .map(|p| apps::cache_age(p).is_none_or(|age| age > apps::REFRESH_AFTER))
            .unwrap_or(false);
        let retry_ok = self.list_helper_started.is_none_or(|t| t.elapsed() > apps::REFRESH_AFTER);
        if (stale && retry_ok || force_refresh) && self.list_helper.is_none() {
            if let Some(p) = cache {
                self.list_helper_started = Some(std::time::Instant::now());
                self.list_helper = crate::launch::spawn_list_apps(&p);
                crate::log!("list-apps helper started: {}", self.list_helper.is_some());
            }
        }
    }

    fn set_apps(&mut self, v: Vec<apps::AppEntry>, src: apps::Source) {
        crate::log!("apps: {} entries from {:?}", v.len(), src);
        self.apps_lc = v.iter().map(|e| e.name.to_lowercase()).collect();
        self.apps = v;
        self.apps_source = src;
        if self.launcher.visible {
            self.launcher.refilter(&self.apps_lc, &self.cfg);
        }
    }

    fn on_list_helper_exit(&mut self) {
        let Some(h) = self.list_helper.take() else { return };
        let mut code = 0u32;
        // SAFETY: valid process handle owned by us (closed when `h` drops).
        unsafe {
            let _ = windows::Win32::System::Threading::GetExitCodeProcess(h.0, &mut code);
        }
        crate::log!("list-apps helper exited with {code}");
        if code == 0 {
            if let Some(v) = apps::cache_path().and_then(|p| apps::load_cache(&p, self.cfg.launcher_include_packaged_apps)) {
                self.set_apps(v, apps::Source::AppsFolder);
            }
        }
    }

    pub fn reload_config(&mut self) {
        let loaded = config::load(self.opts.config_path.as_deref());
        for w in &loaded.warnings {
            crate::log!("config warning: {w}");
        }
        self.cfg = loaded.config;
        self.desktop.apply_config(&self.cfg);
        self.taskbar.apply_config(&self.cfg);
        self.launcher.apply_config(&self.cfg);
        self.taskbar.update_status(&self.cfg);
        self.taskbar.schedule_clock(&self.cfg);
        self.effects.push(Effect::PlaceDesktop);
        self.effects.push(Effect::PlaceTaskbar);
        if !loaded.warnings.is_empty() {
            let msg = loaded.warnings.join("\n");
            self.effects.push(Effect::Message(format!("Configuration warnings:\n\n{msg}")));
        }
    }

    pub fn dump_state(&self) {
        let m = crate::sysinfo::self_memory();
        crate::log!(
            "dump: tasks={} active={:#x} fullscreen={:#x} apps={} ({:?}) launcher_visible={} taskbar={:?} \
             private_bytes={} working_set={} private_ws={}",
            self.tasks.items.len(),
            self.tasks.active,
            self.fullscreen,
            self.apps.len(),
            self.apps_source,
            self.launcher.visible,
            self.taskbar.rect,
            m.private_bytes,
            m.working_set,
            m.private_working_set
        );
        crate::log!("dump: stats {}", stats_report());
        // Screen coordinates of the taskbar buttons (used by the shell tests
        // to click the real buttons).
        let (ox, oy) = (self.taskbar.rect.left, self.taskbar.rect.top);
        if let Some(r) = self.taskbar.layout.launcher {
            crate::log!("dump: button launcher {},{}", ox + (r.l + r.r) / 2, oy + (r.t + r.b) / 2);
        }
        for (t, r) in self.tasks.items.iter().zip(self.taskbar.layout.tasks.iter()).take(self.taskbar.visible_tasks) {
            crate::log!("dump: button {:#x} {},{}", t.hwnd, ox + (r.l + r.r) / 2, oy + (r.t + r.b) / 2);
        }
        for t in &self.tasks.items {
            crate::log!(
                "dump: task {:#x} minimized={} flashing={} icon={} {:?}",
                t.hwnd,
                t.minimized,
                t.flashing,
                t.icon != 0,
                t.title
            );
        }
    }
}

unsafe extern "system" fn icon_callback(target: HWND, _msg: u32, _data: usize, result: LRESULT) {
    with(|a| a.on_icon(raw(target), result.0));
}

/// True if `w` covers the whole monitor that hosts `taskbar`.
pub fn is_fullscreen_on(w: HWND, taskbar: HWND) -> bool {
    // SAFETY: plain queries on arbitrary HWNDs.
    unsafe {
        if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() {
            return false;
        }
        let cls = tasks::class_of(w);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "LiminalDesktop") || GetShellWindow() == w {
            return false;
        }
        let tb_mon = win::monitor_of_window(taskbar);
        if MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST) != tb_mon.handle {
            return false;
        }
        let mut r = RECT::default();
        if GetWindowRect(w, &mut r).is_err() {
            return false;
        }
        let m = tb_mon.rect;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}

// ---------------------------------------------------------------- effects

fn run_effect(e: Effect) {
    crate::log!("effect {e:?}");
    match e {
        Effect::TaskClick(h) => {
            let w = hwnd(h);
            // SAFETY: queries/commands on another app's window; all non-blocking.
            let (fg, iconic) = unsafe { (GetForegroundWindow(), IsIconic(w).as_bool()) };
            if iconic {
                run_effect(Effect::Restore(h));
            } else if fg == w {
                run_effect(Effect::Minimize(h));
            } else {
                run_effect(Effect::Activate(h));
            }
        }
        Effect::Activate(h) => activate(hwnd(h)),
        Effect::Restore(h) => {
            // SAFETY: async show; does not wait for the target thread.
            unsafe {
                let _ = ShowWindowAsync(hwnd(h), SW_RESTORE);
            }
            activate(hwnd(h));
        }
        Effect::Minimize(h) => {
            // WM_SYSCOMMAND lets the application apply its own minimise logic
            // (e.g. minimise-to-tray) and never blocks us.
            // SAFETY: posting to another window.
            unsafe {
                if PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)).is_err() {
                    let _ = ShowWindowAsync(hwnd(h), SW_MINIMIZE);
                }
            }
        }
        Effect::Maximize(h) => {
            // SAFETY: async show.
            unsafe {
                let _ = ShowWindowAsync(hwnd(h), SW_MAXIMIZE);
            }
            activate(hwnd(h));
        }
        Effect::Close(h) => {
            // SAFETY: posting to another window.
            unsafe {
                let _ = PostMessageW(Some(hwnd(h)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
            }
        }
        Effect::ShowLauncher { command } => launcher::show(command),
        Effect::HideLauncher => launcher::hide(),
        Effect::ToggleLauncher => {
            if with(|a| a.launcher.visible).unwrap_or(false) {
                launcher::hide();
            } else {
                launcher::show(false);
            }
        }
        Effect::Launch(req) => crate::launch::launch(&req),
        Effect::Message(m) => ui::info_box(&m),
        Effect::DesktopMenu(pt) => ui::desktop_menu(pt),
        Effect::TaskbarMenu(pt) => ui::desktop_menu(pt),
        Effect::TaskMenu(h, pt) => ui::task_menu(h, pt),
        Effect::OverflowMenu(pt) => ui::overflow_menu(pt),
        Effect::PlaceTaskbar => taskbar::place(),
        Effect::TaskbarZOrder => taskbar::apply_zorder(),
        Effect::PlaceDesktop => desktop::place(),
        Effect::Reload => {
            with(|a| {
                a.reload_config();
                // Re-read the cache so include_packaged_apps applies now.
                a.apps_source = apps::Source::None;
                a.load_apps(false);
            });
            crate::launcher::sync_edit_font();
            // SAFETY: our own window; registering hotkeys sends no messages.
            unsafe {
                let bar = with(|a| a.taskbar.hwnd).unwrap_or_default();
                let _ = UnregisterHotKey(Some(bar), HOTKEY_LAUNCHER);
                let _ = UnregisterHotKey(Some(bar), HOTKEY_RUN);
            }
            register_hotkeys();
        }
        Effect::Quit(code) => {
            with(|a| a.exit_code = code);
            // SAFETY: posts WM_QUIT to this thread.
            unsafe { PostQuitMessage(code) };
        }
        Effect::Power(action) => shell::power(action),
    }
}

/// Brings a window to the foreground. We are allowed to because we are
/// acting on user input that our process received (taskbar click, hotkey).
pub fn activate(w: HWND) {
    // SAFETY: plain calls on another app's window; INPUT array on our stack.
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindowAsync(w, SW_RESTORE);
        }
        // If the application shows a modal dialog, activate the dialog.
        let popup = GetLastActivePopup(w);
        let target = if !popup.is_invalid() && IsWindowVisible(popup).as_bool() { popup } else { w };
        if SetForegroundWindow(target).as_bool() {
            return;
        }
        // No synthetic-input tricks against the foreground lock (they are
        // what keyloggers do, and antivirus heuristics quarantine the binary;
        // see docs/KNOWN_LIMITATIONS.md). SwitchToThisWindow is exported,
        // "not intended for general use", and used by Alt+Tab.
        crate::log!("SetForegroundWindow({:#x}) refused; SwitchToThisWindow", raw(target));
        SwitchToThisWindow(target, true);
    }
}
