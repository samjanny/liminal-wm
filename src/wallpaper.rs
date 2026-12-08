//! Wallpaper decoding with WIC (Windows Imaging Component, part of Windows).
//!
//! The image is decoded once, scaled to the monitor size and kept as a single
//! 32-bit DIB section: memory cost = width * height * 4 bytes per distinct
//! monitor size (8 MiB for 1920x1080). WIC is initialised only for the
//! duration of the decode and released afterwards.

use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

use crate::config::{Color, WallpaperMode};
use crate::win::{wide_os, Gdi};

/// Placement of a `sw x sh` image in a `tw x th` target: returns the scaled
/// size and the offset of the scaled image inside the target (may be negative
/// when cropping). Pure, unit-tested.
pub fn fit(sw: u32, sh: u32, tw: i32, th: i32, mode: WallpaperMode) -> (i32, i32, i32, i32) {
    let (sw, sh) = (sw.max(1) as f64, sh.max(1) as f64);
    let (tw_f, th_f) = (tw as f64, th as f64);
    let (w, h) = match mode {
        WallpaperMode::Stretch => (tw_f, th_f),
        WallpaperMode::Center => (sw, sh),
        WallpaperMode::Fill => {
            let s = (tw_f / sw).max(th_f / sh);
            (sw * s, sh * s)
        }
        WallpaperMode::Fit => {
            let s = (tw_f / sw).min(th_f / sh);
            (sw * s, sh * s)
        }
    };
    let (w, h) = (w.round().max(1.0) as i32, h.round().max(1.0) as i32);
    (w, h, (tw - w) / 2, (th - h) / 2)
}

pub fn load(path: &Path, tw: i32, th: i32, mode: WallpaperMode, bg: Color) -> windows::core::Result<Gdi> {
    // SAFETY: COM is initialised and uninitialised on this thread around the
    // decode; all COM objects are dropped before CoUninitialize. The DIB bits
    // pointer is only written within the bounds computed below.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = (|| {
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let wpath = wide_os(path.as_os_str());
            let decoder = factory.CreateDecoderFromFilename(PCWSTR(wpath.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = decoder.GetFrame(0)?;
            let (mut sw, mut sh) = (0u32, 0u32);
            frame.GetSize(&mut sw, &mut sh)?;
            let (w, h, ox, oy) = fit(sw, sh, tw, th, mode);
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, w as u32, h as u32, WICBitmapInterpolationModeFant)?;
            let conv = factory.CreateFormatConverter()?;
            conv.Initialize(&scaler, &GUID_WICPixelFormat32bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

            // Top-down 32bpp DIB of the target size, pre-filled with the background colour.
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: tw,
                    biHeight: -th,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let owned = Gdi(bmp.into());
            let total = (tw as usize) * (th as usize) * 4;
            let buf = std::slice::from_raw_parts_mut(bits as *mut u8, total);
            for px in buf.chunks_exact_mut(4) {
                px.copy_from_slice(&[bg.b, bg.g, bg.r, 0]);
            }
            // Visible part of the scaled image, in scaled-image coordinates.
            let sx = (-ox).max(0);
            let sy = (-oy).max(0);
            let dx = ox.max(0);
            let dy = oy.max(0);
            let cw = (w - sx).min(tw - dx);
            let ch = (h - sy).min(th - dy);
            if cw > 0 && ch > 0 {
                let stride = (tw * 4) as usize;
                let start = dy as usize * stride + dx as usize * 4;
                let rect = WICRect { X: sx, Y: sy, Width: cw, Height: ch };
                conv.CopyPixels(&rect, stride as u32, &mut buf[start..])?;
            }
            GdiFlush().ok().ok();
            Ok(owned)
        })();
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_modes() {
        // 4:3 image on a 16:9 screen
        assert_eq!(fit(800, 600, 1920, 1080, WallpaperMode::Fill), (1920, 1440, 0, -180));
        assert_eq!(fit(800, 600, 1920, 1080, WallpaperMode::Fit), (1440, 1080, 240, 0));
        assert_eq!(fit(800, 600, 1920, 1080, WallpaperMode::Stretch), (1920, 1080, 0, 0));
        assert_eq!(fit(800, 600, 1920, 1080, WallpaperMode::Center), (800, 600, 560, 240));
        assert_eq!(fit(4000, 1000, 1920, 1080, WallpaperMode::Center), (4000, 1000, -1040, 40));
        assert_eq!(fit(0, 0, 10, 10, WallpaperMode::Fill), (10, 10, 0, 0));
    }
}
