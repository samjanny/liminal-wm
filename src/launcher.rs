//! Keyboard launcher: an EDIT control for the query plus a custom-drawn
//! result list. Created once (hidden) and shown on demand: no window
//! creation cost per use, a few KB while hidden.
//!
//! Keys: type to filter, Up/Down/PgUp/PgDn to select, Enter to launch,
//! Shift+Enter to launch elevated ("runas"), Ctrl+Enter to run the text as a
//! command, Esc to close. The last row always offers "Run <text>".

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, Effect};
use crate::config::{Color, Config};
use crate::launch::{parse_command, ExecRequest};
use crate::win::{self, Gdi};

pub const CLASS: windows::core::PCWSTR = windows::core::w!("LiminalLauncher");
const EDIT_ID: usize = 100;
const WIDTH: i32 = 560;
const EDIT_H: i32 = 34;
const ROW_H: i32 = 28;
const PAD: i32 = 8;

static EDIT_PROC: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    App(usize),
    Command,
}

pub struct Launcher {
    pub hwnd: HWND,
    pub edit: HWND,
    pub visible: bool,
    pub query: String,
    pub results: Vec<Item>,
    pub selected: usize,
    pub scroll: usize,
    pub command_mode: bool,
    dpi: u32,
    font: Gdi,
    bg: Gdi,
    edit_bg: Gdi,
    sel: Gdi,
    accent: Gdi,
    fg: Color,
    dim: Color,
    edit_bg_color: Color,
    max_rows: usize,
}

