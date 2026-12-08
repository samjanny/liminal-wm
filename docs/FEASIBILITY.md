# Feasibility report, Phase 1

Question: can a light, native shell replace the Windows 11 graphical shell
with good compatibility and measurable resource savings?

Short answer: **the replacement itself is feasible and cheap; good
compatibility is reachable but not yet reached; the savings are real for
the shell process itself, while the session-level saving is still
unmeasured.** The evidence and its limits follow. All numbers come from
docs/BENCHMARKS.md and docs/COMPATIBILITY.md; the Sandbox numbers are
preliminary by design.

## 1. What was shown

**Windows keeps working without Explorer.** Window management (creation,
z-order, focus, minimize and maximize, Alt+Tab) lives in user32/win32k and
DWM, not in Explorer. With Explorer stopped and Liminal as the shell, in
Windows Sandbox, every Win32 application available in the image (Command
Prompt, Windows PowerShell, Task Manager, Control Panel, Registry Editor,
File Explorer folder windows, Microsoft Edge) was started through Liminal's
launcher path, appeared on its taskbar, was minimized and restored by real
clicks on its taskbar button, maximized inside the work area, closed, and
removed from the taskbar. The Windows key, Win+R, Alt+F1, Alt+Tab and
Ctrl+Shift+Esc worked. Fullscreen windows covered the taskbar.

**The shell duties work.** Shell window and taskman window registration,
minimized-window handling, work area, the logon ready event and the
startup-programs runner all succeeded. The watchdog restarted a killed shell
in about 1.7 s (1.5 s of it deliberate delay), a requested restart took
about 1 s, a deliberate exit stopped cleanly, and three crashes in a minute
handed the session to Explorer.

**The shell itself costs almost nothing.** As the shell in the Sandbox:
1.5 MiB private working set and 2.0 MiB private memory for the shell
process, 0.9 and 1.3 MiB for the watchdog, one thread each, one context
switch and no measurable CPU in 30 s of idle. The shell process painted
its desktop and taskbar 66 to 109 ms after it started, and 0.18 to 0.32 s
passed from starting the watchdog to a visible taskbar. Two early runs took
about 6 s: the Sandbox was still busy after Explorer had been stopped, and
startup had not yet been reordered to paint first. The executable is
0.5 MB and imports only system DLLs. For comparison, in the same fresh Sandbox session Explorer and
the three shell hosts held 88 to 90 MiB private working set and 82 to 149
threads, plus six WebView2 processes (73 to 80 MiB, about 140 threads)
started by the search host; explorer.exe alone woke up 91 to 1050 times in
30 s idle. On the development machine after a working day, the Explorer
family held about 300 MiB private working set and 450 threads.

## 2. What is not there yet

| Gap | Evidence | Path |
|---|---|---|
| Packaged (UWP/MSIX) apps, e.g. Settings, do not start without Explorer | failed in every valid Sandbox run without Explorer ("file system error", -2147219200 = 0x80040900); the same launch path opens Settings while Explorer runs | `ShellAppRuntime.exe` (shipped with Windows) made Settings open, but only when Liminal did not register its desktop as the shell window; with the shell window registered it exits with code 2 |
| Windows key without the shell window | without `SetShellWindow` the key did nothing even though Liminal was the taskman window; `ShellAppRuntime.exe` also takes the taskman role | a narrow keyboard hook for the Windows key, or registering the shell window after ShellAppRuntime has started; to be tested |
| Notification area (tray icons), notifications, volume keys, Explorer hotkeys | not implemented (out of Phase 1 scope) | tray server (`Shell_TrayWnd` protocol), Core Audio for volume keys |
| Real shell replacement at logon | not testable in Windows Sandbox (the image always logs on with Explorer) | dedicated Hyper-V VM |

The first two gaps conflict today: the configuration that makes packaged
apps work loses the Windows key, and the one that keeps the Windows key
loses packaged apps. Resolving that is the first technical task of Phase 2.

## 3. Savings: what can and cannot be claimed

- **Shell process versus Explorer family**: about 37 times less private
  memory in a fresh session (2.4 MiB for Liminal's two processes versus 88
  to 90 MiB for Explorer and its hosts, WebView2 not included), and
  essentially zero idle wakeups versus hundreds per 30 s. This is
  measured.
- **Session totals**: not demonstrated. Stopping Explorer inside a running
  session left the session total 0 to 15 MiB below the stock session.
  The reason: the search host, its WebView2 processes and the shell host
  stay resident once started. With Liminal as the shell, the total stayed
  within the run-to-run noise of "no shell at all" (+6 MiB in one run,
  -3 MiB in the other). The open question is how much of the 88 to 90 MiB
  family and the 73 to 95 MiB of WebView2 processes never starts when
  Explorer is never launched. Only a logon-time replacement in the VM can
  answer it, with fixed RAM and the protocol in docs/BENCHMARKS.md.
- **CPU**: idle wakeups drop to the clock tick (once a minute); whether that
  is visible in battery life or latency was not measured.

## 4. Risks

- Undocumented interfaces (`SetShellWindow`, `SetTaskmanWindow`, shell-hook
  fullscreen codes, ready events, `ShellAppRuntime.exe` behaviour) may change
  with any Windows update. Each is resolved at run time and fails soft.
- Packaged-app support depends on `ShellAppRuntime.exe`, whose interplay
  with a third-party shell is undocumented.
- An unsigned executable that hooks shell events is a target for antivirus
  heuristics (one development build was quarantined).
- Without a tray, applications that live in the notification area are
  unreachable; for many users this alone rules out daily use today.

## 5. Recommendation

Continue to Phase 2 in the Hyper-V VM:

1. measure A, N and C at logon (the number that decides whether the project
   is worth it);
2. integrate `ShellAppRuntime.exe` and resolve the Windows-key conflict;
3. implement the notification area, then volume keys.

If the logon measurement shows that the search host and WebView2 start
anyway, or that packaged apps cannot be supported reliably, the project is
still useful as a minimal shell for kiosks, virtual machines and dedicated
machines, but not as a general Explorer replacement.
