# Research summary

This is the synthesis of the research done before and during Phase 1. The
detailed notes, with every source, are:

- [`research/windows-shell-apis.md`](research/windows-shell-apis.md): how the
  Windows 11 shell is put together, the APIs and protocols a replacement
  needs, how applications behave without Explorer; includes read-only checks
  of the build 26300 system binaries and registry.
- [`research/alternative-shells.md`](research/alternative-shells.md): how
  existing alternative shells solve the same problems (Cairo and
  ManagedShell, RetroBar, ReactOS Explorer, LiteStep, bbLean, Open-Shell,
  komorebi, GlazeWM, Seelen UI, YASB, ExplorerPatcher, Windhawk mods), with
  their licenses.
- [`BENCHMARKS.md`](BENCHMARKS.md) section 1: the GDI versus Direct2D
  experiment.

Status tags used below: **documented** (Microsoft Learn or KB), **semi**
(documented but "not intended for general use"), **undocumented** (exported
or observable only), **unverified** (plausible, not confirmed by a primary
source or a local test).

## 1. What Explorer is, and what stays without it

| Component | Role | Without Explorer |
|---|---|---|
| Kernel, drivers, services | | unchanged |
| winlogon | logon, Ctrl+Alt+Del (secure attention sequence), starts userinit and dwm, restarts the shell (`AutoRestartShell`) | unchanged |
| dwm | composition of every window | unchanged |
| user32 / win32k | window management: creation, z-order, focus, minimize/maximize, Alt+Tab switcher | unchanged |
| userinit | runs logon scripts, then starts the Winlogon `Shell` command | unchanged |
| sihost (Shell Infrastructure Host) | started by winlogon, not by Explorer | still running |
| explorer.exe | desktop, taskbar, tray server, appbar server, Start menu host, hotkeys (Win+E, Win+D, ...), startup programs, change notifications for folder windows, immersive shell that activates packaged apps | **replaced by Liminal** for desktop, taskbar, launcher and startup programs only |
| StartMenuExperienceHost, ShellExperienceHost, SearchHost, Widgets, TextInputHost | packaged UI hosts, started on demand by Explorer | not started by Liminal |

Consequence: replacing the shell does not touch window management. Windows
still open, move, minimize, maximize and switch the same way; what
disappears is what Explorer itself serves.

## 2. Official ways to run an alternative shell

| Mechanism | Availability | Notes |
|---|---|---|
| Winlogon `Shell` value (HKLM, historically also HKCU) | all editions | the only mechanism on Pro. On build 26300 userinit reads the registry directly (no IniFileMapping) and has a new `Winlogon\ShellPrograms\<exe>` key; whether HKCU is honoured is **unverified** |
| Shell Launcher v1/v2 | Enterprise, Education, IoT only | v2 (`CustomShellHost`) can host UWP apps |
| Assigned Access | kiosk | cannot host a custom Win32 shell |
| `runonce.exe /AlternateShellStartup` | all | documented (KB 951048) way for a non-Explorer shell to run the startup programs once per session |
| `ShellAppRuntime.exe` + `EnableUniversalAppsForCustomShell` | present on build 26300 | built from Shell Launcher v2 sources; may provide the immersive shell packaged apps need; **unverified**, and reported to sign the session out if it fails to start |

`AutoRestartShell` (winlogon) relaunches the configured shell when it exits
with any code other than 1 (**undocumented**, consistent across Cairo's
comments and field reports). Liminal therefore exits with 1 on purpose.

## 3. Applications without Explorer

