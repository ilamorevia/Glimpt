//! 取色成功后在鼠标所在屏幕显示短暂提示。窗口与截图层共用 UI 线程，不接收输入。

use std::cell::Cell;
use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateRoundRectRgn, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, GetStockObject, MonitorFromPoint, SelectObject, SetBkMode, SetDCBrushColor,
    SetTextColor, SetWindowRgn, UpdateWindow, ANTIALIASED_QUALITY, DC_BRUSH, DEFAULT_CHARSET,
    DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FW_SEMIBOLD, HBRUSH, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowTextW,
    KillTimer, RegisterClassExW, SetLayeredWindowAttributes, SetTimer, ShowWindow, LWA_ALPHA,
    MA_NOACTIVATE, SW_SHOWNOACTIVATE, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_PAINT, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const CLASS: PCWSTR = w!("GlimptColorTip");
const TIMER: usize = 1;

thread_local! {
    static TIP: Cell<HWND> = Cell::default();
}

/// 在 UI 线程显示已写入剪贴板的 HEX 或 RGB 文本；提示创建失败不影响复制结果。
pub(crate) fn show(value: &str) {
    dismiss();
    unsafe {
        let mut cursor = POINT::default();
        if GetCursorPos(&mut cursor).is_err() {
            return;
        }
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return;
        }
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let px = |dip: i32| (dip * dpi.max(96) as i32 + 48) / 96;
        let work = info.rcWork;
        let width = px(208).min(work.right - work.left);
        let height = px(38).min(work.bottom - work.top);

        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tip_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return;
        }
        let text = crate::to_wide_null(&format!("已复制 {value}"));
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            CLASS,
            PCWSTR(text.as_ptr()),
            WS_POPUP,
            work.left + (work.right - work.left - width) / 2,
            (work.top + px(18)).min(work.bottom - height),
            width,
            height,
            None,
            None,
            instance,
            None,
        ) else {
            return;
        };
        if SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA).is_err()
            || SetTimer(hwnd, TIMER, 1000, None) == 0
        {
            let _ = DestroyWindow(hwnd);
            return;
        }
        // 设置成功后区域由系统接管，失败时才由本模块释放。
        let shape = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(16), px(16));
        if !shape.is_invalid() && SetWindowRgn(hwnd, shape, false) == 0 {
            let _ = DeleteObject(shape);
        }
        TIP.set(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = UpdateWindow(hwnd);
    }
}

/// 在 UI 线程开始下一次截图前关闭提示；仅在有提示时等桌面合成器移除它。
pub(crate) fn dismiss() {
    let hwnd = TIP.get();
    if !hwnd.is_invalid() {
        unsafe {
            let _ = DestroyWindow(hwnd);
            let _ = DwmFlush();
        }
    }
}

/// # Safety
/// 仅由 Win32 在创建提示窗口的 UI 线程上分派消息，窗口标题由系统持有。
unsafe extern "system" fn tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wp.0 == TIMER => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let _ = KillTimer(hwnd, TIMER);
            if TIP.get() == hwnd {
                TIP.set(HWND::default());
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut rect = RECT::default();
            if !dc.is_invalid() && GetClientRect(hwnd, &mut rect).is_ok() {
                SetDCBrushColor(dc, COLORREF(0x241A14));
                FillRect(dc, &rect, HBRUSH(GetStockObject(DC_BRUSH).0));
                let font = CreateFontW(
                    -rect.bottom * 14 / 38,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    0,
                    0,
                    ANTIALIASED_QUALITY.0 as u32,
                    0,
                    w!("Microsoft YaHei UI"),
                );
                let previous = SelectObject(dc, font);
                let _ = SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0xFFFFFF));
                let mut text = [0u16; 32];
                let count = GetWindowTextW(hwnd, &mut text) as usize;
                DrawTextW(
                    dc,
                    &mut text[..count],
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, previous);
                let _ = DeleteObject(font);
            }
            let _ = EndPaint(hwnd, &paint);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
