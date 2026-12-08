//! Liminal Window Manager: a minimal native shell for Windows 11.
//!
//! One executable, several roles selected by the command line:
//! * `--preview` (default): desktop + taskbar + launcher next to Explorer;
//! * `--shell`: the session's shell (watchdog parent + shell child);
//! * `--exec`, `--list-apps`: short-lived helpers that keep the shell
//!   namespace out of the resident process;
//! * `--quit`, `--toggle-launcher`, `--reload`, `--dump`: control a running instance.

#![windows_subsystem = "windows"]
#![deny(unsafe_op_in_unsafe_fn)]

mod app;
mod apps;
mod clock;
mod config;
mod desktop;
mod launch;
mod launcher;
mod log;
mod search;
mod shell;
mod sysinfo;
mod taskbar;
mod tasks;
mod toml_lite;
mod ui;
mod wallpaper;
mod watchdog;
mod win;

use std::path::PathBuf;

pub const SAMPLE_CONFIG: &str = include_str!("../config/liminal.toml");

const HELP: &str = "\
Liminal Window Manager (POC)

usage:
  liminal [--preview] [--config FILE] [--log FILE]
      Run desktop, taskbar and launcher next to Explorer (no system changes).
  liminal --shell [--config FILE] [--log FILE] [--no-watchdog] [--force]
      Run as the session shell (only for a session without Explorer:
      a VM or Windows Sandbox; see docs/RECOVERY.md).
  liminal --quit | --restart | --toggle-launcher | --reload | --dump
      Control the running instance.
  liminal --version | --help

internal helpers:
  liminal --exec FILE [--params P] [--verb V]
  liminal --list-apps OUTFILE
";

#[derive(Debug, PartialEq)]
enum Command {
    Run { opts: app::Options, watchdog: bool, force: bool },
    Exec(launch::ExecRequest),
    ListApps(PathBuf),
    Control(usize),
    Help,
    Version,
}

fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut mode = None;
    let mut config_path = None;
    let mut log_path = None;
    let mut watchdog = true;
    let mut force = false;
    let mut startup_apps = true;
    let mut supervised = false;
    let mut it = args.iter();
    let value = |it: &mut std::slice::Iter<String>, flag: &str| it.next().cloned().ok_or(format!("{flag} needs a value"));
    while let Some(a) = it.next() {
        match a.as_str() {
            "--preview" => mode = Some(app::Mode::Preview),
            "--shell" => mode = Some(app::Mode::Shell),
            "--config" => config_path = Some(PathBuf::from(value(&mut it, a)?)),
            "--log" => log_path = Some(PathBuf::from(value(&mut it, a)?)),
            "--no-watchdog" => watchdog = false,
            "--no-startup-apps" => startup_apps = false,
            "--supervised" => supervised = true,
            "--force" => force = true,
            "--quit" => return Ok(Command::Control(app::CMD_QUIT)),
            "--toggle-launcher" => return Ok(Command::Control(app::CMD_TOGGLE_LAUNCHER)),
            "--reload" => return Ok(Command::Control(app::CMD_RELOAD)),
            "--dump" => return Ok(Command::Control(app::CMD_DUMP)),
            "--restart" => return Ok(Command::Control(app::CMD_RESTART)),
            "--help" | "-h" | "/?" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--list-apps" => return Ok(Command::ListApps(PathBuf::from(value(&mut it, a)?))),
            "--exec" => {
                let file = value(&mut it, a)?;
                let mut req = launch::ExecRequest { file, params: String::new(), verb: None };
                while let Some(b) = it.next() {
                    match b.as_str() {
                        "--params" => req.params = value(&mut it, b)?,
                        "--verb" => req.verb = Some(value(&mut it, b)?),
                        o => return Err(format!("unexpected argument {o:?} after --exec")),
                    }
                }
                return Ok(Command::Exec(req));
            }
            o => return Err(format!("unknown argument {o:?} (see --help)")),
        }
    }
    let mode = mode.unwrap_or(app::Mode::Preview);
    Ok(Command::Run {
        opts: app::Options { mode, config_path, log_path, run_startup_apps: startup_apps, supervised },
        watchdog: watchdog && mode == app::Mode::Shell,
        force,
    })
}

fn print_console(text: &str) {
    use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    // SAFETY: attaching to the parent's console (if any) so a GUI-subsystem
    // binary can answer --help in a terminal.
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
    use std::io::Write;
    let _ = std::io::stdout().write_all(text.as_bytes());
    let _ = std::io::stdout().flush();
}

fn send_control(code: usize) -> i32 {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    // SAFETY: finding and posting to another instance's window.
    unsafe {
        // Pass on our right to set the foreground window (we were usually
        // just started by the user), so the launcher can take keyboard focus.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let msg = RegisterWindowMessageW(windows::core::w!("Liminal.Command"));
        match FindWindowW(taskbar::CLASS, windows::core::PCWSTR::null()) {
            Ok(h) if !h.is_invalid() => {
                if PostMessageW(Some(h), msg, WPARAM(code), LPARAM(0)).is_ok() {
                    0
                } else {
                    1
                }
            }
            _ => {
                print_console("Liminal is not running.\n");
                1
            }
        }
    }
}

/// Exit code of a `Run` command. winlogon (AutoRestartShell) relaunches the
/// shell it started whenever it exits with anything but 1, so a process
/// winlogon could have started (shell mode, not under our watchdog) reports
/// every deliberate outcome as 1. Only the supervised child keeps the
/// detailed codes, which the watchdog interprets.
fn run_exit_code(mode: app::Mode, supervised: bool, code: i32) -> i32 {
    if mode == app::Mode::Shell && !supervised {
        watchdog::EXIT_WATCHDOG
    } else {
        code
    }
}

