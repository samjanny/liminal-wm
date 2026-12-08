//! Opt-in line logger (disabled by default: zero cost besides one branch).
//!
//! Enabled with `--log <path>` or `[debug] log_file`. Used for diagnostics and
//! by the integration tests, which assert on the lines written here.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static SINK: Mutex<Option<(File, Instant)>> = Mutex::new(None);

pub fn init(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some((f, Instant::now()));
    ENABLED.store(true, Ordering::Release);
    Ok(())
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

pub fn write(args: std::fmt::Arguments<'_>) {
    let mut guard = SINK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((f, start)) = guard.as_mut() {
        let t = start.elapsed();
        let _ = writeln!(f, "[{:>4}.{:03}] [{}] {}", t.as_secs(), t.subsec_millis(), std::process::id(), args);
        let _ = f.flush();
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        if $crate::log::enabled() {
            $crate::log::write(format_args!($($arg)*));
        }
    };
}

/// Appends a crash record to `%LOCALAPPDATA%\Liminal\crash.log` (always on:
/// only written when the process is about to die).
pub fn crash_record(msg: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = std::path::PathBuf::from(base).join("Liminal");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("crash.log")) {
        let _ = writeln!(f, "pid {} args {:?}: {}", std::process::id(), std::env::args().collect::<Vec<_>>(), msg);
    }
}
