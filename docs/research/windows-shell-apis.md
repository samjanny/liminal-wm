# Windows 11 shell replacement: APIs, protocols and behaviour

Research notes for Liminal Window Manager (Rust + Win32/GDI shell replacing `explorer.exe`).
Compiled 2026-12-08. Host used for local checks: Windows 11 Pro build 26300 (it-IT), non-elevated, read-only inspection.

## Legend

| Tag | Meaning |
| --- | --- |
| **[DOC]** | Publicly documented on Microsoft Learn (or MS KB). |
| **[UNDOC]** | Exported or observable but not documented. Behaviour comes from reverse-engineering, ReactOS, Cairo/ManagedShell or other shells. |
| **[LOCAL]** | Observed on the build-26300 host (process tree, registry, strings in system binaries, `GetProcAddress`). This is evidence, not a contract. |
| **[UNVERIFIED]** | Plausible but not confirmed by a primary source or a local test. Needs an experiment (see section 13). |

ReactOS is a clean-room reimplementation. Use it to see how a behaviour *can* work, not as proof of how Windows works.
Cairo/ManagedShell is a real-world .NET shell replacement; its comments record empirical findings on Windows 10/11.

---

## 0. Key takeaways

1. On Pro, the only way to replace the shell is the Winlogon `Shell` value. Shell Launcher needs Enterprise, Education or IoT ([Shell Launcher][L-sl]), and Assigned Access cannot host a custom Win32 shell ([Assigned Access][L-aa]).
2. On build 26300, `userinit.exe` no longer reads the `Shell` value through `GetPrivateProfileString`/IniFileMapping. It has no `system.ini` strings and no such import. It reads the registry directly and has a new per-shell configuration key, `Winlogon\ShellPrograms\<exe>`. The classic `SYS:`->`USR:` trick may therefore be irrelevant. Whether HKCU `Shell` is honoured is **[UNVERIFIED]**. [LOCAL]
3. Windows now ships `ShellAppRuntime.exe`, built from the Shell Launcher v2 `CustomShellHost` sources. It is registered under `Winlogon\ShellAppRuntime` and `Winlogon\ShellPrograms\ShellAppRuntime.exe` (`HandlesShellDesktopSwitchEvent=1`, `AppResolverHostProcess=1`). `userinitext.dll` contains `EnableUniversalAppsForCustomShell` and `LaunchShellAppRuntime`. Reading: when that value is set, userinit starts ShellAppRuntime (the immersive shell that UWP activation needs) *before* a custom shell, and **logs the session off if it fails to start within 5 minutes**. [LOCAL]/[UNVERIFIED]
4. Logon handshake: the shell signals the session-local event **`ShellDesktopSwitchEvent`**. Explorer and ReactOS also signal **`msgina: ShellReadyEvent`** (falling back to `Global\msgina: ShellReadyEvent`). If nothing signals it, the welcome screen waits for a timeout (about 30 s reported) and the Start menu may not initialise. [UNDOC]
5. The tray (`Shell_NotifyIcon`), appbars (`SHAppBarMessage`) and `ITaskbarList*` all talk to whichever top-level window has class **`Shell_TrayWnd`**. They use undocumented `WM_COPYDATA` and `WM_USER+n` protocols. Without that window they fail. Our shell must create a `Shell_TrayWnd` and implement those servers. [UNDOC]
6. Startup apps (Run, RunOnce, Startup folders, MSIX StartupTasks, honouring `StartupApproved`) are run by Explorer, not userinit. Microsoft's documented substitute for a non-Explorer shell is **`runonce.exe /AlternateShellStartup`** ([KB 951048][L-remoteapp]). [DOC]/[LOCAL]
7. `AutoRestartShell` is enforced by winlogon. Empirically it relaunches the *configured* shell when the shell process exits with any code **other than 1**. A shell that is exiting on purpose must exit with code 1 ([Cairo][Cairo-app]). [UNDOC]

---

## 1. Shell architecture on Windows 11

### 1.1 Process roles and who starts them

The "Parent on host" column is the observed parent process. For packaged hosts the parent is the DCOM launcher (`svchost -k DcomLaunch`), because they are activated through COM/AppModel. The *requester* is usually Explorer.

