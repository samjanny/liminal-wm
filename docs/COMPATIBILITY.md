# Compatibility

Status values: **passed**, **failed**, **not run**, **unsupported** (cannot be
tested in that environment, or not implemented by design). Nothing in this
file is inferred: a row is "passed" only if an automated check or a recorded
observation says so. Expectations taken from research are labelled as such.

How the results are produced:

| Script | Environment | What it does |
|---|---|---|
| `scripts/test-preview.ps1` | any desktop with Explorer | starts `liminal --preview` with a log, drives a test window, checks the log and Win32 state |
| `scripts/test-shell.ps1` | Windows Sandbox or a disposable VM only | stops Explorer, runs `liminal --shell`, launches each app through Liminal's own launch path, clicks the real taskbar buttons, keyboard and system checks, recovery |
| `scripts/sandbox/Invoke-SandboxRun.ps1` | host | runs the scenarios above in fresh sandboxes and collects `results.json` files |

## 1. Preview mode (Explorer running), host

Windows 11 Pro build 26300, it-IT, 1920x1080 at 96 DPI, single monitor,
release build of 2026-12-08 13:45, `scripts/test-preview.ps1 -IdleSeconds 15`.

| Check | Status | Detail |
|---|---|---|
| Taskbar window visible after start | passed | "startup complete" seen after at most 389 ms (polling every 100 ms); log timestamps put startup at 73-128 ms |
| Desktop window visible | passed | |
| Appbar: work area excludes the taskbar | passed | work area 0,0-1920,1002; bar 0,1002-1920,1032 |
| Desktop above Explorer's desktop (Progman), below applications | passed | z-order index 191 vs 192 |
| New window appears in the task list | passed | Notepad |
| Active marker follows the foreground window | passed | |
| Minimize reflected on the taskbar | passed | |
| Restore reflected on the taskbar | passed | |
| Maximized window stays inside the work area | passed | -8,-8-1928,1010 (invisible borders) vs work area bottom 1002 |
| Title change with non-ASCII characters | passed | Latin accents, CJK, guillemets |
| Taskbar steps behind a fullscreen window | not run | the probe window was refused the foreground by Windows (the test runner was a background process); a z-order race found during this test was fixed |
| Taskbar topmost again after fullscreen | passed | |
| Closed window removed from the task list | passed | |
| `--toggle-launcher` opens the launcher with focus | failed | launcher visible but not focused: the calling process had no foreground right. Since then the control process passes its right on (`AllowSetForegroundWindow`) and the test asserts only visibility; focus is asserted by the hotkey test |
| Launcher closes | passed | |
| Alt+F1 opens the launcher with focus | not run | needs synthetic input (`-SyntheticInput`), not used on a machine in use |
| Idle: no polling | failed | 993 context switches in 15 s. Cause found with the wakeup counters: the launcher's edit control kept keyboard focus after hiding, so its caret timer kept firing; fixed (focus released on hide). After the fix: 0 context switches in 10 s before the launcher is used, about 4 per second afterwards for a few seconds while Windows flashes a window whose activation it refused (user32 timer 0xFFF8, ends by itself), plus legitimate events from the user's own windows |
| `--quit` exits with code 0 | passed | |
| Work area restored on exit | passed | |
| No BUG or panic lines in the log | passed | |

The full preview test has not been re-run on the host after the two fixes,
by choice: it moves focus and resizes maximized windows on a machine in use.
It was run in Windows Sandbox instead (run `20261208-175925-preview`, commit
a36a7de, environment as in section 2, a WinForms test window because the
image has no Notepad): **all 21 checks passed**, including the two that had
failed or not run on the host: the taskbar stepped behind the fullscreen
window, Alt+F1 opened the launcher with focus, and the idle check saw 4
context switches and 0 ms CPU in 30 s.

Applications seen in the task list during the host runs (log observation,
preview mode): Windows Terminal, a Firefox-based browser, Task Manager,
File Explorer, Notepad. Titles, including non-ASCII ones, were correct.

## 2. Shell mode (Explorer stopped), Windows Sandbox

Windows Sandbox on the development host: Windows 11 Enterprise build 26100,
it-IT, 4 GB RAM, one 1520x823 display, no network, the release binary mapped
read-only. Each run is a fresh sandbox: `Run-InSandbox.ps1` sets
`AutoRestartShell` to 0, stops Explorer, then `scripts/test-shell.ps1` starts
`liminal --shell` (watchdog and shell) and runs every check. The sandbox
logon script runs elevated, so Liminal and every launched app ran elevated
too. Raw results: `benchmarks/sandbox-2026-12-08/`.

The two columns are the two values of `[shell] set_shell_window`:

- **default** (`true`, Liminal's desktop registered with `SetShellWindow`):
  run `20261208-182327-shell`, commit f8dbfd3;
- **no shell window** (`false`): run `20261208-181740-shell-noshellwindow`,
  commit 2c2fe8b (same binary as f8dbfd3, which changed only test scripts).

Earlier runs of the same day gave the same results, except where a test
script error was found and fixed (noted below).

An application row is **passed** only if all of these held: launched through
Liminal's own launch helper (`liminal --exec`, the launcher's code path), its
window appeared in Liminal's task list, a real mouse click on its taskbar
button minimized it and a second click restored it, maximizing kept it inside
the work area, closing it removed it from the task list.

