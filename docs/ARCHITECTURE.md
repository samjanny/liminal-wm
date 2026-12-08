# Architecture

Liminal is one Windows executable (`liminal.exe`, about 400 KB) written in
Rust against Win32 and GDI through the `windows` crate, with no other runtime
dependency. It draws a desktop background, a taskbar and an application
launcher, and in shell mode it also performs the duties Explorer performs for
the session. It does not replace or wrap any Windows component: windows are
still managed by the system window manager (user32/win32k) and composed by DWM.

## Roles of the executable

| Command line | Role | Lifetime |
|---|---|---|
| `liminal` or `liminal --preview` | desktop + taskbar + launcher next to Explorer (appbar) | until quit |
| `liminal --shell` | **watchdog**: starts and supervises the shell child | session |
| `liminal --shell --no-watchdog --supervised` | **shell**: desktop + taskbar + launcher + shell duties | session (restarted by the watchdog) |
| `liminal --exec FILE [--params P] [--verb V]` | launch helper (ShellExecuteEx / packaged app activation) | milliseconds |
| `liminal --list-apps OUT` | enumerates `shell:AppsFolder` into a cache file | about 0.5 s |
| `liminal --quit / --restart / --toggle-launcher / --reload / --dump` | posts a command to the running instance | immediate |

The resident process never loads the shell namespace (shell32 folders, COM
handlers, shell extensions). Everything that needs it runs in a short-lived
copy of the same executable. This keeps the resident private memory at about
2 MiB and keeps third-party shell extensions out of the shell process: a
crash or hang in a handler cannot take the shell down.

## Threads and event loop

One UI thread owns every window. The loop is
`MsgWaitForMultipleObjectsEx(QS_ALLINPUT, MWMO_INPUTAVAILABLE)` with an
infinite timeout; the only handle it also waits on is the `--list-apps`
helper process while one is running. There are no polling timers. The other
threads in the process (three in measurements) are created by Windows (loader
and thread-pool workers) and stay blocked.

Wakeup sources, all event-driven:

| Source | API | Used for |
|---|---|---|
| Shell hook messages | `RegisterShellHookWindow` (documented) | window created/destroyed/activated, title redraw, flash, replaced (hung windows), fullscreen enter/exit (codes 53/54, undocumented), GETMINRECT, TASKMAN, APPCOMMAND |
| WinEvents, out of context | `SetWinEventHook(WINEVENT_OUTOFCONTEXT)` for `EVENT_SYSTEM_FOREGROUND`, `EVENT_SYSTEM_MINIMIZESTART..END`, `EVENT_OBJECT_CLOAKED..UNCLOAKED` only | foreground marker, minimized state, cloaking |
| Clock | `SetCoalescableTimer`, re-armed for the next minute boundary (next second only if the format shows seconds) | clock and memory text |
| Hotkeys | `RegisterHotKey` (launcher hotkey; Win+R in shell mode) | launcher |
| System broadcasts | `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE`, `WM_TIMECHANGE`, `WM_POWERBROADCAST`, appbar callbacks | layout, wallpaper, clock |
| Commands | registered message `Liminal.Command` | `--quit`, `--dump`, ... |

High-volume WinEvent ranges (location, name, value changes) are never hooked:
they fire for carets and controls of every application.

## State and re-entrancy

All state lives in one `App` value in a thread-local `RefCell`, reached only
through `app::with(|app| ...)`. Many Win32 calls send messages back to our own
windows synchronously (`SetWindowPos`, `ShowWindow`, `SetForegroundWindow`,
`TrackPopupMenu`, `MessageBox`, even `GetWindowText` on our own windows). Such
calls are never made while the state is borrowed: handlers push an `Effect`
onto a queue and `app::flush()` runs the queue after each dispatched message,
outside the borrow. A refused nested borrow is logged with both call sites
(`#[track_caller]`) instead of panicking.

## Windows

