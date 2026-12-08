# STATUS - Liminal Window Manager, Phase 1 POC

_Last update: 2026-12-08 18:50 (Europe/Rome). Phase 1 complete; next step is the Hyper-V VM (Phase 2, docs/ROADMAP.md)._

Resume protocol: read this file first, then `git log --oneline`. Do not redo
items marked DONE. Never modify Explorer/Winlogon on the host (see "Rules").

## Rules agreed with the user
- Shell mode (`--shell`) is tested only in **Windows Sandbox** (the user enables
  the feature `Containers-DisposableClientVM` and reboots). The `.wsb` template
  and automated PowerShell scripts live in `scripts/sandbox/`; networking
  disabled, binaries mapped **read-only**, a separate writable folder only for
  results.
- Sandbox performance numbers are **preliminary**. Definitive benchmarks and
  real shell replacement at logon will run later in a dedicated Hyper-V
  Windows 11 VM with fixed RAM and identical configurations.
- Host: only `--preview`. No changes to Explorer, Winlogon or Shell registry values.
  Interactive host tests move focus and open windows: keep them short and rare
  (the user works on the host); prefer the Sandbox.
- Build resources: no incremental, minimal debug info, single shared `target/`
  (`.cargo/config.toml`); check free space with `scripts/check-disk.ps1`; below
  50 GB clean only `target/debug` (never sources, results or benchmark data).
- Git: public repo `samjanny/liminal-wm`; commits authored by samjanny (GitHub
  noreply address); no co-author trailers; code, comments and docs in English;
  no "AI-ish" typography (em/en dashes, curly quotes, arrows, ellipsis
  character, bullets, emoji) in committed files. Plain accented letters are fine.

## Environment facts
- Host: Windows 11 Pro 26300, it-IT, 16 logical CPUs, 31 GB RAM, not elevated.
- Rust 1.95 MSVC, VS Build Tools, Windows SDK 10.0.26100 (rc.exe), `windows` crate 0.101.
- Antivirus: Kaspersky. It quarantined two unversioned builds (one used
  `SendInput`); since the VERSIONINFO resource (build.rs) builds survive.
  Wait a few seconds after a build before starting the exe (scan in progress
  gives "access denied").
- Windows Sandbox: enabled by the user and rebooted (16:40). Guest image:
  Windows 11 Enterprise 26100 it-IT, 4 GB, no Notepad, Calculator, Paint or
  Terminal. One sandbox at a time; a run takes 4-9 minutes.
- Sandbox results: raw folders in `sandbox-out/results/` (ignored); the runs
  cited by the docs are archived in `benchmarks/sandbox-2026-12-08/`
  (`results.json` flattened, logs renamed `liminal-log.txt`).

## Progress
| Area | State |
|---|---|
| Repo skeleton, manifest, VERSIONINFO, build policy, static CRT (no VCRUNTIME140.dll) | DONE |
| Rendering experiment GDI vs D2D (`experiments/render-probe`) | DONE: GDI chosen (1.5 vs 27.5 MiB private, `benchmarks/render-probe-raw.json`) |
| Research (`docs/research/*.md`, summary in `docs/RESEARCH.md`) | DONE |
| All modules (desktop, taskbar, launcher, shell duties, watchdog, helpers) | DONE: compile without warnings, clippy `-D warnings` clean, 50 unit tests pass |
| Preview test (`scripts/test-preview.ps1`) | host: 16 passed, 2 failed (fixed), 2 not run; Sandbox: 21/21 passed |
| Idle behaviour | DONE: 0 context switches in 10 s idle before the launcher is used; launcher caret timer fixed |
| Measurement script (`scripts/measure.ps1`) | DONE (session-level, locale-independent) |
| Shell test (`scripts/test-shell.ps1`) in the Sandbox | DONE: both variants (docs/COMPATIBILITY.md section 2). Fails only: Settings (UWP) without Explorer; Win key when `set_shell_window = false` |
| Sandbox runner (`scripts/sandbox/`: template, host orchestrator, guest runner, `demo` scenario) | DONE |
| Benchmarks A, B, N, C (Sandbox, preliminary) | DONE (docs/BENCHMARKS.md section 4); session savings need the VM |
| Docs (RESEARCH, ARCHITECTURE, COMPATIBILITY, BENCHMARKS, RECOVERY, KNOWN_LIMITATIONS, ROADMAP, README) | DONE |
| Independent code review | DONE: 6 findings and 6 nits fixed (see below); 50 unit tests |
| Final feasibility report | DONE: docs/FEASIBILITY.md |

## Measured so far (preliminary)
- Sandbox, shell mode: shell 1.46 MiB private WS / 1.98 MiB private bytes,
  watchdog 0.92 / 1.29 MiB, 1 thread each, 0-1 context switches and 0 ms CPU
  in 30 s idle; startup 66-109 ms (log); kill to ready 1.6-1.8 s; `--restart`
  1.05-1.08 s. Explorer family in a fresh Sandbox session: 88-90 MiB private
  WS plus 73-80 MiB of WebView2 processes.
- `liminal.exe` release: 506,368 bytes (f8dbfd3) with the static CRT; imports only system DLLs.
- Preview: private bytes ~1.9 MiB, private working set ~1.3-1.5 MiB, working set
  ~12-14 MiB, 4 threads, ~140 handles; startup to "startup complete" < 0.13 s
  (log timestamps).
- Host Explorer family (11 processes) for reference: ~296 MiB private working
  set, 452 threads (single sample while the user was working).

## Open questions (answers so far in docs/RESEARCH.md section 12)
- Packaged apps need `ShellAppRuntime.exe`, which exits with 2 when Liminal
  holds the shell window; without the shell window the Win key does nothing.
  Resolve in Phase 2 (options in docs/ROADMAP.md).
- Per-user Shell value, welcome-screen wait, elevation (UIPI), lock, DPI,
  multi-monitor, startup programs at logon: Hyper-V VM.

## Independent review (2026-12-08)
Read-only reviewer; every finding verified against the code, then fixed:
1. Taskbar wndproc took the state borrow on every message: now only for
   registered message ids (>= 0xC000).
2. `shutdown()` ran the appbar removal and the work-area broadcast inside the
   borrow: now outside. `become_shell` (SetShellWindow) also moved outside.
3. Reload sent WM_SETFONT to the launcher edit inside the borrow: now
   `launcher::sync_edit_font()` after the borrow.
4. `--no-startup-apps` was not forwarded to the supervised child: forwarded.
5. Shell-mode refusal exited with 5 (winlogon would relaunch in a loop): every
   unsupervised shell-mode exit is now 1 (`run_exit_code`, unit-tested).
6. A restarted child saved the crashed child's settings as "original": no
   more save/restore; `shell::reset_session_settings()` (no ARW_HIDE, full
   primary work area) on clean exit, and from the watchdog on exit code 1 and
   before the fallback.
Nits fixed: list-apps helper retried at most every 2 minutes; reload re-reads
the app cache and re-registers hotkeys; own-window activation no longer clears
the fullscreen state; watchdog stops instead of spinning on WAIT_FAILED;
mutex creation failure is EXIT_INIT_FAILED, not "already running"; app dedup
folds non-ASCII case. Not changed: the taskbar context menu activates the
desktop (as Explorer's taskbar menu activates the taskbar); effects queued
during a modal loop (message box, menu) run when the loop ends.
