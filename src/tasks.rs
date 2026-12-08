//! The list of windows shown in the taskbar.
//!
//! * `WinProps` + `is_task` encode the "does this top-level window belong in
//!   the taskbar" rules (pure, unit-tested);
//! * `TaskList` keeps a stable order (first-seen) and the active window;
//! * the Win32 side (`enumerate`, `props_of`) gathers the facts.
//!
//! Updates are event-driven (shell hook + a few WinEvents, see app.rs): on any
//! create/destroy/cloak event the list is re-synchronised with one EnumWindows
//! pass (about a millisecond), which is simpler and more robust than trying to
//! track every incremental state change.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::*;

pub type Hwnd = isize;

pub fn hwnd(h: Hwnd) -> HWND {
    HWND(h as *mut core::ffi::c_void)
}

pub fn raw(h: HWND) -> Hwnd {
    h.0 as Hwnd
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WinProps {
    pub visible: bool,
    pub cloaked: bool,
    pub ex_style: u32,
    pub has_owner: bool,
    pub own_process: bool,
    pub shell_class: bool, // Progman, WorkerW, Shell_TrayWnd...
    pub empty_title: bool,
    pub zero_size: bool,
}

/// Taskbar membership rules (the classic ITaskbarList-era rules, as applied by
/// Explorer and by Cairo/ManagedShell; see docs/RESEARCH.md):
/// visible, not cloaked (other virtual desktop / suspended UWP frame), not one
/// of ours or of the Explorer shell; then WS_EX_APPWINDOW forces inclusion,
/// otherwise tool windows, owned windows and no-activate windows are excluded.
pub fn is_task(p: &WinProps) -> bool {
    let ex = WINDOW_EX_STYLE(p.ex_style);
    if !p.visible || p.cloaked || p.own_process || p.shell_class {
        return false;
    }
    if p.empty_title && p.zero_size {
        return false;
    }
    if ex.contains(WS_EX_APPWINDOW) {
        return true;
    }
    if ex.contains(WS_EX_TOOLWINDOW) || p.has_owner || ex.contains(WS_EX_NOACTIVATE) {
        return false;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub hwnd: Hwnd,
    pub title: String,
    pub icon: isize, // HICON owned by the target window/class: never destroyed by us
    pub icon_requested: bool,
    pub minimized: bool,
    pub flashing: bool,
}

impl Task {
    pub fn new(hwnd: Hwnd, title: String, minimized: bool) -> Self {
        Task { hwnd, title, icon: 0, icon_requested: false, minimized, flashing: false }
    }
}

#[derive(Debug, Default)]
pub struct TaskList {
    pub items: Vec<Task>,
    /// Last foreground window that is a task (0 = none, e.g. desktop focused).
    pub active: Hwnd,
}

impl TaskList {
    /// Merges a fresh enumeration: keeps the existing order, drops windows that
    /// disappeared, appends new ones. Returns true if anything visible changed.
    pub fn sync(&mut self, fresh: Vec<Task>) -> bool {
        let before: Vec<(Hwnd, String, bool)> =
            self.items.iter().map(|t| (t.hwnd, t.title.clone(), t.minimized)).collect();
        let mut kept: Vec<Task> = Vec::with_capacity(fresh.len());
        for old in self.items.drain(..) {
            if let Some(f) = fresh.iter().find(|f| f.hwnd == old.hwnd) {
                kept.push(Task { title: f.title.clone(), minimized: f.minimized, ..old });
            }
        }
        for f in fresh {
            if !kept.iter().any(|k| k.hwnd == f.hwnd) {
                kept.push(f);
            }
        }
        self.items = kept;
        if self.active != 0 && !self.items.iter().any(|t| t.hwnd == self.active) {
            self.active = 0;
        }
        let after: Vec<(Hwnd, String, bool)> =
            self.items.iter().map(|t| (t.hwnd, t.title.clone(), t.minimized)).collect();
        before != after
    }

    pub fn contains(&self, h: Hwnd) -> bool {
        self.items.iter().any(|t| t.hwnd == h)
    }

    pub fn get_mut(&mut self, h: Hwnd) -> Option<&mut Task> {
        self.items.iter_mut().find(|t| t.hwnd == h)
    }

    /// Records a foreground change. A window that is not a task (desktop,
    /// a dialog of ours, the launcher) clears the active marker.
    pub fn set_active(&mut self, h: Hwnd) -> bool {
        let new = if self.contains(h) { h } else { 0 };
        if let Some(t) = self.get_mut(new) {
            t.flashing = false; // activation ends a flash request
        }
        let changed = self.active != new;
        self.active = new;
        changed
    }

    /// HSHELL_WINDOWREPLACED: a hung window was replaced by its ghost (or back).
    pub fn replace(&mut self, old: Hwnd, new: Hwnd) -> bool {
        if self.contains(new) {
            return false;
        }
        if let Some(t) = self.get_mut(old) {
            t.hwnd = new;
            t.icon = 0;
            t.icon_requested = false;
            if self.active == old {
                self.active = new;
            }
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------- Win32 side

pub fn is_cloaked(h: HWND) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: out-pointer to a u32 of the documented size.
    let ok = unsafe {
        DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, std::mem::size_of::<u32>() as u32)
    };
    ok.is_ok() && cloaked != 0
}

pub fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: bounded buffer. GetWindowTextW reads the cached title of windows
    // in other processes without sending a message, so it cannot hang on a hung app.
    let n = unsafe { GetWindowTextW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: bounded buffer.
    let n = unsafe { GetClassNameW(h, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

const SHELL_CLASSES: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

pub fn props_of(h: HWND, own_pid: u32) -> WinProps {
    // SAFETY: all calls accept any HWND value (stale handles just fail).
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == own_pid {
            // Decide before any text query: GetWindowText* on windows of our
            // own process sends WM_GETTEXT* synchronously (re-entrancy).
            return WinProps { own_process: true, ..Default::default() };
        }
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        WinProps {
            visible: IsWindowVisible(h).as_bool(),
            cloaked: is_cloaked(h),
            ex_style: GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            has_owner: GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()),
            own_process: pid == own_pid,
            shell_class: SHELL_CLASSES.contains(&class_of(h).as_str()) || GetShellWindow() == h,
            empty_title: GetWindowTextLengthW(h) == 0,
            zero_size: r.right <= r.left || r.bottom <= r.top,
        }
    }
}

pub fn is_minimized(h: HWND) -> bool {
    // SAFETY: any HWND value is accepted.
    unsafe { IsIconic(h).as_bool() }
}

/// All current task windows, in EnumWindows (z-) order.
pub fn enumerate(own_pid: u32) -> Vec<Task> {
    struct Ctx {
        own_pid: u32,
        out: Vec<Task>,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        // SAFETY: lp is the &mut Ctx passed below, valid during EnumWindows.
        let ctx = unsafe { &mut *(lp.0 as *mut Ctx) };
        if is_task(&props_of(h, ctx.own_pid)) {
            ctx.out.push(Task::new(raw(h), title_of(h), is_minimized(h)));
        }
        true.into()
    }
    let mut ctx = Ctx { own_pid, out: Vec::new() };
    // SAFETY: the callback only runs during this call.
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> WinProps {
        WinProps { visible: true, ..Default::default() }
    }

    #[test]
    fn filter_rules() {
        assert!(is_task(&base()));
        assert!(!is_task(&WinProps { visible: false, ..base() }));
        assert!(!is_task(&WinProps { cloaked: true, ..base() }));
        assert!(!is_task(&WinProps { own_process: true, ..base() }));
        assert!(!is_task(&WinProps { shell_class: true, ..base() }));
        assert!(!is_task(&WinProps { ex_style: WS_EX_TOOLWINDOW.0, ..base() }));
        assert!(!is_task(&WinProps { has_owner: true, ..base() }));
        assert!(!is_task(&WinProps { ex_style: WS_EX_NOACTIVATE.0, ..base() }));
        // APPWINDOW overrides toolwindow/owner/noactivate...
        assert!(is_task(&WinProps { ex_style: (WS_EX_APPWINDOW | WS_EX_TOOLWINDOW).0, has_owner: true, ..base() }));
        // ...but not invisibility or cloaking.
        assert!(!is_task(&WinProps { ex_style: WS_EX_APPWINDOW.0, cloaked: true, ..base() }));
        // Untitled zero-size helper windows are noise; untitled real windows are kept.
        assert!(!is_task(&WinProps { empty_title: true, zero_size: true, ..base() }));
        assert!(is_task(&WinProps { empty_title: true, ..base() }));
    }

    fn t(h: Hwnd, title: &str) -> Task {
        Task::new(h, title.into(), false)
    }

    #[test]
    fn sync_keeps_order_and_appends() {
        let mut l = TaskList::default();
        assert!(l.sync(vec![t(3, "c"), t(1, "a"), t(2, "b")]));
        assert_eq!(l.items.iter().map(|t| t.hwnd).collect::<Vec<_>>(), [3, 1, 2]);
        // z-order changed, window 1 closed, window 4 opened
        assert!(l.sync(vec![t(2, "b"), t(4, "d"), t(3, "c")]));
        assert_eq!(l.items.iter().map(|t| t.hwnd).collect::<Vec<_>>(), [3, 2, 4]);
        // nothing changed except z-order
        assert!(!l.sync(vec![t(4, "d"), t(3, "c"), t(2, "b")]));
        // title change is reported
        assert!(l.sync(vec![t(4, "d"), t(3, "c2"), t(2, "b")]));
        assert_eq!(l.items[0].title, "c2");
    }

    #[test]
    fn sync_preserves_icon_and_clears_stale_active() {
        let mut l = TaskList::default();
        l.sync(vec![t(1, "a"), t(2, "b")]);
        l.get_mut(1).unwrap().icon = 77;
        assert!(l.set_active(2));
        l.sync(vec![t(1, "a")]);
        assert_eq!(l.items[0].icon, 77);
        assert_eq!(l.active, 0);
    }

    #[test]
    fn active_and_flash() {
        let mut l = TaskList::default();
        l.sync(vec![t(1, "a"), t(2, "b")]);
        l.get_mut(2).unwrap().flashing = true;
        assert!(l.set_active(2));
        assert!(!l.items[1].flashing);
        assert!(!l.set_active(2));
        assert!(l.set_active(99)); // non-task (e.g. desktop) clears
        assert_eq!(l.active, 0);
    }

    #[test]
    fn replace_ghost() {
        let mut l = TaskList::default();
        l.sync(vec![t(1, "a"), t(2, "b")]);
        l.set_active(1);
        assert!(l.replace(1, 9));
        assert_eq!(l.items[0].hwnd, 9);
        assert_eq!(l.active, 9);
        assert!(!l.replace(5, 6));
        assert!(!l.replace(9, 2)); // target already present
    }
}
