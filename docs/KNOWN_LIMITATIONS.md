# Known limitations

Liminal is a Phase 1 proof of concept. This list covers what it does not do,
what is not yet verified, and the risks of using it as a shell.

## Not implemented (out of scope for Phase 1)

- **Notification area (system tray).** Without Explorer there is no
  `Shell_TrayWnd`: `Shell_NotifyIcon` calls fail, and applications that live
  only in the tray (or minimize to it) cannot be reached. This is the most
  visible gap for everyday use.
- **Notifications.** Toasts and the notification center belong to Explorer
  and ShellExperienceHost; without them notifications are not shown.
- **Volume, media and brightness keys.** Liminal receives `HSHELL_APPCOMMAND`
  but does not apply the change (Explorer does this itself). Applications that
  handle these keys while focused still work.
- **Explorer hotkeys**: Win+E, Win+D, Win+number, Win+X and the like.
- **Taskbar features of Explorer**: grouping, pinning, jump lists, thumbnails,
  progress and overlay icons (`ITaskbarList3` calls talk to Explorer and have
  no effect without it), per-monitor taskbars. One taskbar is shown, on the
  primary monitor, listing windows from every monitor.
- **Appbar server.** In shell mode there is no `Shell_TrayWnd`, so other
  applications' appbars (third-party docks and bars using `SHAppBarMessage`)
  get no answer and do not reserve screen space.
- Virtual desktops UI, file manager, settings UI, tiling, plugins, themes,
  installer, auto-update. The UI text is English only (day and month names in
  the clock are localized).

## Found in the Windows Sandbox runs

- **Packaged (UWP/MSIX) apps do not start without Explorer.** Settings
  failed with "file system error" (-2147219200) in every valid run with
  Explorer stopped, and opened through the same launch path while Explorer
  was running. Starting `ShellAppRuntime.exe` (part of Windows) made Settings
  open, but only with `[shell] set_shell_window = false`: with Liminal's
  desktop registered as the shell window, ShellAppRuntime exits with code 2.
  Liminal does not start ShellAppRuntime yet.
- **The Windows key needs the shell window.** With `set_shell_window = false`
  the key does nothing although Liminal is the taskman window
  (`SetTaskmanWindow` succeeds). ShellAppRuntime also registers its own
  taskman window, and after it exits no taskman window is left. So today the
  configuration that allows packaged apps loses the Windows key (Win+R and
  Alt+F1 still work), and the default configuration keeps the key but
  cannot start packaged apps.
- **Browsers keep running in the background** after their last window closes
  (Edge kept five processes and about 50 MiB). This is the browser's own
  setting, not something the shell controls; Explorer behaves the same.

## Not yet verified (pending the VM runs)

- **Per-user Shell value** (`HKCU\...\Winlogon\Shell`) on build 26300: recent
  `userinit.exe` builds read the registry directly; whether the per-user value
  is honoured is unconfirmed. The machine-wide value is known to work.
- Lock/unlock, Ctrl+Alt+Del, sleep/resume, DPI and resolution changes and
  multi-monitor in shell mode (the Sandbox cannot test them: its display
  ignores mode changes and it has one display and no sleep).
- **Elevated windows.** Liminal normally runs without elevation (in the
  Sandbox it ran elevated, so this was not tested); User Interface
  Privilege Isolation blocks posting `WM_SYSCOMMAND` to windows of elevated
  processes, so minimize/maximize/close from the taskbar may silently fail for
  them. Activation should still work.
- Startup programs: the Sandbox showed `runonce.exe /AlternateShellStartup`
  started once per session and not again after a shell restart; that it
  runs the Run and RunOnce keys and the Startup folders at logon needs the
  VM.
- **File Explorer windows and `SetShellWindow`.** Other shells report that
  registering a shell window breaks File Explorer's automatic refresh (its
  change-notification server is looked up through the shell window). In the
  Sandbox a folder window opened, worked and closed in both variants, and
  Explorer did not take over the session in either; automatic refresh was
  not tested.

## Behaviour to be aware of

- **Foreground lock.** Windows decides who may take the foreground. Activation
  from the taskbar runs on a user click and normally succeeds; if Windows
  refuses, Liminal falls back to `SwitchToThisWindow`. A launcher opened by a
  command from a background process (`liminal --toggle-launcher` started by a
  script) may appear without keyboard focus; the hotkey path does not have
  this problem. Liminal never injects synthetic input to get around the lock.
- **Exit code 1 is ambiguous.** Task Manager "End task" and `taskkill /f` end
  a process with code 1, the code Liminal uses for a deliberate exit. As with
  Explorer, the shell is then not restarted (docs/RECOVERY.md).
- **Session settings when Liminal exits.** The work area and the
  minimized-window arrangement are reset to "no shell" values (full primary
  monitor, minimized windows shown as an icon row) rather than to what they
  were before Liminal started; Explorer or any other shell started afterwards
  sets its own. If the watchdog itself is killed while the shell crashes,
  nobody resets them until the next sign-in.
- **Wallpaper image memory.** An image wallpaper is decoded once into a bitmap
  per monitor size: width x height x 4 bytes (about 8 MiB at 1920x1080, 33 MiB
  at 3840x2160), counted in Liminal's private memory. `wallpaper = "system"`
  (draws Windows' own wallpaper with `PaintDesktop`) and a solid colour cost
  nothing extra.
- **Application list.** The full `shell:AppsFolder` list is cached on disk
  and refreshed by a helper process at start and when the launcher opens, if
  the cache is older than two minutes (until the first refresh completes,
  only Start Menu shortcuts are listed). Newly installed apps may appear with
  that delay. Only names are searched.
- **Undocumented interfaces** are used where Windows offers nothing else:
  `SetShellWindow`, `SetTaskmanWindow` (resolved at run time; missing exports
  only disable the feature), the shell-hook fullscreen codes 53/54, the
  ready events, and `SwitchToThisWindow`. A Windows update could change them.

## Distribution

- The binary is **not code-signed**. During development Kaspersky quarantined
  two builds (one of them used `SendInput`, since removed); builds that carry
  a VERSIONINFO resource have not been flagged so far. A public release needs
  code signing; antivirus heuristics may still react to an unknown executable
  that registers shell hooks and manages other windows.
- Only Windows 11 (build 26100 and later) on x64 has been considered.

## Measurement limits

- Numbers measured on the development host were taken while the machine was
  in use; numbers from Windows Sandbox are preliminary (shared pages with the
  host, dynamic memory). Definitive figures need the dedicated Hyper-V VM with
  fixed RAM (docs/BENCHMARKS.md).
