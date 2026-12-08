//! Rendering-technology probe for Liminal.
//!
//! Creates one taskbar-like window (1280x40 logical px, 12 "buttons" + clock text),
//! renders it with either GDI or Direct2D/DirectWrite, repaints it 200 times, and
//! prints resource figures measured *inside* the process:
//!
//! * time from process creation to end of first paint
//! * private bytes (commit), working set, private working set
//! * GDI / USER object counts, handle count, thread count, loaded module count
//! * average repaint time
//!
//! Usage: render-probe gdi|d2d|none
//! `none` creates the window but never paints (baseline).

use std::mem::size_of;
use std::time::Instant;

use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    None,
    Gdi,
    D2d,
}

struct State {
    mode: Mode,
    d2d: Option<D2dRes>,
    first_paint_done: bool,
    first_paint_ms: f64,
    paints: u32,
    paint_total: f64,
    start: Instant,
    labels: Vec<Vec<u16>>,
}

struct D2dRes {
    _factory: ID2D1Factory,
    target: ID2D1HwndRenderTarget,
    brush_bg: ID2D1SolidColorBrush,
    brush_btn: ID2D1SolidColorBrush,
    brush_txt: ID2D1SolidColorBrush,
    text_format: IDWriteTextFormat,
}

static mut STATE: Option<State> = None;

#[allow(static_mut_refs)]
fn state() -> &'static mut State {
    // SAFETY: single-threaded experiment; STATE is initialised before the window exists.
    unsafe { STATE.as_mut().unwrap() }
}

const W: i32 = 1280;
const H: i32 = 40;
const REPAINTS: u32 = 200;

