//! The taskbar: launcher button, one button per task window, memory
//! indicator, clock. GDI-painted into a back buffer, repainted only when
//! something changed (InvalidateRect), never animated.

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, Effect, Mode};
use crate::config::{Color, Config, Edge};
use crate::tasks::Hwnd;
use crate::win::{self, Gdi};

pub const CLASS: windows::core::PCWSTR = windows::core::w!("LiminalTaskbar");
const TIMER_CLOCK: usize = 1;
// From UI/Controls (not compiled in to keep the feature set small).
const WM_MOUSELEAVE: u32 = 0x02A3;

// ---------------------------------------------------------------- layout (pure)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct R {
    pub l: i32,
    pub t: i32,
    pub r: i32,
    pub b: i32,
}

impl R {
    pub fn rect(self) -> RECT {
        RECT { left: self.l, top: self.t, right: self.r, bottom: self.b }
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layout {
    pub launcher: Option<R>,
    pub tasks: Vec<R>,
    pub overflow: Option<R>,
    pub mem: Option<R>,
    pub clock: Option<R>,
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutInput {
    pub w: i32,
    pub h: i32,
    pub horizontal: bool,
    pub n_tasks: usize,
    pub gap: i32,
    pub mem_extent: i32,   // 0 = hidden
    pub clock_extent: i32, // width (horizontal) of the clock text area
    pub btn_max: i32,
    pub btn_min: i32,
    pub row: i32, // row height for vertical bars
}

pub fn layout(i: &LayoutInput) -> Layout {
    let mut out = Layout::default();
    if i.horizontal {
        let launcher = R { l: 0, t: 0, r: i.h, b: i.h };
        let clock = R { l: i.w - i.clock_extent, t: 0, r: i.w, b: i.h };
        let mem = (i.mem_extent > 0).then(|| R { l: clock.l - i.mem_extent, t: 0, r: clock.l, b: i.h });
        let right = mem.map_or(clock.l, |m| m.l) - i.gap;
        let left = launcher.r + i.gap;
        out.launcher = Some(launcher);
        out.clock = Some(clock);
        out.mem = mem;
        let avail = (right - left).max(0);
        if i.n_tasks > 0 && avail > 0 {
            let n = i.n_tasks as i32;
            let (count, size, overflow) = fit_buttons(avail, n, i.btn_max, i.btn_min, i.h, i.gap);
            let mut x = left;
            for _ in 0..count {
                out.tasks.push(R { l: x, t: 2, r: x + size - i.gap, b: i.h - 2 });
                x += size;
            }
            if overflow {
                out.overflow = Some(R { l: x, t: 2, r: (x + i.h).min(right), b: i.h - 2 });
            }
        }
    } else {
        let launcher = R { l: 0, t: 0, r: i.w, b: i.row };
        let clock = R { l: 0, t: i.h - i.row, r: i.w, b: i.h };
        let mem = (i.mem_extent > 0).then(|| R { l: 0, t: clock.t - i.row, r: i.w, b: clock.t });
        let bottom = mem.map_or(clock.t, |m| m.t) - i.gap;
        let top = launcher.b + i.gap;
        out.launcher = Some(launcher);
        out.clock = Some(clock);
        out.mem = mem;
        let avail = (bottom - top).max(0);
        if i.n_tasks > 0 && avail > 0 {
            let n = i.n_tasks as i32;
            let per = i.row + i.gap;
            let fits = (avail / per).max(0);
            let (count, overflow) = if n <= fits { (n, false) } else { ((fits - 1).max(0), true) };
            let mut y = top;
            for _ in 0..count {
                out.tasks.push(R { l: 2, t: y, r: i.w - 2, b: y + i.row });
                y += per;
            }
            if overflow {
                out.overflow = Some(R { l: 2, t: y, r: i.w - 2, b: y + i.row });
            }
        }
    }
    out
}

/// Horizontal button fitting: returns (visible count, slot size incl. gap, overflow?).
fn fit_buttons(avail: i32, n: i32, max: i32, min: i32, overflow_w: i32, gap: i32) -> (i32, i32, bool) {
    let slot = (avail / n).min(max + gap);
    if slot >= min + gap {
        return (n, slot, false);
    }
    let room = avail - overflow_w;
    let count = (room / (min + gap)).max(0);
    if count == 0 {
        return (0, 0, true);
    }
    (count, (room / count).min(max + gap), true)
}

// ---------------------------------------------------------------- window

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    None,
    Launcher,
    Task(usize),
    Overflow,
    Mem,
    Clock,
    Empty,
}

struct Palette {
    bg: Gdi,
    button: Gdi,
    hover: Gdi,
    active: Gdi,
    accent: Gdi,
    flash: Gdi,
    fg: Color,
    dim: Color,
}

pub struct Taskbar {
    pub hwnd: HWND,
    pub dpi: u32,
    pub rect: RECT,
    pub appbar: bool,
    pub layout: Layout,
    pub visible_tasks: usize,
    font: Gdi,
    pal: Palette,
    hover: Hit,
    pressed: Hit,
    tracking: bool,
    pub clock_text: String,
    pub mem_text: String,
    clock_seconds: bool,
}

fn blend(a: Color, b: Color, t: f32) -> Color {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b) }
}

