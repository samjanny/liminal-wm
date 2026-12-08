# Benchmarks

This file describes how resource usage is measured and lists every result
obtained so far, with the conditions it was obtained under. Results are never
estimated or extrapolated: a figure that has not been measured is marked
"not measured".

## Metrics

All process figures come from one `NtQuerySystemInformation(SystemProcessInformation)`
snapshot per sample (`scripts/lib/Native.cs`), which is locale independent
(performance counter names are localized on non-English Windows).

| Metric | Meaning |
|---|---|
| Private working set | private pages resident in RAM: the best single "how much RAM does this process cost" figure |
| Working set | resident pages including shared ones (DLL code); summing it over processes double counts |
| Private bytes | committed private memory (charged against the commit limit), resident or not |
| Threads, handles | kernel object counts |
| GDI / USER objects | `GetGuiResources` (where the process can be opened) |
| CPU time, cycles | over an idle window, per process |
| Context switches | per-thread deltas over an idle window: how often the process wakes up |
| System | commit total, available physical memory (`GetPerformanceInfo`) |
| Startup | time from process start to the "startup complete" log line |

## Scenarios

| Id | Session state |
|---|---|
| A | stock: Explorer is the shell |
| B | Explorer plus `liminal --preview` |
| C | Liminal is the shell (`liminal --shell`, watchdog included), Explorer not running |
| N | no shell at all (Explorer stopped, nothing started): the floor |

The cost of the executable itself is Liminal's own processes in B or C. The
saving from replacing Explorer is the difference of **session totals** and of
**system memory** between A and C in the same machine image, because the
Explorer family (explorer.exe, StartMenuExperienceHost, ShellExperienceHost,
SearchHost, TextInputHost, Widgets, ...) is not a fixed set: some of these
processes are started on demand and some stay with any shell. N separates the
two: A - N is what the stock shell costs, C - N is what Liminal costs.

## Reproducing

```powershell
# one scenario, current session (read-only, safe on any machine)
.\scripts\measure.ps1 -Label A -Samples 5 -IdleSeconds 60 -SettleSeconds 300

# A, B, N and C in fresh Windows Sandboxes (preliminary numbers)
.\scripts\sandbox\Invoke-SandboxRun.ps1 -Scenario all -Build
```

Protocol for definitive numbers (dedicated Hyper-V VM, not yet available):
fixed RAM (no dynamic memory), one checkpointed Windows 11 image used for
every scenario, automatic logon, no network, 5 minutes settle time after
logon, 5 samples of 60 s idle each, the VM rebooted between scenarios, three
boots per scenario. A and C differ only in the Winlogon `Shell` value
(docs/RECOVERY.md).

## Results so far

### 1. Rendering technology (experiment, host)

`experiments/render-probe` draws a taskbar-like window with GDI or with
Direct2D + DirectWrite; five runs each, 2026-12-08, host described below.
Raw data: `benchmarks/render-probe-raw.json`.

| Mode | Private bytes (MiB) | Private WS (MiB) | Threads | Handles | Loaded modules | First paint (ms) | Repaint (ms) |
|---|---|---|---|---|---|---|---|
| no drawing (baseline) | 1.27-1.30 | 0.86-0.89 | 4 | 96-102 | 22-23 | 19-187 | 0.01 |
| GDI | 1.41-1.54 (mean 1.49) | 0.95-0.98 | 4 | 99 | 23 | 27-35 (mean 29) | 0.87-1.35 |
| Direct2D + DirectWrite | 27.4-31.7 (mean 28.3) | 16.1-20.3 (mean 17.0) | 18 | 744 | 48 | 95-184 (mean 120) | 16.5 (waits for vsync) |

Decision: GDI. Direct2D would cost about 27 MiB of private memory and 14
threads for no visible benefit in a flat, static UI.

### 2. Liminal in preview mode (host, preliminary)

Host: Windows 11 Pro build 26300, it-IT, 16 logical CPUs, 31 GB RAM,
1920x1080 at 96 DPI, the machine in normal use. Release build of
2026-12-08 13:45 (dynamic CRT, 390 KB). One run of `scripts/test-preview.ps1`,
figures taken after the functional tests.

| Metric | Value |
|---|---|
| Private bytes | 1.88 MiB |
| Private working set | 1.36 MiB |
| Working set | 13.62 MiB |
| Threads | 4 (1 UI thread, 3 created by Windows, blocked) |
| Handles | 134 |
| GDI / USER objects | 25 / 16 |
| Startup to "startup complete" | 73-128 ms (log timestamps, 4 starts) |
| Wakeups, idle, launcher not yet used | 0 context switches in 10 s |
| Wakeups after the launcher fix | about 4 per second for a few seconds (a Windows foreground-flash timer, ends by itself, and the user's own window events), then only the clock |

The private working set measured by Liminal itself (`--dump`) was 1.23-1.40
MiB across four runs.

### 3. Explorer shell family on the same host (reference only)

Two single samples while the machine was in use (13:51 and 14:09), session
of a user with a browser, terminals and File Explorer windows open. These are
**not** savings: they show the order of magnitude of what the stock shell
keeps resident, which depends on uptime and use.

| Group | Processes | Private WS (MiB) | Working set (MiB) | Private bytes (MiB) | Threads | Handles |
|---|---|---|---|---|---|---|
| Explorer family | 11 | 296-323 | 1221-1249 | 865-894 | 452-488 | 23633-24571 |
| explorer.exe alone | 1 | 132-166 | 373-409 | 366-395 | 196-231 | 10418-11369 |
| Liminal (preview) | 1 | 1.4 | 13.6 | 1.9 | 4 | 134 |

explorer.exe alone also held 691-783 GDI and 565-718 USER objects.

### 4. Executable

| Build | Size |
|---|---|
| release (opt-level "s", LTO, 1 codegen unit, panic = abort, stripped, VERSIONINFO, static CRT) | 504,320 bytes |

Imports only system DLLs (kernel32, user32, gdi32, shell32, ole32, combase,
oleaut32, advapi32, dwmapi, psapi, ntdll, bcryptprimitives). No networking
library is linked, and Liminal never opens a network connection; only
programs the user launches may.

### 5. Not measured yet

| Item | Where |
|---|---|
| Scenarios A, B, N, C as session totals | Windows Sandbox (preliminary), then the Hyper-V VM |
| Watchdog process cost | Sandbox / VM (shell mode is refused on a host where Explorer runs) |
| Liminal in shell mode (with the task list of a real session) | Sandbox / VM |
| Memory growth over a long session, handle/GDI leaks over many window events | VM |
| Startup time in shell mode at logon, time to a usable desktop | VM |

## Targets from the brief

| Target | Status |
|---|---|
| Private memory < 30 MiB (ideal < 15) | preview: 1.9 MiB private bytes, 1.4 MiB private WS; shell mode not measured |
| Idle CPU about 0 % | 0 wakeups in 10 s when idle; the clock wakes it once a minute |
| Executable < 5 MiB | 0.5 MiB |
| Startup < 1 s | about 0.1 s to a painted desktop and taskbar (preview) |
| Preferably one process | preview: 1; shell: 2 (watchdog + shell) plus short-lived helpers when launching apps or refreshing the app list |
| Zero network | no networking library imported |
