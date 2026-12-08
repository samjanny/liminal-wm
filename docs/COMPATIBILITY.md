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
It runs again in the Sandbox (`preview` scenario).

Applications seen in the task list during the host runs (log observation,
preview mode): Windows Terminal, a Firefox-based browser, Task Manager,
File Explorer, Notepad. Titles, including non-ASCII ones, were correct.

## 2. Shell mode (Explorer stopped)

Not run yet: Windows Sandbox is not enabled on the development machine.
`scripts/test-shell.ps1` covers every row below; the Sandbox image does not
contain Firefox, Chrome, VS Code or Windows Terminal (and the sandbox has no
network to install them), so those rows need the Hyper-V VM.

| Application or feature | Status | Expectation from research (not a result) |
|---|---|---|
| Notepad | not run | Win32: expected to work |
| Command Prompt, Windows PowerShell | not run | console windows: expected to work |
| Task Manager | not run | expected to work |
| Control Panel, Registry Editor | not run | expected to work (elevation prompt for regedit) |
| File Explorer as a file manager | not run | with `SetShellWindow` it should open a folder window; without it, it may start the whole Explorer shell (both variants are tested) |
| Microsoft Edge | not run | expected to work (no network in the Sandbox) |
| Settings (UWP) | not run | packaged apps may not finish activating without Explorer's immersive shell; `ShellAppRuntime.exe` is a candidate fix |
| Calculator (UWP) | not run | same as Settings, if the package is in the image |
| Firefox, Chrome, VS Code, Windows Terminal | not run | need the Hyper-V VM |
| Win key opens the launcher | not run | via `SetTaskmanWindow` (`SC_TASKLIST` / `HSHELL_TASKMAN`) |
| Win+R | not run | registered by Liminal in shell mode |
| Alt+Tab | not run | handled by the system, expected to work |
| Ctrl+Shift+Esc | not run | unclear whether it needs Explorer |
| Win+E, Win+D | not run | Explorer hotkeys, not implemented by Liminal: expected unsupported |
| Volume keys | not run | `HSHELL_APPCOMMAND` is received; applying the change is not implemented: unsupported |
| Ctrl+Alt+Del -> Task Manager | not run | handled by winlogon; cannot be synthesized, manual check |
| Lock / unlock | not run | manual check |
| Sleep / resume | unsupported in the Sandbox | Hyper-V VM |
| Fullscreen window | not run | |
| Resolution change | not run | `ChangeDisplaySettings` inside the Sandbox |
| DPI change | not run | manual check |
| Multi-monitor | unsupported in the Sandbox | single virtual display |
| Shell restart and crash recovery | not run | watchdog restart, `--restart`, `--quit`, fallback to Explorer after 3 crashes |
| Startup programs | not run | `runonce.exe /AlternateShellStartup` |
