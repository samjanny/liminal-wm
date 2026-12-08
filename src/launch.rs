//! Starting programs.
//!
//! Design: the resident shell never calls ShellExecuteEx or touches the shell
//! namespace itself. Everything that needs the Windows Shell (shortcuts, URLs,
//! documents, `shell:AppsFolder\...` packaged apps, App Paths resolution,
//! "runas") is delegated to a short-lived copy of our own executable started
//! with `--exec`. Benefits, measured in docs/BENCHMARKS.md:
//! * the shell's private memory does not grow with shell32/COM/namespace state;
//! * a crash or hang inside a shell extension or handler cannot take the shell down.
//!
//! Cost: one extra process creation (~tens of ms) per launch.

use std::path::Path;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use crate::win::{quote_arg, wide};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecRequest {
    pub file: String,
    pub params: String,
    pub verb: Option<String>,
}

/// Splits a Run-dialog style command into (file, parameters).
///
/// * `"C:\a b\x.exe" -flag` -> file in quotes, rest are parameters
/// * `C:\Program Files\App\app.exe` (an existing path with spaces) -> whole string
/// * `notepad C:\x.txt` -> first token, rest
///
/// `%VAR%` references are expanded first, like the Run dialog does.
pub fn parse_command(input: &str, exists: impl Fn(&str) -> bool) -> Option<ExecRequest> {
    let expanded = crate::config::expand_env(input.trim());
    let s = expanded.trim();
    if s.is_empty() {
        return None;
    }
    let (file, params) = if let Some(rest) = s.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => (rest[..end].to_string(), rest[end + 1..].trim().to_string()),
            None => (rest.to_string(), String::new()),
        }
    } else if s.contains(char::is_whitespace) && exists(s) {
        (s.to_string(), String::new())
    } else {
        match s.find(char::is_whitespace) {
            Some(i) => (s[..i].to_string(), s[i..].trim().to_string()),
            None => (s.to_string(), String::new()),
        }
    };
    if file.is_empty() {
        return None;
    }
    Some(ExecRequest { file, params, verb: None })
}

/// Builds the command line of the `--exec` helper.
pub fn helper_command_line(exe: &Path, req: &ExecRequest) -> String {
    let mut cmd = format!("{} --exec {}", quote_arg(&exe.to_string_lossy()), quote_arg(&req.file));
    if !req.params.is_empty() {
        cmd.push_str(" --params ");
        cmd.push_str(&quote_arg(&req.params));
    }
    if let Some(v) = &req.verb {
        cmd.push_str(" --verb ");
        cmd.push_str(&quote_arg(v));
    }
    cmd
}

/// Starts a process from a full command line; returns the process handle if
/// `keep_handle`, otherwise closes everything immediately.
pub fn spawn(cmdline: &str, flags: PROCESS_CREATION_FLAGS, keep_handle: bool) -> windows::core::Result<Option<crate::win::Handle>> {
    let mut cmd = wide(cmdline);
    let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: cmd is a mutable, NUL-terminated buffer (CreateProcessW may write to it);
    // si/pi live on our stack for the duration of the call.
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )?;
    }
    let thread = crate::win::Handle(pi.hThread);
    drop(thread);
    let process = crate::win::Handle(pi.hProcess);
    Ok(if keep_handle { Some(process) } else { None })
}

/// Launches `req` through the `--exec` helper. Must be called while we hold
/// the foreground right (in response to user input), so that the launched
/// application is allowed to come to the foreground.
pub fn launch(req: &ExecRequest) {
    let Ok(exe) = std::env::current_exe() else { return };
    let cmd = helper_command_line(&exe, req);
    crate::log!("launch: {cmd}");
    // SAFETY: no preconditions; fails harmlessly if we are not foreground.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if let Err(e) = spawn(&cmd, PROCESS_CREATION_FLAGS(0), false) {
        crate::log!("launch failed: {e}");
        crate::ui::error_box(&format!("Cannot start the launch helper:\n{e}"));
    }
}

/// Starts `--list-apps <cache>` at below-normal priority; returns its process
/// handle so the message loop can wait for it without polling.
pub fn spawn_list_apps(cache: &Path) -> Option<crate::win::Handle> {
    let exe = std::env::current_exe().ok()?;
    let cmd = format!("{} --list-apps {}", quote_arg(&exe.to_string_lossy()), quote_arg(&cache.to_string_lossy()));
    match spawn(&cmd, BELOW_NORMAL_PRIORITY_CLASS, true) {
        Ok(h) => h,
        Err(e) => {
            crate::log!("list-apps helper failed to start: {e}");
            None
        }
    }
}

// ---------------------------------------------------------------- helper side