| Application or feature | Default | No shell window | Detail |
|---|---|---|---|
| Command Prompt | passed | passed | window in 0.37-0.38 s |
| Windows PowerShell | passed | passed | 0.35-0.41 s |
| Task Manager | passed | passed | 0.76-0.80 s |
| Control Panel | passed | passed | opens in an explorer.exe folder window (`CabinetWClass`); 1.2 s |
| Registry Editor | passed | passed | 0.35 s (no elevation prompt: the session was elevated) |
| File Explorer (folder window) | passed | passed | `explorer.exe C:\Windows` opens a folder window; Explorer did **not** start the desktop or taskbar in either variant. Automatic refresh of folder contents not tested |
| Microsoft Edge | passed | passed | 3.4-3.7 s; keeps 5-6 background processes after its window closes (browser setting) |
| Settings (UWP, `ms-settings:`) | **failed** | **failed** | "Errore nel file system (-2147219200)" message box; the same launch with Explorer running opens Settings (control check, passed in every run) |
| Settings after starting `ShellAppRuntime.exe` | **failed** | passed | default: ShellAppRuntime exits at once with code 2. No shell window: it keeps running, takes over the taskman window, and Settings opens (`ApplicationFrameHost`) |
| Calculator (UWP), Paint, Notepad, Windows Terminal | unsupported | unsupported | not installed in the Sandbox image |
| Firefox, Chrome, VS Code | not run | not run | not in the image, no network: Hyper-V VM |
| Windows key opens the launcher | passed | **failed** | `SetTaskmanWindow` succeeds in both variants, but the key reaches Liminal only when a shell window is registered. With ShellAppRuntime running, and after it is stopped, the key still does nothing (no taskman window is left) |
| Win+R (launcher in command mode) | passed | passed | hotkey registered by Liminal |
| Alt+F1 (launcher) | passed | passed | |
| Alt+Tab | passed | passed | handled by the system |
| Ctrl+Shift+Esc (Task Manager) | passed | passed | handled by the system |
| Win+E, Win+D | unsupported | unsupported | Explorer hotkeys, not implemented |
| Volume keys | unsupported | unsupported | `HSHELL_APPCOMMAND` is received; applying the change is not implemented |
| Fullscreen window covers the taskbar | passed | passed | taskbar leaves the topmost band and is below the fullscreen window |
| Taskbar topmost again after fullscreen | passed | passed | |
| Ctrl+Alt+Del, lock / unlock, DPI change | not run | not run | cannot be synthesized or would leave the sandbox locked: manual checks |
| Resolution change | unsupported | unsupported | `ChangeDisplaySettings` reports success but the Sandbox display stays at 1520x823 |
| Sleep / resume, multi-monitor | unsupported | unsupported | not available in Windows Sandbox |

Shell duties and recovery (identical in both variants unless noted):

| Check | Status | Detail |
|---|---|---|
| Start: watchdog and shell running, desktop and taskbar visible | passed | 0.18-0.32 s from starting the watchdog to a visible taskbar in the five runs after startup was reordered to paint first (two earlier runs took about 6 s while the Sandbox was still busy after Explorer had been stopped) |
| Desktop registered with `SetShellWindow` | passed | default variant; skipped by configuration in the other |
| Taskman window registered (`SetTaskmanWindow`) | passed | |
| Minimized windows hidden (`ARW_HIDE`) | passed | |
| Work area excludes the taskbar | passed | |
| Ready event signalled | passed | `ShellDesktopSwitchEvent` set; the two `msgina` ready events do not exist on this build |
| Startup programs runner | passed | `runonce.exe /AlternateShellStartup` started once |
| Killed shell restarted by the watchdog | passed | 1.63-1.76 s, of which 1.5 s is the deliberate restart delay |
| Restarted shell does not run startup programs again | passed | (one earlier run reported "failed" because the test read the log before the line was written; fixed in the test) |
| `liminal --restart` | passed | 1.05-1.08 s |
| `liminal --quit` | passed | shell and watchdog end, watchdog exit code 1, no fallback |
| Three crashes within 60 s | passed | watchdog starts Explorer (`Shell_TrayWnd` present) and exits |
| No BUG or panic lines in the log | passed | |

Test script errors found and fixed during these runs (not Liminal defects):
an Edge window that appeared after the 20 s timeout was attributed to the
next application, Settings, so one run showed Edge "failed" and Settings
"passed"; windows are now matched by process name and Edge gets 60 s. Earlier
runs also stumbled over Notepad missing from the image and PowerShell 5.1
strict-mode details.

Problems in Liminal found by these runs and fixed: with no shell window, a
transient null foreground right after a fullscreen window took the
foreground made the taskbar topmost again over the fullscreen window
(fixed in 2c2fe8b; passed since).