| Window | Class | Style | Notes |
|---|---|---|---|
| Desktop | `LiminalDesktop` | `WS_POPUP`, `WS_EX_TOOLWINDOW`, covers the virtual screen | Shell mode: `HWND_BOTTOM` and registered with `SetShellWindow`. Preview: inserted directly above Explorer's `Progman`, so it covers Explorer's desktop and stays below every application. Paints a solid colour, the system wallpaper (`PaintDesktop`) or an image decoded once by WIC into a per-monitor DIB. Right click opens the desktop menu. |
| Taskbar | `LiminalTaskbar` | `WS_EX_TOOLWINDOW`, `WS_EX_TOPMOST`, `WS_EX_NOACTIVATE` | Preview: an appbar negotiated with Explorer (`SHAppBarMessage`). Shell: sets the work area itself (`SPI_SETWORKAREA`). Leaves the topmost band and sits behind a fullscreen window on its monitor. |
| Launcher | `LiminalLauncher` + `EDIT` child | popup, topmost | Shown on demand at one fifth of the work area height; hidden on Esc, on launch and on deactivation. Keyboard focus is released before hiding (an edit control that keeps focus keeps its caret timer running). |

Rendering is GDI with a memory back buffer per paint, per-monitor-v2 DPI
awareness (manifest) and fonts created for the window DPI. The GDI choice was
measured against Direct2D/DirectWrite (`experiments/render-probe`,
`benchmarks/render-probe-raw.json`): GDI used about 26 MiB less private
memory and 14 fewer threads, with a faster first paint.

## Task list

`EnumWindows` is run only on create/destroy/cloak events (and when a
foreground window is not yet known); everything else updates one entry.
A top-level window is a task when it is visible, not DWM-cloaked, not owned by
Liminal's process and not an Explorer shell window; `WS_EX_APPWINDOW` then
forces inclusion, otherwise tool windows, owned windows and no-activate
windows are excluded. Windows of our own process are recognised before any
text query. Titles are read with `GetWindowTextW`, which never blocks on a
hung window; icons are requested asynchronously with
`SendMessageCallbackW(WM_GETICON)` and fall back to the class icon.

Taskbar actions use the same paths as Explorer: a click activates
(`SetForegroundWindow` on the last active popup, falling back to
`SwitchToThisWindow`), minimizes the foreground task or restores a minimized
one; minimize, maximize and close are posted as `WM_SYSCOMMAND` so that the
application handles them as if its own caption buttons were used.

## Launching and application discovery

`launch::launch` calls `AllowSetForegroundWindow(ASFW_ANY)` and starts
`liminal --exec`. The helper initialises COM (STA), calls `ShellExecuteExW`
(App Paths, documents, URLs, verbs such as `runas`) and, for
`shell:AppsFolder\<AUMID>` entries, `IApplicationActivationManager`.

The launcher lists Start Menu shortcuts (`.lnk`, `.url`, `.appref-ms` under
the user and common Programs folders, scanned in process without COM) and,
when enabled, every entry of `shell:AppsFolder` (Win32 and packaged apps),
enumerated by `liminal --list-apps` at below-normal priority into
`%LOCALAPPDATA%\Liminal\apps.tsv`. At start the cache is used if present
(the shortcut scan only when it is not); the helper refreshes it at start and
when the launcher opens, if the cache is older than two minutes. Search is a linear scan with a
small ranking function (exact, prefix, word start, initials, substring,
subsequence); there is no index and no background indexing.

## Shell duties (shell mode)

| Duty | API | Status |
|---|---|---|
| Shutdown order | `SetProcessShutdownParameters(0x100)` | documented |
| Hide minimized windows (no icon row) | `SPI_SETMINIMIZEDMETRICS` with `ARW_HIDE`, not persisted | documented |
| Work area | `SPI_SETWORKAREA` with `SPIF_SENDCHANGE`, not persisted | documented |
| Shell window | `SetShellWindow` (configurable) | undocumented export, resolved at run time |
| Win key, Ctrl+Esc | `SetTaskmanWindow` -> `WM_SYSCOMMAND/SC_TASKLIST`, `HSHELL_TASKMAN` | undocumented export, resolved at run time |
| Ready signal (ends the welcome screen) | named events `ShellDesktopSwitchEvent`, `msgina: ShellReadyEvent` | undocumented |
| Startup programs | `runonce.exe /AlternateShellStartup` once per session (KB 951048) | documented |
| Lock, sign out, restart, shut down | `LockWorkStation`, `ExitWindowsEx` | documented |