fn main() {
    let mode = match std::env::args().nth(1).as_deref() {
        Some("gdi") => Mode::Gdi,
        Some("d2d") => Mode::D2d,
        Some("none") => Mode::None,
        _ => {
            eprintln!("usage: render-probe gdi|d2d|none");
            std::process::exit(2);
        }
    };
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let labels = (0..12)
            .map(|i| format!("Window title number {i} - Application"))
            .chain(std::iter::once("12:34".to_string()))
            .map(|s| s.encode_utf16().collect())
            .collect();
        STATE = Some(State {
            mode,
            d2d: None,
            first_paint_done: false,
            first_paint_ms: 0.0,
            paints: 0,
            paint_total: 0.0,
            start: Instant::now(),
            labels,
        });

        let hinst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("RenderProbe"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            w!("RenderProbe"),
            w!("probe"),
            WS_POPUP,
            0,
            0,
            W,
            H,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap();
        if mode == Mode::D2d {
            state().d2d = Some(create_d2d(hwnd));
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn create_d2d(hwnd: HWND) -> D2dRes {
    let factory: ID2D1Factory =
        D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
    let props = D2D1_RENDER_TARGET_PROPERTIES::default();
    let hprops = D2D1_HWND_RENDER_TARGET_PROPERTIES {
        hwnd,
        pixelSize: D2D_SIZE_U { width: W as u32, height: H as u32 },
        presentOptions: D2D1_PRESENT_OPTIONS_NONE,
    };
    let target = factory.CreateHwndRenderTarget(&props, &hprops).unwrap();
    let c = |r: f32, g: f32, b: f32| D2D1_COLOR_F { r, g, b, a: 1.0 };
    let brush_bg = target.CreateSolidColorBrush(&c(0.12, 0.12, 0.13), None).unwrap();
    let brush_btn = target.CreateSolidColorBrush(&c(0.22, 0.22, 0.24), None).unwrap();
    let brush_txt = target.CreateSolidColorBrush(&c(0.9, 0.9, 0.9), None).unwrap();
    let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
    let text_format = dw
        .CreateTextFormat(
            w!("Segoe UI"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            12.0,
            w!("en-us"),
        )
        .unwrap();
    let _ = text_format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let _ = text_format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    D2dRes { _factory: factory, target, brush_bg, brush_btn, brush_txt, text_format }
}

unsafe fn paint_gdi(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    // Double buffer, as the real taskbar would.
    let mem = CreateCompatibleDC(Some(hdc));
    let bmp = CreateCompatibleBitmap(hdc, W, H);
    let old_bmp = SelectObject(mem, bmp.into());
    let bg = CreateSolidBrush(COLORREF(0x00211f1f));
    let btn = CreateSolidBrush(COLORREF(0x003d3838));
    let font = CreateFontW(
        -16, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
        w!("Segoe UI"),
    );
    let old_font = SelectObject(mem, font.into());
    let full = RECT { left: 0, top: 0, right: W, bottom: H };
    FillRect(mem, &full, bg);
    SetBkMode(mem, TRANSPARENT);
    SetTextColor(mem, COLORREF(0x00e6e6e6));
    let st = state();
    for (i, label) in st.labels.iter().enumerate() {
        let x = 4 + i as i32 * 98;
        let mut r = RECT { left: x, top: 4, right: x + 94, bottom: H - 4 };
        if i < 12 {
            FillRect(mem, &r, btn);
        }
        r.left += 6;
        let mut buf = label.clone();
        DrawTextW(mem, &mut buf, &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    }
    let _ = BitBlt(hdc, 0, 0, W, H, Some(mem), 0, 0, SRCCOPY);
    SelectObject(mem, old_font);
    SelectObject(mem, old_bmp);
    let _ = DeleteObject(font.into());
    let _ = DeleteObject(bg.into());
    let _ = DeleteObject(btn.into());
    let _ = DeleteObject(bmp.into());
    let _ = DeleteDC(mem);
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn paint_d2d(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    BeginPaint(hwnd, &mut ps);
    let st = state();
    let d = st.d2d.as_ref().unwrap();
    d.target.BeginDraw();
    d.target.Clear(Some(&D2D1_COLOR_F { r: 0.12, g: 0.12, b: 0.13, a: 1.0 }));
    for (i, label) in st.labels.iter().enumerate() {
        let x = 4.0 + i as f32 * 98.0;
        let r = D2D_RECT_F { left: x, top: 4.0, right: x + 94.0, bottom: H as f32 - 4.0 };
        if i < 12 {
            d.target.FillRectangle(&r, &d.brush_btn);
        }
        let tr = D2D_RECT_F { left: x + 6.0, ..r };
        d.target.DrawText(
            label,
            &d.text_format,
            &tr,
            &d.brush_txt,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    let _ = &d.brush_bg;
    let _ = d.target.EndDraw(None, None);
    let _ = EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let st = state();
            let t0 = Instant::now();
            match st.mode {
                Mode::Gdi => paint_gdi(hwnd),
                Mode::D2d => paint_d2d(hwnd),
                Mode::None => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                }
            }
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            if !st.first_paint_done {
                st.first_paint_done = true;
                st.first_paint_ms = ms_since_process_creation();
                // Let the system settle, then start the repaint loop.
                SetTimer(Some(hwnd), 1, 300, None);
            } else {
                st.paints += 1;
                st.paint_total += dt;
                if st.paints < REPAINTS {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                } else {
                    report();
                    let _ = DestroyWindow(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = KillTimer(Some(hwnd), 1);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn ms_since_process_creation() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = Default::default();
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).unwrap();

        let now = windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime();
        let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        (f(now) - f(c)) as f64 / 10_000.0
    }
}

fn report() {
    let st = state();
    unsafe {
        let proc_ = GetCurrentProcess();
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        GetProcessMemoryInfo(proc_, &mut m as *mut _ as *mut PROCESS_MEMORY_COUNTERS, m.cb).unwrap();
        let gdi = GetGuiResources(proc_, GR_GDIOBJECTS);
        let user = GetGuiResources(proc_, GR_USEROBJECTS);
        let mut handles = 0u32;
        let _ = GetProcessHandleCount(proc_, &mut handles);
        let (threads, modules) = thread_and_module_count();
        let mode = match st.mode {
            Mode::Gdi => "gdi",
            Mode::D2d => "d2d",
            Mode::None => "none",
        };
        let mib = |b: usize| b as f64 / (1024.0 * 1024.0);
        println!(
            "{{\"mode\":\"{mode}\",\"first_paint_ms\":{:.1},\"avg_repaint_ms\":{:.3},\"private_bytes_mib\":{:.2},\"working_set_mib\":{:.2},\"private_ws_mib\":{:.2},\"peak_ws_mib\":{:.2},\"gdi\":{gdi},\"user\":{user},\"handles\":{handles},\"threads\":{threads},\"modules\":{modules}}}",
            st.first_paint_ms,
            st.paint_total / st.paints.max(1) as f64,
            mib(m.PrivateUsage),
            mib(m.WorkingSetSize),
            mib(m.PrivateWorkingSetSize),
            mib(m.PeakWorkingSetSize),
        );
        let _ = st.start;
    }
}

fn thread_and_module_count() -> (u32, u32) {
    unsafe {
        let pid = GetCurrentProcessId();
        let mut threads = 0;
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) {
            let mut te = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
            if Thread32First(snap, &mut te).is_ok() {
                loop {
                    if te.th32OwnerProcessID == pid {
                        threads += 1;
                    }
                    if Thread32Next(snap, &mut te).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        let mut modules = 0;
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) {
            let mut me = MODULEENTRY32W { dwSize: size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
            if Module32FirstW(snap, &mut me).is_ok() {
                loop {
                    modules += 1;
                    if Module32NextW(snap, &mut me).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        (threads, modules)
    }
}