| Feature used by applications | Server | Without Explorer |
|---|---|---|
| Notification icons (`Shell_NotifyIcon`) | `Shell_TrayWnd` (`WM_COPYDATA`, undocumented format) | fails |
| Appbars (`SHAppBarMessage`) | `Shell_TrayWnd` | fails |
| `ITaskbarList*` (progress, overlay, fullscreen marking) | Explorer's taskband | no effect |
| Packaged apps (Settings, Calculator, Store), toasts, flyouts | Explorer's immersive shell | activation reported to stop at the splash screen (Cairo issues); **to be tested** |
| Folder window auto-refresh | change notification server reached through the shell window | breaks when another process registers the shell window (Cairo #434) |
| Startup programs | Explorer | `runonce /AlternateShellStartup` |
| Win32 applications, consoles, browsers, editors | none | work |

## 4. Window enumeration and monitoring

- **Events**: `RegisterShellHookWindow` (semi) delivers created, destroyed,
  activated, redraw (title), flash, replaced (hung window ghosts), and the
  undocumented fullscreen enter/exit codes 53/54. Out-of-context WinEvent hooks
  add foreground, minimize start/end and DWM cloaking. This is the consensus of
  Cairo/ManagedShell, RetroBar and ReactOS; polling is never needed.
- **Initial list and resync**: `EnumWindows`.
- **Which windows are tasks** (consensus rule): visible, not cloaked, no owner
  unless `WS_EX_APPWINDOW`, not `WS_EX_TOOLWINDOW`, not `WS_EX_NOACTIVATE`
  unless `WS_EX_APPWINDOW`. Refinements seen in ManagedShell and not yet in
  Liminal: the `ITaskList_Deleted` window property and immersive frames
  without `WS_EX_WINDOWEDGE`.
- **Minimized windows**: a shell sets `ARW_HIDE` in the minimized metrics so
  minimized windows are not drawn as icons at the bottom of the screen; LiteStep
  and ReactOS note this is needed before registering for shell hooks.
- **Titles and icons** must never block on hung windows: `GetWindowText` for
  other processes' windows does not send messages; icons through
  `SendMessageCallback` or `SendMessageTimeout`.

## 5. Foreground, activation, minimize

`SetForegroundWindow` is subject to the foreground lock: allowed when the
calling process received the last input, among other conditions. A taskbar
click satisfies it. Shells fall back to `SwitchToThisWindow` (semi, used by
Alt+Tab). Some (RetroBar) inject a dummy key to obtain the foreground right;
Liminal does not, because synthetic input is what keyloggers do and an
antivirus quarantined a build that did it. Minimize, maximize and close are
sent as `WM_SYSCOMMAND` so that applications handle them as their own
caption buttons; User Interface Privilege Isolation blocks this for elevated
windows when the shell is not elevated (**unverified** in practice).

## 6. Taskbar registration and work area

With Explorer running, a bar must be an appbar (`SHAppBarMessage`, documented)
and Explorer adjusts the work area. As the shell, Liminal sets the work area
itself (`SPI_SETWORKAREA`, documented, not persisted) and keeps its bar
topmost except while a fullscreen window is in the foreground on its monitor
(shell-hook codes 53/54 plus a geometric check, as ManagedShell does).

## 7. Start menu replacement and application discovery

The Start menu is a packaged app hosted by StartMenuExperienceHost; it cannot
be reused without Explorer. Sources of applications for a launcher:

- Start Menu folders (`FOLDERID_Programs`, `FOLDERID_CommonPrograms`):
  shortcuts, documented, cheap to scan without COM.
- `shell:AppsFolder`: every application the Start menu lists, including
  packaged apps with their AUMIDs (documented shell namespace, needs COM and
  shell32 state, so Liminal enumerates it in a short-lived helper process and
  caches the result).
- Launching: `ShellExecuteEx` (App Paths, documents, URLs, verbs);
  `IApplicationActivationManager::ActivateApplication` for AUMIDs.

No indexing service is used; the list is a few hundred names and a linear scan
per keystroke costs microseconds.

## 8. Notifications and tray

Out of scope for Phase 1. A tray needs a `Shell_TrayWnd` window implementing
the undocumented `WM_COPYDATA` protocol and broadcasting `TaskbarCreated`
(ManagedShell's TrayService is the reference implementation, Apache-2.0).
Toasts and the notification center need the immersive shell.

## 9. Multi-monitor and DPI

Per-monitor-v2 DPI awareness in the manifest; layout and fonts are computed
for the DPI of the monitor a window is on and recomputed on `WM_DPICHANGED`.
The desktop window spans the virtual screen; the taskbar sits on the primary
monitor and lists windows from all monitors. Per-monitor taskbars are future
work. None of this has been verified on real multi-monitor or mixed-DPI
setups yet.

## 10. Existing projects and licenses

| Project | License | Use for Liminal |
|---|---|---|
| ManagedShell, Cairo, RetroBar | Apache-2.0 | may be adapted with attribution and change notices |
| Open-Shell, YASB | MIT | may be adapted with attribution |
| ReactOS Explorer and shell32 | LGPL-2.1+ | study only |
| LiteStep, bbLean, GlazeWM, ExplorerPatcher | GPL | study only |
| Seelen UI | AGPL | study only |
| komorebi | source-available, derived works not allowed | study only; nothing transcribed |

Liminal's code is original; no code was copied from any of these projects.

## 11. Decisions taken from the research

| Question | Decision |
|---|---|
| Rendering | GDI (measured: Direct2D costs about 27 MiB private memory and 14 threads) |
| Event source | shell hook + three narrow WinEvent ranges; no polling |
| Shell-namespace work | short-lived helper processes, never in the resident shell |
| Startup programs | `runonce.exe /AlternateShellStartup` instead of a custom runner |
| Deliberate exit | exit code 1; watchdog for crashes |
| `SetShellWindow` | on by default, configurable, both variants tested |
| Win key | `SetTaskmanWindow` (undocumented, resolved at run time) |
| Foreground lock | no synthetic input; `SwitchToThisWindow` fallback |

## 12. Open questions

The list with test procedures is in `research/windows-shell-apis.md`,
section 13. Answers from the Windows Sandbox runs of 2026-12-08 (build
26100, Explorer stopped inside a running session; docs/COMPATIBILITY.md):

| # | Question | Answer so far |
|---|---|---|
| 1 | Is the per-user `Shell` value honoured on build 26300? | open (needs the VM: the Sandbox always logs on with Explorer) |
| 2 | Do packaged apps activate without Explorer, and does `ShellAppRuntime.exe` change that? | no: Settings fails ("file system error", -2147219200) and opens while Explorer runs. With `ShellAppRuntime.exe` started it opens, but only if no other window is registered as the shell window (otherwise ShellAppRuntime exits with code 2) |
| 3 | Does the Win key reach a window registered with `SetTaskmanWindow`? Ctrl+Shift+Esc, Alt+Tab? | yes, but only while a shell window is registered (`SetShellWindow`); without it the key does nothing. ShellAppRuntime registers its own taskman window. Ctrl+Shift+Esc and Alt+Tab work without Explorer |
| 4 | Can a non-elevated shell minimize and close elevated windows? | open: in the Sandbox the test session, and so Liminal, ran elevated |
| 5 | Welcome-screen wait with the ready events; does userinit signal them? | open (logon only, VM). `ShellDesktopSwitchEvent` exists in a running session and was set; the two `msgina` events do not exist on this build |
| 6 | File Explorer windows with and without `SetShellWindow` | a folder window opens, works and closes in both cases and Explorer does not take over the session; automatic refresh not tested |
