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

### 4. Windows Sandbox: scenarios A, B, N, C (preliminary)

Environment as in docs/COMPATIBILITY.md section 2: Windows 11 Enterprise
build 26100 in Windows Sandbox, 4 GB RAM, 16 logical CPUs, no network. Each
scenario starts from a fresh sandbox, but Explorer has always run first: the
Sandbox logs on with Explorer, so N and C are measured after stopping it
inside a running session. Three samples per scenario, 30 s idle each,
`scripts/measure.ps1`. Raw data in `benchmarks/sandbox-2026-12-08/`.

When each scenario was measured:

- **A**: about a minute after logon, nothing else started (run `170821-baseline`).
- **B**: a fresh `liminal --preview`, 10 s after start, measured after the
  preview tests had run in the same sandbox (run `175925-preview`).
- **N**: right after stopping Explorer, before starting Liminal.
- **C**: Liminal as the shell, measured after the compatibility tests
  launched and closed seven applications, with leftover processes stopped.

N and C come from two runs: `174600-shell` and `182327-shell`.

**Liminal's own processes** (C, run `182327-shell`; run `174600-shell` within
0.01 MiB):

| Process | Private WS (MiB) | Private bytes (MiB) | Working set (MiB) | Threads | Handles | GDI / USER | Context switches in 30 s idle | CPU in 30 s idle |
|---|---|---|---|---|---|---|---|---|
| shell | 1.46 | 1.98 | 15.0 | 1 | 183 | 25 / 19 | 0-1 | 0 ms |
| watchdog | 0.92 | 1.29 | 8.0 | 1 | 111 | 0 / 3 | 0 | 0 ms |
| preview (B) | 1.03-1.05 | 1.56-1.59 | 9.4 | 1-2 | 114 | 17 / 10 | 1-29 (29 in the first sample, after start) | 0-16 ms |

The shell's working set includes shared system DLL pages; the private
figures are what it costs.

**The Explorer shell family in A.** explorer.exe, StartMenuExperienceHost,
SearchHost and ShellHost used 88-90 MiB private working set and 82-149
threads. SearchHost had also started six msedgewebview2.exe processes, using
73-80 MiB private working set and 133-141 threads. Over 30 s idle,
explorer.exe made 91-1050 context switches and used 0-203 ms CPU.

**Session totals** (processes of the interactive session):

| Scenario | Run | Processes | Private WS (MiB) | Private bytes (MiB) | System commit (MiB) | Available RAM (MiB) |
|---|---|---|---|---|---|---|
| A stock | 170821 | 25 | 285.9-295.7 | 394.8-408.8 | 1286-1331 | 2457-2482 |
| B Explorer + preview | 175925 | 27 | 374.7-377.3 | 531.3-535.4 | 1437-1452 | 2349-2361 |
| N no shell | 174600 | 26 | 281.1-282.2 | 398.4-401.4 | 1313-1347 | 2481-2507 |
| C Liminal | 174600 | 28 | 287.0-287.4 | 409.4-410.8 | 1350-1359 | 2452-2461 |
| N no shell | 182327 | 26 | 292.1-293.2 | 409.1-411.7 | 1317-1322 | 2496-2511 |
| C Liminal | 182327 | 28 | 289.1-290.0 | 410.5-412.3 | 1357-1372 | 2436-2447 |

How to read these totals:

- **A, N and C are almost equal** because the Sandbox cannot show the
  saving. Stopping Explorer does not stop what it started: in N and C,
  SearchHost (40 MiB), ShellHost (18 MiB) and the six WebView2 processes
  (91-95 MiB) are still resident. The test runner's own powershell.exe
  (64-72 MiB) is counted in every scenario. Only a logon with Liminal as
  the shell, in the VM, shows what never starts.
- **C minus N is within the noise.** It was +6 MiB in one run and -3 MiB in
  the other. Liminal's own 2.4 MiB is smaller than the run-to-run variation
  of the other processes.
- **B is not comparable with A.** The preview tests had made the Explorer
  family grow first (explorer.exe 52 MiB, StartMenuExperienceHost 49 MiB),
  so B mostly measures that growth.
- **System commit and available RAM** are 35-50 MiB worse in C than in N.
  This is not attributable to Liminal: C is measured after seven
  applications ran, N before any.
- **Idle activity in C belongs to the test runner.** In the 30 s idle
  windows, powershell.exe made 369-376 context switches and used
  234-422 ms CPU, with csrss.exe serving it (538-558 switches). Liminal's
  two processes made 0-1 context switches. In N the whole session made
  42-450 context switches, in A 531-4342.

Startup and recovery in shell mode, as measured by the tests:

| Metric | Value |
|---|---|
| Starting the watchdog to a visible taskbar | 0.18-0.32 s (five runs) |
| Shell process start to "startup complete" (log) | 66-109 ms (18 starts, including restarts) |
| Killed shell to restarted and ready | 1.63-1.76 s (1.5 s deliberate delay) |
| `--restart` to ready | 1.05-1.08 s |

### 5. Executable

| Build | Size |
|---|---|
| release (opt-level "s", LTO, 1 codegen unit, panic = abort, stripped, VERSIONINFO, static CRT) | 506,368 bytes (commit f8dbfd3) |

Imports only system DLLs (kernel32, user32, gdi32, shell32, ole32, combase,
oleaut32, advapi32, dwmapi, psapi, ntdll, bcryptprimitives). No networking
library is linked, and Liminal never opens a network connection; only
programs the user launches may.

### 6. Not measured yet

| Item | Where |
|---|---|
| Session totals with Liminal as the shell **from logon** (A versus C without Explorer ever started) | Hyper-V VM |
| Startup at logon, time to a usable desktop, welcome-screen wait | Hyper-V VM |
| Memory growth over a long session, handle/GDI leaks over many window events | Hyper-V VM |
| Liminal with a real user's task list (dozens of windows) | Hyper-V VM |

## Targets from the brief

| Target | Status |
|---|---|
| Private memory < 30 MiB (ideal < 15) | shell 2.0 MiB private bytes (1.5 MiB private WS) plus watchdog 1.3 MiB (0.9); preview 1.6-1.9 MiB |
| Idle CPU about 0 % | 0 ms CPU and 0-1 context switches in 30 s idle (shell and watchdog); the clock wakes it once a minute |
| Executable < 5 MiB | 0.5 MiB |
| Startup < 1 s | 66-109 ms to a painted desktop and taskbar (log), 0.18-0.32 s including the watchdog start (shell mode, Sandbox) |
| Preferably one process | preview: 1; shell: 2 (watchdog + shell) plus short-lived helpers when launching apps or refreshing the app list |
| Zero network | no networking library imported |
