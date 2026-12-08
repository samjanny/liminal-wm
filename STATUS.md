# STATUS  -  Liminal Window Manager, Phase 1 POC

_Last update: 2026-12-08 12:30 (Europe/Rome)_

Resume protocol: read this file first, then `git log --oneline`. Do not redo
items marked DONE. Never modify Explorer/Winlogon on the host (see "Rules").

## Rules agreed with the user
- Shell mode (`--shell`) is tested only in **Windows Sandbox** (user enables the
  feature `Containers-DisposableClientVM` + reboot). `.wsb` config + automated
  PowerShell scripts live in the repo (`scripts/sandbox/`); networking disabled,
  binaries mapped **read-only**, a separate writable folder only for results.
- Sandbox perf numbers = **preliminary**. Definitive benchmarks will run later in
  a dedicated Hyper-V Windows 11 VM with fixed RAM (not available to us now).
- Host: only `--preview`. No changes to Explorer, Winlogon, Shell registry values.
- Build resources: no incremental, minimal debug info, single shared `target/`
  (`.cargo/config.toml`); check free space with `scripts/check-disk.ps1`; below
  50 GB clean only `target/debug` (never sources, results or benchmark data).
- Local commits only, never push.

## Environment facts
- Host: Windows 11 Pro 26300, it-IT, 16 logical CPUs, 31 GB RAM, not elevated.
- Rust 1.95 MSVC, VS 2022/18 Build Tools, `windows` crate 0.101.
- Windows Sandbox: NOT yet enabled (checked 12:25). Hyper-V present, needs admin.
- Explorer on host: ~363 MB private bytes (single sample, 12:00).

## Progress
| Area | State |
|---|---|
| Repo skeleton, manifest, build policy | DONE |
| Rendering experiment GDI vs D2D (`experiments/render-probe`) | DONE  -  GDI chosen (1.5 vs 27.5 MiB private, see benchmarks/render-probe-raw.json) |
| Research: alternative shells (`docs/research/alternative-shells.md`) | written by sub-agent, needs review |
| Research: Windows shell APIs (`docs/research/windows-shell-apis.md`) | sub-agent running / may have failed (weekly rate limit until Dec 11) |
| Core modules: toml_lite, config, clock, search, launch, apps, tasks, win, log, app | WRITTEN, not yet compiled |
| desktop, wallpaper, taskbar, launcher, ui, shell, watchdog, sysinfo, main | TODO |
| Compile + unit tests + clippy | TODO |
| Preview-mode testing on host | TODO |
| Sandbox scripts (.wsb, automation) | TODO |
| Benchmarks A/B (host), C (sandbox, preliminary) | TODO |
| Docs (RESEARCH, ARCHITECTURE, COMPATIBILITY, BENCHMARKS, RECOVERY, KNOWN_LIMITATIONS, ROADMAP, README) | TODO |
| Independent code review | TODO |
| Final feasibility report | TODO |

## Open questions / to verify empirically
- Does `SetWindowPos(HWND_BOTTOM)` put our preview desktop below Progman (invisible)?
- Does the Win key send `WM_SYSCOMMAND SC_TASKLIST` / `HSHELL_TASKMAN` to a window set with `SetTaskmanWindow` (shell mode)?
- Does AppsFolder enumeration / `shell:AppsFolder` launching work without Explorer?
- Alt+Tab, Ctrl+Shift+Esc, Win+L, volume keys without Explorer (sandbox).