/// Entry point of `liminal.exe --exec <file> [--params p] [--verb v]`.
/// Runs in its own short-lived process.
pub fn run_exec_helper(req: &ExecRequest) -> i32 {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    // SAFETY: COM initialisation for this (only) thread of the helper process.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    }
    let file = wide(&req.file);
    let params = wide(&req.params);
    let verb = req.verb.as_deref().map(wide);
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // NOASYNC: we exit right after; FLAG_LOG_USAGE deliberately not set (no usage tracking).
        fMask: SEE_MASK_NOASYNC,
        lpVerb: verb.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if req.params.is_empty() { PCWSTR::null() } else { PCWSTR(params.as_ptr()) },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: all strings outlive the call; sei is fully initialised.
    let res = unsafe { ShellExecuteExW(&mut sei) };
    let code = match res {
        Ok(()) => 0,
        Err(e) => {
            // ShellExecuteEx has already shown its own error UI (no FLAG_NO_UI).
            // Packaged apps get a second chance through the activation manager.
            if let Some(aumid) = req.file.strip_prefix(APPS_FOLDER_PREFIX).filter(|a| a.contains('!')) {
                if activate_packaged_app(aumid).is_ok() {
                    0
                } else {
                    1
                }
            } else {
                let _ = e;
                1
            }
        }
    };
    // SAFETY: matching CoInitializeEx above.
    unsafe { CoUninitialize() };
    code
}

pub const APPS_FOLDER_PREFIX: &str = "shell:AppsFolder\\";

fn activate_packaged_app(aumid: &str) -> windows::core::Result<u32> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    // SAFETY: COM is initialised on this thread by the caller.
    unsafe {
        let mgr: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        let id = wide(aumid);
        mgr.ActivateApplication(PCWSTR(id.as_ptr()), PCWSTR::null(), AO_NONE)
    }
}

/// Entry point of `liminal.exe --list-apps <out>`: enumerates shell:AppsFolder
/// (exactly the Start menu "All apps" list, localised names, packaged apps
/// included) and writes `name<TAB>parsing-name` lines atomically to `out`.
pub fn run_list_apps_helper(out: &Path) -> i32 {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;

    let mut lines = String::new();
    let mut count = 0usize;
    // SAFETY: COM calls on an STA initialised here; every returned string is
    // freed with CoTaskMemFree exactly once.
    let res: windows::core::Result<()> = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        (|| {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut batch: [Option<IShellItem>; 32] = Default::default();
                let mut fetched = 0u32;
                let hr = items.Next(&mut batch, Some(&mut fetched));
                for item in batch.iter().take(fetched as usize).flatten() {
                    let take = |sigdn| -> Option<String> {
                        let p = item.GetDisplayName(sigdn).ok()?;
                        let s = p.to_string().ok();
                        CoTaskMemFree(Some(p.0 as *const _));
                        s
                    };
                    let (Some(name), Some(parsing)) = (take(SIGDN_NORMALDISPLAY), take(SIGDN_PARENTRELATIVEPARSING)) else {
                        continue;
                    };
                    let clean = |s: &str| s.replace(['\t', '\r', '\n'], " ");
                    lines.push_str(&clean(&name));
                    lines.push('\t');
                    lines.push_str(&clean(&parsing));
                    lines.push('\n');
                    count += 1;
                }
                if hr.is_err() || fetched == 0 || (fetched as usize) < batch.len() {
                    break;
                }
            }
            Ok(())
        })()
    };
    // SAFETY: matching CoInitializeEx.
    unsafe { CoUninitialize() };
    if res.is_err() || count == 0 {
        return 1;
    }
    if let Some(dir) = out.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = out.with_extension("tmp");
    if std::fs::write(&tmp, lines.as_bytes()).is_err() || std::fs::rename(&tmp, out).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return 2;
    }
    0
}

#[allow(dead_code)]
fn _assert_handle_is_send(_: HANDLE) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> (String, String) {
        let r = parse_command(s, |x| x == "C:\\Program Files\\App\\app.exe").unwrap();
        (r.file, r.params)
    }

    #[test]
    fn command_parsing() {
        assert_eq!(p("notepad"), ("notepad".into(), "".into()));
        assert_eq!(p("  notepad  C:\\x.txt "), ("notepad".into(), "C:\\x.txt".into()));
        assert_eq!(p("\"C:\\a b\\x.exe\" -f \"q r\""), ("C:\\a b\\x.exe".into(), "-f \"q r\"".into()));
        assert_eq!(p("C:\\Program Files\\App\\app.exe"), ("C:\\Program Files\\App\\app.exe".into(), "".into()));
        assert_eq!(p("C:\\Program Files\\Other\\o.exe"), ("C:\\Program".into(), "Files\\Other\\o.exe".into()));
        assert_eq!(p("\"unterminated path"), ("unterminated path".into(), "".into()));
        assert_eq!(p("https://example.org/?a=b c"), ("https://example.org/?a=b".into(), "c".into()));
        assert!(parse_command("   ", |_| false).is_none());
        assert!(parse_command("\"\"", |_| false).is_none());
    }

    #[test]
    fn env_vars_are_expanded() {
        std::env::set_var("LIMINAL_T_DIR", "C:\\some dir");
        let r = parse_command("\"%LIMINAL_T_DIR%\\x.exe\" a", |_| false).unwrap();
        assert_eq!(r.file, "C:\\some dir\\x.exe");
        assert_eq!(r.params, "a");
    }

    #[test]
    fn helper_cmdline_quoting() {
        let req = ExecRequest { file: "C:\\a b\\c.lnk".into(), params: "--x \"y\"".into(), verb: Some("runas".into()) };
        let c = helper_command_line(Path::new("C:\\L im\\liminal.exe"), &req);
        assert_eq!(c, "\"C:\\L im\\liminal.exe\" --exec \"C:\\a b\\c.lnk\" --params \"--x \\\"y\\\"\" --verb runas");
    }
}
