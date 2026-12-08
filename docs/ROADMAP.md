# Roadmap

Each phase ends with measurements and a written go / no-go, like Phase 1.
Items are ordered by how much they decide whether Liminal can be used as a
daily shell, not by effort.

## Phase 1: proof of concept (current)

Done:

- Research on the Windows 11 shell and on existing alternative shells.
- Desktop, taskbar, launcher, shell duties, watchdog, configuration.
- Preview mode validated on a real desktop; idle behaviour measured.
- Test and measurement scripts for preview, shell mode and Windows Sandbox.

Still open in Phase 1:

1. Run every Sandbox scenario (`scripts/sandbox/Invoke-SandboxRun.ps1
   -Scenario all`) and record the results in docs/COMPATIBILITY.md and
   docs/BENCHMARKS.md.
2. Answer the open questions in docs/RESEARCH.md section 12, above all:
   packaged-app activation without Explorer, the Win key through
   `SetTaskmanWindow`, File Explorer with and without `SetShellWindow`.
3. Fix what those runs find; independent code review.
4. Final feasibility report.

## Phase 2: measured shell replacement in a VM

- Dedicated Hyper-V Windows 11 VM, fixed RAM, one image for every scenario.
- Real replacement at logon through the Winlogon `Shell` value (per user if
  build 26300 honours it, otherwise machine wide); welcome-screen timing,
  startup programs, sign out, restart, shut down, lock, sleep.
- Definitive A / C / N benchmarks (docs/BENCHMARKS.md protocol), three boots
  each, plus a long-running session (8 h with scripted window activity) to
  detect memory, handle or GDI leaks.
- Applications that the Sandbox cannot test: Firefox, Chrome, VS Code,
  Windows Terminal, Office if available; elevated windows.
- Packaged apps: test `ShellAppRuntime.exe`
  (`EnableUniversalAppsForCustomShell`) if they do not activate.

## Phase 3: the gaps that block daily use

In order of importance:

1. **Notification area**: a `Shell_TrayWnd` window implementing the tray
   protocol (`Shell_NotifyIcon` over `WM_COPYDATA`), `TaskbarCreated`
   broadcast, icon menus and balloon fallbacks; appbar server for third-party
   bars. ManagedShell (Apache-2.0) is the reference.
2. **Volume and media keys** through the Core Audio API (`IAudioEndpointVolume`)
   on `HSHELL_APPCOMMAND`, with a minimal on-screen indicator.
3. **Hotkeys** people rely on: Win+D (show desktop), Win+E (open a folder
   window), Win+number.
4. Per-monitor taskbars; taskbar on the monitor of the active window.
5. Task filter refinements from ManagedShell (`ITaskList_Deleted`, immersive
   frames), `ITaskbarList` basics (progress) if a tray window exists.
6. Network and battery status as text, without flyouts.

## Phase 4: distribution

- Code signing (antivirus heuristics react to unsigned executables that hook
  shell events and manage other windows).
- Installer-free setup: a command that registers and unregisters the shell
  for the current user with a verified rollback.
- Localized UI text.
- Accessibility: UI Automation for the taskbar and launcher, high-contrast
  colours, keyboard navigation of the taskbar.

## Not planned

Animations, transparency effects, widgets, web content, plugins, telemetry,
online search, automatic updates. Each would cost memory, wakeups or trust
for little benefit in a minimal shell.
