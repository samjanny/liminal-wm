//! Memory figures for the taskbar indicator and for diagnostics.
//! Sampled only when the clock ticks or on events: never polled.

use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetCurrentProcess;

#[derive(Debug, Clone, Copy, Default)]
pub struct SelfMemory {
    pub private_bytes: usize,
    pub working_set: usize,
    pub private_working_set: usize,
}

pub fn self_memory() -> SelfMemory {
    let mut m = PROCESS_MEMORY_COUNTERS_EX2 { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
    // SAFETY: the struct is sized correctly and lives on our stack.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, m.cb) }.is_ok();
    if !ok {
        return SelfMemory::default();
    }
    SelfMemory { private_bytes: m.PrivateUsage, working_set: m.WorkingSetSize, private_working_set: m.PrivateWorkingSetSize }
}

/// (memory load in percent, total bytes)
pub fn system_memory() -> (u32, u64) {
    let mut s = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: dwLength set, struct on our stack.
    if unsafe { GlobalMemoryStatusEx(&mut s) }.is_err() {
        return (0, 0);
    }
    (s.dwMemoryLoad, s.ullTotalPhys)
}

pub fn format_mib(bytes: usize) -> String {
    let mib = bytes as f64 / (1024.0 * 1024.0);
    if mib >= 100.0 {
        format!("{mib:.0}M")
    } else {
        format!("{mib:.1}M")
    }
}

/// "RAM 41% | 3.1M": system memory load, then Liminal's private working set.
pub fn status_text() -> String {
    let (load, _) = system_memory();
    format!("RAM {load}% \u{00b7} {}", format_mib(self_memory().private_working_set))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(format_mib(3 * 1024 * 1024 + 200 * 1024), "3.2M");
        assert_eq!(format_mib(150 * 1024 * 1024), "150M");
    }

    #[test]
    fn live_values_are_sane() {
        let m = self_memory();
        assert!(m.working_set > 0 && m.private_bytes > 0);
        let (load, total) = system_memory();
        assert!(load <= 100 && total > 0);
    }
}
