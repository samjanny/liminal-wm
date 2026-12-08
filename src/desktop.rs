//! The desktop window: background colour or wallpaper, context menu, always
//! at the bottom of the z-order.
//!
//! One window spans the virtual screen (all monitors). In shell mode it is
//! registered with SetShellWindow (configurable, see shell.rs); in preview mode
//! it sits directly above Explorer's own desktop (Progman) so Explorer stays
//! untouched underneath.

use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::app::{self, Effect, Mode};
use crate::config::{Config, Wallpaper};
use crate::win::{self, Gdi};

pub const CLASS: windows::core::PCWSTR = windows::core::w!("LiminalDesktop");

/// Read by the window procedure without borrowing the app state, because
/// WM_WINDOWPOSCHANGING can arrive while the state is borrowed elsewhere.
static SHELL_MODE: AtomicBool = AtomicBool::new(false);

pub struct Desktop {
    pub hwnd: HWND,
    bg: Gdi,
    wallpaper: Wallpaper,
    cfg_snapshot: (Wallpaper, crate::config::WallpaperMode, crate::config::Color),
    /// Wallpaper scaled per distinct monitor size: (w, h, bitmap).
    cache: Vec<(i32, i32, Gdi)>,
}

impl Desktop {
    pub fn create(hinst: HINSTANCE, cfg: &Config, mode: Mode) -> windows::core::Result<Desktop> {
        SHELL_MODE.store(mode == Mode::Shell, Ordering::Relaxed);
        // SAFETY: class registration and window creation with valid static strings.
        unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                // TOOLWINDOW: not in Alt+Tab; NOREDIRECTION is not used (GDI paints need the bitmap).
                WS_EX_TOOLWINDOW,
                CLASS,
                windows::core::w!("Liminal Desktop"),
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
            Ok(Desktop {
                hwnd,
                bg: win::solid_brush(cfg.desktop_background),
                wallpaper: cfg.wallpaper.clone(),
                cfg_snapshot: (cfg.wallpaper.clone(), cfg.wallpaper_mode, cfg.desktop_background),
                cache: Vec::new(),
            })
        }
    }

    pub fn apply_config(&mut self, cfg: &Config) {
        let snap = (cfg.wallpaper.clone(), cfg.wallpaper_mode, cfg.desktop_background);
        if snap != self.cfg_snapshot {
            self.cache.clear();
            self.cfg_snapshot = snap;
        }
        self.bg = win::solid_brush(cfg.desktop_background);
        self.wallpaper = cfg.wallpaper.clone();
        // SAFETY: our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Builds the scaled wallpaper bitmaps for the current monitor sizes.
    fn ensure_wallpapers(&mut self) {
        let Wallpaper::File(path) = &self.wallpaper else { return };
        let (_, mode, bg) = self.cfg_snapshot.clone();
        for m in win::monitors() {
            let (w, h) = (win::rect_w(&m.rect), win::rect_h(&m.rect));
            if self.cache.iter().any(|(cw, ch, _)| *cw == w && *ch == h) {
                continue;
            }
            match crate::wallpaper::load(path, w, h, mode, bg) {
                Ok(bmp) => self.cache.push((w, h, bmp)),
                Err(e) => {
                    crate::log!("wallpaper {}: {e}", path.display());
                    self.wallpaper = Wallpaper::None;
                    return;
                }
            }
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        self.ensure_wallpapers();
        let mut ps = PAINTSTRUCT::default();
        // SAFETY: BeginPaint/EndPaint pair on our own window; all GDI objects
        // created here are released before returning.
        unsafe {
            let hdc = BeginPaint(hwnd, &mut ps);
            match &self.wallpaper {
                Wallpaper::System => {
                    win::fill(hdc, &ps.rcPaint, &self.bg);
                    // The system already holds this wallpaper in session memory.
                    let _ = PaintDesktop(hdc);
                }
                Wallpaper::File(_) => {
                    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
                    let mem = CreateCompatibleDC(Some(hdc));
                    for m in win::monitors() {
                        let (w, h) = (win::rect_w(&m.rect), win::rect_h(&m.rect));
                        let (x, y) = (m.rect.left - vx, m.rect.top - vy);
                        if let Some((_, _, bmp)) = self.cache.iter().find(|(cw, ch, _)| *cw == w && *ch == h) {
                            let old = SelectObject(mem, bmp.0);
                            let _ = BitBlt(hdc, x, y, w, h, Some(mem), 0, 0, SRCCOPY);
                            SelectObject(mem, old);
                        } else {
                            win::fill(hdc, &RECT { left: x, top: y, right: x + w, bottom: y + h }, &self.bg);
                        }
                    }
                    let _ = DeleteDC(mem);
                }
                Wallpaper::None => win::fill(hdc, &ps.rcPaint, &self.bg),
            }
            let _ = EndPaint(hwnd, &ps);
        }
    }
}

/// Effect: size the desktop to the virtual screen and push it to the bottom.
pub fn place() {
    let Some(hwnd) = app::with(|a| a.desktop.hwnd) else { return };
    // SAFETY: our own window; called outside any state borrow.
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let after = insert_after(hwnd).unwrap_or(HWND_BOTTOM);
        let _ = SetWindowPos(hwnd, Some(after), x, y, w, h, SWP_NOACTIVATE);
        crate::log!(
            "desktop placed {x},{y} {w}x{h}; below: {:?}",
            GetWindow(hwnd, GW_HWNDNEXT).map(|n| crate::tasks::class_of(n)).unwrap_or_default()
        );
    }
}

/// Where the desktop belongs in the z-order. `None` = already there.
/// Shell mode: the very bottom. Preview mode: directly above Explorer's
/// desktop window (otherwise Progman would cover us).
fn insert_after(me: HWND) -> Option<HWND> {
    if SHELL_MODE.load(Ordering::Relaxed) {
        return Some(HWND_BOTTOM);
    }
    // SAFETY: z-order queries on arbitrary windows.
    unsafe {
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return Some(HWND_BOTTOM);
        }
        let above_shell = GetWindow(shell, GW_HWNDPREV).ok()?;
        if above_shell == me {
            None
        } else {
            Some(above_shell)
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            if app::with(|a| a.desktop.paint(hwnd)).is_none() {
                // Not initialised yet: validate to avoid an endless WM_PAINT.
                // SAFETY: our own window.
                unsafe {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_WINDOWPOSCHANGING => {
            // Never come above other windows, whatever activates us.
            // SAFETY: lParam points to a WINDOWPOS for this message.
            let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            if !pos.flags.contains(SWP_NOZORDER) {
                match insert_after(hwnd) {
                    Some(after) => pos.hwndInsertAfter = after,
                    None => pos.flags |= SWP_NOZORDER,
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            // SAFETY: our own window.
            unsafe {
                let _ = ClientToScreen(hwnd, &mut pt);
            }
            app::post(Effect::DesktopMenu(pt));
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            app::with(|a| a.desktop.cache.clear());
            app::post(Effect::PlaceDesktop);
            app::post(Effect::PlaceTaskbar);
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            if wp.0 as u32 == SPI_SETDESKWALLPAPER.0 {
                // SAFETY: our own window.
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            // SAFETY: default handling.
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_CLOSE => LRESULT(0), // Alt+F4 on the desktop must not kill the shell
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}
