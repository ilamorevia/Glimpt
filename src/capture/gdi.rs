//! GDI `BitBlt` fallback screen capture backend.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::types::{CapturedImage, RectI};

struct ScreenDcGuard(HDC);

impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = ReleaseDC(None, self.0);
            }
        }
    }
}

pub(crate) struct MemDcGuard(pub HDC);

impl Drop for MemDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

pub(crate) struct BitmapGuard(pub HBITMAP);

impl Drop for BitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 .0));
            }
        }
    }
}

pub(crate) struct SelectObjectGuard {
    pub dc: HDC,
    pub prev: HGDIOBJ,
}

impl Drop for SelectObjectGuard {
    fn drop(&mut self) {
        if !self.dc.is_invalid() && !self.prev.is_invalid() {
            unsafe {
                let _ = SelectObject(self.dc, self.prev);
            }
        }
    }
}

/// Captures the entire virtual desktop using GDI `BitBlt` into a top-down 32bpp BGRA buffer.
pub fn capture_gdi() -> Result<CapturedImage, String> {
    let origin_x = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let origin_y = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };
    capture_region_gdi(RectI::from_xywh(origin_x, origin_y, width, height))
}

/// 按虚拟桌面物理像素抓取矩形，返回自上而下的 BGRA。空选区、分配或拷贝失败返回错误。
pub fn capture_region_gdi(region: RectI) -> Result<CapturedImage, String> {
    let region = region.normalized();
    let (origin_x, origin_y) = (region.left, region.top);
    let (width, height) = (region.width(), region.height());
    if width <= 0 || height <= 0 {
        return Err(format!(
            "GDI capture region has invalid dimensions: {width}x{height}"
        ));
    }

    let width_u32 = width as u32;
    let height_u32 = height as u32;
    let byte_len = (width_u32 as usize)
        .checked_mul(height_u32 as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "GDI capture dimensions overflow buffer size".to_string())?;

    let screen_dc_raw = unsafe { GetDC(None) };
    if screen_dc_raw.is_invalid() {
        return Err("GetDC(None) failed".to_string());
    }
    let screen_dc = ScreenDcGuard(screen_dc_raw);

    let mem_dc_raw = unsafe { CreateCompatibleDC(screen_dc.0) };
    if mem_dc_raw.is_invalid() {
        return Err("CreateCompatibleDC failed".to_string());
    }
    let mem_dc = MemDcGuard(mem_dc_raw);

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // Negative height = top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: Default::default(),
    };

    let mut bits_ptr: *mut c_void = ptr::null_mut();
    let hbitmap_raw =
        unsafe { CreateDIBSection(mem_dc.0, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) }
            .map_err(|e| format!("CreateDIBSection failed: {e}"))?;

    if hbitmap_raw.is_invalid() || bits_ptr.is_null() {
        return Err("CreateDIBSection returned invalid handle or null pixel buffer".to_string());
    }
    let bitmap = BitmapGuard(hbitmap_raw);

    let prev_obj = unsafe { SelectObject(mem_dc.0, HGDIOBJ(bitmap.0 .0)) };
    if prev_obj.is_invalid() {
        return Err("SelectObject failed for DIB section".to_string());
    }
    let _select_guard = SelectObjectGuard {
        dc: mem_dc.0,
        prev: prev_obj,
    };

    unsafe {
        BitBlt(
            mem_dc.0,
            0,
            0,
            width,
            height,
            screen_dc.0,
            origin_x,
            origin_y,
            SRCCOPY | CAPTUREBLT,
        )
    }
    .map_err(|e| format!("BitBlt failed: {e}"))?;

    let mut bgra = vec![0u8; byte_len];
    unsafe {
        // DIB 由 GDI 和 CPU 共享，读取前必须确保批处理的 BitBlt 已完成。
        GdiFlush()
            .ok()
            .map_err(|e| format!("GdiFlush failed: {e}"))?;
        ptr::copy_nonoverlapping(bits_ptr as *const u8, bgra.as_mut_ptr(), byte_len);
    }

    // GDI BitBlt leaves the alpha byte undefined/zero on desktop surfaces; force opaque alpha.
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }

    Ok(CapturedImage {
        origin_x,
        origin_y,
        width: width_u32,
        height: height_u32,
        bgra,
    })
}
