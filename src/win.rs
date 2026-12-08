//! Small Win32 helpers: UTF-16 strings, RAII owners for GDI objects and kernel
//! handles, DPI scaling, monitor geometry.
//!
//! Every `unsafe` block here wraps a single API call whose preconditions are
//! met locally (valid pointers to stack/heap buffers we own, handles we own).

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;

/// UTF-16, NUL-terminated copy of `s` (for passing to W APIs).
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn wide_os(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// String from a UTF-16 buffer, stopping at the first NUL. Invalid surrogates
/// become U+FFFD rather than failing (window titles can contain anything).
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

pub fn pcwstr(v: &[u16]) -> PCWSTR {
    debug_assert_eq!(v.last(), Some(&0), "PCWSTR must be NUL-terminated");
    PCWSTR(v.as_ptr())
}

/// Owner of a GDI object (font, brush, bitmap, pen); deleted on drop.
pub struct Gdi(pub HGDIOBJ);

impl Gdi {
    pub fn font(&self) -> HFONT {
        HFONT(self.0 .0)
    }
    pub fn brush(&self) -> HBRUSH {
        HBRUSH(self.0 .0)
    }
    pub fn bitmap(&self) -> HBITMAP {
        HBITMAP(self.0 .0)
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: we own the object and it is not selected into a DC
            // (callers restore DC selections before dropping).
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
}

pub fn solid_brush(c: crate::config::Color) -> Gdi {
    // SAFETY: plain value argument.
    Gdi(unsafe { CreateSolidBrush(windows::Win32::Foundation::COLORREF(c.colorref())) }.into())
}

pub fn create_font(family: &str, size_pt: i32, dpi: u32, bold: bool) -> Gdi {
    let mut lf = LOGFONTW {
        lfHeight: -mul_div(size_pt, dpi as i32, 72),
        lfWeight: if bold { FW_SEMIBOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
        lfCharSet: DEFAULT_CHARSET,
        lfOutPrecision: OUT_DEFAULT_PRECIS,
        lfClipPrecision: CLIP_DEFAULT_PRECIS,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    // Config validation guarantees < 32 UTF-16 units; truncate defensively anyway.
    for (dst, src) in lf.lfFaceName.iter_mut().take(31).zip(family.encode_utf16()) {
        *dst = src;
    }
    // SAFETY: lf is a valid LOGFONTW on our stack.
    Gdi(unsafe { CreateFontIndirectW(&lf) }.into())
}

/// Owner of a kernel handle; closed on drop.
pub struct Handle(pub HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            // SAFETY: we own the handle.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

/// Off-screen buffer for flicker-free painting: draw into `dc`, then `blit`.
pub struct BackBuffer {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}

impl BackBuffer {
    pub fn new(target: HDC, w: i32, h: i32) -> Option<Self> {
        // SAFETY: target is a valid DC for the duration of the paint cycle.
        unsafe {
            let dc = CreateCompatibleDC(Some(target));
            if dc.is_invalid() {
                return None;
            }
            let bmp = CreateCompatibleBitmap(target, w.max(1), h.max(1));
            if bmp.is_invalid() {
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp.into());
            Some(BackBuffer { dc, bmp, old, w, h })
        }
    }

    pub fn blit(&self, target: HDC, x: i32, y: i32) {
        // SAFETY: both DCs valid; sizes are ours.
        unsafe {
            let _ = BitBlt(target, x, y, self.w, self.h, Some(self.dc), 0, 0, SRCCOPY);
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        // SAFETY: restore the original bitmap before deleting ours.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    ((a as i64 * b as i64 + (c as i64 / 2)) / c as i64) as i32
}

pub fn scale(v: i32, dpi: u32) -> i32 {
    mul_div(v, dpi as i32, 96)
}

pub fn rect_w(r: &RECT) -> i32 {
    r.right - r.left
}

pub fn rect_h(r: &RECT) -> i32 {
    r.bottom - r.top
}

pub fn rect_contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

#[derive(Debug, Clone, Copy)]
pub struct MonitorGeom {
    pub handle: HMONITOR,
    pub rect: RECT,
    pub work: RECT,
}

pub fn primary_monitor() -> MonitorGeom {
    // SAFETY: MONITORINFO is on our stack with cbSize set.
    unsafe {
        let h = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        monitor_geom(h)
    }
}

pub fn monitor_of_window(hwnd: HWND) -> MonitorGeom {
    // SAFETY: as above; MonitorFromWindow accepts any HWND value.
    unsafe { monitor_geom(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) }
}

pub fn monitor_geom(h: HMONITOR) -> MonitorGeom {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: mi is valid, cbSize set.
    unsafe {
        let _ = GetMonitorInfoW(h, &mut mi);
    }
    MonitorGeom { handle: h, rect: mi.rcMonitor, work: mi.rcWork }
}

pub fn monitors() -> Vec<MonitorGeom> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, data: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {
        // SAFETY: data is the &mut Vec passed below, alive for the call.
        let v = unsafe { &mut *(data.0 as *mut Vec<MonitorGeom>) };
        v.push(monitor_geom(h));
        true.into()
    }
    let mut v: Vec<MonitorGeom> = Vec::new();
    // SAFETY: callback only runs during this call; pointer stays valid.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), windows::Win32::Foundation::LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Text width/height of `s` in the font currently selected into `dc`.
pub fn text_extent(dc: HDC, s: &[u16]) -> (i32, i32) {
    let mut sz = windows::Win32::Foundation::SIZE::default();
    // SAFETY: s is a valid slice, sz on stack.
    unsafe {
        let _ = GetTextExtentPoint32W(dc, s, &mut sz);
    }
    (sz.cx, sz.cy)
}

pub fn draw_text(dc: HDC, s: &str, r: RECT, flags: DRAW_TEXT_FORMAT) {
    let mut buf: Vec<u16> = s.encode_utf16().collect();
    let mut r = r;
    // SAFETY: buf is an owned mutable buffer (DT_END_ELLIPSIS may write without DT_MODIFYSTRING? no: only with DT_MODIFYSTRING, which we never pass).
    unsafe {
        DrawTextW(dc, &mut buf, &mut r, flags | DT_NOPREFIX);
    }
}

pub fn fill(dc: HDC, r: &RECT, brush: &Gdi) {
    // SAFETY: valid DC and brush.
    unsafe {
        FillRect(dc, r, brush.brush());
    }
}

/// Quotes one argument following the MSVCRT/CommandLineToArgvW rules.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat('\\').take(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat('\\').take(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat('\\').take(backslashes * 2));
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip() {
        let s = "Città - \u{1F600} \"q\"";
        let w = wide(s);
        assert_eq!(*w.last().unwrap(), 0);
        assert_eq!(from_wide(&w), s);
        assert_eq!(from_wide(&[0x41, 0xD800, 0x42, 0]), "A\u{FFFD}B");
    }

    #[test]
    fn quoting_matches_argv_rules() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), "\"\"");
        assert_eq!(quote_arg("C:\\Program Files\\x"), "\"C:\\Program Files\\x\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg("C:\\dir with space\\"), "\"C:\\dir with space\\\\\"");
        assert_eq!(quote_arg("back\\\\\"q"), "\"back\\\\\\\\\\\"q\"");
    }

    #[test]
    fn muldiv_rounds() {
        assert_eq!(scale(30, 96), 30);
        assert_eq!(scale(30, 144), 45);
        assert_eq!(scale(30, 120), 38);
        assert_eq!(mul_div(9, 96, 72), 12);
    }
}
