# Liminal Window Manager

A minimal, native replacement for the Windows 11 graphical shell (the part of
`explorer.exe` that draws the desktop, the taskbar and the Start menu).
Written in Rust against Win32 and GDI; one executable of about 0.5 MB, about
2 MiB of private memory, no polling, no network, no telemetry.

Windows itself is unchanged: the kernel, drivers, services, the window
manager in user32/win32k and the DWM compositor keep doing their work.
Liminal only provides what the user sees around the application windows.

**Status: Phase 1 proof of concept, complete.** Preview mode works next to
Explorer and has been tested on a real desktop. Shell mode (Explorer not
running) has been tested in Windows Sandbox: Win32 applications, the
taskbar, the launcher, keyboard shortcuts and crash recovery work; packaged
(Store) apps such as Settings do not start yet, and there is no tray. It has
not yet replaced Explorer at logon. See [docs/FEASIBILITY.md](docs/FEASIBILITY.md),
[STATUS.md](STATUS.md) and [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md).
Do not use it as the shell of an account you depend on.

## What it has

- **Desktop**: solid colour, the system wallpaper or an image; right-click
  menu (launcher, run, terminal, files, Task Manager, settings, configuration,
  lock, sign out, restart, shut down).
- **Taskbar**: launcher button, one button per application window with its
  icon and title, active-window marker, attention (flashing) state, clock,
  optional memory indicator. Click to activate, minimize or restore; right
  click for minimize, maximize, restore and close. Updated by window events
  only.
- **Launcher**: keyboard-driven search over Start Menu shortcuts and every
  installed application including Store (UWP/MSIX) apps; typing a path, URL
  or command runs it; Shift+Enter runs as administrator. Opened with the
  launcher button, Alt+F1 (configurable), and in shell mode the Win key and
  Win+R.
- **Shell mode**: work area, minimized-window handling, Win key, logon ready
  signal, startup programs, session end, and a watchdog that restarts the
  shell after a crash and falls back to Explorer if it keeps crashing.

What it does not have: notification area (tray icons), notifications,
volume and media keys, grouping, pinning, jump lists, thumbnails, virtual
desktop UI, file manager. See [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Building

Requirements: Windows 10/11 x64, Rust 1.82 or later with the MSVC toolchain
(Visual Studio Build Tools with the C++ workload). The Windows SDK resource
compiler (`rc.exe`) is used to embed version information; without it the
build still succeeds with a warning.

```powershell
cargo build --release
.\target\release\liminal.exe --version
cargo test
cargo clippy --all-targets -- -D warnings
```

The only dependency is the `windows` crate. The C runtime is linked
statically, so the executable needs nothing beyond Windows itself.

## Running

Preview mode, next to Explorer (no permanent change: quitting restores
everything):

```powershell
.\target\release\liminal.exe
.\target\release\liminal.exe --log $env:TEMP\liminal.log
```

Liminal's desktop covers Explorer's, its taskbar reserves the bottom of the
screen as an application bar, and Explorer's own taskbar stays where it is.

Control a running instance:

```text
liminal --toggle-launcher   show or hide the launcher
liminal --reload            re-read the configuration
liminal --restart           restart Liminal
liminal --dump              write state and wakeup counters to the log
liminal --quit              exit
```

Shell mode is for Windows Sandbox or a disposable virtual machine only.
[docs/RECOVERY.md](docs/RECOVERY.md) explains how to enter it, how to get
out of it, and what happens on a crash.

## Configuration

Every setting is optional. Liminal reads, in order: `--config FILE`,
`liminal.toml` next to the executable, `%APPDATA%\Liminal\config.toml`.
[config/liminal.toml](config/liminal.toml) is the documented sample:
colours, taskbar position and size, font, clock format, launcher hotkey,
wallpaper, shell options. Errors are reported with line numbers and the
default is used for the faulty key.

## Measured so far

Liminal as the shell in Windows Sandbox (Windows 11 build 26100, 4 GB),
compared with the Explorer shell family in a fresh session of the same
image; preliminary:

| | Liminal (shell + watchdog) | Explorer family (explorer.exe, StartMenuExperienceHost, SearchHost, ShellHost) |
|---|---|---|
| Private working set | 1.5 + 0.9 MiB | 88-90 MiB, plus 73-80 MiB in six WebView2 processes started by SearchHost |
| Private memory (private bytes) | 2.0 + 1.3 MiB | |
| Threads | 1 + 1 | 82-149, plus 133-141 in WebView2 |
| Idle activity in 30 s | 0-1 context switches, 0 ms CPU | explorer.exe alone: 91-1050 context switches, up to 203 ms CPU |
| Startup | 66-109 ms to a painted desktop and taskbar | |

On the development machine after a working day, explorer.exe alone held
132-166 MiB private working set.

These are not yet session savings: stopping Explorer inside a running
session leaves the search host and its WebView2 processes resident, so the
session totals with Explorer, with Liminal and with no shell were within
15 MiB of each other in the Sandbox. What is saved when Explorer never starts
needs a logon-time test in a VM. Method and every number in
[docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Documentation

| File | Content |
|---|---|
| [STATUS.md](STATUS.md) | current state, what is done and what is pending |
| [docs/RESEARCH.md](docs/RESEARCH.md) | how the Windows shell works and what replacing it involves, with sources |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | processes, event loop, windows, shell duties, watchdog |
| [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) | test results per application and feature |
| [docs/BENCHMARKS.md](docs/BENCHMARKS.md) | measurement method and results |
| [docs/RECOVERY.md](docs/RECOVERY.md) | safe use of shell mode and how to recover |
| [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) | what is missing or unverified |
| [docs/ROADMAP.md](docs/ROADMAP.md) | next phases |
| [docs/FEASIBILITY.md](docs/FEASIBILITY.md) | Phase 1 conclusion: what was shown, what is missing, recommendation |

## Tests

- `cargo test`: unit tests for the pure parts (task filter, taskbar layout,
  search ranking, configuration, TOML parser, clock format, watchdog policy,
  command line).
- `scripts/test-preview.ps1`: end-to-end test of preview mode on a desktop
  with Explorer (opens and closes a Notepad window, checks the work area,
  z-order, task list, launcher, idle wakeups, clean exit).
- `scripts/test-shell.ps1`: end-to-end test of shell mode; refuses to run
  outside Windows Sandbox unless told it is in a disposable VM.
- `scripts/sandbox/Invoke-SandboxRun.ps1`: runs the scenarios in fresh
  Windows Sandboxes (no network, binaries mapped read-only) and collects the
  results.
- `scripts/measure.ps1`: read-only resource snapshot of the current session.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
