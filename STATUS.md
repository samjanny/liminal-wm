# STATUS - Liminal Window Manager, Phase 1 POC

_Last update: 2026-12-08 17:30 (Europe/Rome)_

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
- Windows Sandbox: NOT yet enabled (`WindowsSandbox.exe` absent, checked 13:20).

## Progress
| Area | State |
|---|---|
| Repo skeleton, manifest, VERSIONINFO, build policy, static CRT (no VCRUNTIME140.dll) | DONE |
| Rendering experiment GDI vs D2D (`experiments/render-probe`) | DONE: GDI chosen (1.5 vs 27.5 MiB private, `benchmarks/render-probe-raw.json`) |
| Research (`docs/research/*.md`, summary in `docs/RESEARCH.md`) | DONE |
| All modules (desktop, taskbar, launcher, shell duties, watchdog, helpers) | DONE: compile without warnings, clippy `-D warnings` clean, 49 unit tests pass |
| Preview test on host (`scripts/test-preview.ps1`) | last run: 16 passed, 2 failed, 2 not run. Both failures fixed afterwards (launcher caret timer; test now measures idle after the foreground-flash timer ends); re-run pending |
| Idle behaviour | DONE: 0 context switches in 10 s idle before the launcher is used; launcher caret timer fixed |
| Measurement script (`scripts/measure.ps1`) | DONE (session-level, locale-independent) |
| Shell test script (`scripts/test-shell.ps1`) | WRITTEN, not yet run (needs Sandbox) |
| Sandbox runner (`scripts/sandbox/`: template, host orchestrator, guest runner) | WRITTEN; parses and compiles under PowerShell 5.1; not yet run (Sandbox not enabled) |
| Benchmarks A, B, N, C (Sandbox, preliminary; host runs deferred to the Sandbox by user choice) | TODO: scripts ready, Sandbox not enabled |
| Docs (RESEARCH, ARCHITECTURE, COMPATIBILITY, BENCHMARKS, RECOVERY, KNOWN_LIMITATIONS, ROADMAP, README) | DONE for what is measured; COMPATIBILITY section 2 and BENCHMARKS A/B/C/N wait for the Sandbox runs |
| Independent code review | TODO |
| Final feasibility report | TODO |

## Measured so far (host, preview mode, preliminary)
- `liminal.exe` release: 504,320 bytes with the static CRT (390 KB before); imports only system DLLs.
- Preview: private bytes ~1.9 MiB, private working set ~1.3-1.5 MiB, working set
  ~12-14 MiB, 4 threads, ~140 handles; startup to "startup complete" < 0.13 s
  (log timestamps).
- Host Explorer family (11 processes) for reference: ~296 MiB private working
  set, 452 threads (single sample while the user was working).

## Open questions / to verify in the Sandbox
- UWP activation (Settings, Calculator) without Explorer; ShellAppRuntime.exe.
- File Explorer as a file manager with and without `SetShellWindow`.
- Win key via `SetTaskmanWindow`; Win+R; Alt+Tab; Ctrl+Shift+Esc; volume keys.
- Watchdog recovery and fallback timings.