Session settings are not saved and restored: after a crash and a restart the
"original" values would be the ones the crashed instance had set. On a clean
exit, and from the watchdog when the shell ended without cleaning up (exit
code 1 from Task Manager or `taskkill`, or before starting the fallback),
they are reset to what a session without a shell needs: no `ARW_HIDE` (so
minimized windows stay reachable as an icon row) and the whole primary
monitor as work area. A shell started afterwards applies its own values.

## Watchdog and exit codes

`liminal --shell` is the process winlogon starts. It owns one hidden window
(to see `WM_QUERYENDSESSION`/`WM_ENDSESSION`), no timers and no threads, and
waits on the shell child's process handle.

| Child exit code | Meaning | Watchdog action |
|---|---|---|
| 0 | quit (preview semantics) | stop |
| 1 | deliberate exit in shell mode, or killed with `taskkill /f` / Task Manager "End task" | stop |
| 3 | restart requested (`--restart`, menu) | restart now, without startup apps |
| 4 | another instance is running | stop |
| 5 | refused (`--shell` while another shell runs) | stop |
| 6 | window creation failed | start the fallback shell |
| anything else (crash, `Stop-Process`) | unexpected | restart after 1.5 s; after 3 such exits within 60 s start the fallback (`[shell] fallback`, default `explorer.exe`) |

Nothing is restarted while the session is ending. These codes are used only
between the supervised child and the watchdog. Any shell-mode process that
winlogon could have started (the watchdog, or `--shell --no-watchdog`) exits
with 1 for every deliberate outcome, including "another shell is running",
because winlogon's AutoRestartShell relaunches the shell on any other code.
Without a watchdog, exit code 3 makes the process relaunch itself after
releasing its single-instance mutex.

## Configuration

`config/liminal.toml` documents every key. Lookup order: `--config FILE`,
`liminal.toml` next to the executable, `%APPDATA%\Liminal\config.toml`,
built-in defaults. The parser (`toml_lite.rs`) implements the TOML subset the
file needs (tables, strings, integers, floats, booleans, arrays) and reports
errors with line numbers; unknown keys and bad values become warnings and the
default is used. `--reload` (or the desktop menu) re-reads it.

## Diagnostics

Logging is off by default and costs one branch per call site. `--log FILE`
writes timestamped lines (task list changes, effects, shell duties).
`--dump` adds the state, memory counters, the taskbar button positions and the
cumulative wakeup sources (loop wakeups, messages by id, WinEvents by id),
which is how the idle behaviour is verified. A panic is written to
`%LOCALAPPDATA%\Liminal\crash.log`; the binary aborts on panic (no unwinding)
so the watchdog sees a crash exit code.

## Source map

| Module | Lines | Purpose |
|---|---|---|
| `main.rs` | 278 | command line, roles, panic hook, relaunch |
| `app.rs` | 869 | state, event loop, effects, shell-hook and WinEvent handling |
| `taskbar.rs` | 823 | layout (pure, unit-tested), painting, input, placement, z-order |
| `launcher.rs` | 514 | launcher window, search UI, keyboard handling |
| `config.rs`, `toml_lite.rs` | 941 | configuration and the TOML subset parser |
| `tasks.rs` | 308 | task filter (pure), window queries, task list |
| `launch.rs` | 296 | command parsing, helper processes, ShellExecuteEx, app activation |
| `win.rs` | 277 | UTF-16 strings, RAII handles, GDI helpers, DPI, monitors |
| `shell.rs` | 259 | shell duties, appbar protocol, power actions |
| `clock.rs` | 244 | strftime subset with localized names, tick alignment |
| `desktop.rs`, `wallpaper.rs` | 357 | desktop window, WIC wallpaper decoding and fitting |
| `watchdog.rs` | 225 | supervision policy (pure, unit-tested) and loop |
| `ui.rs` | 200 | menus and message boxes |
| `apps.rs`, `search.rs` | 304 | application discovery, cache, ranking |
| `sysinfo.rs`, `log.rs` | 125 | memory counters, logging |

About 6000 lines including tests. Every `unsafe` block is a call into Win32
and carries a `SAFETY` comment; there is no `unsafe` data-structure code.