fn relaunch(args: &[String]) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = win::quote_arg(&exe.to_string_lossy());
    for a in args {
        cmd.push(' ');
        cmd.push_str(&win::quote_arg(a));
    }
    let r = launch::spawn(&cmd, windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(0), false);
    crate::log!("relaunch {cmd} -> {:?}", r.is_ok());
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("panic: {info}");
        crate::log!("{msg}");
        log::crash_record(&msg);
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match parse_args(&args) {
        Err(e) => {
            print_console(&format!("error: {e}\n\n{HELP}"));
            2
        }
        Ok(Command::Help) => {
            print_console(HELP);
            0
        }
        Ok(Command::Version) => {
            print_console(concat!("liminal ", env!("CARGO_PKG_VERSION"), "\n"));
            0
        }
        Ok(Command::Control(c)) => send_control(c),
        Ok(Command::Exec(req)) => launch::run_exec_helper(&req),
        Ok(Command::ListApps(out)) => launch::run_list_apps_helper(&out),
        Ok(Command::Run { opts, watchdog, force }) => {
            let (mode, supervised) = (opts.mode, opts.supervised);
            let outer = |code: i32| run_exit_code(mode, supervised, code);
            if opts.mode == app::Mode::Shell && !force {
                if let Some(other) = shell::other_shell_running() {
                    ui::error_box(&format!(
                        "Liminal --shell refused: another shell is running ({other}).\n\n\
                         Shell mode is meant for a session without Explorer (a VM or\n\
                         Windows Sandbox). Use --preview to try Liminal next to Explorer."
                    ));
                    std::process::exit(outer(app::EXIT_REFUSED));
                }
            }
            if watchdog {
                let loaded = config::load(opts.config_path.as_deref());
                if let Some(p) = opts.log_path.clone().or(loaded.config.log_file.clone()) {
                    let _ = log::init(&p);
                }
                let mut fwd = Vec::new();
                if let Some(c) = &opts.config_path {
                    fwd.extend(["--config".to_string(), c.to_string_lossy().into_owned()]);
                }
                if let Some(l) = &opts.log_path {
                    fwd.extend(["--log".to_string(), l.to_string_lossy().into_owned()]);
                }
                if force {
                    fwd.push("--force".into());
                }
                if !opts.run_startup_apps {
                    fwd.push("--no-startup-apps".into());
                }
                watchdog::run(&fwd, &loaded.config.shell_fallback)
            } else {
                let supervised = opts.supervised;
                let code = app::run(opts);
                if code == app::EXIT_RESTART && !supervised {
                    // No watchdog: relaunch ourselves with the same arguments
                    // (app::run has released the single-instance mutex).
                    relaunch(&args);
                    outer(app::EXIT_OK)
                } else {
                    outer(code)
                }
            }
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn default_is_preview() {
        match parse_args(&[]).unwrap() {
            Command::Run { opts, watchdog, force } => {
                assert_eq!(opts.mode, app::Mode::Preview);
                assert!(!watchdog && !force && opts.run_startup_apps);
            }
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn shell_with_options() {
        match parse_args(&args(&["--shell", "--config", "C:\\a b\\c.toml", "--no-startup-apps"])).unwrap() {
            Command::Run { opts, watchdog, .. } => {
                assert_eq!(opts.mode, app::Mode::Shell);
                assert!(watchdog);
                assert!(!opts.run_startup_apps);
                assert_eq!(opts.config_path, Some(PathBuf::from("C:\\a b\\c.toml")));
            }
            c => panic!("{c:?}"),
        }
        match parse_args(&args(&["--shell", "--no-watchdog"])).unwrap() {
            Command::Run { watchdog, .. } => assert!(!watchdog),
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn helpers_and_errors() {
        assert_eq!(
            parse_args(&args(&["--exec", "x.lnk", "--params", "-a b", "--verb", "runas"])).unwrap(),
            Command::Exec(launch::ExecRequest { file: "x.lnk".into(), params: "-a b".into(), verb: Some("runas".into()) })
        );
        assert_eq!(parse_args(&args(&["--list-apps", "o.tsv"])).unwrap(), Command::ListApps("o.tsv".into()));
        assert_eq!(parse_args(&args(&["--quit"])).unwrap(), Command::Control(app::CMD_QUIT));
        assert!(parse_args(&args(&["--config"])).is_err());
        assert!(parse_args(&args(&["--bogus"])).is_err());
        assert!(parse_args(&args(&["--exec", "a", "b"])).is_err());
    }

    #[test]
    fn exit_codes_seen_by_winlogon() {
        use app::Mode::{Preview, Shell};
        // Unsupervised shell (the watchdog itself, or --no-watchdog): always 1,
        // so that AutoRestartShell never loops on a refusal or a restart.
        for code in [app::EXIT_OK, app::EXIT_RESTART, app::EXIT_ALREADY_RUNNING, app::EXIT_REFUSED, app::EXIT_INIT_FAILED] {
            assert_eq!(run_exit_code(Shell, false, code), 1);
        }
        // The supervised child keeps the codes the watchdog interprets.
        assert_eq!(run_exit_code(Shell, true, app::EXIT_REFUSED), app::EXIT_REFUSED);
        assert_eq!(run_exit_code(Shell, true, app::EXIT_RESTART), app::EXIT_RESTART);
        // Preview is an ordinary application.
        assert_eq!(run_exit_code(Preview, false, app::EXIT_OK), 0);
        assert_eq!(run_exit_code(Preview, false, app::EXIT_ALREADY_RUNNING), app::EXIT_ALREADY_RUNNING);
    }
}
