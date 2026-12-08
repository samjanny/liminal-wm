# Recovery and safe operation

Liminal in **preview** mode changes nothing persistent: it is an ordinary
application that registers an appbar with Explorer. Shell mode replaces the
session's shell and must only be used where losing the shell costs nothing:
Windows Sandbox or a disposable virtual machine with a checkpoint.

Never register Liminal as the shell of an account you depend on until the
open points below have been verified on your Windows build.

## 1. Preview mode

| Situation | What to do |
|---|---|
| Quit | desktop menu "Exit Liminal (preview)", `liminal --quit`, or end `liminal.exe` in Task Manager |
| Restart | desktop menu "Restart Liminal" or `liminal --restart` |
| The work area stays reduced after a crash | Explorer normally drops the appbar of a destroyed window; if not, start and quit Liminal again (`liminal`, then `liminal --quit`) or restart Explorer from Task Manager |
| Something looks wrong | run with `--log %TEMP%\liminal.log`, then `liminal --dump` and read the log |

## 2. Shell mode in Windows Sandbox (supported test environment)

Everything happens inside a disposable session: closing the Sandbox window
discards it. `scripts/sandbox/Invoke-SandboxRun.ps1` stages a read-only copy
of the binaries and scripts and runs the tests; the guest writes only to its
results folder.

Inside the Sandbox, shell mode is entered by stopping Explorer after setting
`AutoRestartShell=0` (otherwise winlogon restarts Explorer):

```powershell
Set-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon' AutoRestartShell 0 -Type DWord
Stop-Process -Name explorer -Force
C:\Liminal\bin\liminal.exe --shell --log C:\Results\liminal.log
```

To return to Explorer inside the Sandbox: `liminal --quit`, then run
`explorer.exe` from Task Manager ("Run new task") or from a console.

## 3. Shell at logon in a virtual machine

Take a VM checkpoint first. Copy `liminal.exe` (and optionally `liminal.toml`)
to a folder that standard users cannot modify, for example `C:\Liminal`.

On Windows 11 Pro the only shell replacement mechanism is the Winlogon `Shell`
value (Shell Launcher requires Enterprise, Education or IoT).

**Per user (preferred, unverified on build 26300).** Historically honoured;
recent `userinit.exe` builds read the registry directly and it is not yet
confirmed that the per-user value is still used (docs/RESEARCH.md):

```bat
reg add "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "C:\Liminal\liminal.exe --shell" /f
```

Restore (then sign out and in):

```bat
reg delete "HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /f
```

**Machine wide (VM only, administrator).** Affects every account:

```bat
reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "C:\Liminal\liminal.exe --shell" /f
```

Restore:

```bat
reg add "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon" /v Shell /t REG_SZ /d "explorer.exe" /f
```

Keep `AutoRestartShell` at its default (1): winlogon then restarts the
configured shell if the watchdog process itself dies unexpectedly.

## 4. Getting out of a session without a working shell

In order of preference:

1. **Liminal's own menu.** Right click the desktop: "Sign out...", "Restart
   Liminal", "Exit Liminal...". The launcher (Win key, Alt+F1 or Win+R) can
   run `taskmgr`, `cmd` or any program.
2. **Task Manager.** Ctrl+Alt+Del is handled by winlogon and always works:
   choose Task Manager, then "Run new task" and enter `explorer.exe` (starts
   Explorer as the shell for this session, once Liminal has exited) or
   `C:\Liminal\liminal.exe --shell`. Whether Ctrl+Shift+Esc works without
   Explorer is checked by the Sandbox test (docs/COMPATIBILITY.md).
3. **Sign out** from the Ctrl+Alt+Del screen, then fix the registry from
   another account or restore the checkpoint.
4. **Safe Mode with Command Prompt** (Shift + Restart, Troubleshoot, Startup
   Settings) starts `cmd.exe` as the shell (`SafeBoot\AlternateShell`); run
   the restore command from section 3 there.
5. **Another administrator account**: edit HKLM directly, or load the user's
   `NTUSER.DAT` in regedit (File, Load Hive) to remove the per-user value.
6. **Restore the VM checkpoint.**

## 5. What happens on abnormal exits

| Event | Result |
|---|---|
| The shell process crashes or is killed with `Stop-Process` (exit code not 0/1/3/4/5/6) | the watchdog restarts it after 1.5 s, without rerunning startup programs |
| Three such exits within 60 s | the watchdog starts the fallback (`[shell] fallback`, default `explorer.exe`) and exits |
| Window creation fails at startup (exit code 6) | fallback started immediately |
| The shell process is ended with Task Manager "End task" or `taskkill /f` (exit code 1) | treated as deliberate, like Explorer: no restart. Use "Run new task" |
| "Exit Liminal" from the menu, or `liminal --quit` | shell and watchdog exit with 1; winlogon does not restart them; the session continues without a shell |
| The watchdog is killed, the shell keeps running | the shell keeps working unsupervised; if the watchdog died with a code other than 1, winlogon starts the configured shell again, whose child exits at once because an instance is running |
| Sign out, restart, shut down | the watchdog sees `WM_QUERYENDSESSION` and never restarts during the session end |
| Panic in the shell | `%LOCALAPPDATA%\Liminal\crash.log` gets a record, the process aborts, the watchdog restarts it |

Session settings changed by shell mode (work area, minimized-window
arrangement) are never persisted. When the shell exits cleanly, when it is
ended from Task Manager, and before the watchdog starts the fallback, they are
reset for a session without a shell: the whole primary monitor is the work
area and minimized windows appear as small title bars at the bottom of the
screen, so they can still be reached without a taskbar.

## 6. Watchdog cost

The watchdog is a second process with one hidden window, no timers and no
threads of its own, blocked on the shell's process handle. Its memory is
reported separately in docs/BENCHMARKS.md. `liminal --shell --no-watchdog`
runs the shell without it; then winlogon's AutoRestartShell is the only
safety net (restart unless the exit code is 1).