| Process | Parent on host [LOCAL] | Role | Without Explorer |
| --- | --- | --- | --- |
| `winlogon.exe` | smss (exited) | Per-session logon: SAS (Ctrl+Alt+Del), starts `userinit`, `dwm`, `fontdrvhost`; owns the logon->desktop switch and `AutoRestartShell` | Unaffected |
| `dwm.exe` | winlogon | Desktop Window Manager (composition) | Unaffected |
| `userinit.exe` | winlogon (exits after logon) | Runs logon scripts, launches the `Shell` value, can signal `ShellDesktopSwitchEvent` itself (section 3) | Unaffected; launches our shell |
| `explorer.exe` | userinit (exited) | Desktop (`Progman`), taskbar (`Shell_TrayWnd`), tray, appbar server, Run/Startup items, Win+X hotkeys, the "immersive shell" (`CImmersiveShell`/twinui) for UWP lifecycle, XAML Alt+Tab, Task View, Snap UI | Replaced by us |
| `sihost.exe` | `svchost` (**UserManager** service) | Shell Infrastructure Host. Loads `ClipboardServer`, `NotificationPlatformComponent`, `twinui.pcshell`, `desktopshellext` [LOCAL]. Spawns `ShellHost.exe` and `CrossDeviceResume.exe` | Still started (service-driven) |
| `ShellHost.exe` | sihost | Hosts `ControlCenter.dll` (Quick Settings, new in 24H2+) [LOCAL] | Started by sihost; UI entry point is the taskbar |
| `ShellExperienceHost.exe` | DcomLaunch | Packaged. Notification Center/toasts (`Windows.UI.ActionCenter`, `NotificationControllerPS`), clock/calendar flyout, Quick Actions data [LOCAL] | Activated on demand; who triggers it without Explorer is **[UNVERIFIED]** |
| `StartMenuExperienceHost.exe` | DcomLaunch | Packaged Start menu (`StartMenu.dll`, `StartDocked.dll`) [LOCAL]. Waits for `ShellDesktopSwitchEvent` ([EP #4][EP-4]) | Not useful (no Start button or Win key routing) |
| `SearchHost.exe` | DcomLaunch | Packaged Windows Search UI (WebView2) | Activated by the taskbar search box; no entry point |
| `TextInputHost.exe` | DcomLaunch | Touch keyboard, emoji panel, IME candidate UI | Activated on demand by the text input stack |
| `ctfmon.exe` | `svchost` (**TextInputManagementService**) | Text Services Framework / IME | Unaffected (service-started on Win11) [LOCAL] |
| `ApplicationFrameHost.exe` | DcomLaunch (`-Embedding`) | Hosts `ApplicationFrameWindow` frames around UWP CoreWindows | COM-activated on demand by UWP activation |
| `RuntimeBroker.exe` | DcomLaunch (`-Embedding`) | Per-app permission broker for packaged apps | COM-activated on demand |
| `WidgetService.exe` / `Widgets.exe` | DcomLaunch | Widgets board/runtime | Started on demand; the only UI entry points (taskbar, Win+W) belong to Explorer |
| `PhoneExperienceHost.exe` | DcomLaunch | Phone Link background host | Background/startup task; independent |
| `LockApp.exe` | (on lock) | Lock screen UI | Driven by winlogon/LogonUI, independent |
| `taskhostw.exe` | `svchost` (Schedule) | Scheduled-task host | Independent |
| Run-key apps (e.g. `SecurityHealthSystray.exe`, `RtkAudUService64.exe`) | **explorer.exe** [LOCAL] | Startup items | **Do not start** unless we run them (section 11.5) |

Notes:
- Local Winlogon values: `Shell=explorer.exe`, `Userinit=userinit.exe,`, `AutoRestartShell=1`, `ShellInfrastructure=sihost.exe`, `ShellAppRuntime=ShellAppRuntime.exe`, `EnableSIHostIntegration=1`, `SiHostCritical=0`, `ShellCritical=0`. [LOCAL]
- `GetShellWindow()` returns `Progman` and `GetTaskmanWindow()` returns `MSTaskSwWClass` (the window that lists taskbar buttons inside `Shell_TrayWnd`), both owned by explorer. [LOCAL]
- Re-activatable on demand by apps, through COM/AppModel activation and independent of Explorer: `ApplicationFrameHost`, `RuntimeBroker`, `TextInputHost`, `SearchHost` (search URIs), `ShellExperienceHost` (toast delivery), `LockApp`, `SystemSettings.exe` (`ms-settings:`). Whether these *render* without an immersive-shell host is a separate question (section 4.2).

### 1.2 `ShellAppRuntime.exe` (new, important) [LOCAL]/[UNVERIFIED]

- File: `C:\Windows\System32\ShellAppRuntime.exe` (10.0.26100.10068). It embeds source paths `shell\embedded\sys\shelllauncher\customshellhost\shellappruntime\shellappruntime.cpp` and the `customshellhost\lib\{desktopwindow,shellwindow,traywindow,shellobject,wnfmonitor}.cpp` modules, plus `shell\lib\runonce\runonce.cpp`. It is therefore built from the Shell Launcher v2 `CustomShellHost` code base.
- Strings include `Progman`, `SHELLHOOK`, `WaitForImmersiveShell`, `LaunchCustomShell`, `CloakDesktopWindow`, `Local\ShellStartupEvent` and `AppResolverReadyEvent`.
- Registry: `HKLM\...\Winlogon\ShellPrograms\ShellAppRuntime.exe` holds `HandlesShellDesktopSwitchEvent=1`, `AppResolverHostProcess=1` and `SupportsRailV2=1`. Sibling keys exist for `RdpInit.exe` and `RdpShell.exe` (RemoteApp/RAIL shells).
- It was **not running** on the host while Explorer was the shell.
- **Who launches it:** `userinit.exe` loads `userinitext.dll` ("UserInit Utility Extension DLL", 10.0.26100.9818). Its strings include:
  - `EnableUniversalAppsForCustomShell` next to `SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon` (the value is absent on the host);
  - `LaunchShellAppRuntime`, `ShellAppRuntimeReadyTime`, "Waiting for ShellStartupEvent to get triggered", `Local\ShellStartupEvent`, `SetShellDesktopSwitchEvent`;
  - "USERINIT: ShellAppRuntime did not launch within 5 minutes" and "USERINIT: Logging off session since LaunchShellAppRuntime failed!";
  - `ctfmon.exe /n` and the Run/RunOnce paths.

  Most likely flow: for a non-Explorer `Shell` with `EnableUniversalAppsForCustomShell` set (probably `REG_DWORD 1` under HKLM `Winlogon`), userinit launches `ShellAppRuntime.exe`, waits for `Local\ShellStartupEvent`, then starts the custom shell. **[UNVERIFIED]**. The value is undocumented. A Horizon (Omnissa) setting with a similar name, `EnableUWPAppsForCustomShell`, appears in a Microsoft Q&A thread ([Q&A][QA-uwpcustom]).
- A third-party issue (low-confidence source, build 26300) reports that starting `ShellAppRuntime.exe` *before* a replacement shell lets Calculator, Settings and Store activate with no explorer.exe. The same report says it then owns `GetShellWindow()` as `Progman` ([rustyfiles #771][rustyfiles-771]).
- Consequence: if it owns the shell window, our `SetShellWindow` will fail (only one shell window per window station, section 8). Two models to evaluate: (a) Liminal owns the shell window and UWP may break; (b) `ShellAppRuntime` owns it and Liminal acts as a non-"shell window" taskbar/desktop. See section 13.

---

## 2. Mechanisms for running an alternative shell

### 2.1 Winlogon `Shell` value

| Item | Status | Detail |
| --- | --- | --- |
| `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell` | [DOC] | Userinit runs the programs in this value ([MSGina features][L-msgina]). The default is `explorer.exe`. Machine-wide, needs admin to write. |
| `HKCU\...\Winlogon\Shell` (per user) | [UNVERIFIED] on 26300 | Historically honoured through IniFileMapping `USR:`. ReactOS userinit reads HKCU first, then HKLM ([ReactOS userinit][ROS-userinit]). Red-team catalogues still use it (Atomic Red Team T1547.004). No authoritative confirmation for Windows 11. |
| `HKLM\...\IniFileMapping\system.ini\boot\Shell` | [DOC] mechanism; [LOCAL] value | On the host: `SYS:Microsoft\Windows NT\CurrentVersion\Winlogon`. `SYS:` maps to `HKLM\SOFTWARE\...` and `USR:` to `HKCU\...` (see IniFileMapping remarks in [GetPrivateProfileString][L-gpps]). It only matters if something reads `system.ini [boot] Shell` through the profile API. |
| Does userinit use IniFileMapping? | [LOCAL] evidence: **no** | `userinit.exe` (10.0.26100.9818) imports `RegGetValueW`/`RegQueryValueExW`/`RegOpenKeyExW`, not `GetPrivateProfileString*`. It has no `system.ini`/`boot` strings, but it does contain `Software\Microsoft\Windows NT\CurrentVersion\Winlogon`, `Shell`, `DefaultShell`, `OverrideShellProgram`, `AlternateShell`, `UseAlternateShell`, `Winlogon\ShellPrograms\%s`, `Winlogon\AlternateShells\AvailableShells` and `ShellAppRuntime.exe`. |
| Safe mode | [LOCAL]/ReactOS | `HKLM\SYSTEM\CurrentControlSet\Control\SafeBoot\AlternateShell` (`cmd.exe`) is used when `SafeBoot\Option\UseAlternateShell=1`. This is the recovery path if our shell is broken. |

**Recommendation for development:** do not register Liminal as the HKLM shell on the main account. Run it first as a "non-shell" over Explorer, then on a test account, and only then as the shell. Always keep a recovery path: Ctrl+Shift+Esc -> Task Manager -> "Run new task" -> `explorer.exe`, or Safe Mode.

### 2.2 Shell Launcher and Assigned Access [DOC]

| Feature | Editions | Notes |
| --- | --- | --- |
| Shell Launcher v1 | Enterprise/LTSC, Education, IoT Enterprise/LTSC (**not Pro**) | Replaces Explorer with `Eshell.exe`, which launches one Win32 app ([Shell Launcher][L-sl]). |
| Shell Launcher v2 (1809+) | Same (**not Pro**) | `CustomShellHost.exe` hosts a Win32 or UWP shell and can launch UWP apps (Settings, touch keyboard). Exit codes map to actions: 0 restart shell, 1 restart device, 2 shutdown, 3 do nothing. Present on the host binary-wise ([LOCAL]) but not licensed on Pro. |
| Assigned Access | **Pro**, Enterprise, Education, IoT | Only a kiosk (single UWP app or Edge) or a "restricted user experience" (Explorer with a tailored Start/taskbar). It cannot host a custom Win32 shell ([Assigned Access][L-aa]). |

### 2.3 `AutoRestartShell` semantics

- [DOC] (Windows 2000 reference, still the default 1): "Determines whether the ... user interface (typically, Explorer.exe) restarts automatically if it stops unexpectedly" ([AutoRestartShell][L-ars]).
- **Who restarts it:** winlogon. `winlogon.exe` contains `AutoRestartShell`, `ShellRestart`, `NotifyEndShell` and `EndShell`. `userinit.exe` contains `xShellProcessInfo`, which suggests userinit hands the shell process to winlogon. [LOCAL]/[UNDOC]
- **Exit-code rule:** Cairo's comment says "WinLogon will automatically launch the local machine shell if AutoRestartShell is enabled and the shell window process exits with code 0. Setting the exit code to 1 indicates that we are shutting down intentionally" ([CairoApplication.xaml.cs][Cairo-app]). This matches field reports: `Stop-Process` (exit code -1) -> Explorer restarts; `taskkill /f` (exit code 1) -> it does not ([tenforums thread][TF-taskkill], via search summary). The working rule is therefore "restart unless exit code == 1". [UNDOC]
- **Non-Explorer shells:** Cairo's wording implies winlogon relaunches the *HKLM* shell, whatever it is. An XP Embedded thread reported it did not restart custom shells on XPe ([XPe thread][XPe-thread]). Status on Windows 11: **[UNVERIFIED]**.
- Design rules for Liminal:
  - Exit with code **1** on a deliberate exit or logoff.
  - A crash (`0xC0000005` and similar) should let winlogon restart us.
  - Never exit with code 0 when we are the shell unless we want a restart.

---

## 3. Logon handshake and shell-ready signalling

| Name (as opened) | Namespace | Who sets | Who waits | Status |
| --- | --- | --- | --- | --- |
| `ShellDesktopSwitchEvent` | Session-local (no prefix, i.e. `\Sessions\N\BaseNamedObjects`) | Explorer; Cairo `SetShellReadyEvent()` opens it with `EVENT_MODIFY_STATE` and calls `SetEvent` ([ShellHelper.cs][MS-shellhelper]); possibly userinit for shells not flagged `HandlesShellDesktopSwitchEvent` | winlogon (switches from the Winlogon/welcome desktop to `Default`); StartMenuExperienceHost ([EP #4][EP-4]); third-party tools wait on it as "Explorer signals Winlogon's event" ([AHK script][AHK-gist]); string also present in sihost, twinui, twinui.pcshell, LogonController, runonce [LOCAL] | [UNDOC] |
| `msgina: ShellReadyEvent` -> fallback `Global\msgina: ShellReadyEvent` | Session-local, then Global | ReactOS explorer after creating the desktop ("WinXP: Notify msgina to hide the welcome screen") ([ReactOS explorer.cpp][ROS-explorer]) | XP-era msgina. `ShellReadyEvent` still appears in explorer.exe and userinit.exe [LOCAL] | [UNDOC], legacy; cheap to set as well |
| `Local\ShellStartupEvent` | Local | Explorer / ShellAppRuntime | userinit (`WaitOnShellStartupEvent`, `ShellStartupWaitResult`) [LOCAL] | [UNDOC], semantics **[UNVERIFIED]** |

Evidence and behaviour:
- `winlogon.exe` strings: `ShellDesktopSwitchEvent`, `ReadyForDesktopSwitchEvent`, `WluiReadyForDesktopSwitchEvent`, `Wl_ShellReadyOrTimedOut`, `DelayedDesktopSwitchTimeout`, `ShellStartupTimeout`, `SiHostReadyTimeout`. [LOCAL]
- `userinit.exe` and `userinitext.dll` strings: `SetShellDesktopSwitchEvent`, `HandlesShellDesktopSwitchEvent`, `StartWaitForShellInitializationIfNeeded`, `GetWindowThreadProcessId failed for GetShellWindow=0x%x`. Reading: for shells not marked `ShellPrograms\<exe>\HandlesShellDesktopSwitchEvent=1`, userinit may wait for a shell window or `ShellStartupEvent` and then signal the event itself. **[UNVERIFIED]**
- **If never signalled:** "the logon screen just gives up waiting after some time and displays whatever is on screen". The startup sound is also skipped, because Explorer plays it just before signalling ([EP #4][EP-4]). The delay is reported as ~30 s. The documented `DelayedDesktopSwitchTimeout` (HKLM `...\Policies\System`, default 30 s) controls a related session/desktop switch delay ([KB 940452][L-30s]). [DOC] for the value, [UNVERIFIED] that it is the same timeout.
- **Recommended sequence for Liminal:**
  1. Create the shell window and call `SetShellWindow`.
  2. Create `Shell_TrayWnd`.
  3. Broadcast `TaskbarCreated`.
  4. `SetEvent(OpenEvent(EVENT_MODIFY_STATE, FALSE, L"ShellDesktopSwitchEvent"))`.
  5. Try `msgina: ShellReadyEvent`, then `Global\msgina: ShellReadyEvent`.
  6. Start the startup apps (section 11.5).

`TaskbarCreated` [DOC]: "When the taskbar is created, it registers a message with the TaskbarCreated string and then broadcasts this message to all top-level windows". Apps re-add their tray icons when they receive it. On Windows 10+ it is also broadcast when the primary display DPI changes ([The Taskbar][L-taskbar]). Our tray must broadcast it with `SendNotifyMessage(HWND_BROADCAST, RegisterWindowMessage(L"TaskbarCreated"), 0, 0)` after creating `Shell_TrayWnd`, and again on DPI change ([TrayService.cs][MS-tray]).

---

## 4. Behaviour of apps and system features without Explorer

### 4.1 Feature matrix

| Feature | Without Explorer | Status / source |
| --- | --- | --- |
| Win32 apps | Work normally | [DOC] (no dependency) |
| UWP/MSIX apps (Calculator, Settings, Store) | Process starts but activation does not complete (splash only) unless an immersive-shell host exists: Explorer's `CImmersiveShell` or, apparently, `ShellAppRuntime.exe` (opt-in via `EnableUniversalAppsForCustomShell`, section 1.2) | Shell Launcher v1 doc: a custom shell can't launch UWP apps such as Settings; v2 adds support ([Shell Launcher][L-sl]). [UNVERIFIED] for ShellAppRuntime ([rustyfiles #771][rustyfiles-771]) |
| Windows Terminal | Packaged, but its launcher is a desktop-bridge (full-trust Win32) process, so it most likely works | [UNVERIFIED] |
| File Explorer as file manager | `explorer.exe` with no arguments becomes the **shell** if `GetShellWindow()==NULL` (ReactOS also requires the Winlogon `Shell` value to contain `explorer.exe`). Otherwise it opens a folder window | ReactOS `bExplorerIsShell = (GetShellWindow()==NULL) && IsExplorerSystemShell()` ([explorer.cpp][ROS-explorer]); Cairo always passes a folder argument when launching explorer as shell ([ShellHelper.cs][MS-shellhelper]). [UNDOC] on Windows |
| Toast notifications / Notification Center | Platform pieces run in sihost (`NotificationPlatformComponent`) and the UI in ShellExperienceHost. Whether toasts render with no Explorer is unknown | [UNVERIFIED] |
| `Shell_NotifyIcon` | Fails (returns FALSE) if no `Shell_TrayWnd` exists. Apps retry on `TaskbarCreated` | [UNDOC] protocol, section 7.1 |
| `ITaskbarList` / `ITaskbarList3` | Talks to the window stored in the `TaskbandHWND` property of `Shell_TrayWnd`. With no tray the calls fail. Apps wait for `TaskbarButtonCreated` before using `ITaskbarList3` ([ITaskbarList3][L-tbl3]) | [UNDOC] protocol, section 5.5 |
| `SHAppBarMessage` | Sends `WM_COPYDATA` to `Shell_TrayWnd`; with none, `ABM_NEW` and the rest fail | [UNDOC] protocol, section 7 |
| Alt+Tab | The XAML switcher lives in Explorer (twinui). Without it, the system is believed to fall back to the classic user32/win32k switcher (`EVENT_SYSTEM_SWITCHSTART` refers to the system "switch window") | [UNVERIFIED], test |
| Win key alone / Ctrl+Esc | win32k notifies the shell. ReactOS posts `WM_SYSCOMMAND(SC_TASKLIST)` to the *shell window* and sends `HSHELL_TASKMAN` to shell hooks ([hotkey.c][ROS-hotkey]). `SC_TASKLIST` = "Activates the Start menu" ([WM_SYSCOMMAND][L-syscmd]) | [DOC] constant; [UNDOC] routing on Windows |
| Win+R, Win+E, Win+D, Win+X, Win+number, Win+Tab, Win+arrows (Snap) | Implemented by Explorer. Gone without it. `RegisterHotKey` says Win-key shortcuts are "reserved for use by the operating system" ([RegisterHotKey][L-rhk]); in practice a Win+letter registration only fails if someone else already owns it | [DOC] reservation note; [UNVERIFIED] that free Win+ combos can be registered when Explorer is absent |
| Ctrl+Alt+Del | Secure Attention Sequence handled by winlogon | [DOC] ([MSGina features][L-msgina]) |
| Win+L | Handled by the system/winlogon, independent of Explorer. Can be disabled with `DisableLockWorkstation` (0 on host). Programmatic: `LockWorkStation` ([LockWorkStation][L-lws]) | [UNVERIFIED] handler; [DOC] API |
| Ctrl+Shift+Esc | Opens Task Manager without Explorer. This is the standard recovery path after Explorer dies | [UNVERIFIED] handler identity |
| Volume/media keys | Unhandled `WM_APPCOMMAND`s reach shell hooks as `HSHELL_APPCOMMAND`. ReactOS explorer adjusts the volume itself ([taskswnd.cpp][ROS-taskswnd]). On Windows the volume OSD is Explorer's, so keys may do nothing without it | [DOC] message; [UNVERIFIED] Windows behaviour |
| Minimised windows | Without `ARW_HIDE` they show as small title bars at the bottom-left of the work area (section 6.4) | [DOC] |

### 4.2 Immersive shell services Explorer provides

ManagedShell calls into Explorer's `CImmersiveShell` (`IServiceProvider`) to open the Action Center, Control Center, network/battery/clock flyouts (`IShellExperienceManagerFactory`, `IActionCenterExperienceManager`, ...). It first calls `AllowSetForegroundWindow` on Explorer's PID ([ImmersiveShellHelper.cs][MS-immersive]). These interfaces are [UNDOC] and only exist while some process hosts the immersive shell.

---

## 5. Window enumeration and monitoring for a taskbar

### 5.1 `RegisterShellHookWindow` [DOC, "not intended for general use"]

- `BOOL RegisterShellHookWindow(HWND)`. Messages arrive as `RegisterWindowMessage(L"SHELLHOOK")`, with the `HSHELL_*` code in `wParam` and the HWND or data in `lParam` ([RegisterShellHookWindow][L-rshw]).
- Delivered "only those sent to the Shell window associated with the specified window's desktop". You do **not** need to be the shell or call `SetTaskmanWindow`: tools such as AutoHotkey use it while Explorer runs. ManagedShell nevertheless calls `SetTaskmanWindow(hookWnd)` before registering, with the comment "prevent other shells from working properly" ([TasksService.cs][MS-tasks]).
- ReactOS comment: setting `ARW_HIDE` "is also needed in order to receive HSHELL_* notification messages" ([explorer.cpp][ROS-explorer]). Not confirmed for Windows; set it anyway (section 6.4). **[UNVERIFIED]**

| Code | Value | `lParam` | Semantics and caveats |
| --- | --- | --- | --- |
| `HSHELL_WINDOWCREATED` | 1 | hwnd | Doc: "top-level, unowned window has been created". In practice it fires when a qualifying top-level window is **shown** (`SWP_SHOWWINDOW`): `WS_EX_APPWINDOW`, or not `WS_EX_TOOLWINDOW` and unowned. ReactOS implements exactly this ([winpos.c][ROS-winpos]). [UNDOC] nuance |
| `HSHELL_WINDOWDESTROYED` | 2 | hwnd | Fires on destroy **and when a top-level window is hidden** (ReactOS `SWP_HIDEWINDOW` path). The window may still exist; re-validate with `IsWindow`/`IsWindowVisible` |
| `HSHELL_ACTIVATESHELLWINDOW` | 3 | unused | "The shell should activate its main window" |
| `HSHELL_WINDOWACTIVATED` | 4 | hwnd (or 0 = desktop/none) | Activation changed to a top-level window |
| `HSHELL_RUDEAPPACTIVATED` | 0x8004 | hwnd | `WINDOWACTIVATED` OR `HSHELL_HIGHBIT` (0x8000): the activated window is fullscreen ("rude") |
| `HSHELL_GETMINRECT` | 5 | `SHELLHOOKINFO*` {hwnd, rc} | Fill `rc` with the taskbar button rect for the minimise/restore animation (sent synchronously) |
| `HSHELL_REDRAW` | 6 | hwnd | Title or icon changed (`SetWindowText`, `WM_SETICON`) |
| `HSHELL_FLASH` | 0x8006 | hwnd | `REDRAW` OR `HSHELL_HIGHBIT`: `FlashWindow(Ex)` requested attention |
| `HSHELL_TASKMAN` | 7 | ignore | Win key / Ctrl+Esc ("user selected the task list"). With `WH_SHELL`, returning TRUE suppresses the system task list |
| `HSHELL_LANGUAGE` | 8 | HKL | Keyboard layout changed |
| `HSHELL_SYSMENU` | 9 | | System menu request (header-defined, behaviour undocumented) |
| `HSHELL_ENDTASK` | 10 | hwnd | "window that should be forced to exit" (End Task / hung-app close) |
| `HSHELL_ACCESSIBILITYSTATE` | 11 | | FilterKeys/MouseKeys/StickyKeys toggled |
| `HSHELL_APPCOMMAND` | 12 | `GET_APPCOMMAND_LPARAM` | Unhandled `WM_APPCOMMAND` (volume/media/browser keys). The shell should act on it |
| `HSHELL_WINDOWREPLACED` | 13 | hwnd (old) | Hung-window ghosting: the ghost replaces the hung window, or the reverse |
| `HSHELL_WINDOWREPLACING` | 14 | hwnd (new) | Paired with 13. Swap the button target |
| `HSHELL_MONITORCHANGED` | 16 | hwnd | Window moved to another monitor (Win8+). Use it for per-monitor taskbars |
| (fullscreen enter/exit) | 53 / 54 | hwnd | [UNDOC] Values used by ManagedShell; apparently emitted alongside `ITaskbarList2::MarkFullscreenWindow` ([NativeMethods.User32.cs][MS-user32]) |

Sources: [ShellProc][L-shellproc], [RegisterShellHookWindow][L-rshw], ManagedShell's handler ([TasksService.cs][MS-tasks]).

### 5.2 `SetWinEventHook` (out-of-context)

- [DOC] "The client thread that calls SetWinEventHook must have a message loop". Out-of-context events are queued and delivered on the hooking thread. They are "noticeably slower than in-context hook functions due to marshaling". USER allocates memory per queued event, so a slow consumer degrades the whole system ([SetWinEventHook][L-swevh], [Out-of-context][L-ooc]).
- Use `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS` (no DLL injection, fits our single UI thread). Register **narrow ranges**, one hook per event or a tight min..max range, never `EVENT_MIN..EVENT_MAX`. Filter early on `idObject == OBJID_WINDOW && idChild == CHILDID_SELF` and on top-level HWNDs.

| Event | Value | Volume | Use |
| --- | --- | --- | --- |
| `EVENT_SYSTEM_FOREGROUND` | 0x0003 | Low | Active-button tracking (more reliable than `HSHELL_WINDOWACTIVATED` for owned dialogs) |
| `EVENT_SYSTEM_MOVESIZESTART/END` | 0x000A/0x000B | Low | Drag/resize start and end |
| `EVENT_SYSTEM_MINIMIZESTART/END` | 0x0016/0x0017 | Low | Minimise/restore state |
| `EVENT_SYSTEM_SWITCHSTART/END` | 0x0014/0x0015 | Low | Classic Alt+Tab |
| `EVENT_SYSTEM_DESKTOPSWITCH` | 0x0020 | Low | Secure desktop / UAC / lock |
| `EVENT_OBJECT_CLOAKED/UNCLOAKED` | 0x8017/0x8018 | Low | UWP frames, virtual desktops (ManagedShell hooks exactly this range) |
| `EVENT_OBJECT_SHOW/HIDE` | 0x8002/0x8003 | Medium-high (caret, cursor, child windows) | Backup for show/hide; filter to top-level |
| `EVENT_OBJECT_CREATE/DESTROY` | 0x8000/0x8001 | High (caret, controls, every window) | Avoid, or filter hard |
| `EVENT_OBJECT_NAMECHANGE` | 0x800C | **High** (any window/control/cursor name) | Title changes; prefer `HSHELL_REDRAW`, or filter to tracked HWNDs |
| `EVENT_OBJECT_LOCATIONCHANGE` | 0x800B | **Very high** (caret, every move/resize) | Avoid. Use `HSHELL_MONITORCHANGED` for monitor moves |

Event values and descriptions: [Event Constants][L-evc].

### 5.3 Cloaking

`DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &u32, 4)` returns non-zero if the window is cloaked: `DWM_CLOAKED_APP` 0x1, `DWM_CLOAKED_SHELL` 0x2 (for example another virtual desktop, or a suspended UWP frame), `DWM_CLOAKED_INHERITED` 0x4 ([DWMWINDOWATTRIBUTE][L-dwmwa]) [DOC]. `EnumWindows` and the shell hook both report cloaked UWP windows, so filter them out ([ApplicationWindow.cs][MS-appwin]).

### 5.4 "Is this a taskbar window?"

The documented rule [DOC] ([The Taskbar][L-taskbar]): the Shell creates a button for unowned windows. `WS_EX_APPWINDOW` forces a button; `WS_EX_TOOLWINDOW` (on an unowned window) prevents it; a hidden owner also prevents it. To change eligibility, an app must hide the window, change the style, then show it again.

Practical algorithm, combining ManagedShell ([ApplicationWindow.cs][MS-appwin]) with the documented rule:

```
eligible(h) =
    IsWindow(h) && IsWindowVisible(h)
 && GetAncestor(h, GA_PARENT) == GetDesktopWindow()      // top-level
 && (GetWindow(h, GW_OWNER) == NULL || ex & WS_EX_APPWINDOW)
 && !(ex & WS_EX_TOOLWINDOW)
 && (!(ex & WS_EX_NOACTIVATE) || ex & WS_EX_APPWINDOW)
 && GetProp(h, L"ITaskList_Deleted") == NULL            // [UNDOC] ITaskbarList::DeleteTab marker
 && DWMWA_CLOAKED == 0
 && !immersive_shell_window(h)  // e.g. ApplicationFrameWindow/Windows.UI.Core.CoreWindow
                                 //      without WS_EX_WINDOWEDGE (ManagedShell heuristic)
```

- Re-evaluate on `HSHELL_REDRAW`, `HSHELL_WINDOWACTIVATED` and `EVENT_OBJECT_(UN)CLOAKED`, because styles and cloak state change after creation.
- Raymond Chen's Alt+Tab rule, which is related but not identical: walk to the root owner with `GetAncestor(GA_ROOTOWNER)`, then follow `GetLastActivePopup` to the first visible popup. `WS_EX_TOOLWINDOW` counts as invisible; `WS_EX_APPWINDOW` counts as unowned. He calls it an implementation detail that has been tweaked over time ([Old New Thing][R-alttab]). [DOC-ish blog]
- Explorer's exact internal rule is [UNDOC]. Its decisions show up through the `TaskbarButtonCreated` message it sends to the windows it adopts ([ITaskbarList3][L-tbl3]). Our shell should send `TaskbarButtonCreated` to each window when it creates the button, as ManagedShell does.

### 5.5 `ITaskbarList*` server protocol [UNDOC]

ManagedShell sets the property `TaskbandHWND` on its `Shell_TrayWnd` to point at its hook window. It removes the property from Explorer's tray if Explorer's tray exists ([TasksService.cs][MS-tasks]). `ITaskbarList` then sends the hook window:

| Message | Method |
| --- | --- |
| `WM_USER+50` | `ActivateTab` |
| `WM_USER+60` | `MarkFullscreenWindow` (`wParam` = entering) |
| `WM_USER+64` | `SetProgressValue` (`wParam` hwnd, `lParam` value) |
| `WM_USER+65` | `SetProgressState` |
| `WM_USER+67` / `+68` | `RegisterTab` / `UnregisterTab` |
| `WM_USER+71` / `+72` | `SetTabOrder` / `SetTabActive` |
| `WM_USER+76` / `+77` / `+78` | `ThumbBarAddButtons` / `ThumbBarUpdateButtons` / `ThumbBarSetImageList` |
| `WM_USER+79` / `+85` | `SetOverlayIcon` (icon, then description) |
| `WM_USER+80` / `+81` | `SetThumbnailTooltip` / `SetThumbnailClip` |
| `WM_USER+87` | `SetTabProperties` |

`AddTab`/`DeleteTab` appear to arrive as shell-hook `WINDOWCREATED`/`DESTROYED` plus the `ITaskList_Deleted` property. All values come from ManagedShell; verify each one before relying on it.

---

## 6. Foreground management

### 6.1 Rules [DOC] ([SetForegroundWindow][L-sfw])

A process may set the foreground only if it is a desktop app, the foreground has not been locked with `LockSetForegroundWindow`, and no menus are active. At least one of these must also hold:
- the foreground lock timeout has expired;
- the caller is the foreground process;
- the caller was started by the foreground process;
- there is no foreground window;
- **the caller received the last input event**;
- either side is being debugged.

Even then it "is possible for a process to be denied". A process that may set the foreground can delegate the right with `AllowSetForegroundWindow(pid)` ([AllowSetForegroundWindow][L-asfw]). The delegation expires on the next user input that is not directed at that process.

- `SPI_GETFOREGROUNDLOCKTIMEOUT` (0x2000): "amount of time following user input ... during which the system will not allow applications to force themselves into the foreground" ([SystemParametersInfo][L-spi]). The registry value on the host is `HKCU\Control Panel\Desktop\ForegroundLockTimeout=200000` (ms). [LOCAL]
- A taskbar button click is user input to *our* process, so `SetForegroundWindow` from the click handler is allowed. Do it synchronously in the click path, not from a timer or a worker thread.
- Launching an app: we are foreground at launch time, and the child is "started by the foreground process", so it may take the foreground. For COM/`ShellExecuteEx` launches that run through other processes (UWP, DDE, Explorer), call `AllowSetForegroundWindow(ASFW_ANY)` or `CoAllowSetForegroundWindow` first. ManagedShell grants Explorer the right before invoking flyouts ([ImmersiveShellHelper.cs][MS-immersive]).

### 6.2 Activate, minimise and restore recipe

| Situation | Call |
| --- | --- |
| Button click on a non-active window, not minimised | `SetForegroundWindow(h)` (optionally `BringWindowToTop`) |
| Button click on a minimised window | `ShowWindowAsync(h, SW_RESTORE)`, then `SetForegroundWindow(h)` |
| Button click on the active window | `ShowWindowAsync(h, SW_MINIMIZE)`, or `PostMessage(h, WM_SYSCOMMAND, SC_MINIMIZE, 0)` (respects app overrides; blocked by UIPI for elevated targets) |
| Hung window | Always use `ShowWindowAsync` ("without waiting for the operation to complete") ([ShowWindowAsync][L-swa]); check `IsHungAppWindow` [UNDOC export, LOCAL] |
| Close from context menu | `PostMessage(h, WM_SYSCOMMAND, SC_CLOSE, 0)` |
| Alt+Tab-like switch | `SwitchToThisWindow(h, TRUE)` [DOC, "not intended for general use"] ([SwitchToThisWindow][L-stw]) restores and activates in one call |

### 6.3 UIPI and elevated windows

- UIPI blocks window messages from a lower to a higher integrity level ([ChangeWindowMessageFilterEx][L-cwmf]) [DOC]. Reports show `ShowWindow`, `SetWindowPos`/`BringWindowToTop` and `SetFocus` returning `ERROR_ACCESS_DENIED` on elevated targets from a medium-IL process ([MS newsgroup][UIPI-thread]). [UNVERIFIED on 26300]
- Explorer appears to rely on private "IAM access" (`NtUserEnableIAMAccess`) privileges ([ADeltaX gist][ADeltaX-gist]) [UNDOC]. A third-party taskbar has no equivalent.
- Mitigations:
  - (a) Accept the limitation and show elevated windows as read-only buttons.
  - (b) Ship a manifest with `uiAccess="true"`. This bypasses UIPI but requires an Authenticode-signed binary installed under `Program Files` or `System32` ([UIA security][L-uiaccess]) [DOC].
  - (c) Use a small elevated helper (cost: a UAC prompt per logon unless launched through a scheduled task).

### 6.4 Minimised windows without Explorer (`MINIMIZEDMETRICS.iArrange`)

- `ARW_HIDE` (0x8): "Hide minimized windows by moving them off the visible area of the screen" ([MINIMIZEDMETRICS][L-mm]) [DOC].
- Explorer sets it at startup and ReactOS clears it on exit ([explorer.cpp][ROS-explorer]). On the host, `SPI_GETMINIMIZEDMETRICS.iArrange = 0x8` but `HKCU\Control Panel\Desktop\WindowMetrics\MinArrange` is absent. Explorer therefore sets it **without** `SPIF_UPDATEINIFILE`: it is per-session and not persisted. [LOCAL]
- Liminal should set `iArrange |= ARW_HIDE` at startup with `fWinIni=0` and restore the previous value on a clean exit. ManagedShell also sets `iWidth=140` ([TasksService.cs][MS-tasks]).

---

## 7. Appbars, work area and fullscreen

### 7.1 Wire protocol to `Shell_TrayWnd` [UNDOC]

`SHAppBarMessage` and `Shell_NotifyIcon` locate the tray window by class `Shell_TrayWnd` and send it `WM_COPYDATA` ([TrayService.cs][MS-tray], [NativeMethods.Shell32.cs][MS-shell32]). ReactOS names the `dwData` values `TABDMC_*` ([traywnd.cpp][ROS-traywnd]).

| `COPYDATASTRUCT.dwData` | Payload | Meaning |
| --- | --- | --- |
| 0 (`TABDMC_APPBAR`) | `APPBARMSGDATAV3 { APPBARDATAV2 abd; DWORD dwMessage; DWORD pad; INT64 hSharedMemory; DWORD dwSourceProcessId; DWORD pad; }` with `APPBARDATAV2 { DWORD cbSize; DWORD hWnd; UINT uCallbackMessage; UINT uEdge; RECT rc; INT64 lParam; }`. The layout is bitness-independent: handles are 32-bit, so 32- and 64-bit clients interoperate | `ABM_*`. For `ABM_QUERYPOS`, `ABM_SETPOS` and `ABM_GETTASKBARPOS` the caller passes a shared-memory copy of `APPBARDATA`. The server writes back through `SHLockShared(hSharedMemory, dwSourceProcessId)` / `SHUnlockShared` (shlwapi exports [LOCAL]). The return value of the `WM_COPYDATA` becomes the result of `SHAppBarMessage` |
| 1 (`TABDMC_NOTIFY`) | `SHELLTRAYDATA { DWORD dwSignature; DWORD dwMessage /*NIM_**/; NOTIFYICONDATA32 nid; }`. `nid` uses the Unicode `NOTIFYICONDATAW` field order with `hWnd`, `hIcon` and `hBalloonIcon` as 32-bit `DWORD`s | `Shell_NotifyIcon`. Return 1 for success. Handles are 32-bit values that are valid cross-process |
| 2 (`TABDMC_LOADINPROC`) | | Loads in-process shell service objects (legacy) |
| 3 | `WINNOTIFYICONIDENTIFIER { dwMagic; dwMessage; cbSize; pad; DWORD hWnd; UINT uID; GUID guidItem; }` | `Shell_NotifyIconGetRect`. Return the icon rect |

Implementation notes:
- If more than one `Shell_TrayWnd` exists, `FindWindow` returns the first in z-order. ManagedShell keeps its own tray `HWND_TOPMOST` and pushes Explorer's to the bottom with a 100 ms timer. Its tray window is a hidden `WS_EX_TOPMOST|WS_EX_TOOLWINDOW` window; it forwards unhandled messages to Explorer's tray when one exists ([TrayService.cs][MS-tray]).
- Explorer creates a `TrayNotifyWnd` child; some apps look for it. ManagedShell creates one too.
- ReactOS (2025) ships a complete appbar server, `CAppBarManager`, that handles `ABM_NEW`, `ABM_REMOVE`, `ABM_QUERYPOS`, `ABM_SETPOS`, `ABM_GETSTATE`, `ABM_GETTASKBARPOS`, `ABM_ACTIVATE`, `ABM_WINDOWPOSCHANGED`, `ABM_GETAUTOHIDEBAR`, `ABM_SETAUTOHIDEBAR` and `ABM_SETSTATE`. It is the best reference for our server ([appbar.cpp][ROS-appbar]). ManagedShell only implements a subset ([AppBarManager.cs][MS-appbar]).

### 7.2 Work area [DOC]

- `SPI_SETWORKAREA`: "In a system with multiple display monitors, the function sets the work area of the monitor that contains the specified rectangle" ([SystemParametersInfo][L-spi]). Set each monitor separately, using virtual-screen coordinates.
- Use `SPIF_SENDCHANGE` so that `WM_SETTINGCHANGE(SPI_SETWORKAREA)` is broadcast and maximised windows re-layout. ManagedShell also passes `SPIF_UPDATEINIFILE` ([AppBarManager.cs][MS-appbar]); this is unnecessary because the work area is not a profile setting.
- Recompute after `WM_DISPLAYCHANGE` and DPI changes. Restore the full monitor rects on exit; otherwise the reserved strip persists until something resets it.
- Read the work area per monitor with `GetMonitorInfo(...).rcWork`. `SPI_GETWORKAREA` only returns the primary monitor's.

### 7.3 Appbar notifications we must emit as the server

- `ABN_POSCHANGED`, `ABN_STATECHANGE` and `ABN_WINDOWARRANGE` go to each registered appbar's `uCallbackMessage` ([Application Desktop Toolbars][L-appbar]).
- `ABN_FULLSCREENAPP` (`lParam` TRUE/FALSE) tells appbars to drop or restore topmost when a fullscreen app opens or closes ([ABN_FULLSCREENAPP][L-abnfs]) [DOC].
- Fullscreen detection inputs: `HSHELL_RUDEAPPACTIVATED`, codes 53/54 (section 5.1), `ITaskbarList2::MarkFullscreenWindow` (`WM_USER+60`), and the geometry test "window rect covers the monitor rect and the window is not the desktop/shell window". Apps can read the result through `SHQueryUserNotificationState` ([SHQueryUserNotificationState][L-squns]); with no Explorer its data source is **[UNVERIFIED]**.

---

## 8. Shell, Progman and Taskman window APIs (user32)

All of these are exported by user32 on 26300 [LOCAL]. Only `GetShellWindow` is documented.

| Function | Signature (Wine/ReactOS) | Status | Effect |
| --- | --- | --- | --- |
| `GetShellWindow` | `HWND GetShellWindow(void)` | [DOC] | "handle of the Shell's desktop window. If no Shell process is present, the return value is NULL" ([GetShellWindow][L-gsw]) |
| `SetShellWindow` | `BOOL SetShellWindow(HWND)` | [UNDOC] | Same as `SetShellWindowEx(h, h)` ([ReactOS desktop.c][ROS-desktop]) |
| `SetShellWindowEx` | `BOOL SetShellWindowEx(HWND hwndShell, HWND hwndListView)` | [UNDOC] | ReactOS: **fails if a shell window is already set** in the window station; fails if either window is `WS_EX_TOPMOST`; marks the shell window `WNDS2_BOTTOMMOST` and moves it `HWND_BOTTOM`; records the window and `ppiShellProcess` ([window.c][ROS-window]). Destroying the window clears it. Cairo checks `SetShellWindow(h)==1` ([ShellWindow.cs][MS-shellwindow]) |
| `SetProgmanWindow` / `GetProgmanWindow` | `HWND SetProgmanWindow(HWND)` / `HWND GetProgmanWindow(void)` | [UNDOC] | Stores or returns the "Progman" window in desktop info. On the host `GetProgmanWindow()==GetShellWindow()` (`Progman`) [LOCAL] |
| `SetTaskmanWindow` / `GetTaskmanWindow` | `HWND/BOOL SetTaskmanWindow(HWND)` / `HWND GetTaskmanWindow(void)` | [UNDOC] | Stores the task-list window. On the host it is Explorer's `MSTaskSwWClass` [LOCAL]. Effect on Windows beyond storage is unknown |
| `SetWindowBand` / `CreateWindowInBand` / `GetWindowBand` | z-order bands (`ZBID_*`) | [UNDOC] | Used by Start and the taskbar for band-ordered z-order. Gated by private "IAM" checks, so unusable by third parties without injection ([ADeltaX gist][ADeltaX-gist]) |

### 8.1 Z-order of the shell window

- Windows keeps the shell window at the bottom of the non-topmost band. On the host, `Progman` (ex-style `0x00200080` = `WS_EX_NOREDIRECTIONBITMAP|WS_EX_TOOLWINDOW`) is the lowest *visible* top-level window; only hidden IME windows sit below it. [LOCAL]
- Whether `SetWindowPos(other, HWND_BOTTOM)` lands **above** the shell window, as Explorer's behaviour suggests, is **[UNVERIFIED]**. ReactOS does not special-case it. Test this.
- Techniques for a desktop window to stay at the bottom:
  1. Call `SetShellWindow` (the system then treats it as bottom-most).
  2. In `WM_WINDOWPOSCHANGING`, force `pos->hwndInsertAfter = HWND_BOTTOM`, or add `SWP_NOZORDER` whenever the window would move up. This covers the case where `SetShellWindow` failed.
  3. Never use `WS_EX_TOPMOST` (`SetShellWindowEx` rejects it).
  4. Return `MA_NOACTIVATE` from `WM_MOUSEACTIVATE` if the desktop should not steal activation. Explorer's desktop does activate, so that clicking it deactivates apps.
- Cairo creates a plain `WS_POPUP|WS_VISIBLE` window covering the virtual screen with `WS_EX_TOOLWINDOW` (no taskbar button) and calls `SetShellWindow`. It handles `WM_SETTINGCHANGE` for `SPI_SETWORKAREA` and `SPI_SETDESKWALLPAPER` ([ShellWindow.cs][MS-shellwindow]).

### 8.2 Wallpaper apps on Windows 11 24H2+ (WorkerW changes)

Microsoft's guidance, relayed in the Lively tracker ([Lively #2074][Lively-2074]):
- "we no longer create multiple top-level HWNDs". `Progman` is created with `WS_EX_NOREDIRECTIONBITMAP`; `SHELLDLL_DefView` (icons) is a layered **child** of `Progman`.
- On the "raised desktop" message (`0x052C`, typically sent as `(0xD, 1)`), Explorer creates a **child** `WorkerW` z-ordered under the DefView.
- Wallpaper apps must create their own `WS_EX_LAYERED` child of `Progman` between DefView and WorkerW. The raised state "is the default state for builds >= 26100". The recommended check is "Progman has `WS_EX_NOREDIRECTIONBITMAP`".
- Host check: `Progman` -> children: `SHELLDLL_DefView` only (`WS_EX_LAYERED`, ex-style `0x80000`). The top-level `WorkerW` windows that exist are hidden and unrelated. [LOCAL]
- Implication for Liminal: wallpaper engines (Lively, Wallpaper Engine) look for `Progman`/`SHELLDLL_DefView`/`WorkerW` by class name and send `0x052C`. Supporting them means emulating that hierarchy under a window of class `Progman` titled "Program Manager". This is optional and post-PoC.

---

## 9. Start menu and app discovery

| Need | API | Status | Needs Explorer? |
| --- | --- | --- | --- |
| Classic Start Menu shortcuts | `SHGetKnownFolderPath(FOLDERID_Programs)` (per-user) and `FOLDERID_CommonPrograms` (all users); also `FOLDERID_Startup` / `FOLDERID_CommonStartup` for startup items ([KNOWNFOLDERID][L-kf]) | [DOC] | No (filesystem + `IShellLinkW`) |
| All apps incl. packaged | Enumerate `FOLDERID_AppsFolder` (`shell:AppsFolder`, virtual, `{1e87508d-89c2-42f0-8a7e-645a0f50ca58}`) with `SHGetKnownFolderItem` -> `IShellItem` -> `BHID_EnumItems`. Read `PKEY_AppUserModel_ID` per item | [DOC] | Implemented in-process (shell32/windows.storage). No Explorer process needed, **[UNVERIFIED]** in practice |
| Packaged apps (alternative) | `Windows.Management.Deployment.PackageManager.FindPackagesForUser` + `Package.GetAppListEntries()` ([PackageManager][L-pkgmgr]); Cairo uses this ([ManagedShell StoreAppHelper][MS-storeapp]) | [DOC] | No |
| Launch packaged app | `IApplicationActivationManager::ActivateApplication(aumid, args, AO_NONE, &pid)` ([ActivateApplication][L-aam]), or `ShellExecuteExW("shell:AppsFolder\\<AUMID>")` | [DOC] | Activation needs an immersive-shell host to complete (section 4.1). A third-party report says `ShellExecuteW` on `shell:AppsFolder\AUMID` failed with error 2 in its context, while `explorer.exe shell:AppsFolder\...` worked; low confidence |
| Launch Win32 / documents | `ShellExecuteExW` (honours App Paths, file associations, verbs) | [DOC] | No |
| Run-dialog semantics | `App Paths` (`HKLM/HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\<exe>`) are used by `ShellExecuteEx`, not by `CreateProcess` ([App registration][L-apppaths]). Shell32's `RunFileDlg` is ordinal-only (#61) and not exported by name [LOCAL]; write our own dialog over `ShellExecuteExW` | [DOC]/[UNDOC] | No |
| Icons | `SHGetFileInfoW` / `IShellItemImageFactory::GetImage` (packaged app logos at the right scale) | [DOC] | No |

---

## 10. Multi-monitor and DPI

- Declare **Per-Monitor V2** in the manifest (`<dpiAwareness>PerMonitorV2</dpiAwareness>`, with `<dpiAware>true/pm</dpiAware>` as fallback) ([High DPI desktop apps][L-dpi], [Application manifests][L-manifest]) [DOC]. Per-Monitor V2 gives automatic non-client scaling and child-window DPI notifications.
- `WM_DPICHANGED`: `wParam` = new DPI (LOWORD x / HIWORD y); `lParam` = suggested `RECT*`. Call `SetWindowPos` with it ([WM_DPICHANGED][L-dpichanged]) [DOC]. Re-create GDI fonts per DPI (`GetDpiForWindow`, `GetSystemMetricsForDpi`, `SystemParametersInfoForDpi`).
- `WM_DISPLAYCHANGE` (resolution or monitor set changed) and `WM_SETTINGCHANGE` with `wParam == SPI_SETWORKAREA`: rebuild the per-monitor bars and recompute work areas ([WM_DISPLAYCHANGE][L-dispchange]) [DOC].
- Explorer runs one `Shell_TrayWnd` on the primary monitor and one `Shell_SecondaryTrayWnd` per additional monitor (the host has one monitor, so only `Shell_TrayWnd`) [LOCAL/UNDOC].
- For Liminal: one bar window per `HMONITOR` from `EnumDisplayMonitors`. Assign buttons by `MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST)` and update on `HSHELL_MONITORCHANGED`. Only the primary bar needs class `Shell_TrayWnd`.
- Broadcast `TaskbarCreated` when the primary DPI changes (section 3).

---

## 11. Session events a shell must handle

### 11.1 End session [DOC]

- `WM_QUERYENDSESSION` / `WM_ENDSESSION` ([WM_QUERYENDSESSION][L-qes], [WM_ENDSESSION][L-es]):
  - Return TRUE quickly.
  - Persist state in `WM_ENDSESSION(wParam=TRUE)`. After returning, the process can be terminated at any time.
  - Use `ShutdownBlockReasonCreate` only if a block is really needed ([ShutdownBlockReasonCreate][L-sbr]).
- `SetProcessShutdownParameters(level, 0)` orders shutdown notifications, higher levels first. ReactOS explorer uses level 2, "the very last, but before any TaskMgr instance (which has a shutdown level of 1)" ([explorer.cpp][ROS-explorer], [SetProcessShutdownParameters][L-spsp]).
- When our shell gets `WM_ENDSESSION`, the session is ending: exit with code **1** (section 2.3) so winlogon does not restart it.

### 11.2 Logoff, shutdown, restart, lock [DOC]

- `ExitWindowsEx(EWX_LOGOFF | ..., reason)` needs no privilege. `EWX_SHUTDOWN`, `EWX_REBOOT` and `EWX_POWEROFF` require enabling `SE_SHUTDOWN_NAME` with `AdjustTokenPrivileges` first ([ExitWindowsEx][L-ewx]).
- `InitiateShutdownW` is the modern alternative.
- `EWX_HYBRID_SHUTDOWN` gives a "Fast startup"-style shutdown, matching Explorer's default.
- Lock: `LockWorkStation()` ([LockWorkStation][L-lws]). Sleep: `SetSuspendState` (powrprof).

### 11.3 Session notifications [DOC]

`WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION)` delivers `WM_WTSSESSION_CHANGE` (`WTS_SESSION_LOCK`/`UNLOCK`, `WTS_CONSOLE_CONNECT`/`DISCONNECT`, `WTS_REMOTE_*`) ([WTSRegisterSessionNotification][L-wtsrsn]). Use it to pause the clock and animations while locked, and to re-validate state after reconnect.

### 11.4 Power [DOC]

- `WM_POWERBROADCAST`: `PBT_APMSUSPEND`, `PBT_APMRESUMEAUTOMATIC`, `PBT_APMRESUMESUSPEND` and `PBT_POWERSETTINGCHANGE` ([WM_POWERBROADCAST][L-pbt]).
- On Modern Standby systems use `RegisterSuspendResumeNotification` ([RegisterSuspendResumeNotification][L-rsrn]) and `RegisterPowerSettingNotification(GUID_CONSOLE_DISPLAY_STATE)`.
- On resume: re-enumerate monitors, re-apply work areas, refresh the clock.

### 11.5 Startup apps: who runs them

| Item | Runner with Explorer | Without Explorer |
| --- | --- | --- |
| `HKLM`/`HKCU\...\Run`, `RunOnce`, `RunOnceEx`, `Policies\Explorer\Run`, Wow6432Node variants | **explorer.exe** (Run-key processes are its children on the host) [LOCAL] | Not run ([KB 951048][L-remoteapp]) |
| Startup folders (`FOLDERID_Startup`, `FOLDERID_CommonStartup`) | explorer.exe | Not run |
| Enable/disable state (Task Manager "Startup apps") | Honoured through `HKCU/HKLM\...\Explorer\StartupApproved\{Run,Run32,StartupFolder}` (binary; ManagedShell treats a first byte other than 2 as disabled) [UNDOC] ([StartupRunner.cs][MS-startup]) | Our responsibility |
| MSIX `StartupTask`s | Via `Windows.ApplicationModel.Internal.StartupTaskActivator` (string in runonce.exe) [LOCAL] | Our responsibility |
| Logon scripts | **userinit** (`UserInitLogonScript`, `UserInitMprLogonScript`) [LOCAL] | Unchanged |

- **Documented substitute:** run `runonce.exe /AlternateShellStartup` once per logon. Microsoft gives it as the workaround for sessions where "the Run registry entry, the RunOnce registry entry, the startup applications" are not processed without Explorer ([KB 951048][L-remoteapp]) [DOC].
- `runonce.exe` (26300) contains `AlternateShellStartup`, `StartupApproved`, Run/RunOnce/RunOnceEx paths, `Serialize` (startup delay), `ShellDesktopSwitchEvent` (it probably waits for the desktop switch) and `RunStuffHasBeenRun` (a once-per-session guard, so items are not re-run after a shell restart) [LOCAL].
- Semantics [DOC] ([Run and RunOnce][L-run]):
  - order within a key is indeterminate;
  - a `!` prefix defers RunOnce deletion until after the command runs; a `*` prefix runs the entry in Safe Mode;
  - HKLM `RunOnce` executes only when an administrator logs on;
  - the system may delay Run and Startup items.
- Liminal plan: on the first start of the session as shell (guard with a volatile flag), signal `ShellDesktopSwitchEvent`, then `ShellExecuteExW("runonce.exe", "/AlternateShellStartup")`. Do **not** re-run after a crash restart. Cairo skips startup apps when passed `/restart` ([CairoApplication.xaml.cs][Cairo-app]).

---

## 12. Summary table: feature -> API status -> Explorer dependency

| Feature | Public documented API | Undocumented needed | Explorer (or substitute) required? |
| --- | --- | --- | --- |
| Be the shell process at logon | Winlogon `Shell` (HKLM) | `ShellPrograms` flags; HKCU behaviour unclear | No (we replace it) |
| Finish logon transition quickly | - | `ShellDesktopSwitchEvent`, `msgina: ShellReadyEvent` | No |
| Restart on crash / no restart on exit | `AutoRestartShell` (old doc) | Exit code 1 = no restart | No |
| Desktop window at the bottom | `GetShellWindow`, `WM_WINDOWPOSCHANGING` | `SetShellWindow(Ex)` | No (conflicts with ShellAppRuntime if it runs) |
| Window list (taskbar buttons) | `RegisterShellHookWindow` ("not for general use"), `SetWinEventHook`, `EnumWindows`, `DWMWA_CLOAKED` | Show/hide semantics of WINDOWCREATED/DESTROYED; codes 53/54 | No |
| Activate/minimise/restore | `SetForegroundWindow`, `ShowWindowAsync`, `AllowSetForegroundWindow` | `SwitchToThisWindow` (semi-documented), IAM for elevated windows | No (elevated windows need uiAccess) |
| Hide minimised "icons" | `SPI_SETMINIMIZEDMETRICS` + `ARW_HIDE` | - | No |
| Taskbar progress, overlays, thumb buttons | `ITaskbarList3` (client side) | `TaskbandHWND` prop + `WM_USER+n` protocol | Our `Shell_TrayWnd` |
| `TaskbarButtonCreated` to apps | Documented message (sender side undocumented) | - | We send it |
| Notification area icons | `Shell_NotifyIcon` (client side), `TaskbarCreated` | `WM_COPYDATA` dwData=1 `SHELLTRAYDATA`; dwData=3 icon rect | Our `Shell_TrayWnd` |
| Appbars (third-party docks) | `SHAppBarMessage`, `ABN_*`, `SPI_SETWORKAREA` | `WM_COPYDATA` dwData=0 `APPBARMSGDATAV3` + `SHLockShared` | Our `Shell_TrayWnd` + appbar server |
| Work area per monitor | `SPI_SETWORKAREA`, `GetMonitorInfo` | - | No |
| Fullscreen detection | `ABN_FULLSCREENAPP`, `SHQueryUserNotificationState` | `HSHELL_RUDEAPPACTIVATED` details, 53/54 | No |
| Start menu listing | Known folders, `FOLDERID_AppsFolder`, `PackageManager` | - | No |
| Launch Win32 apps | `ShellExecuteExW`, App Paths | - | No |
| Launch UWP/MSIX apps | `IApplicationActivationManager` | Immersive shell host; `EnableUniversalAppsForCustomShell` | **Yes**: Explorer or `ShellAppRuntime.exe` [UNVERIFIED] |
| Toasts / Notification Center UI | WinRT toast APIs (client) | `CImmersiveShell` experience managers | Probably (immersive shell) [UNVERIFIED] |
| Quick Settings / volume / network flyouts | - | `IShellExperienceManagerFactory` via `CImmersiveShell` | Yes (or build our own with Core Audio, WLAN and power APIs) |
| Win key -> our launcher | `WM_SYSCOMMAND SC_TASKLIST` constant, `HSHELL_TASKMAN`, `WH_KEYBOARD_LL` | Routing of Win key to the shell window | No |
| Win+letter hotkeys | `RegisterHotKey(MOD_WIN, ...)` (Win combos "reserved") | - | No, once Explorer is not holding them [UNVERIFIED] |
| Alt+Tab | `EVENT_SYSTEM_SWITCHSTART/END` | - | Modern UI yes; classic fallback [UNVERIFIED] |
| Snap / Task View / virtual desktops UI | - | `IVirtualDesktopManagerInternal` etc. | Yes |
| Startup apps | Run/RunOnce doc, `runonce.exe /AlternateShellStartup` | `StartupApproved` format | No (use runonce or our own runner) |
| Lock / logoff / shutdown | `LockWorkStation`, `ExitWindowsEx`, `InitiateShutdownW` | - | No |
| Session / power events | `WTSRegisterSessionNotification`, `WM_POWERBROADCAST`, `RegisterSuspendResumeNotification` | - | No |
| Wallpaper-engine compatibility | - | `Progman`/`SHELLDLL_DefView`/`WorkerW` hierarchy, msg `0x052C` | No (emulate class names) |

---

## 13. Open questions and experiments

Run these on a test account, using an HKLM shell value pointing to a small Rust probe, or by killing Explorer manually in a disposable session.

1. **HKCU Shell on 26300:** set `HKCU\...\Winlogon\Shell` on a test user and log on. Does userinit honour it with `IniFileMapping ... = SYS:` unchanged?
2. **`ShellDesktopSwitchEvent`:** with a probe shell that never signals, measure the welcome-screen delay. Then test whether userinit signals the event itself for unflagged shells.
3. **AutoRestartShell:** have the probe shell exit with 0, 1, -1 and an access violation; record which cases winlogon relaunches, and what it relaunches (HKLM shell?).
4. **ShellAppRuntime.exe:**
   - With `HKLM\...\Winlogon\EnableUniversalAppsForCustomShell=1` (DWORD, guessed type) and a probe shell, does userinit launch it, and with which arguments? Test on a VM or a spare account: the strings say failure **logs the session off**.
   - Does it create `Progman` and own `GetShellWindow()`?
   - Does it create a `Shell_TrayWnd` (it contains `traywindow.cpp`)?
   - Does starting it make UWP activation and toasts work?
5. **Classic Alt+Tab** without Explorer, and whether `RegisterHotKey(MOD_WIN, 'R')` succeeds.
6. **Win key routing:** with our window as `SetShellWindow`, log `WM_SYSCOMMAND/SC_TASKLIST` and `HSHELL_TASKMAN` when the Win key is pressed.
7. **HWND_BOTTOM vs shell window:** does `SetWindowPos(app, HWND_BOTTOM)` go below our shell window?
8. **Elevated targets:** `SetForegroundWindow`, `ShowWindowAsync`, `SwitchToThisWindow` and `PostMessage(WM_SYSCOMMAND)` from medium IL on an elevated window.
9. **`ARW_HIDE` and shell-hook delivery:** does `HSHELL_*` (especially `GETMINRECT`) depend on `ARW_HIDE` or on `SetTaskmanWindow` on Windows?
10. **Volume/media keys** without Explorer: confirm we receive `HSHELL_APPCOMMAND` and must apply the change ourselves through Core Audio `IAudioEndpointVolume`.

---

## References

The bracketed tags used in the text are Markdown reference links; their targets are defined below. In rendered views they are the clickable links in the text; view the raw file for the full URL list. Groups: Microsoft Learn/KB (`L-*`, primary), The Old New Thing (`R-*`), source code (`ROS-*` ReactOS, `MS-*` ManagedShell, `Cairo-*`), and community trackers (secondary, lower confidence).

[L-sl]: https://learn.microsoft.com/en-us/windows/configuration/shell-launcher/
[L-aa]: https://learn.microsoft.com/en-us/windows/configuration/assigned-access/
[L-ars]: https://learn.microsoft.com/en-us/previous-versions/windows/it-pro/windows-2000-server/cc939703(v=technet.10)
[L-msgina]: https://learn.microsoft.com/en-us/windows/win32/secauthn/msgina-dll-features
[L-gpps]: https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getprivateprofilestringw
[L-30s]: https://learn.microsoft.com/en-us/troubleshoot/windows-server/user-profiles-and-logon/welcome-screen-displayed-for-30-seconds
[L-remoteapp]: https://learn.microsoft.com/en-us/troubleshoot/windows-server/remote/application-not-start-in-remoteapp-session
[L-run]: https://learn.microsoft.com/en-us/windows/win32/setupapi/run-and-runonce-registry-keys
[L-taskbar]: https://learn.microsoft.com/en-us/windows/win32/shell/taskbar
[L-tbl3]: https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-itaskbarlist3
[L-appbar]: https://learn.microsoft.com/en-us/windows/win32/shell/application-desktop-toolbars
[L-abnfs]: https://learn.microsoft.com/en-us/windows/win32/shell/abn-fullscreenapp
[L-squns]: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shqueryusernotificationstate
[L-shellproc]: https://learn.microsoft.com/en-us/windows/win32/winmsg/shellproc
[L-rshw]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registershellhookwindow
[L-gsw]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getshellwindow
[L-swevh]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook
[L-ooc]: https://learn.microsoft.com/en-us/windows/win32/winauto/out-of-context-hook-functions
[L-evc]: https://learn.microsoft.com/en-us/windows/win32/winauto/event-constants
[L-dwmwa]: https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute
[L-sfw]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow
[L-asfw]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-allowsetforegroundwindow
[L-stw]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-switchtothiswindow
[L-swa]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync
[L-cwmf]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changewindowmessagefilterex
[L-uiaccess]: https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-securityoverview
[L-mm]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-minimizedmetrics
[L-spi]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow
[L-syscmd]: https://learn.microsoft.com/en-us/windows/win32/menurc/wm-syscommand
[L-rhk]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey
[L-lws]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-lockworkstation
[L-kf]: https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid
[L-aam]: https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nf-shobjidl_core-iapplicationactivationmanager-activateapplication
[L-pkgmgr]: https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.packagemanager.findpackagesforuser
[L-apppaths]: https://learn.microsoft.com/en-us/windows/win32/shell/app-registration
[L-dpi]: https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows
[L-manifest]: https://learn.microsoft.com/en-us/windows/win32/sbscs/application-manifests
[L-dpichanged]: https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-dpichanged
[L-dispchange]: https://learn.microsoft.com/en-us/windows/win32/gdi/wm-displaychange
[L-qes]: https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-queryendsession
[L-es]: https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-endsession
[L-sbr]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-shutdownblockreasoncreate
[L-spsp]: https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-setprocessshutdownparameters
[L-ewx]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-exitwindowsex
[L-wtsrsn]: https://learn.microsoft.com/en-us/windows/win32/api/wtsapi32/nf-wtsapi32-wtsregistersessionnotification
[L-pbt]: https://learn.microsoft.com/en-us/windows/win32/power/wm-powerbroadcast
[L-rsrn]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registersuspendresumenotification

Raymond Chen, The Old New Thing:

[R-alttab]: https://devblogs.microsoft.com/oldnewthing/20071008-00/?p=24863

Source code (reference implementations):

[ROS-explorer]: https://github.com/reactos/reactos/blob/master/base/shell/explorer/explorer.cpp
[ROS-userinit]: https://github.com/reactos/reactos/blob/master/base/system/userinit/userinit.c
[ROS-appbar]: https://github.com/reactos/reactos/blob/master/base/shell/explorer/appbar.cpp
[ROS-traywnd]: https://github.com/reactos/reactos/blob/master/base/shell/explorer/traywnd.cpp
[ROS-taskswnd]: https://github.com/reactos/reactos/blob/master/base/shell/explorer/taskswnd.cpp
[ROS-window]: https://github.com/reactos/reactos/blob/master/win32ss/user/ntuser/window.c
[ROS-winpos]: https://github.com/reactos/reactos/blob/master/win32ss/user/ntuser/winpos.c
[ROS-hotkey]: https://github.com/reactos/reactos/blob/master/win32ss/user/ntuser/hotkey.c
[ROS-desktop]: https://github.com/reactos/reactos/blob/master/win32ss/user/user32/misc/desktop.c
[MS-shellhelper]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/Helpers/ShellHelper.cs
[MS-shellwindow]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/SupportingClasses/ShellWindow.cs
[MS-tasks]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/TasksService.cs
[MS-appwin]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTasks/ApplicationWindow.cs
[MS-tray]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.WindowsTray/TrayService.cs
[MS-appbar]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.AppBar/AppBarManager.cs
[MS-shell32]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Interop/NativeMethods.Shell32.cs
[MS-user32]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Interop/NativeMethods.User32.cs
[MS-startup]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.Common/SupportingClasses/StartupRunner.cs
[MS-immersive]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.UWPInterop/ImmersiveShellHelper.cs
[MS-storeapp]: https://github.com/cairoshell/ManagedShell/blob/master/src/ManagedShell.UWPInterop/StoreAppHelper.cs
[Cairo-app]: https://github.com/cairoshell/cairoshell/blob/master/Cairo%20Desktop/Cairo%20Desktop/CairoApplication.xaml.cs

Community / issue trackers (secondary; lower confidence):

[EP-4]: https://github.com/valinet/ExplorerPatcher/issues/4
[Lively-2074]: https://github.com/lively-community/lively/issues/2074
[rustyfiles-771]: https://github.com/gelenmedya/rustyfiles/issues/771
[QA-uwpcustom]: https://learn.microsoft.com/en-us/answers/questions/2262053/cant-login-error-code-4nsvw
[XPe-thread]: https://groups.google.com/g/microsoft.public.windowsxp.embedded/c/IZ1mBrlAruY
[TF-taskkill]: https://www.tenforums.com/general-support/167255-bat-file-restart-explorer-exe-sometimes-fail.html
[UIPI-thread]: https://groups.google.com/g/microsoft.public.vc.mfc/c/jJMzd31GESY
[ADeltaX-gist]: https://gist.github.com/ADeltaX/80d220579400a95c336af0eec372ecb0
[AHK-gist]: https://gist.github.com/qwerty12/3c0c62dbe412e278316e1dc5a0fb87c2