fn palette(cfg: &Config) -> Palette {
    Palette {
        bg: win::solid_brush(cfg.taskbar_background),
        button: win::solid_brush(cfg.taskbar_button),
        hover: win::solid_brush(blend(cfg.taskbar_button, cfg.taskbar_foreground, 0.10)),
        active: win::solid_brush(cfg.taskbar_active),
        accent: win::solid_brush(cfg.taskbar_accent),
        flash: win::solid_brush(cfg.taskbar_flash),
        fg: cfg.taskbar_foreground,
        dim: blend(cfg.taskbar_foreground, cfg.taskbar_background, 0.45),
    }
}

impl Taskbar {
    pub fn create(hinst: HINSTANCE, cfg: &Config) -> windows::core::Result<Taskbar> {
        // SAFETY: class registration / window creation with static strings.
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
                // NOACTIVATE: clicking the bar never steals focus from the app,
                // so "is this window active?" stays answerable at click time.
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                CLASS,
                windows::core::w!("Liminal Taskbar"),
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
            let dpi = GetDpiForWindow(hwnd).max(96);
            Ok(Taskbar {
                hwnd,
                dpi,
                rect: RECT::default(),
                appbar: false,
                layout: Layout::default(),
                visible_tasks: 0,
                font: win::create_font(&cfg.font_family, cfg.font_size, dpi, false),
                pal: palette(cfg),
                hover: Hit::None,
                pressed: Hit::None,
                tracking: false,
                clock_text: String::new(),
                mem_text: String::new(),
                clock_seconds: crate::clock::has_seconds(&cfg.clock_format),
            })
        }
    }

    pub fn apply_config(&mut self, cfg: &Config) {
        self.font = win::create_font(&cfg.font_family, cfg.font_size, self.dpi, false);
        self.pal = palette(cfg);
        self.clock_seconds = crate::clock::has_seconds(&cfg.clock_format);
        self.invalidate();
    }

    pub fn invalidate(&self) {
        // SAFETY: our own window; asynchronous.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Refreshes clock and memory text (called by the clock timer and on events).
    pub fn update_status(&mut self, cfg: &Config) {
        let t = crate::clock::now();
        let clock = crate::clock::format(&cfg.clock_format, &t, &crate::clock::LocaleNames);
        let mem = if cfg.show_memory { crate::sysinfo::status_text() } else { String::new() };
        if clock != self.clock_text || mem != self.mem_text {
            self.clock_text = clock;
            self.mem_text = mem;
            self.invalidate();
        }
    }

    /// Arms a one-shot timer for the next minute (or second) boundary, with
    /// coalescing tolerance so the system can batch the wake-up.
    pub fn schedule_clock(&mut self, cfg: &Config) {
        let t = crate::clock::now();
        let ms = crate::clock::ms_until_next_tick(&t, crate::clock::has_seconds(&cfg.clock_format));
        let tolerance = if self.clock_seconds { 50 } else { 500 };
        // SAFETY: our own window; replaces any existing timer with the same id.
        unsafe {
            SetCoalescableTimer(Some(self.hwnd), TIMER_CLOCK, ms, None, tolerance);
        }
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        let l = &self.layout;
        if l.launcher.is_some_and(|r| r.contains(x, y)) {
            return Hit::Launcher;
        }
        if let Some(i) = l.tasks.iter().position(|r| r.contains(x, y)) {
            return Hit::Task(i);
        }
        if l.overflow.is_some_and(|r| r.contains(x, y)) {
            return Hit::Overflow;
        }
        if l.mem.is_some_and(|r| r.contains(x, y)) {
            return Hit::Mem;
        }
        if l.clock.is_some_and(|r| r.contains(x, y)) {
            return Hit::Clock;
        }
        Hit::Empty
    }

    /// Screen rectangle of the button for `h` (for HSHELL_GETMINRECT).
    pub fn button_screen_rect(&self, index: usize) -> Option<RECT> {
        let r = self.layout.tasks.get(index)?;
        Some(RECT {
            left: self.rect.left + r.l,
            top: self.rect.top + r.t,
            right: self.rect.left + r.r,
            bottom: self.rect.top + r.b,
        })
    }

    fn paint(&mut self, hwnd: HWND, cfg: &Config, tasks: &crate::tasks::TaskList) {
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: BeginPaint/EndPaint pair; every object selected into the back
        // buffer is restored before the buffer is dropped.
        unsafe {
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let (w, h) = (win::rect_w(&rc), win::rect_h(&rc));
            if let Some(bb) = win::BackBuffer::new(hdc, w, h) {
                let dc = bb.dc;
                let old_font = SelectObject(dc, self.font.0);
                SetBkMode(dc, TRANSPARENT);
                let s = |v: i32| win::scale(v, self.dpi);
                let horizontal = cfg.taskbar_position.is_horizontal();

                let clock_w: Vec<u16> = self.clock_text.encode_utf16().collect();
                let mem_w: Vec<u16> = self.mem_text.encode_utf16().collect();
                let (cw, _) = win::text_extent(dc, &clock_w);
                let (mw, _) = if mem_w.is_empty() { (0, 0) } else { win::text_extent(dc, &mem_w) };
                self.layout = layout(&LayoutInput {
                    w,
                    h,
                    horizontal,
                    n_tasks: tasks.items.len(),
                    gap: s(2),
                    mem_extent: if mem_w.is_empty() { 0 } else { mw + s(16) },
                    clock_extent: cw + s(16),
                    btn_max: s(cfg.taskbar_button_max_width),
                    btn_min: s(44),
                    row: s(cfg.taskbar_size.min(32)),
                });
                self.visible_tasks = self.layout.tasks.len();

                win::fill(dc, &rc, &self.pal.bg);

                if let Some(r) = self.layout.launcher {
                    if self.hover == Hit::Launcher {
                        win::fill(dc, &r.rect(), &self.pal.hover);
                    }
                    // Three-bar glyph, drawn with rectangles: crisp at any DPI.
                    let bar_w = (r.r - r.l).min(r.b - r.t) * 2 / 5;
                    let thick = s(2).max(1);
                    let cx = (r.l + r.r) / 2;
                    let cy = (r.t + r.b) / 2;
                    for k in -1..=1 {
                        let y = cy + k * thick * 3 - thick / 2;
                        let bar = RECT { left: cx - bar_w / 2, top: y, right: cx + bar_w / 2, bottom: y + thick };
                        win::fill(dc, &bar, &self.pal.accent);
                    }
                }

                for (i, r) in self.layout.tasks.iter().enumerate() {
                    let t = &tasks.items[i];
                    let is_active = t.hwnd == tasks.active && !t.minimized;
                    let bg = if t.flashing {
                        &self.pal.flash
                    } else if is_active {
                        &self.pal.active
                    } else if self.hover == Hit::Task(i) {
                        &self.pal.hover
                    } else {
                        &self.pal.button
                    };
                    win::fill(dc, &r.rect(), bg);
                    if is_active {
                        let a = match cfg.taskbar_position {
                            Edge::Bottom => RECT { left: r.l, top: r.b - s(2), right: r.r, bottom: r.b },
                            Edge::Top => RECT { left: r.l, top: r.t, right: r.r, bottom: r.t + s(2) },
                            Edge::Left => RECT { left: r.l, top: r.t, right: r.l + s(2), bottom: r.b },
                            Edge::Right => RECT { left: r.r - s(2), top: r.t, right: r.r, bottom: r.b },
                        };
                        win::fill(dc, &a, &self.pal.accent);
                    }
                    let icon = s(16);
                    let mut text_left = r.l + s(6);
                    if t.icon != 0 && r.r - r.l > icon + s(8) {
                        let iy = r.t + (r.b - r.t - icon) / 2;
                        let _ = DrawIconEx(dc, r.l + s(6), iy, HICON(t.icon as *mut _), icon, icon, 0, None, DI_NORMAL);
                        text_left += icon + s(6);
                    }
                    let color = if t.minimized { self.pal.dim } else { self.pal.fg };
                    SetTextColor(dc, COLORREF(color.colorref()));
                    if r.r - text_left > s(8) {
                        let tr = RECT { left: text_left, top: r.t, right: r.r - s(4), bottom: r.b };
                        win::draw_text(dc, &t.title, tr, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS);
                    }
                }

                if let Some(r) = self.layout.overflow {
                    win::fill(dc, &r.rect(), if self.hover == Hit::Overflow { &self.pal.hover } else { &self.pal.button });
                    SetTextColor(dc, COLORREF(self.pal.fg.colorref()));
                    let hidden = tasks.items.len() - self.visible_tasks;
                    win::draw_text(dc, &format!("+{hidden}"), r.rect(), DT_SINGLELINE | DT_VCENTER | DT_CENTER);
                }
                if let Some(r) = self.layout.mem {
                    SetTextColor(dc, COLORREF(self.pal.dim.colorref()));
                    win::draw_text(dc, &self.mem_text, r.rect(), DT_SINGLELINE | DT_VCENTER | DT_CENTER);
                }
                if let Some(r) = self.layout.clock {
                    SetTextColor(dc, COLORREF(self.pal.fg.colorref()));
                    win::draw_text(dc, &self.clock_text, r.rect(), DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
                }
                SelectObject(dc, old_font);
                bb.blit(hdc, 0, 0);
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

/// Small icon registered with a window's class (fallback when WM_GETICON fails).
pub fn class_icon(h: HWND) -> isize {
    // SAFETY: GetClassLongPtrW accepts any HWND; the icon is owned by the class.
    unsafe {
        let i = GetClassLongPtrW(h, GCLP_HICONSM);
        if i != 0 {
            return i as isize;
        }
        GetClassLongPtrW(h, GCLP_HICON) as isize
    }
}

/// Effect: compute the taskbar rectangle on the primary monitor and apply it.
/// Preview mode negotiates with Explorer through the appbar protocol; shell
/// mode sets the work area itself.
pub fn place() {
    let Some((hwnd, edge, size_logical, mode, appbar, fullscreen)) =
        app::with(|a| (a.taskbar.hwnd, a.cfg.taskbar_position, a.cfg.taskbar_size, a.mode, a.taskbar.appbar, a.fullscreen))
    else {
        return;
    };
    let mon = win::primary_monitor();
    // SAFETY: GetDpiForWindow on our own window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let thick = win::scale(size_logical, dpi);
    let m = mon.rect;
    let mut r = match edge {
        Edge::Bottom => RECT { left: m.left, top: m.bottom - thick, right: m.right, bottom: m.bottom },
        Edge::Top => RECT { left: m.left, top: m.top, right: m.right, bottom: m.top + thick },
        Edge::Left => RECT { left: m.left, top: m.top, right: m.left + thick, bottom: m.bottom },
        Edge::Right => RECT { left: m.right - thick, top: m.top, right: m.right, bottom: m.bottom },
    };
    if appbar {
        r = crate::shell::appbar_set_pos(hwnd, edge, r, thick);
    }
    // SAFETY: our own window, outside any state borrow.
    unsafe {
        // Keep the z-order chosen by apply_zorder while a fullscreen app runs.
        let z = if fullscreen != 0 { SWP_NOZORDER } else { SET_WINDOW_POS_FLAGS(0) };
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top, win::rect_w(&r), win::rect_h(&r), SWP_NOACTIVATE | z);
    }
    if mode == Mode::Shell {
        let mut work = m;
        match edge {
            Edge::Bottom => work.bottom = r.top,
            Edge::Top => work.top = r.bottom,
            Edge::Left => work.left = r.right,
            Edge::Right => work.right = r.left,
        }
        crate::shell::set_work_area(work);
    }
    app::with(|a| {
        if a.taskbar.dpi != dpi {
            a.taskbar.dpi = dpi;
            a.taskbar.font = win::create_font(&a.cfg.font_family, a.cfg.font_size, dpi, false);
        }
        a.taskbar.rect = r;
        a.taskbar.invalidate();
    });
    crate::log!("taskbar placed {:?} (dpi {dpi})", r);
}

/// Effect: topmost normally; behind the foreground window while a fullscreen
/// application runs on the taskbar's monitor.
pub fn apply_zorder() {
    let Some((hwnd, fullscreen)) = app::with(|a| (a.taskbar.hwnd, a.fullscreen)) else { return };
    // SAFETY: our own window.
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let fs = crate::tasks::hwnd(fullscreen);
        if fullscreen != 0 && IsWindow(Some(fs)).as_bool() {
            // Leave the topmost band, then sit directly behind the fullscreen window.
            let a = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
            let b = SetWindowPos(hwnd, Some(fs), 0, 0, 0, 0, flags);
            crate::log!("taskbar: behind fullscreen {fullscreen:#x}: notopmost {:?} insert-after {:?}", a.is_ok(), b.is_ok());
        } else {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    }
}

fn point_of(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xffff) as i16 as i32, ((lp.0 >> 16) & 0xffff) as i16 as i32)
}

fn screen_point(hwnd: HWND, x: i32, y: i32) -> POINT {
    let mut pt = POINT { x, y };
    // SAFETY: our own window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }
    pt
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Registered messages first (their ids are not constants). Only ids in
    // the registered range (0xC000..=0xFFFF) look at the state: messages that
    // Windows sends back synchronously while the state is borrowed
    // (WM_ERASEBKGND from BeginPaint, WM_SETTINGCHANGE broadcasts) must not.
    let registered = if msg >= 0xC000 { app::with(|a| (a.msg_shellhook, a.msg_command)) } else { None };
    if let Some((shellhook, command)) = registered {
        if msg == shellhook && msg != 0 {
            let code = wp.0 as u32;
            if code == windows::Win32::UI::WindowsAndMessaging::HSHELL_GETMINRECT {
                // lParam points to a SHELLHOOKINFO copied into our process.
                // SAFETY: documented layout {HWND hwnd; RECT rc;} for this code.
                let info = unsafe { &mut *(lp.0 as *mut SHELLHOOKINFO) };
                let target = info.hwnd.0 as Hwnd;
                let rect = app::with(|a| {
                    let i = a.tasks.items.iter().position(|t| t.hwnd == target)?;
                    a.taskbar.button_screen_rect(i)
                })
                .flatten();
                return match rect {
                    Some(r) => {
                        info.rc = r;
                        LRESULT(1)
                    }
                    None => LRESULT(0),
                };
            }
            // Undocumented HSHELL_FULLSCREENENTER (53) / EXIT (54): re-check.
            let r = if code == 53 || code == 54 {
                app::with(|a| {
                    // SAFETY: no preconditions.
                    let fg = unsafe { GetForegroundWindow() };
                    a.check_fullscreen(fg.0 as Hwnd);
                    LRESULT(0)
                })
            } else {
                app::with(|a| a.on_shellhook(code, lp.0))
            };
            return r.unwrap_or(LRESULT(0));
        }
        if msg == command && msg != 0 {
            match wp.0 {
                // In shell mode exit with 1: winlogon's AutoRestartShell does
                // not relaunch a shell that exits with 1 (no watchdog case).
                app::CMD_QUIT => {
                    let shell = app::with(|a| a.mode == Mode::Shell).unwrap_or(false);
                    app::post(Effect::Quit(if shell { app::EXIT_SHELL_QUIT } else { app::EXIT_OK }))
                }
                app::CMD_RESTART => app::post(Effect::Quit(app::EXIT_RESTART)),
                app::CMD_TOGGLE_LAUNCHER => app::post(Effect::ToggleLauncher),
                app::CMD_RELOAD => app::post(Effect::Reload),
                app::CMD_DUMP => {
                    app::with(|a| a.dump_state());
                }
                _ => {}
            }
            return LRESULT(1);
        }
    }

    match msg {
        WM_PAINT => {
            let done = app::with(|a| {
                let tasks = std::mem::take(&mut a.tasks);
                a.taskbar.paint(hwnd, &a.cfg, &tasks);
                a.tasks = tasks;
            });
            if done.is_none() {
                // SAFETY: our own window.
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = point_of(lp);
            app::with(|a| {
                let tb = &mut a.taskbar;
                if !tb.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: valid struct; our own window.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    tb.tracking = true;
                }
                let h = tb.hit(x, y);
                if h != tb.hover {
                    tb.hover = h;
                    tb.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            app::with(|a| {
                a.taskbar.tracking = false;
                if a.taskbar.hover != Hit::None {
                    a.taskbar.hover = Hit::None;
                    a.taskbar.invalidate();
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point_of(lp);
            app::with(|a| a.taskbar.pressed = a.taskbar.hit(x, y));
            // SAFETY: capture on our own window.
            unsafe {
                SetCapture(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            // SAFETY: releasing our own capture.
            unsafe {
                let _ = ReleaseCapture();
            }
            let (x, y) = point_of(lp);
            let pt = screen_point(hwnd, x, y);
            app::with(|a| {
                let h = a.taskbar.hit(x, y);
                let pressed = std::mem::replace(&mut a.taskbar.pressed, Hit::None);
                if h != pressed {
                    return;
                }
                match h {
                    Hit::Launcher => a.effects.push(Effect::ToggleLauncher),
                    Hit::Task(i) => {
                        if let Some(t) = a.tasks.items.get(i) {
                            a.effects.push(Effect::TaskClick(t.hwnd));
                        }
                    }
                    Hit::Overflow => a.effects.push(Effect::OverflowMenu(pt)),
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            // Middle click closes the window (like a browser tab).
            let (x, y) = point_of(lp);
            app::with(|a| {
                if let Hit::Task(i) = a.taskbar.hit(x, y) {
                    if let Some(t) = a.tasks.items.get(i) {
                        a.effects.push(Effect::Close(t.hwnd));
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = point_of(lp);
            let pt = screen_point(hwnd, x, y);
            app::with(|a| match a.taskbar.hit(x, y) {
                Hit::Task(i) => {
                    if let Some(t) = a.tasks.items.get(i) {
                        a.effects.push(Effect::TaskMenu(t.hwnd, pt));
                    }
                }
                _ => a.effects.push(Effect::TaskbarMenu(pt)),
            });
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_CLOCK => {
            app::with(|a| {
                a.taskbar.update_status(&a.cfg);
                a.taskbar.schedule_clock(&a.cfg);
            });
            LRESULT(0)
        }
        WM_TIMECHANGE => {
            app::with(|a| {
                a.taskbar.update_status(&a.cfg);
                a.taskbar.schedule_clock(&a.cfg);
            });
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            // Resume: the clock and the window list may be stale.
            if wp.0 as u32 == windows::Win32::UI::WindowsAndMessaging::PBT_APMRESUMEAUTOMATIC {
                app::with(|a| {
                    a.taskbar.update_status(&a.cfg);
                    a.taskbar.schedule_clock(&a.cfg);
                    a.resync_tasks();
                });
            }
            LRESULT(1)
        }
        WM_HOTKEY => {
            match wp.0 as i32 {
                app::HOTKEY_LAUNCHER => app::post(Effect::ToggleLauncher),
                app::HOTKEY_RUN => app::post(Effect::ShowLauncher { command: true }),
                _ => {}
            }
            LRESULT(0)
        }
        WM_SYSCOMMAND if (wp.0 & 0xfff0) as u32 == SC_TASKLIST => {
            // Sent by the system to the taskman window for the Windows key / Ctrl+Esc.
            app::post(Effect::ToggleLauncher);
            LRESULT(0)
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            app::post(Effect::PlaceTaskbar);
            app::post(Effect::PlaceDesktop);
            LRESULT(0)
        }
        // Work-area changes are not handled here: in preview mode Explorer
        // notifies appbars with ABN_POSCHANGED (reacting to WM_SETTINGCHANGE
        // as well would re-negotiate in a loop with our own SETPOS).
        m if m == app::WM_APP_APPBAR => {
            match wp.0 as u32 {
                windows::Win32::UI::Shell::ABN_POSCHANGED => app::post(Effect::PlaceTaskbar),
                windows::Win32::UI::Shell::ABN_FULLSCREENAPP => {
                    app::with(|a| {
                        // SAFETY: no preconditions.
                        let fg = unsafe { GetForegroundWindow() };
                        a.check_fullscreen(fg.0 as Hwnd);
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        m if m == app::WM_APP_STARTUP => {
            crate::shell::run_startup_apps_if_needed();
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wp.0 != 0 {
                crate::log!("session ending");
                app::post(Effect::Quit(app::EXIT_OK));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            app::post(Effect::Quit(app::EXIT_OK));
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn input(n: usize) -> LayoutInput {
        LayoutInput { w: 1000, h: 30, horizontal: true, n_tasks: n, gap: 2, mem_extent: 100, clock_extent: 60, btn_max: 200, btn_min: 44, row: 30 }
    }

    #[test]
    fn horizontal_basic() {
        let l = layout(&input(3));
        assert_eq!(l.launcher, Some(R { l: 0, t: 0, r: 30, b: 30 }));
        assert_eq!(l.clock, Some(R { l: 940, t: 0, r: 1000, b: 30 }));
        assert_eq!(l.mem, Some(R { l: 840, t: 0, r: 940, b: 30 }));
        assert_eq!(l.tasks.len(), 3);
        assert_eq!(l.tasks[0].l, 32);
        assert_eq!(l.tasks[0].r - l.tasks[0].l, 200); // capped at max
        assert!(l.overflow.is_none());
        // buttons never overlap the memory indicator
        assert!(l.tasks.iter().all(|r| r.r <= 838));
    }

    #[test]
    fn horizontal_shrinks_then_overflows() {
        let l = layout(&input(10)); // avail = 838-32 = 806 -> 80 per slot
        assert_eq!(l.tasks.len(), 10);
        assert!(l.overflow.is_none());
        assert_eq!(l.tasks[0].r - l.tasks[0].l, 78);
        let l = layout(&input(40));
        assert!(l.overflow.is_some());
        assert!(l.tasks.len() < 40 && !l.tasks.is_empty());
        let o = l.overflow.unwrap();
        assert!(o.r <= 838, "overflow button inside task area: {o:?}");
        assert!(l.tasks.iter().all(|r| r.r - r.l >= 44));
    }

    #[test]
    fn vertical_layout() {
        let i = LayoutInput { w: 160, h: 600, horizontal: false, n_tasks: 30, gap: 2, mem_extent: 1, clock_extent: 60, btn_max: 200, btn_min: 44, row: 28 };
        let l = layout(&i);
        assert_eq!(l.launcher, Some(R { l: 0, t: 0, r: 160, b: 28 }));
        assert_eq!(l.clock, Some(R { l: 0, t: 572, r: 160, b: 600 }));
        assert_eq!(l.mem, Some(R { l: 0, t: 544, r: 160, b: 572 }));
        assert!(l.overflow.is_some());
        let last = l.overflow.unwrap();
        assert!(last.b <= 542);
    }

    #[test]
    fn no_tasks_no_mem() {
        let mut i = input(0);
        i.mem_extent = 0;
        let l = layout(&i);
        assert!(l.tasks.is_empty() && l.overflow.is_none() && l.mem.is_none());
    }

    #[test]
    fn tiny_bar_does_not_panic() {
        let i = LayoutInput { w: 50, h: 30, horizontal: true, n_tasks: 5, gap: 2, mem_extent: 40, clock_extent: 40, btn_max: 200, btn_min: 44, row: 30 };
        let l = layout(&i);
        assert!(l.tasks.is_empty());
    }
}
