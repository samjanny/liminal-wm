# Alternative Windows shells: a technical reference survey

> Research note for **Liminal Window Manager**, a native Rust proof of concept that replaces the Windows 11 Explorer shell (desktop, taskbar, keyboard launcher; GDI; single-threaded, event-driven Win32).
> Date: 2026-12-08. This note is research only. It is **not legal advice**. Get a real legal review before you copy any code.

**Method.** I read the source of shallow clones, treating it as untrusted data and executing none of it. GitHub metadata and issues came through `gh`, and API semantics came from Microsoft Learn. These are the commits I read:

| Repo | Branch @ commit |
|---|---|
| [cairoshell/ManagedShell](https://github.com/cairoshell/ManagedShell) | master @ `6c1586d8e9` |
| [cairoshell/cairoshell](https://github.com/cairoshell/cairoshell) | master @ `8a589397a2` |
| [dremin/RetroBar](https://github.com/dremin/RetroBar) | master @ `c6e84b05af` |
| [reactos/reactos](https://github.com/reactos/reactos) (`base/shell/explorer`, `dll/win32/shell32/shelldesktop`) | master @ `9425bc5179` |
| [lsdev/litestep](https://github.com/lsdev/litestep) | master @ `2b1c9eeb73` |
| [diab0l/bbMean](https://github.com/diab0l/bbMean) (bbLean 1.17 fork) | master @ `5734928600` |
| [Open-Shell/Open-Shell-Menu](https://github.com/Open-Shell/Open-Shell-Menu) | master @ `729c3686d0` |
| [LGUG2Z/komorebi](https://github.com/LGUG2Z/komorebi) | master @ `72aa4c97ad` |
| [glzr-io/glazewm](https://github.com/glzr-io/glazewm) | main @ `5709ad0a3c` |
| [eythaann/Seelen-UI](https://github.com/eythaann/Seelen-UI) | master @ `784c74cfc9` |
| [amnweb/yasb](https://github.com/amnweb/yasb) | main @ `4c1dc8424f` |
| [valinet/ExplorerPatcher](https://github.com/valinet/ExplorerPatcher) | master @ `7f9e2b600e` |
| [ramensoftware/windhawk-mods](https://github.com/ramensoftware/windhawk-mods) | main @ `867f1c70a7` |

Abbreviations used below for base URLs:
`MS/` = `https://github.com/cairoshell/ManagedShell/blob/master/src/`,
`CAIRO/` = `https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/`,
`RB/` = `https://github.com/dremin/RetroBar/blob/master/RetroBar/`,
`ROS/` = `https://github.com/reactos/reactos/blob/master/`,
`LS/` = `https://github.com/lsdev/litestep/blob/master/litestep/`,
`BB/` = `https://github.com/diab0l/bbMean/blob/master/blackbox/blackbox/`,
`KOMO/` = `https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/`,
`GZ/` = `https://github.com/glzr-io/glazewm/blob/main/packages/`,
`SLU/` = `https://github.com/eythaann/Seelen-UI/blob/master/src/background/`,
`YASB/` = `https://github.com/amnweb/yasb/blob/main/src/core/`.
Links below spell out the full URL.

---

## 0. Executive summary for Liminal

1. **Shell-mode detection**: every shell checks `GetShellWindow() == NULL` at startup, before it creates any window. Cairo and RetroBar do this, and so does ReactOS, which also checks that the HKLM Winlogon `Shell` value names its own exe. See [Cairo InitializationRoutines](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/Cairo%20Desktop/CairoApplicationInitializationService.InitializationRoutines.cs) and [ROS explorer.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp).
2. **Logon handshake**: open and set the named event `ShellDesktopSwitchEvent` (Vista and later). Older code also sets `msgina: ShellReadyEvent` and `Global\msgina: ShellReadyEvent`. Setting all of them is harmless. Sources: [MS ShellHelper.SetShellReadyEvent](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/ShellHelper.cs), [LS litestep.cpp](https://github.com/lsdev/litestep/blob/master/litestep/litestep.cpp), [ROS explorer.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp). If no shell signals, the Welcome screen stays for up to about 30 s ([Raymond Chen, 2025](https://devblogs.microsoft.com/oldnewthing/20250428-00/?p=111121)).
3. **Taskbar event source (consensus)**: use `RegisterShellHookWindow` plus `RegisterWindowMessage("SHELLHOOK")`, and add `SetWinEventHook(EVENT_OBJECT_CLOAKED..EVENT_OBJECT_UNCLOAKED, WINEVENT_OUTOFCONTEXT|WINEVENT_SKIPOWNPROCESS)` so windows are re-evaluated when they cloak or uncloak. Seed the list with `EnumWindows` at startup ([MS TasksService.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/TasksService.cs)). Before registering, set `MINIMIZEDMETRICS.iArrange |= ARW_HIDE`. LiteStep's comment says this "is necessary to enable WH_SHELL-style hooks, including RegisterShellHook"; ReactOS has the same note ([LS litestep.cpp](https://github.com/lsdev/litestep/blob/master/litestep/litestep.cpp), [ROS explorer.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp)).
4. **Taskbar eligibility rule (consensus)**: include a window when it is visible, not DWM-cloaked, has `(owner == NULL || WS_EX_APPWINDOW)`, does not have `WS_EX_TOOLWINDOW`, has `(!WS_EX_NOACTIVATE || WS_EX_APPWINDOW)`, has no `ITaskList_Deleted` property, and is not an "immersive shell" frame. section 4.1 has the details.
5. **Fullscreen**: on Windows 8+, the shell hook delivers the undocumented codes `HSHELL_FULLSCREENENTER = 53` and `HSHELL_FULLSCREENEXIT = 54`. `ITaskbarList2::MarkFullscreenWindow` arrives as `WM_USER+60` on the window named by the `TaskbandHWND` property. Back both up with a geometric check ([MS FullScreenHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/FullScreenHelper.cs)).
6. **Tray server**: register a window of class `Shell_TrayWnd` and handle `WM_COPYDATA`: dwData 0 is AppBar, 1 is NotifyIcon, 3 is an icon-rect query. Then broadcast `TaskbarCreated` ([MS TrayService.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/TrayService.cs)). The wire format is undocumented.
7. **Critical pitfall: calling `SetShellWindow` breaks File Explorer auto-refresh.** The `SHChangeNotify` server lives in the shell window, and ReactOS shell32 finds it with `GetShellWindow()` plus `WM_USER+25` ([Cairo #434](https://github.com/cairoshell/cairoshell/issues/434), [ROS changenotify.cpp](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/changenotify.cpp)).
8. **Hard limit: UWP apps cannot be activated without explorer.exe.** That includes the Settings app, toasts, Action Center, and the Wi-Fi, volume, and battery flyouts. The only supported workaround is Shell Launcher v2 (`CustomShellHost.exe`), which needs an Enterprise or Education SKU. Sources: [Cairo #365](https://github.com/cairoshell/cairoshell/issues/365), [#936](https://github.com/cairoshell/cairoshell/issues/936), [#373](https://github.com/cairoshell/cairoshell/issues/373), [Microsoft Learn: Shell Launcher](https://learn.microsoft.com/windows/configuration/shell-launcher).
9. **Startup apps**: read Run, RunOnce, RunOnceEx, Policies\Explorer\Run, and both Startup folders. Honour `Explorer\StartupApproved\*`, where an odd first byte means disabled. Use a volatile `StartupHasBeenRun` session key so a crashed shell does not run them a second time ([MS StartupRunner.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/SupportingClasses/StartupRunner.cs), [ROS startup.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/startup.cpp)).
10. **Crash and exit semantics**: Winlogon `AutoRestartShell` relaunches the *HKLM* shell when the shell process exits with code 0. Cairo exits with code 1 on purpose so it does not get replaced by Explorer ([Cairo CairoApplication.xaml.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/Cairo%20Desktop/CairoApplication.xaml.cs)).
11. **Licenses**: we can adapt code from ManagedShell, Cairo, and RetroBar (Apache-2.0, with attribution and change notices) and from Open-Shell and YASB (MIT). ReactOS (LGPL-2.1+) and LiteStep, bbLean, GlazeWM, ExplorerPatcher, and Seelen UI (GPL or AGPL) are study only. **komorebi is not open source**: its license forbids distributing derived works, so treat it as study only and do not transcribe it (section 6).

---

## 1. Legend

- **Doc**: documented, supported Win32/COM API.
- **Semi**: documented but marked "not intended for general use", for example [`RegisterShellHookWindow`](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow) and `SwitchToThisWindow`.
- **Undoc**: undocumented export, message, structure, or COM interface (`SetShellWindow`, `SetTaskmanWindow`, `HSHELL` 53/54, the `Shell_TrayWnd` `WM_COPYDATA` format, ITaskbarList `WM_USER+n` messages, `ImmersiveShell`).
- **Shell mode**: the Winlogon `Shell` value starts our exe and no Explorer is running. **Overlay mode**: we run on top of Explorer and hide its taskbar.

---

## 2. Per-project analysis

### 2.1 ManagedShell (C# library behind Cairo and RetroBar)

| | |
|---|---|
| Language | C# (.NET Framework 4.8 / .NET 6+; WPF dispatcher) |
| License | **Apache-2.0** ([LICENSE](https://github.com/cairoshell/ManagedShell/blob/master/LICENSE)). Two embedded files have their own permissive notices: `ComTaskScheduler.cs` (MIT, 2014 Matthias) and `IApplicationActivationManager.cs` (Microsoft, ISC-style). No NOTICE file |
| Status | Active (last push Dec 2026) |
| Architecture | [`ShellManager`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell/ShellManager.cs) composes `TrayService` + `ExplorerTrayService` -> `NotificationArea`, `TasksService` -> `Tasks`, `FullScreenHelper`, `ExplorerHelper`, and `AppBarManager`. It runs on one UI thread with message-only `NativeWindowEx` sinks and 100 ms `DispatcherTimer` polls |

**Desktop and z-order.** [`ShellWindow`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/SupportingClasses/ShellWindow.cs) creates a native `WS_POPUP|WS_VISIBLE` window with `WS_EX_TOOLWINDOW|WS_EX_NOACTIVATE` that spans `SystemInformation.VirtualScreen`. It removes `WS_EX_NOACTIVATE` after creation and then calls `SetShellWindow(hwnd)` (Undoc). It turns `WM_SETTINGCHANGE` into events: `SPI_SETWORKAREA` raises WorkAreaChanged, and `SPI_SETDESKWALLPAPER` raises WallpaperChanged and returns `MA_NOACTIVATE`. Cairo parents its WPF desktop to this window (see section 2.2).

**Taskbar window list.** [`TasksService.Initialize`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/TasksService.cs) runs these steps in order:
- It creates a hidden message window and calls `SetTaskmanWindow(hwnd)` (Undoc; the code comment says "prevent other shells from working properly"). It then calls `RegisterShellHookWindow` and registers the `SHELLHOOK`, `TaskbarCreated`, and `TaskbarButtonCreated` messages.
- On Windows 8+ it hooks `EVENT_OBJECT_CLOAKED..UNCLOAKED` (out of context, skip own process). On Windows 7 with multiple monitors it hooks `EVENT_OBJECT_LOCATIONCHANGE`; Windows 8+ uses `HSHELL_MONITORCHANGED` (16) instead.
- It sets the `TaskbandHWND` property on the topmost `Shell_TrayWnd` so that in-process `ITaskbarList` objects send their `WM_USER+n` messages to it.
- It sets `MINIMIZEDMETRICS` (`iWidth=140`, `ARW_HIDE`).
- It calls `EnumWindows` to seed the list. It sends `TaskbarButtonCreated` to each window, but only in shell mode and never on Server Core.

Shell hook handling covers `WINDOWCREATED`, `DESTROYED`, `REPLACING`/`REPLACED` (14/13), `WINDOWACTIVATED` and `RUDEAPPACTIVATED` (0x8004, where `lParam == 0` means the desktop was activated), `FLASH` (0x8006), `REDRAW`, `ENDTASK`, `MONITORCHANGED`, `FULLSCREENENTER`/`EXIT` (53/54), and `GETMINRECT`. For `GETMINRECT` it writes the button rectangle into `SHELLHOOKINFO.rc` and returns 1, which steers the minimize animation. The enum values are in [NativeMethods.User32.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Interop/NativeMethods.User32.cs).

The ITaskbarList messages it decodes are: `WM_USER+50` ActivateTab, `+60` MarkFullscreenWindow (wParam!=0 means entering), `+64` SetProgressValue, `+65` SetProgressState, `+67`/`+68` Register/UnregisterTab, `+71` SetTabOrder, `+72` SetTabActive, `+76..78` ThumbBar*, `+79` SetOverlayIcon, `+80` SetThumbnailTooltip, `+81` SetThumbnailClip, `+85` overlay description, and `+87` SetTabProperties (all Undoc).

**Filter rule.** The rule lives in [`ApplicationWindow.CanAddToTaskbar` and `getShowInTaskbar`](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/ApplicationWindow.cs):
- The basic test is `IsWindow && IsWindowVisible && (owner==NULL || APPWINDOW) && (!NOACTIVATE || APPWINDOW) && !TOOLWINDOW && !GetProp("ITaskList_Deleted")`.
- On Windows 8+ the window is also dropped if `DWMWA_CLOAKED != 0`.
- It is also dropped if it is an *immersive shell window*: class `ApplicationFrameWindow`, `Windows.UI.Core.CoreWindow`, `StartMenuSizingFrame`, or `Shell_LightDismissOverlay` **without** `WS_EX_WINDOWEDGE`.
- UWP detection checks whether the exe path contains `applicationframehost.exe`. The AUMID comes from the window property store, and UWP icons come from `AppxManifest.xml` `Square44x44Logo` through `PackageManager.FindPackagesForUser` ([StoreAppHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.UWPInterop/StoreAppHelper.cs)).
- Window icons are tried in this order: `WM_GETICON` (ICON_SMALL2 / ICON_SMALL / ICON_BIG) through `SendMessageTimeout` with a 1 s timeout, then `GCLP_HICONSM`/`GCLP_HICON`, then `WM_QUERYDRAGICON`, then the exe icon.

**Activation, minimize, restore** ([ApplicationWindow.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/ApplicationWindow.cs)):
- `BringToFront`: if the window is minimized it sends `SC_RESTORE` with `SendMessageTimeout` (200 ms). Otherwise it calls `ShowWindow(SW_SHOWMAXIMIZED)` when the window is maximized and `SW_SHOW` when it is not. Either way it then calls `SetForegroundWindow(GetLastActivePopup(hwnd))`.
- `Minimize`: calls `AllowSetForegroundWindow(pid)` and then `PostMessage(WM_SYSCOMMAND, SC_MINIMIZE)`, but only if `WS_MINIMIZEBOX` is set and the window is enabled.
- Close: `SC_CLOSE` with a 200 ms timeout. If the window does not respond, it is removed from the list.

**Work area and AppBar.** [AppBarManager.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/AppBarManager.cs):
- In overlay mode it is a client of Explorer (`SHAppBarMessage ABM_NEW/QUERYPOS/SETPOS`). It also proxies other apps' `ABM_QUERYPOS`/`SETPOS` to Explorer by re-allocating the shared block for Explorer's PID with `SHAllocShared`/`SHLockShared`.
- In shell mode it computes each monitor's work area from its *own* bars and calls `SystemParametersInfo(SPI_SETWORKAREA, ..., SPIF_UPDATEINIFILE|SPIF_SENDWININICHANGE)`. It **does not** act as an appbar server for third-party appbars; the code says "some day we will manage AppBars if we are shell, but today is not that day". It answers only `ABM_GETTASKBARPOS`, `GETSTATE`, `GETAUTOHIDEBAR(EX)`, and `ACTIVATE`/`WINDOWPOSCHANGED`.
- `ResetWorkArea` sets the work area back to the virtual screen on exit; the code marks this "TODO this is wrong for multi-display".

**Tray.** [TrayService.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/TrayService.cs):
- It registers `Shell_TrayWnd` (`WS_POPUP`, `WS_EX_TOPMOST|WS_EX_TOOLWINDOW`) with a child `TrayNotifyWnd`, and it keeps both hidden: if `SWP_SHOWWINDOW` is seen, it strips `WS_VISIBLE`.
- `WM_COPYDATA` dispatch:
  - dwData 0: AppBar (`APPBARMSGDATAV3`, checked by size).
  - dwData 1: `SHELLTRAYDATA{dwSignature, dwMessage, NOTIFYICONDATA}`. Its HWND and HICON fields are **32-bit**, as defined in [NativeMethods.Shell32.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Interop/NativeMethods.Shell32.cs).
  - dwData 3: `WINNOTIFYICONIDENTIFIER`, an icon-rect query that returns the top-left corner for message 1 and the bottom-right corner for message 2.
- Anything it does not handle is forwarded to Explorer's tray. `WM_USER+372` is *posted* rather than sent.
- A 100 ms timer keeps the window topmost, because `Shell_NotifyIcon` goes to the first `Shell_TrayWnd` that `FindWindow` returns.
- `Run()` broadcasts `TaskbarCreated` through `SendNotifyMessage(HWND_BROADCAST)`.
- In shell mode, [ShellServiceObject.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/ShellServiceObject.cs) co-creates `SysTrayObject` `{35CEC8A3-2BE6-11D2-8773-92E220524153}` and calls `IOleCommandTarget::Exec(CGID_ShellServiceObject, OLECMDID_NEW)` to start the legacy system tray objects.
- [ExplorerTrayService.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/ExplorerTrayService.cs) imports icons that already exist in Explorer. It uses `ITrayNotify` (Undoc) and falls back to `TB_GETBUTTON` plus `ReadProcessMemory` on Explorer's toolbar.
- Balloons (`NIF_INFO`) are rendered by ManagedShell itself ([NotificationBalloon.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/NotificationBalloon.cs)).

**Fullscreen.** [FullScreenHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/FullScreenHelper.cs) is event-driven on Windows 8+ (HSHELL 53/54, `MarkFullscreenWindow`, activation, and monitor-change events) and polls every 100 ms on Windows 7. The rules:
- The effective rectangle is the *client* rectangle when the style has `CAPTION|THICKFRAME`, `POPUP|THICKFRAME`, or `POPUP|BORDER`; otherwise it is the window rectangle.
- That rectangle must equal a screen's bounds, or the virtual screen's bounds.
- The window is excluded when it is our own process, invisible, iconic, has the `NonRudeHWND` property, is cloaked, is an immersive shell window, or is `LAYERED` with `TRANSPARENT` or `NOACTIVATE`.
- A fullscreen app that loses the foreground stays fullscreen when the new foreground window is on another monitor or is `WS_EX_TOPMOST`.

**Startup apps.** [StartupRunner.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/SupportingClasses/StartupRunner.cs) runs:
- HKLM and HKCU `Run`, plus `Wow6432Node\...\Run`.
- `Policies\Explorer\Run`.
- `RunOnce` and `RunOnceEx`. HKLM RunOnce is skipped because it cannot be deleted; HKCU RunOnce values are deleted after they run.
- The common and per-user Startup folders.

Entries are filtered by `Explorer\StartupApproved\{Run,Run32,StartupFolder}`, where an odd first byte means disabled. Arguments are found by splitting after `.exe`. Packaged-app `StartupTask`s are not handled; I found no code for them.

**Other.** `ImmersiveShellHelper` uses `CImmersiveShell` and `IShellExperienceManagerFactory` (Undoc) to open the Action Center, network, clock, and battery flyouts. These live inside Explorer, so they only work in overlay mode ([ImmersiveShellHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.UWPInterop/ImmersiveShellHelper.cs)). UWP launch goes through `IApplicationActivationManager::ActivateApplication` (Doc) or `shell:appsFolder\<AUMID>` ([ShellHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/ShellHelper.cs)). In shell mode, launching a bare `explorer.exe` passes the Computer folder as an argument; without it, the new Explorer would try to become the shell.

**Multi-monitor and DPI.** `Shell_SecondaryTrayWnd` instances are hidden one by one ([ExplorerHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/ExplorerHelper.cs)). `AppBarWindow` handles `WM_DPICHANGED` and `WM_DISPLAYCHANGE`. On Windows 11, *a `WS_EX_TOOLWINDOW` does not receive `WM_DPICHANGED`*, so they hide the window from the taskbar another way ([AppBarWindow.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/AppBarWindow.cs)). A `WM_WINDOWPOSCHANGING` hook forces `HWND_TOPMOST` while the window is raising, because "sometimes Windows thinks we shouldn't go topmost".

### 2.2 Cairo Desktop

| | |
|---|---|
| Language / License | C# WPF / **Apache-2.0** ([LICENSE](https://github.com/cairoshell/cairoshell/blob/master/LICENSE)) |
| Status | Active (Dec 2026, .NET 10 migration) |
| Architecture | Generic Host plus DI, a menu bar, a taskbar, a dynamic desktop, and extensions, all on ManagedShell |

- **Becoming the shell.** `SetIsCairoRunningAsShell` runs *before any window is created*. It computes `IsAppRunningAsShell = (GetShellWindow()==NULL && !/noshell) || /shell` ([InitializationRoutines.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/Cairo%20Desktop/CairoApplicationInitializationService.InitializationRoutines.cs)). `OnStartup` then sets up the window services, calls `ShellHelper.SetShellReadyEvent()`, and runs `StartupRunner` only in shell mode and not on a `/restart=true` launch ([CairoApplication.xaml.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/Cairo%20Desktop/CairoApplication.xaml.cs)).
- **Exit and crash.**
  - In shell mode `OnExit` sets exit code **1**. The comment explains that Winlogon launches the *local machine* shell when AutoRestartShell is set and the shell exits with code 0.
  - `DispatcherUnhandledException` shows a "restart Cairo?" dialog. On `UCEERR_RENDERTHREADFAILURE` it restarts on its own and calls `FailFast`.
  - `RestartCairo()` starts a new instance with `/restart=true` and then shuts the current one down.
- **Desktop window** ([DesktopManager.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/CairoDesktop.DynamicDesktop/Services/DesktopManager.cs), [Desktop.xaml.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/CairoDesktop.DynamicDesktop/Desktop.xaml.cs)). Shell mode uses the native `ShellWindow`, with the desktop as its child.
  - In overlay mode on Windows 8+, the desktop is a child of Progman/WorkerW (`AllowProgmanChild`; Windows 7 is excluded because of layered-child limits). It is recreated when DWM restarts and repositioned on `TaskbarCreated`.
  - Otherwise, `WM_WINDOWPOSCHANGING` rewrites `hwndInsertAfter` so the window stays just above the lowest desktop window.
  - Pitfall: in overlay mode the desktop is one pixel shorter than the screen. The code says "making size of screen causes explorer to send ABN_FULLSCREENAPP", so a desktop window that covers the screen counts as a fullscreen app.
  - Alt+F4 on the desktop opens the Shut Down dialog.
- **Keyboard.** Cairo has a `WH_KEYBOARD_LL` listener ([LowLevelKeyboardListener.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/CairoDesktop.Common/LowLevelKeyboardListener.cs)), and its menu bar registers an LWin hotkey that toggles the programs menu ([MenuBarHotKeyService.cs](https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/CairoDesktop.MenuBar/Services/MenuBarHotKeyService.cs)).
- **Known shell-mode issues.**
  - UWP apps and Settings fail: "only Explorer (and an enterprise-edition-only shell launcher) have the code to activate these apps" ([#365](https://github.com/cairoshell/cairoshell/issues/365)). The maintainer says there is no sustainable fix, so overlay mode is the focus ([#936](https://github.com/cairoshell/cairoshell/issues/936)).
  - The Wi-Fi flyout and Win+key shortcuts are missing ([#373](https://github.com/cairoshell/cairoshell/issues/373), [#953](https://github.com/cairoshell/cairoshell/issues/953)).
  - **File Explorer windows stop auto-refreshing once `SetShellWindow` has been called**, according to the maintainer. Another developer blames `SetTaskmanWindow` instead ([#434](https://github.com/cairoshell/cairoshell/issues/434)).

### 2.3 RetroBar

| | |
|---|---|
| Language / License | C# WPF / **Apache-2.0** ([LICENSE](https://github.com/dremin/RetroBar/blob/master/LICENSE)). The bundled gong-wpf-dragdrop is BSD-3 ([DistLicense.txt](https://github.com/dremin/RetroBar/blob/master/DistLicense.txt)) |
| Status | Very active (Nov 2026). In practice it is a taskbar for overlay mode |

- It sets `IsAppRunningAsShell = GetShellWindow()==0` ([App.xaml.cs](https://github.com/dremin/RetroBar/blob/master/RetroBar/App.xaml.cs)).
- [ExplorerMonitor.cs](https://github.com/dremin/RetroBar/blob/master/RetroBar/Utilities/ExplorerMonitor.cs) handles Explorer restarts. On `TaskbarCreated` it re-evaluates shell status ("some apps may delay the Shell process startup"), hides Explorer's taskbar again, reopens its taskbars, and disposes and re-initializes `Tasks` so stale File Explorer windows do not linger.
- Click semantics: **capture `Window.State` on mouse-*down***. If it was Active and the window can minimize, minimize it on click; otherwise call `BringToFront` ([TaskButton.xaml.cs](https://github.com/dremin/RetroBar/blob/master/RetroBar/Controls/TaskButton.xaml.cs)). This works because clicking the bar steals activation before mouse-up arrives.
- On wheel-up it sends a fake keypress of the unassigned virtual key **0xE8** before `SetForegroundWindow`, so the process passes the foreground lock (same file).
- Start menu tracking uses `IAppVisibility` (Doc) for the modern Start menu and class polling for Open-Shell's `OpenShell.CMenuContainer` ([StartMenuMonitor.cs](https://github.com/dremin/RetroBar/blob/master/RetroBar/Utilities/StartMenuMonitor.cs)).
- Fullscreen problems from the issue tracker:
  - The topmost bar stays over some fullscreen apps ([#654](https://github.com/dremin/RetroBar/issues/654), [#976](https://github.com/dremin/RetroBar/issues/976)).
  - Borderless fullscreen is not detected above 100% scaling ([#881](https://github.com/dremin/RetroBar/issues/881)).
  - Exclusive-fullscreen games are pushed back to windowed mode while the bar runs, possibly linked to multi-display mode ([#1497](https://github.com/dremin/RetroBar/issues/1497)).

### 2.4 ReactOS Explorer (`base/shell/explorer`, rshell, shell32 desktop)

| | |
|---|---|
| Language | C++ (ATL/WTL-style) |
| License | Explorer files are **LGPL-2.1-or-later** (file headers, e.g. [appbar.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/appbar.cpp) with its SPDX tag and [explorer.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp)). `rshell/CQuickLaunchBand.*` is **GPL-2.0-or-later**. The repo as a whole is GPL-2.0 (GitHub metadata) |
| Status | Active (Dec 2026); appbar server rewritten in 2025 |

- **Shell detection and startup** ([explorer.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp)). The startup sequence:
  1. `SetProcessShutdownParameters(2, 0)`: shut down last, but before Task Manager.
  2. Shell mode = `GetShellWindow()==NULL && IsExplorerSystemShell()`, where HKLM Winlogon `Shell` must contain our exe name. Otherwise run as a file-browser window.
  3. `OleInitialize`, then `_ShellDDEInit`, then `FileIconInit`, then `_WinList_Init` (ShellWindows).
  4. Create the tray, then `HideMinimizedWindows(TRUE)`. The comment says this is "needed in order to receive HSHELL_* notification messages".
  5. `ProcessRunOnceItems` *before* the desktop is created.
  6. `DesktopCreateWindow`.
  7. Set `msgina: ShellReadyEvent`, or `Global\msgina: ShellReadyEvent` as a fallback.
  8. Start the startup items.
  9. Enter the tray message loop.
  10. On exit, restore the minimized metrics.
- **Startup** ([startup.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/startup.cpp)):
  - A named mutex `ExplorerIsShellMutex` serializes Explorers that start at the same time.
  - It waits up to 3 s for `GetShellWindow()` while pumping tray messages.
  - It runs once per session: it creates the volatile key `StartupHasBeenRun` under `SHCreateSessionKey` (Doc) and skips startup if the key already existed.
  - Order: HKLM RunOnceEx and RunOnce (admin only, before the desktop), then HKLM Run, HKCU Run, the common Startup folder, the user Startup folder, and HKCU RunOnce.
  - Each step is gated by `SHRestricted(REST_NO*RUN*)` (Doc), and everything is skipped in safe mode (`SM_CLEANBOOT`).
  - The working directory is `%SystemRoot%`.
- **Desktop** ([CDesktopBrowser.cpp](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/shelldesktop/CDesktopBrowser.cpp)). The window has class `Progman`, title `Program Manager`, style `WS_POPUP|WS_CLIPSIBLINGS|WS_CLIPCHILDREN`, and `WS_EX_TOOLWINDOW`, and it hosts an `IShellView` of the desktop folder. `CDefView` calls `SetShellWindowEx(progman, listview)` ([CDefView.cpp](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/CDefView.cpp)). The desktop also **hosts the change-notification server**: `SHChangeNotify` calls `GetShellWindow()` and then `SendMessage(WM_USER+25 /*WM_DESKTOP_GET_CNOTIFY_SERVER*/)` ([changenotify.cpp](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/changenotify.cpp), [CChangeNotifyServer.h](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/shelldesktop/CChangeNotifyServer.h)). This explains Cairo #434.
- **Task list** ([taskswnd.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/taskswnd.cpp), [traywnd.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/traywnd.cpp)):
  - Registration: `RegisterShellHook(hwnd, 3 /*RSH_TASKMAN*/)` (shell32 export, Undoc).
  - `IsTaskWnd` = `IsWindow && IsWindowVisible && !special && (APPWINDOW || no owner) && !TOOLWINDOW`. ReactOS does not check cloaking.
  - Shell hook codes: `HSHELL_TASKMAN` opens the Start menu, which is how Ctrl+Esc and the Win key reach the shell. `HSHELL_ACTIVATESHELLWINDOW` calls `SwitchToThisWindow(tray)`. `WINDOWDESTROYED` is handled lazily, because the window still exists when the message arrives.
  - Button click: if the window is active and not minimized, `ShowWindowAsync(SW_MINIMIZE)`, skipped when `IsHungAppWindow` is true; otherwise `SwitchToThisWindow(hwnd, TRUE)` (Semi).
  - Rude-window test: use the client rectangle when `WS_THICKFRAME|WS_DLGFRAME|WS_BORDER` are all set, otherwise the window rectangle. The window rectangle must contain the monitor rectangle, and the window counts as active when it shares the foreground thread or is in the foreground window's owner chain.
- **AppBar server** ([appbar.cpp](https://github.com/reactos/reactos/blob/master/base/shell/explorer/appbar.cpp), originally Wine/CodeWeavers 2008):
  - It is a complete `ABM_NEW...ABM_SETSTATE` dispatcher for `WM_COPYDATA` on `Shell_TrayWnd`. Output goes into the caller's shared block through `SHLockShared(hOutput, dwProcessId)`.
  - `QUERYPOS` subtracts the tray rectangle and the other bars on the same monitor. `SETPOS` stores the result and fires a "stuck app change".
  - The work area is recomputed per monitor through `SPI_SETWORKAREA`, and `ABN_POSCHANGED` is posted to every bar.
  - This is the only open implementation of a real appbar server I found.

### 2.5 LiteStep

| | |
|---|---|
| Language / License | C++ / **GPL-2.0-or-later** (header in [litestep.cpp](https://github.com/lsdev/litestep/blob/master/litestep/litestep.cpp)) |
| Status | Dormant: last commit Jul 2017, last push Jun 2018 |
| Architecture | Core exe, an `lsapi` DLL, and plug-in modules talking over `LM_*` messages. Core services: TrayService, DDEService, COMService (ShellServiceObjects), FullscreenMonitor, StartupRunner, RecoveryMenu, and an optional ExplorerService |

- **Handshake.** `SetWelcomeScreenEvent` sets `ShellDesktopSwitchEvent` on Vista+ and `msgina: ShellReadyEvent` on older systems ([litestep.cpp](https://github.com/lsdev/litestep/blob/master/litestep/litestep.cpp)).
- **Explorer already running.** If `Shell_TrayWnd` belongs to explorer.exe and `LSCloseExplorer` is set, LiteStep posts **`0x5B4`** (Explorer's private "exit" message) to the tray on Vista+. It waits 3 s, then calls `TerminateProcess`. ExplorerPatcher uses the same message ([utility.h](https://github.com/valinet/ExplorerPatcher/blob/master/ExplorerPatcher/utility.h)).
- **Shell window and hook.**
  - It calls `SetShellWindow` through `GetProcAddress`.
  - `ARW_HIDE` "is necessary to enable WH_SHELL-style hooks, including RegisterShellHook".
  - `RegisterShellHook` is shell32 ordinal **181**, called with `RSH_TASKMAN` (3) on NT.
  - Shell hook messages are translated into `LM_SHELLHOOK+code` for modules, and `HSHELL_GETMINRECT` is unpacked.
- **ITaskbarList.** [TaskbarListHandler.cpp](https://github.com/lsdev/litestep/blob/master/litestep/TaskbarListHandler.cpp) sets `TaskbandHWND` on the tray and decodes the same `WM_USER+50..87` set as ManagedShell. Two independent implementations agree on these numbers.
- **Startup** ([StartupRunner.cpp](https://github.com/lsdev/litestep/blob/master/litestep/StartupRunner.cpp)):
  - It runs only on the first run in the session: there is a volatile `StartupHasBeenRun` key under `HKCU\...\Explorer\SessionInfo\<SessionId>`.
  - Each location is gated by `SHRestricted`.
  - Order: HKLM RunOnce, RunOnceEx, HKLM Run (both registry views), Policies\Run (HKLM and HKCU), HKCU Run, the Startup folders (common, common-alt, user, user-alt), and HKCU RunOnce.
- **Crash recovery.** [RecoveryMenu.cpp](https://github.com/lsdev/litestep/blob/master/litestep/RecoveryMenu.cpp) registers the global hotkey **Ctrl+Alt+F1** through `RegisterHotKey`. It opens a menu with Recycle, Quit, Terminate, Run..., Start Explorer as shell, and Shutdown. Run... uses shell32 ordinal 61, `RunFileDlg`. This is a good pattern for a single-process shell.
- **Explorer desktop hosting.** [ExplorerService.cpp](https://github.com/lsdev/litestep/blob/master/litestep/ExplorerService.cpp) can host the real Explorer desktop through shell32 ordinals 200/201 (`SHCreateDesktop`/`SHDesktopMessageLoop`) and a custom `IShellDesktopTray`. It is **disabled by default** ([buildoptions.h](https://github.com/lsdev/litestep/blob/master/litestep/buildoptions.h)). I have not checked whether it works on Windows 11.

### 2.6 Blackbox family: bbLean / bbMean, BlackboxZero, xoblite

- **bbLean / bbMean**: C++, **GPL-2.0** ("GPL version 2" in [Blackbox.cpp](https://github.com/diab0l/bbMean/blob/master/blackbox/blackbox/Blackbox.cpp) and in [blackbox/GPL.TXT](https://github.com/diab0l/bbMean/tree/master/blackbox)). bbMean has been dormant since 2013; [dopedealer/bbLean](https://github.com/dopedealer/bbLean) is a GPL-2.0 fork with a 2026 push.
  - It detects Explorer with `FindWindow("Shell_TrayWnd")` (`underExplorer`). Startup is skipped when running under Explorer or when `StartupHasBeenRun` is set.
  - It sets `ShellDesktopSwitchEvent` or `msgina: ShellReadyEvent` depending on the OS version.
  - It calls `RegisterShellHook` by shell32 ordinal `0xB5` with flag 3 on NT.
  - Shell hook mapping: `HSHELL_TASKMAN` becomes `BB_WINKEY`, which is how the Win key reaches its menu. It also handles `WINDOWREPLACING`/`REPLACED` in [Workspaces.cpp](https://github.com/diab0l/bbMean/blob/master/blackbox/blackbox/Workspaces.cpp).
  - When running under Explorer, the tray is taken over by a hook DLL (`Hooks/trayhook.cpp`).
  - Known issue under modern Windows with a custom shell: the Win key opens an unclickable Start menu, and notifications do not work ([proj.run-uwp-apps-with-windows-custom-shell](https://github.com/a-l-r1/proj.run-uwp-apps-with-windows-custom-shell), AGPL-3.0 notes).
- **BlackboxZero**: **unreachable**. I found no repository under that name on GitHub or SourceForge. Skipped.
- **xoblite**: an "extended shell" for Windows 11, with a bb5 RC6 preview dated 2025-04-22. The site publishes **no source and no license** ([xoblite.net](https://xoblite.net/)), so there is nothing to study at code level.

### 2.7 Open-Shell (Start menu replacement, not a shell)

| | |
|---|---|
| Language / License | C++ / **MIT** ([LICENSE](https://github.com/Open-Shell/Open-Shell-Menu/blob/master/LICENSE)) |
| Status | Active (Nov 2026) |

- **App enumeration** ([MetroLinkManager.cpp](https://github.com/Open-Shell/Open-Shell-Menu/blob/master/Src/StartMenu/StartMenuDLL/MetroLinkManager.cpp)):
  - It enumerates `FOLDERID_AppsFolder` `{1E87508D-89C2-42F0-8A7E-645A0F50CA58}` with `IShellItem::BindToHandler(BHID_EnumItems)`.
  - For each item it reads the property store. An item is a launchable app when `PKEY_AppUserModel` pid 14 (`MetroAppLauncher`) is nonzero, and it takes `PKEY_AppUserModel_ID` from the same store.
  - It filters with `ParentID` (content tiles), `InstalledBy`, `IsDualMode`, `PreventPinning`, and `ExcludeFromShowInNewInstall` ([ItemManager.cpp](https://github.com/Open-Shell/Open-Shell-Menu/blob/master/Src/StartMenu/StartMenuDLL/ItemManager.cpp)).
  - Classic programs come from the Start Menu folders.
- **Launch**: `ShellExecuteEx` with `SEE_MASK_CLASSNAME|SEE_MASK_INVOKEIDLIST`, `lpClass = "Launcher.ImmersiveApplication"`, on the AppsFolder item. It then writes a UserAssist entry so the item is recorded as recently used. All of these APIs are documented, but UWP activation itself still needs Explorer (section 3).

### 2.8 Legacy and partly reachable projects

| Project | Lang | License | Status | Note |
|---|---|---|---|---|
| Emerge Desktop | C/C++ | GPLv2 / GPLv3 ([SourceForge](https://sourceforge.net/projects/emerge/)) | Last update 2015 | Modular (core, tasks, tray). I did not read the source. Study only |
| SharpEnviro | Delphi / C# | GPLv2 ([SourceForge](https://sourceforge.net/projects/sharpe/)) | Last update 2014, XP to Win7 | Not read. Study only |
| WinXShell (shell part = PExplorer) | C++ | **LGPL-2.1** ([slorelee/PExplorer](https://github.com/slorelee/PExplorer)) | Last push Jan 2025 | Based on the ReactOS ("ROS") explorer, aimed at WinPE. Inherits section 2.4 |

### 2.9 komorebi (tiling window manager, Rust)

| | |
|---|---|
| License | **"Komorebi License 2.0.0"**, a fork of PolyForm Strict 1.0.0. **Not OSI open source.** Use is allowed only for a "permitted purpose", which means personal, non-commercial use. Sharing the source unchanged is allowed, but "you may not otherwise distribute the software or new works based on the software". Commercial use needs a paid Individual Commercial Use License ([LICENSE.md](https://github.com/LGUG2Z/komorebi/blob/master/LICENSE.md), [README](https://github.com/LGUG2Z/komorebi/blob/master/README.md)) |
| Status | Very active (Oct-Dec 2026) |

*Below I describe only behaviour and the Win32 API facts, so that Liminal does not derive from the expression.*
- **Event source**: there is no shell hook. A dedicated thread calls `SetWinEventHook(EVENT_MIN, EVENT_MAX, ..., WINEVENT_OUTOFCONTEXT|WINEVENT_SKIPOWNPROCESS)`, pumps `GetMessage`, and sends events over a bounded crossbeam channel ([winevent_listener.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/winevent_listener.rs)). The callback drops events whose `idObject != OBJID_WINDOW` ([windows_callbacks.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/windows_callbacks.rs)).
- **Event mapping** ([window_manager_event.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/window_manager_event.rs)): Destroy, Hide, Cloak/Uncloak, MinimizeStart/End, Show, Focus/Foreground, MoveSizeStart/End, and capture. `OBJECT_NAMECHANGE` is treated as a "show" for configured apps, because "Firefox doesn't send ObjectCreate or ObjectShow on launch". This is a useful fact for the taskbar too.
- **Manageability** ([window.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/window.rs)): the window must be a window, wider and taller than a minimum, and have a title. It must not be cloaked, unless the event itself is hide or cloak. It needs `WS_CAPTION` and `WS_EX_WINDOWEDGE`, and must not have `WS_EX_DLGMODALFRAME` or `WS_EX_LAYERED` unless the app is whitelisted. User ignore and manage rules apply, and `Chrome_RenderWidgetHostHWND` is permanently ignored ([lib.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/lib.rs)). This rule is for tiling, not for a taskbar, so it is stricter than Explorer's.
- **Focus.** An empty mouse `SendInput` passes the foreground lock check before `SetForegroundWindow` ([windows_api.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/windows_api.rs)).
- **DPI.** It calls `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` (same file).
- **Monitors.** A hidden window listens for `WM_DISPLAYCHANGE`, `WM_DEVICECHANGE` (`DBT_*`, device-interface notifications), `WM_SETTINGCHANGE(SPI_SETWORKAREA)`, `WM_POWERBROADCAST` (suspend, resume, lid), and `WM_WTSSESSION_CHANGE` ([monitor_reconciliator/hidden.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/monitor_reconciliator/hidden.rs)).
- **Cleanup.** A "reaper" thread removes dead HWNDs ([reaper.rs](https://github.com/LGUG2Z/komorebi/blob/master/komorebi/src/reaper.rs)).

### 2.10 GlazeWM (tiling window manager, Rust)

| | |
|---|---|
| License | **GPL-3.0** ([LICENSE.md](https://github.com/glzr-io/glazewm/blob/main/LICENSE.md); `license = "GPL-3"` in `packages/wm/Cargo.toml`) |
| Status | Active (Jun 2026) |

- **Event source**: six ranged `SetWinEventHook`s, `(DESTROY..HIDE)`, `(MINIMIZESTART..END)`, `(MOVESIZESTART..END)`, `(FOREGROUND)`, `(LOCATIONCHANGE..NAMECHANGE)`, and `(CLOAKED..UNCLOAKED)`, all out of context and skipping their own process. The code comment says separate ranges are "more performant than a single hook". Events are accepted only when `idObject==OBJID_WINDOW && idChild==0 && hwnd!=0` ([window_listener.rs](https://github.com/glzr-io/glazewm/blob/main/packages/wm-platform/src/platform_impl/windows/window_listener.rs)).
- **Manageability** ([manage_window.rs](https://github.com/glzr-io/glazewm/blob/main/packages/wm/src/commands/window/manage_window.rs), [native_window.rs](https://github.com/glzr-io/glazewm/blob/main/packages/wm-platform/src/platform_impl/windows/native_window.rs)):
  - The window must be visible, meaning `IsWindowVisible && !DWMWA_CLOAKED`, and its process name and title must be readable.
  - It must not have `WS_CHILD`, `WS_EX_NOACTIVATE`, or `WS_EX_TOOLWINDOW`.
  - An *owned window without `WS_CAPTION`* is rejected. This catches the menus and autocomplete popups that some apps create as top-level windows.
- **Display events.** `WM_DISPLAYCHANGE`, `WM_SETTINGCHANGE(SPI_SETWORKAREA)`, `WM_DEVICECHANGE(DBT_DEVNODES_CHANGED)`, and power broadcasts ([display_listener.rs](https://github.com/glzr-io/glazewm/blob/main/packages/wm-platform/src/platform_impl/windows/display_listener.rs)).

### 2.11 Seelen UI (Rust/Tauri desktop environment on top of Explorer)

| | |
|---|---|
| License | **AGPL-3.0**, with a CLA ([LICENSE](https://github.com/eythaann/Seelen-UI/blob/master/LICENSE), [CLA.md](https://github.com/eythaann/Seelen-UI/blob/master/CLA.md)) |
| Status | Very active (Dec 2026). It depends on explorer.exe and is not a shell replacement |

- **Events.** It uses both a global `SetWinEventHook(EVENT_MIN..EVENT_MAX)` ([platform/hook/windows/mod.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/platform/hook/windows/mod.rs)) and `RegisterShellHookWindow` ([event_window.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/windows_api/event_window.rs)).
- **Interactable-window rule** ([interactable.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/platform/window/windows/interactable.rs), [windows/mod.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/platform/window/windows/mod.rs)). It extends the Explorer rule as follows:
  - `ITaskList_Deleted` is excluded, and so is the class `Windows.Internal.Shell.TabProxyWindow` (Edge tabs).
  - `WS_EX_APPWINDOW` *overrides* the owner, tool-window, and no-activate checks.
  - The process must be openable with `PROCESS_QUERY_LIMITED_INFORMATION`.
  - **Frozen (suspended UWP) processes are excluded.** The check reads the `IsFrozen` flag of `PROCESS_EXTENDED_BASIC_INFORMATION` through `NtQueryInformationProcess` (Undoc) ([windows_api/mod.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/windows_api/mod.rs)).
  - For an `ApplicationFrameHost` frame, the real app is the `Windows.UI.Core.CoreWindow` child with the same title. When the app is minimized, the same window is found detached as a top-level window instead.
- **Tray and taskbar.** It injects hook DLLs into Explorer with `SetWindowsHookEx(WH_CALLWNDPROC)` on the `Shell_TrayWnd` thread ([tray_hook_loader.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/system_modules/system_tray/application/windows/tray_hook_loader.rs), [taskbar_guard.rs](https://github.com/eythaann/Seelen-UI/blob/master/src/background/widgets/weg/windows/taskbar_guard.rs)). This only works when Explorer is the shell.

### 2.12 YASB (Python status bar)

| | |
|---|---|
| License | **MIT**, two copyright holders: amnweb 2024 and the original denBot 2021 ([LICENSE](https://github.com/amnweb/yasb/blob/main/LICENSE)) |
| Status | Very active (Dec 2026); runs on top of Explorer |

- **Taskbar events.** The shell hook handles `WINDOWCREATED`, `DESTROYED`, `ENDTASK`, `ACTIVATED`/`RUDEAPPACTIVATED`, `REDRAW`, `FLASH`, `REPLACING`/`REPLACED`, and `MONITORCHANGED`, and WinEvents are used as well ([window_manager.py](https://github.com/amnweb/yasb/blob/main/src/core/services/taskbar/window_manager.py)).
- **Filter** ([application_window.py](https://github.com/amnweb/yasb/blob/main/src/core/services/taskbar/application_window.py)):
  - The window must be top level (`GetAncestor(GA_ROOT)==hwnd`) and have a non-empty title.
  - It must pass the immersive and `CanAddToTaskbar` checks ported from ManagedShell.
  - It uses a process blocklist (`SearchHost.exe`) and a class blocklist: `Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, `DV2ControlHost`, `Windows.UI.Composition.DesktopWindowContentBridge`, `ForegroundStaging`, `ApplicationManager_DesktopShellWindow`, `Windows.UI.Input.InputSite.WindowClass`, `Windows.Internal.Shell.TabProxyWindow`, and several WinUI 3 popup bridge classes.
  - **Ghost UWP heuristic**: a cloaked `ApplicationFrameHost` window whose `IVirtualDesktopManager::GetWindowDesktopId` is `GUID_NULL` (Doc) is treated as a prelaunched app, such as Settings, and hidden.
- **Systray** ([systray_monitor.py](https://github.com/amnweb/yasb/blob/main/src/core/services/systray/systray_monitor.py)): the same technique as ManagedShell. It creates a topmost `Shell_TrayWnd`, uses a 100 ms timer to stay topmost, parses `WM_COPYDATA`, and forwards `WM_COPYDATA`, `WM_ACTIVATEAPP`, `WM_COMMAND`, and messages from `WM_USER` up to the real tray.

### 2.13 Explorer-modding tools (insight only)

- **ExplorerPatcher**: C, **GPL-2.0** ([LICENSE](https://github.com/valinet/ExplorerPatcher/blob/master/LICENSE)), active.
  - It patches explorer.exe in process, using symbols for `twinui.pcshell.dll`, and intercepts `CLSID_ImmersiveShell` creation ([dllmain.c](https://github.com/valinet/ExplorerPatcher/blob/master/ExplorerPatcher/dllmain.c)).
  - It can terminate `ShellExperienceHost.exe` so that it reloads.
  - To restart Explorer it uses Restart Manager (`RmShutdown`/`RmRestart`) or posts `0x5B4` ([utility.h](https://github.com/valinet/ExplorerPatcher/blob/master/ExplorerPatcher/utility.h)).
  - Takeaway: Start, flyouts, and immersive app hosting live in `twinui.pcshell.dll` inside explorer.exe, so a replacement shell does not get them.
- **Windhawk mods**: each mod sets its own license, and mods without a license field are submitted under **MIT** ([README](https://github.com/ramensoftware/windhawk-mods/blob/main/README.md)). In this snapshot, 650 of 1066 mods have no `@license` line. The rest include MIT (~280), GPL-3.0 variants (~110), Apache-2.0, and GPL-2.0. The Windhawk engine is GPL-3.0 ([ramensoftware/windhawk](https://github.com/ramensoftware/windhawk)). The taskbar mods hook Explorer's XAML taskbar internals, so they are irrelevant to a replacement shell apart from UX ideas.

---

## 3. Windows 10/11 without explorer.exe: what breaks

These findings come from several projects. They limit what Liminal can promise in shell mode.

| Area | Symptom without Explorer | Evidence | Mitigation |
|---|---|---|---|
| UWP/MSIX app activation, including **Settings** (`ms-settings:`) | "Class not registered" or nothing happens | [Cairo #365](https://github.com/cairoshell/cairoshell/issues/365), [#936](https://github.com/cairoshell/cairoshell/issues/936), [#434](https://github.com/cairoshell/cairoshell/issues/434) | Shell Launcher v2 (`CustomShellHost.exe`, Enterprise/Education only; 1809+ hosts UWP) ([Learn](https://learn.microsoft.com/windows/configuration/shell-launcher), [kiosk article](https://learn.microsoft.com/en-us/windows/configuration/kiosk-shelllauncher)), or **overlay mode** |
| Toast notifications, Action Center, Wi-Fi, volume, and battery flyouts, Win+key shortcuts | Missing | [Cairo #373](https://github.com/cairoshell/cairoshell/issues/373), [#953](https://github.com/cairoshell/cairoshell/issues/953); ImmersiveShell only inside Explorer ([MS ImmersiveShellHelper.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.UWPInterop/ImmersiveShellHelper.cs)) | Legacy balloons (`NIF_INFO`) can be drawn by us. Toasts cannot |
| File Explorer windows auto-refresh | Stops once we call `SetShellWindow` | [Cairo #434](https://github.com/cairoshell/cairoshell/issues/434), [ROS changenotify.cpp](https://github.com/reactos/reactos/blob/master/dll/win32/shell32/changenotify.cpp) | Implementing the server is undocumented. Option: **do not call `SetShellWindow`** and keep the desktop at the bottom with `WM_WINDOWPOSCHANGING` (Cairo's non-shell path). Trade-off: `GetShellWindow()` stays NULL, so some apps may misbehave. To be tested |
| Legacy system tray objects (network, volume) | Missing or legacy only | [MS ShellServiceObject.cs](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/ShellServiceObject.cs), Cairo #373 | Start `SysTrayObject` through `IOleCommandTarget` (Undoc, partial) |
| Virtual desktops and Task View | Absent (twinui) | [ExplorerPatcher dllmain.c](https://github.com/valinet/ExplorerPatcher/blob/master/ExplorerPatcher/dllmain.c) (twinui patches) | Out of scope for the PoC |
| Welcome-screen delay | Up to 30 s if no ready signal | [Old New Thing](https://devblogs.microsoft.com/oldnewthing/20250428-00/?p=111121) | Set `ShellDesktopSwitchEvent` early |

---

## 4. Consensus recipes worth emulating (described in our own words)

### 4.1 Taskbar eligibility (proposed Liminal rule)
1. Ignore our own windows, `GetShellWindow()`, `Progman`/`WorkerW`, and `Shell_TrayWnd`/`Shell_SecondaryTrayWnd` (YASB blocklist).
2. Require `IsWindow`, `IsWindowVisible`, and no `WS_CHILD`.
3. Require `DWMWA_CLOAKED == 0`. Re-test on `EVENT_OBJECT_CLOAKED`/`UNCLOAKED`. In shell mode there are no virtual-desktop cloaks, but UWP frames still cloak.
4. Start from Explorer's documented rule ([Learn: Managing Taskbar Buttons](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar)): unowned windows get a button, `WS_EX_APPWINDOW` forces one, and `WS_EX_TOOLWINDOW` suppresses one. ManagedShell's implementation is `(owner==NULL || APPWINDOW) && !TOOLWINDOW && (!NOACTIVATE || APPWINDOW)`. Seelen differs slightly: APPWINDOW overrides TOOLWINDOW.
5. Exclude windows with `GetProp(h, "ITaskList_Deleted")`, which `ITaskbarList::DeleteTab` sets.
6. Exclude immersive frames: `ApplicationFrameWindow`, `Windows.UI.Core.CoreWindow`, `StartMenuSizingFrame`, or `Shell_LightDismissOverlay` without `WS_EX_WINDOWEDGE`.
7. Optional extras: `Windows.Internal.Shell.TabProxyWindow`, the frozen-process check (Undoc), and the ghost-UWP check via `IVirtualDesktopManager` (Doc).
8. Re-evaluate on `HSHELL_REDRAW` and `EVENT_OBJECT_NAMECHANGE`. Styles can change after creation (Learn says to hide, restyle, then show).

### 4.2 Event sources for a single-threaded GDI shell
- **Primary**: the shell hook (Semi) on the main window, after `ARW_HIDE`. Ask for `SetTaskmanWindow` (Undoc) or `RSH_TASKMAN` registration so that `HSHELL_TASKMAN` (Ctrl+Esc, Win key) arrives. Treat it as the launcher trigger, as ReactOS and bbLean do.
- **Secondary**: `SetWinEventHook` for `CLOAKED..UNCLOAKED` and `NAMECHANGE` (Doc). An out-of-context hook delivers callbacks on the installing thread's message loop, so it fits Liminal's single thread. komorebi spawns a thread only because its core is multi-threaded. Prefer narrow ranges (GlazeWM) over `EVENT_MIN..EVENT_MAX` (komorebi, Seelen), and filter on `OBJID_WINDOW`/`CHILDID_SELF`.
- **Bootstrap and recovery**: run `EnumWindows` once at startup and again after `TaskbarCreated` or an Explorer restart (RetroBar).
- **Display**: `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, `WM_SETTINGCHANGE(SPI_SETWORKAREA)`, and `WM_DEVICECHANGE`. Learn notes that Explorer also rebroadcasts `TaskbarCreated` when the primary DPI changes.

### 4.3 Click and activation semantics
- Record the active state on button-down (RetroBar). Active and not minimized: minimize with `PostMessage(WM_SYSCOMMAND, SC_MINIMIZE)` after `AllowSetForegroundWindow`, or `ShowWindowAsync(SW_MINIMIZE)`; skip hung windows (`IsHungAppWindow`, ReactOS).
- Otherwise, if iconic, send `SC_RESTORE` with `SendMessageTimeout` (~200 ms) and then `SetForegroundWindow(GetLastActivePopup(h))` (ManagedShell).
- If the foreground lock gets in the way, inject a harmless input first: VK 0xE8 (RetroBar) or an empty mouse input (komorebi). `SwitchToThisWindow` (Semi) is ReactOS's choice.
- Answer `HSHELL_GETMINRECT` with the button rectangle so minimize animations land on the taskbar.

### 4.4 Logon and startup sequence (shell mode)
1. Decide whether we are the shell before creating any window: `GetShellWindow()==NULL`, plus our exe named in HKCU or HKLM Winlogon `Shell` ([MS EnvironmentHelper.IsAppConfiguredAsShell](https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/EnvironmentHelper.cs)).
2. Call `SetProcessShutdownParameters(2,0)` (ReactOS) and set `ARW_HIDE`.
3. Create the tray window, broadcast `TaskbarCreated`, create the taskbar, and register the shell hook.
4. Create the desktop window and decide on `SetShellWindow` (see section 3).
5. Set `ShellDesktopSwitchEvent` and the legacy `msgina` events.
6. Run startup items once per session (volatile `StartupHasBeenRun` under `SHCreateSessionKey`), after `RunOnce`, honouring `StartupApproved` and `SHRestricted`. Run them on a worker or deferred to keep the UI thread responsive.
7. In shell mode, exit with a non-zero code when the user quits on purpose (Cairo). A crash relaunches HKLM `Shell`, which is usually explorer.exe, as a safety net.

### 4.5 Tray server
Use the ManagedShell and YASB technique (section 2.1): a hidden `Shell_TrayWnd` with a `TrayNotifyWnd` child, `WM_COPYDATA` dwData 0/1/3, 32-bit handle fields, `NIM_ADD/MODIFY/DELETE/SETVERSION/SETFOCUS`, `NIS_HIDDEN`, and GUID identity. In overlay mode, add topmost re-assertion and forwarding. Rebroadcast `TaskbarCreated` after a restart.

### 4.6 Fullscreen detection
Combine the event signals (HSHELL 53/54 and `MarkFullscreenWindow`) with the geometric rule: client rectangle when framed, compared with the monitor bounds through `MonitorFromWindow` (Learn's taskbar doc describes the same "cover the screen" rule). Apply the exclusions from ManagedShell (`NonRudeHWND`, cloaked, own process, layered-transparent). Compare in **physical pixels** with a per-monitor DPI-aware process to avoid RetroBar #881. Drop topmost while a fullscreen app is on that monitor, and never steal focus (RetroBar #1497). Documented alternative not used by any surveyed project: `SHQueryUserNotificationState`; not tested without Explorer.

### 4.7 Crash recovery
Combine Cairo's self-restart with a `--restart` flag that skips startup apps, LiteStep's Ctrl+Alt+F1 recovery menu (offering "Run..." and "Start Explorer"), and the per-session startup guard. Restore the work area and minimized metrics on a clean exit (ReactOS, ManagedShell).

---

## 5. Feature implementation matrix

| Feature | Who implements it, and how | API status |
|---|---|---|
| **Desktop window** | ManagedShell/Cairo: native popup spanning the virtual screen + `SetShellWindow`; overlay: child of Progman/WorkerW or `WM_WINDOWPOSCHANGING` bottom pinning, 1 px short. ReactOS: `Progman`/"Program Manager" + `IShellView` + `SetShellWindowEx`, hosts the change-notify server. LiteStep: `SetShellWindow` on main window (optional real Explorer desktop via ordinals 200/201) | `SetShellWindow(Ex)` Undoc; `SetWindowPos`/`WM_WINDOWPOSCHANGING` Doc; change-notify protocol Undoc |
| **Taskbar list** | ManagedShell/Cairo/RetroBar/YASB: shell hook + CLOAK WinEvents + `EnumWindows`; ReactOS/LiteStep/bbLean: shell hook (RSH_TASKMAN). Tiling WMs (komorebi, GlazeWM): WinEvents only | `RegisterShellHookWindow` Semi; `RegisterShellHook`/`SetTaskmanWindow` Undoc; `SetWinEventHook`, `DWMWA_CLOAKED` Doc |
| **Active indicator** | `HSHELL_WINDOWACTIVATED`/`RUDEAPPACTIVATED` (lParam 0 = desktop) in all shell-hook users; `EVENT_SYSTEM_FOREGROUND` in WMs; flashing via `HSHELL_FLASH` | Semi / Doc |
| **Launcher** | Cairo: Win-key hotkey + LL keyboard hook; ReactOS/bbLean: `HSHELL_TASKMAN` -> menu; LiteStep: `RunFileDlg` (ordinal 61); Open-Shell: AppsFolder + Start Menu folders | LL hook/`RegisterHotKey` Doc; `HSHELL_TASKMAN` Semi; `RunFileDlg` Undoc |
| **UWP launch** | Open-Shell: `ShellExecuteEx` class `Launcher.ImmersiveApplication` on AppsFolder item; ManagedShell: `IApplicationActivationManager` or `shell:appsFolder\AUMID`. **All fail in shell mode** | APIs Doc; working requires Explorer (or Shell Launcher v2) |
| **Tray** | ManagedShell/YASB: own `Shell_TrayWnd` + `WM_COPYDATA` + forward; ReactOS/LiteStep: native tray; Seelen: hook DLL into Explorer; bbLean: hook DLL when under Explorer | `WM_COPYDATA` format Undoc; `TaskbarCreated` Doc |
| **Notifications** | Legacy balloons rendered by ManagedShell/RetroBar; toasts/Action Center only via Explorer's ImmersiveShell (ManagedShell flyout helpers) | Balloons via Undoc tray protocol; ImmersiveShell Undoc; toasts unavailable without Explorer |
| **Appbar server** | ReactOS: full server (`SHLockShared`, per-monitor work area, `ABN_POSCHANGED`); ManagedShell: partial (own bars only, `SPI_SETWORKAREA`), proxies to Explorer in overlay mode | `SHAppBarMessage`/`SPI_SETWORKAREA` Doc; server side (`WM_COPYDATA` dwData 0, `SHLockShared`) Undoc |
| **Fullscreen detection** | ManagedShell: HSHELL 53/54 + `MarkFullscreenWindow` + rect rules + `NonRudeHWND`; ReactOS: `SHELL_IsRudeWindow`; LiteStep: `FullscreenMonitor`; RetroBar issues show the fragility | HSHELL 53/54 and `WM_USER+60` Undoc; geometry Doc |
| **Logon handshake** | `ShellDesktopSwitchEvent` (ManagedShell, LiteStep, bbLean); `msgina: ShellReadyEvent` (+`Global\`) (ReactOS, LiteStep/bbLean on XP) | Undoc event names |
| **Startup apps** | ManagedShell `StartupRunner` (StartupApproved aware); ReactOS (mutex, session key, policies, safe mode); LiteStep (session key, policies, alt-startup folders) | Registry/`SHCreateSessionKey`/`SHRestricted` Doc; `StartupApproved` byte format Undoc |
| **Crash recovery** | Cairo: restart dialog, auto-restart, `/restart`, exit code 1 vs AutoRestartShell; LiteStep: Ctrl+Alt+F1 recovery menu; RetroBar: `TaskbarCreated` re-init; komorebi: dead-HWND reaper | `AutoRestartShell` ([TechNet](https://technet.microsoft.com/en-us/library/cc939703.aspx)) Doc (legacy); rest app logic |

---

## 6. License verdict for reuse

Liminal plans to use MIT OR Apache-2.0. **Not legal advice.**

| Project | SPDX / terms | Copy or adapt into Liminal? | Conditions / notes |
|---|---|---|---|
| ManagedShell, Cairo Desktop, RetroBar | `Apache-2.0` | **Yes, with conditions** | A translation from C# to Rust is still a derivative work. Keep the Apache license text, add a prominent "modified from ..." notice in each changed file (section 4(b)), and keep the copyright attributions. None of these repos has a NOTICE file. For a dual "MIT OR Apache-2.0" crate, mark derived files `SPDX-License-Identifier: Apache-2.0` or dual-license them only if Apache terms are still met, and list them in `THIRD_PARTY_NOTICES`. RetroBar's gong-wpf-dragdrop is BSD-3 and irrelevant here |
| ManagedShell `ComTaskScheduler.cs` | `MIT` (2014 Matthias) | Yes | Keep the notice |
| ManagedShell `IApplicationActivationManager.cs` | Microsoft ISC-style notice | Yes | Keep the notice. These are interface declarations anyway |
| Open-Shell | `MIT` | **Yes** | Keep the copyright and permission notice |
| YASB | `MIT` (amnweb 2024 + denBot 2021) | **Yes** | Keep both notices. Its systray and filter code are themselves ports of ManagedShell ideas |
| Windhawk mods without `@license` | `MIT` by repo policy | Yes, case by case | Check each file's `@license` field; ~110 are GPL-3.0 |
| ReactOS explorer, shell32 desktop, appbar.cpp; PExplorer/WinXShell | `LGPL-2.1-or-later` (some rshell files are `GPL-2.0-or-later`) | **Study only** | Copying into a statically linked Rust binary would require LGPL relinking terms and would keep those parts under the LGPL, which does not fit an MIT/Apache crate. appbar.cpp also carries Wine/CodeWeavers copyright |
| LiteStep | `GPL-2.0-or-later` | **Study only** | Copyleft would cover all of Liminal |
| bbLean / bbMean | `GPL-2.0` | **Study only** | Same |
| Emerge Desktop, SharpEnviro | `GPL-2.0` / `GPL-3.0` | **Study only** (not read) | Same |
| GlazeWM | `GPL-3.0` | **Study only** | Same |
| ExplorerPatcher | `GPL-2.0` | **Study only** | It is also an in-process Explorer patcher, so it is not applicable |
| Seelen UI | `AGPL-3.0` + CLA | **Study only** | Network copyleft as well |
| Windhawk (engine) | `GPL-3.0` | Study only | Not needed |
| **komorebi** | `LicenseRef-Komorebi-2.0.0` (PolyForm-Strict fork) | **No. Do not copy, translate, or closely paraphrase.** | You may not distribute new works based on it, and it is not OSI-approved. Study for "research ... for the benefit of public knowledge" is a permitted purpose, but keep Liminal's code free of its structure and expression. Use only generic Win32 facts that other sources also confirm |
| xoblite, BlackboxZero | No source / unreachable | Nothing to reuse |  -  |

**Interface facts.** Message numbers (`WM_USER+64`, `0x5B4`, HSHELL 53/54), class names, GUIDs/CLSIDs, registry paths, event names, and struct layouts are needed for interoperability. They are generally treated as unprotectable facts, and most of them appear in at least one permissively licensed source above, usually ManagedShell under Apache-2.0. Even so, **record where each constant came from** (a comment with the URL) and prefer the Apache-2.0 or MIT source as the reference.

---

## 7. Open questions to verify experimentally on Windows 11 (26300)

1. Does `SetShellWindow` (or its absence) actually change behaviour on Windows 11? Check Explorer refresh (Cairo #434), `GetShellWindow()` consumers, and Progman-dependent apps.
2. Does `HSHELL_TASKMAN` still arrive on the Win key in shell mode, or does `StartMenuExperienceHost` intercept it (bbLean report)?
3. Does `RegisterShellHookWindow` deliver `HSHELL_WINDOWCREATED` reliably without `ARW_HIDE` on Windows 11? (Three projects say `ARW_HIDE` is required.)
4. Are `HSHELL_FULLSCREENENTER`/`EXIT` (53/54) sent to a non-Explorer shell hook window?
5. Does `SHQueryUserNotificationState` work without Explorer?
6. Do packaged-app startup tasks (`windows.startupTask`) ever run without Explorer? None of the surveyed projects handles them.

---

## 8. Additional sources

- Microsoft Learn: [RegisterShellHookWindow](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow) (Semi; HSHELL table), [The Taskbar](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar) (button rules, TaskbarCreated, fullscreen-cover rule), [Shell Launcher](https://learn.microsoft.com/windows/configuration/shell-launcher), [Kiosk with Shell Launcher](https://learn.microsoft.com/en-us/windows/configuration/kiosk-shelllauncher).
- [Winlogon AutoRestartShell (TechNet, legacy)](https://technet.microsoft.com/en-us/library/cc939703.aspx); [Old New Thing: 30-second Welcome screen](https://devblogs.microsoft.com/oldnewthing/20250428-00/?p=111121).
- Issue trackers: [Cairo #365](https://github.com/cairoshell/cairoshell/issues/365), [#373](https://github.com/cairoshell/cairoshell/issues/373), [#434](https://github.com/cairoshell/cairoshell/issues/434), [#936](https://github.com/cairoshell/cairoshell/issues/936), [#953](https://github.com/cairoshell/cairoshell/issues/953); [RetroBar #654](https://github.com/dremin/RetroBar/issues/654), [#881](https://github.com/dremin/RetroBar/issues/881), [#976](https://github.com/dremin/RetroBar/issues/976), [#1497](https://github.com/dremin/RetroBar/issues/1497).
- Project pages: [Emerge (SourceForge)](https://sourceforge.net/projects/emerge/), [SharpEnviro (SourceForge)](https://sourceforge.net/projects/sharpe/), [PExplorer](https://github.com/slorelee/PExplorer), [xoblite.net](https://xoblite.net/), [UWP under custom shell notes](https://github.com/a-l-r1/proj.run-uwp-apps-with-windows-custom-shell).