impl Launcher {
    pub fn create(hinst: HINSTANCE, cfg: &Config) -> windows::core::Result<Launcher> {
        // SAFETY: class registration and window creation; the EDIT subclass
        // stores the original procedure before any message can reach it.
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                windows::core::w!("Liminal Launcher"),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst),
                None,
            )?;
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("EDIT"),
                windows::core::w!(""),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(hwnd),
                Some(HMENU(EDIT_ID as *mut _)),
                Some(hinst),
                None,
            )?;
            let old = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
            EDIT_PROC.store(old, Ordering::Release);
            let dpi = GetDpiForWindow(hwnd).max(96);
            let mut l = Launcher {
                hwnd,
                edit,
                visible: false,
                query: String::new(),
                results: Vec::new(),
                selected: 0,
                scroll: 0,
                command_mode: false,
                dpi,
                font: win::create_font(&cfg.font_family, cfg.font_size + 2, dpi, false),
                bg: win::solid_brush(cfg.taskbar_background),
                edit_bg: win::solid_brush(cfg.taskbar_button),
                sel: win::solid_brush(cfg.taskbar_active),
                accent: win::solid_brush(cfg.taskbar_accent),
                fg: cfg.taskbar_foreground,
                dim: Color { r: 0x80, g: 0x80, b: 0x80 },
                edit_bg_color: cfg.taskbar_button,
                max_rows: cfg.launcher_max_results,
            };
            l.apply_config(cfg);
            // The state does not exist yet, so nothing can be re-entered.
            SendMessageW(l.edit, WM_SETFONT, Some(WPARAM(l.font.0 .0 as usize)), Some(LPARAM(0)));
            Ok(l)
        }
    }

    pub fn apply_config(&mut self, cfg: &Config) {
        self.font = win::create_font(&cfg.font_family, cfg.font_size + 2, self.dpi, false);
        self.bg = win::solid_brush(cfg.taskbar_background);
        self.edit_bg = win::solid_brush(cfg.taskbar_button);
        self.sel = win::solid_brush(cfg.taskbar_active);
        self.accent = win::solid_brush(cfg.taskbar_accent);
        self.fg = cfg.taskbar_foreground;
        let b = cfg.taskbar_background;
        let f = cfg.taskbar_foreground;
        self.dim = Color { r: ((b.r as u16 + f.r as u16) / 2) as u8, g: ((b.g as u16 + f.g as u16) / 2) as u8, b: ((b.b as u16 + f.b as u16) / 2) as u8 };
        self.edit_bg_color = cfg.taskbar_button;
        self.max_rows = cfg.launcher_max_results;
    }

    fn s(&self, v: i32) -> i32 {
        win::scale(v, self.dpi)
    }

    /// Recomputes `results` for the current query.
    pub fn refilter(&mut self, apps_lc: &[String], _cfg: &Config) {
        let q = self.query.trim();
        let mut v: Vec<Item> = if self.command_mode {
            Vec::new()
        } else {
            crate::search::rank(q, apps_lc).into_iter().map(Item::App).collect()
        };
        if !q.is_empty() {
            let looks_like_command = self.command_mode
                || q.contains(['\\', '/', ':', '"', '%'])
                || v.is_empty();
            if looks_like_command {
                v.insert(0, Item::Command);
            } else {
                v.push(Item::Command);
            }
        }
        self.results = v;
        self.selected = 0;
        self.scroll = 0;
        self.invalidate();
    }

    fn invalidate(&self) {
        // SAFETY: our own window, asynchronous.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn move_selection(&mut self, delta: i32) {
        if self.results.is_empty() {
            return;
        }
        let n = self.results.len() as i32;
        let new = (self.selected as i32 + delta).clamp(0, n - 1) as usize;
        self.selected = new;
        if new < self.scroll {
            self.scroll = new;
        } else if new >= self.scroll + self.max_rows {
            self.scroll = new + 1 - self.max_rows;
        }
        self.invalidate();
    }

    fn row_at(&self, y: i32) -> Option<usize> {
        let top = self.s(PAD) + self.s(EDIT_H) + self.s(PAD);
        if y < top {
            return None;
        }
        let i = ((y - top) / self.s(ROW_H)) as usize + self.scroll;
        (i < self.results.len() && i < self.scroll + self.max_rows).then_some(i)
    }

    /// The request for the selected row (None if nothing to launch).
    fn request(&self, apps: &[crate::apps::AppEntry], elevated: bool, force_command: bool) -> Option<ExecRequest> {
        let item = if force_command { Item::Command } else { *self.results.get(self.selected)? };
        let mut req = match item {
            Item::App(i) => {
                let e = apps.get(i)?;
                ExecRequest { file: e.target.clone(), params: String::new(), verb: None }
            }
            Item::Command => parse_command(&self.query, |p| std::path::Path::new(p).exists())?,
        };
        if elevated {
            req.verb = Some("runas".into());
        }
        Some(req)
    }

    fn total_height(&self) -> i32 {
        self.s(PAD) * 3 + self.s(EDIT_H) + self.s(ROW_H) * self.max_rows as i32
    }

    fn paint(&self, hwnd: HWND, apps: &[crate::apps::AppEntry]) {
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: BeginPaint/EndPaint pair; selections restored before the buffer drops.
        unsafe {
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (w, h) = (win::rect_w(&rc), win::rect_h(&rc));
            if let Some(bb) = win::BackBuffer::new(hdc, w, h) {
                let dc = bb.dc;
                win::fill(dc, &rc, &self.accent); // 1px border
                let inner = RECT { left: 1, top: 1, right: w - 1, bottom: h - 1 };
                win::fill(dc, &inner, &self.bg);
                let edit_box = RECT { left: self.s(PAD), top: self.s(PAD), right: w - self.s(PAD), bottom: self.s(PAD) + self.s(EDIT_H) };
                win::fill(dc, &edit_box, &self.edit_bg);
                let old = SelectObject(dc, self.font.0);
                SetBkMode(dc, TRANSPARENT);
                let top = edit_box.bottom + self.s(PAD);
                let visible = self.results.iter().enumerate().skip(self.scroll).take(self.max_rows);
                for (row, (i, item)) in visible.enumerate() {
                    let y = top + row as i32 * self.s(ROW_H);
                    let r = RECT { left: self.s(PAD), top: y, right: w - self.s(PAD), bottom: y + self.s(ROW_H) };
                    if i == self.selected {
                        win::fill(dc, &r, &self.sel);
                        let bar = RECT { left: r.left, top: r.top, right: r.left + self.s(3), bottom: r.bottom };
                        win::fill(dc, &bar, &self.accent);
                    }
                    let text_r = RECT { left: r.left + self.s(12), right: r.right - self.s(8), ..r };
                    match item {
                        Item::App(a) => {
                            SetTextColor(dc, COLORREF(self.fg.colorref()));
                            let name = apps.get(*a).map(|e| e.name.as_str()).unwrap_or("?");
                            win::draw_text(dc, name, text_r, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS);
                        }
                        Item::Command => {
                            SetTextColor(dc, COLORREF(self.dim.colorref()));
                            let label = "Run  ";
                            let lw: Vec<u16> = label.encode_utf16().collect();
                            let (tw, _) = win::text_extent(dc, &lw);
                            win::draw_text(dc, label, text_r, DT_SINGLELINE | DT_VCENTER | DT_LEFT);
                            SetTextColor(dc, COLORREF(self.fg.colorref()));
                            let qr = RECT { left: text_r.left + tw, ..text_r };
                            win::draw_text(dc, self.query.trim(), qr, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_PATH_ELLIPSIS);
                        }
                    }
                }
                if self.results.is_empty() {
                    SetTextColor(dc, COLORREF(self.dim.colorref()));
                    let r = RECT { left: self.s(PAD) + self.s(12), top, right: w - self.s(PAD), bottom: top + self.s(ROW_H) };
                    let hint = if self.command_mode { "Type a command, Enter to run" } else { "Type to search applications; Enter launches, Esc closes" };
                    win::draw_text(dc, hint, r, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS);
                }
                SelectObject(dc, old);
                bb.blit(hdc, 0, 0);
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

/// Effect: show and focus the launcher on the taskbar's monitor.
pub fn show(command: bool) {
    let Some((hwnd, edit, mon, h, w)) = app::with(|a| {
        a.load_apps(false);
        let l = &mut a.launcher;
        l.command_mode = command;
        l.query.clear();
        // SAFETY: our own window.
        l.dpi = unsafe { GetDpiForWindow(a.taskbar.hwnd) }.max(96);
        let mon = win::monitor_of_window(a.taskbar.hwnd);
        (l.hwnd, l.edit, mon, l.total_height(), l.s(WIDTH))
    }) else {
        return;
    };
    let work = mon.work;
    let x = work.left + (win::rect_w(&work) - w) / 2;
    let y = work.top + win::rect_h(&work) / 5;
    // SAFETY: our own windows, outside any state borrow (these calls send
    // WM_SETTEXT/EN_CHANGE/WM_ACTIVATE back to us synchronously).
    unsafe {
        let s = |v: i32| app::with(|a| a.launcher.s(v)).unwrap_or(v);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(edit, None, s(PAD) + s(8), s(PAD) + (s(EDIT_H) - s(22)) / 2, w - 2 * s(PAD) - s(16), s(22), SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = SetWindowTextW(edit, windows::core::w!(""));
        app::with(|a| {
            a.launcher.visible = true;
            a.launcher.refilter(&a.apps_lc, &a.cfg);
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        if !SetForegroundWindow(hwnd).as_bool() {
            crate::log!("launcher: SetForegroundWindow refused");
        }
        let _ = SetFocus(Some(edit));
    }
}

/// Effect: hide the launcher.
pub fn hide() {
    let Some((hwnd, edit)) = app::with(|a| {
        if !a.launcher.visible {
            return None;
        }
        a.launcher.visible = false;
        Some((a.launcher.hwnd, a.launcher.edit))
    })
    .flatten() else {
        return;
    };
    // SAFETY: our own windows.
    unsafe {
        // Drop keyboard focus first: an edit control that keeps focus in a
        // hidden window keeps its caret, and the caret's blink timer wakes
        // this thread forever (measured: ~13 wakeups/s; see BENCHMARKS.md).
        let f = GetFocus();
        if f == edit || f == hwnd {
            let _ = SetFocus(None);
        }
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

fn shift_down() -> bool {
    // SAFETY: no preconditions.
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

fn ctrl_down() -> bool {
    // SAFETY: no preconditions.
    unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
}

/// Handles navigation keys for both the launcher and its EDIT child.
/// Returns true if the key was consumed.
fn on_key(vk: u16) -> bool {
    let consumed = app::with(|a| {
        let l = &mut a.launcher;
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => {
                a.effects.push(Effect::HideLauncher);
                true
            }
            VK_RETURN => {
                if let Some(req) = l.request(&a.apps, shift_down(), ctrl_down()) {
                    a.effects.push(Effect::Launch(req));
                    a.effects.push(Effect::HideLauncher);
                }
                true
            }
            VK_UP => {
                l.move_selection(-1);
                true
            }
            VK_DOWN | VK_TAB => {
                l.move_selection(1);
                true
            }
            VK_PRIOR => {
                l.move_selection(-(l.max_rows as i32));
                true
            }
            VK_NEXT => {
                l.move_selection(l.max_rows as i32);
                true
            }
            _ => false,
        }
    });
    app::flush();
    consumed.unwrap_or(false)
}

/// Gives the edit control the launcher's current font (after a reload).
/// Called outside the state borrow: the control repaints and asks its parent
/// for colours (WM_CTLCOLOREDIT) while handling WM_SETFONT.
pub fn sync_edit_font() {
    let Some((edit, font)) = app::with(|a| (a.launcher.edit, a.launcher.font.0)) else { return };
    // SAFETY: our own child control; the font stays alive in the launcher state.
    unsafe {
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_KEYDOWN
            if on_key(wp.0 as u16) => {
                return LRESULT(0);
            }
        // Swallow the characters of keys handled above (avoids the EDIT beep).
        WM_CHAR if matches!(wp.0 as u32, 0x0D | 0x1B | 0x09) => return LRESULT(0),
        WM_GETDLGCODE => return LRESULT(DLGC_WANTALLKEYS as isize),
        _ => {}
    }
    let prev = EDIT_PROC.load(Ordering::Acquire);
    // SAFETY: `prev` is the original EDIT window procedure saved at subclassing.
    unsafe {
        let prev: WNDPROC = std::mem::transmute::<isize, WNDPROC>(prev);
        CallWindowProcW(prev, hwnd, msg, wp, lp)
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            if app::with(|a| a.launcher.paint(hwnd, &a.apps)).is_none() {
                // SAFETY: our own window.
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_COMMAND => {
            let id = wp.0 & 0xffff;
            let code = (wp.0 >> 16) as u32;
            if id == EDIT_ID && code == EN_CHANGE {
                // GetWindowTextW on our own child sends WM_GETTEXT, handled by
                // the EDIT procedure: safe here, before borrowing the state.
                let Some(edit) = app::with(|a| a.launcher.edit) else { return LRESULT(0) };
                let mut buf = vec![0u16; 1024];
                // SAFETY: bounded buffer.
                let n = unsafe { GetWindowTextW(edit, &mut buf) };
                let text = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
                app::with(|a| {
                    a.launcher.query = text;
                    a.launcher.refilter(&a.apps_lc, &a.cfg);
                });
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wp.0 as *mut _);
            let brush = app::with(|a| {
                // SAFETY: the DC is provided by the EDIT control for this message.
                unsafe {
                    SetTextColor(hdc, COLORREF(a.launcher.fg.colorref()));
                    SetBkColor(hdc, COLORREF(a.launcher.edit_bg_color.colorref()));
                }
                a.launcher.edit_bg.0 .0 as isize
            });
            LRESULT(brush.unwrap_or(0))
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) as u32 == WA_INACTIVE {
                app::post(Effect::HideLauncher);
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            on_key(wp.0 as u16);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            app::with(|a| {
                if let Some(i) = a.launcher.row_at(y) {
                    if i != a.launcher.selected {
                        a.launcher.selected = i;
                        a.launcher.invalidate();
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            app::with(|a| {
                if let Some(i) = a.launcher.row_at(y) {
                    a.launcher.selected = i;
                    if let Some(req) = a.launcher.request(&a.apps, shift_down(), false) {
                        a.effects.push(Effect::Launch(req));
                        a.effects.push(Effect::HideLauncher);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
            app::with(|a| a.launcher.move_selection(if delta > 0 { -3 } else { 3 }));
            LRESULT(0)
        }
        WM_CLOSE => {
            app::post(Effect::HideLauncher);
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_equality() {
        assert_ne!(Item::App(0), Item::Command);
    }
}
