//! 长截图的无焦点工具栏和外框。窗口只投递命令，不在 Win32 回调里抓屏、拼接或打开对话框。

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetMonitorInfoW, InvalidateRect, MonitorFromRect, SelectObject, SetBkMode, SetTextColor,
    UpdateWindow, ANTIALIASED_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH,
    DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FF_SWISS, FW_NORMAL,
    FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_TT_PRECIS,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
    IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW,
    SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity, SetWindowLongPtrW, ShowWindow,
    BS_OWNERDRAW, GWLP_USERDATA, HMENU, IDC_ARROW, LWA_COLORKEY, MA_NOACTIVATE, SW_HIDE,
    SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND,
    WM_DRAWITEM, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WNDCLASSEXW, WS_CHILD, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
};

use super::{Command, RectI, SelectObjectGuard, Status};

pub(super) const TIMER: usize = 1;
pub(super) const WM_ACTION: u32 = WM_APP + 11;
const INTERVAL_MS: u32 = 60;
const BORDER: i32 = 3;
const BORDER_CLASS: PCWSTR = w!("GlimptScrollBorderClass");
const BAR_CLASS: PCWSTR = w!("GlimptScrollBarClass");
const KEY: COLORREF = rgb(255, 0, 255);
const BG: COLORREF = rgb(20, 30, 48);
const BUTTONS: [(Command, &str); 4] = [
    (Command::Copy, "复制 (Enter)"),
    (Command::Save, "保存 (Ctrl+S)"),
    (Command::Pin, "贴图 (Ctrl+T)"),
    (Command::Cancel, "取消 (Esc)"),
];

pub(super) const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

pub(super) struct BrushGuard(pub HBRUSH);
impl Drop for BrushGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}

pub(super) struct FontGuard(pub HFONT);
impl Drop for FontGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0);
        }
    }
}

pub(super) fn create_ui_font(height_px: i32, weight: i32) -> FontGuard {
    FontGuard(unsafe {
        CreateFontW(
            -height_px,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_TT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            ANTIALIASED_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft YaHei UI"),
        )
    })
}

fn px(dip: i32, dpi: u32) -> i32 {
    (dip * dpi as i32 + 48) / 96
}

fn monitor(region: RectI) -> Result<(RectI, u32), String> {
    let rect = RECT {
        left: region.left,
        top: region.top,
        right: region.right,
        bottom: region.bottom,
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut y) = (96, 96);
    unsafe {
        GetMonitorInfoW(monitor, &mut info)
            .ok()
            .map_err(|err| err.to_string())?;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
    }
    let r = info.rcWork;
    Ok((RectI::new(r.left, r.top, r.right, r.bottom), dpi.max(96)))
}

fn border_rect(r: RectI) -> RectI {
    RectI::new(
        r.left - BORDER,
        r.top - BORDER,
        r.right + BORDER,
        r.bottom + BORDER,
    )
}

fn supports_exclusion() -> bool {
    // 早于 Windows 10 2004 时该标志会静默降级到黑块，不能只看设置是否成功。
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    unsafe { RtlGetVersion(&mut version).is_ok() && version.dwBuildNumber >= 19041 }
}

fn bar_rect(region: RectI, work: RectI, dpi: u32) -> RectI {
    let gap = px(12, dpi);
    let w = px(460, dpi).min(work.width());
    let h = px(72, dpi);
    let x = (region.left + (region.width() - w) / 2).clamp(work.left, work.right - w);
    let y =
        (region.top + (region.height() - h) / 2).clamp(work.top, (work.bottom - h).max(work.top));
    for (left, top) in [
        (x, region.bottom + gap),
        (x, region.top - gap - h),
        (region.right + gap, y),
        (region.left - gap - w, y),
    ] {
        let rect = RectI::from_xywh(left, top, w, h);
        if rect.intersect(&work) == rect {
            return rect;
        }
    }
    // 近全屏时必须先启用 Windows 捕获排除，再显示工具栏。
    RectI::from_xywh(x, work.top + gap, w, h)
}

struct Window(HWND);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.0);
        }
    }
}

struct BarView {
    status: RefCell<String>,
    color: Cell<COLORREF>,
    font: FontGuard,
    button_font: FontGuard,
    dpi: u32,
}

pub(super) struct Controls {
    bar: Window,
    border: Window,
    // HWND 中借用稳定地址；按字段顺序先销毁窗口，再释放字体与状态。
    view: Box<BarView>,
    pub work: RectI,
    pub bounds: RectI,
    pub dpi: u32,
}

impl Controls {
    /// 创建外框、命令按钮和采样计时器，失败时释放此前已创建的窗口。
    pub(super) fn new(region: RectI) -> Result<Self, String> {
        let (work, dpi) = monitor(region)?;
        let bounds = bar_rect(region, work, dpi);
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map_err(|e| e.to_string())?
            .into();
        // 局部变量按声明逆序析构，创建中途失败时也要先销毁借用 view 的窗口。
        let view = Box::new(BarView {
            status: RefCell::new("准备取景…".into()),
            color: Cell::new(Status::Ready.color()),
            font: create_ui_font(px(14, dpi), FW_SEMIBOLD.0 as i32),
            button_font: create_ui_font(px(13, dpi), FW_NORMAL.0 as i32),
            dpi,
        });
        let border = make_window(instance, BORDER_CLASS, border_rect(region), true)?;
        let bar = make_window(instance, BAR_CLASS, bounds, false)?;
        unsafe {
            SetLayeredWindowAttributes(border.0, KEY, 255, LWA_COLORKEY)
                .map_err(|e| e.to_string())?;
            SetWindowLongPtrW(border.0, GWLP_USERDATA, view.color.get().0 as isize);
            SetWindowLongPtrW(bar.0, GWLP_USERDATA, &*view as *const BarView as isize);
            if !bounds.intersect(&region).is_empty()
                && (!supports_exclusion()
                    || SetWindowDisplayAffinity(bar.0, WDA_EXCLUDEFROMCAPTURE).is_err())
            {
                return Err("系统无法排除工具栏，请缩小选区给工具栏留出空间".into());
            }
            let corner = DWMWCP_ROUNDSMALL;
            let _ = DwmSetWindowAttribute(
                bar.0,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const c_void,
                size_of_val(&corner) as u32,
            );
            let gap = px(6, dpi);
            let w = (bounds.width() - 2 * px(10, dpi) - 3 * gap) / 4;
            for (i, (_, label)) in BUTTONS.iter().enumerate() {
                let wide = crate::to_wide_null(label);
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    PCWSTR(wide.as_ptr()),
                    WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_OWNERDRAW as u32),
                    px(10, dpi) + i as i32 * (w + gap),
                    px(34, dpi),
                    w,
                    px(28, dpi),
                    bar.0,
                    HMENU((i + 1) as *mut c_void),
                    instance,
                    None,
                )
                .map_err(|e| e.to_string())?;
            }
            if SetTimer(bar.0, TIMER, INTERVAL_MS, None) == 0 {
                return Err("无法启动长截图计时器".into());
            }
            let _ = ShowWindow(border.0, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(border.0);
            let _ = ShowWindow(bar.0, SW_SHOWNOACTIVATE);
            let _ = UpdateWindow(bar.0);
        }
        Ok(Self {
            bar,
            border,
            view,
            work,
            bounds,
            dpi,
        })
    }

    pub(super) fn bar(&self) -> HWND {
        self.bar.0
    }
    pub(super) fn border(&self) -> HWND {
        self.border.0
    }

    /// 输出过程中避免置顶工具挡住系统对话框。只在重试时恢复原先可见的窗口，不改变前台归属。
    pub(super) fn hide_for_dialog(&self, preview: HWND) -> impl FnOnce() {
        let visible = [self.bar(), self.border(), preview].map(|hwnd| unsafe {
            if !hwnd.is_invalid() && IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_HIDE);
                Some(hwnd)
            } else {
                None
            }
        });
        move || {
            for hwnd in visible.into_iter().flatten() {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    let _ = UpdateWindow(hwnd);
                }
            }
        }
    }

    pub(super) fn command(&self, id: usize) -> Option<Command> {
        BUTTONS.get(id.checked_sub(1)?).map(|(action, _)| *action)
    }

    /// 尺寸和状态都不变时避免持续重绘，减少静止页面的桌面合成开销。
    pub(super) fn update(&self, color: COLORREF, text: String) {
        let changed = self.view.color.replace(color) != color;
        if changed {
            unsafe {
                SetWindowLongPtrW(self.border(), GWLP_USERDATA, color.0 as isize);
                let _ = InvalidateRect(self.border(), None, false);
            }
        }
        if changed || *self.view.status.borrow() != text {
            self.view.status.replace(text);
            unsafe {
                let _ = InvalidateRect(self.bar(), None, false);
            }
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(self.bar(), TIMER);
        }
    }
}

fn make_window(
    instance: HINSTANCE,
    class: PCWSTR,
    r: RectI,
    border: bool,
) -> Result<Window, String> {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(if border { border_proc } else { bar_proc }),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("无法注册手动长截图窗口".into());
        }
        let mut style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        if border {
            style |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
        }
        CreateWindowExW(
            style,
            class,
            w!("Glimpt · 手动长截图"),
            WS_POPUP,
            r.left,
            r.top,
            r.width(),
            r.height(),
            None,
            None,
            instance,
            None,
        )
        .map(Window)
        .map_err(|e| e.to_string())
    }
}

fn fill(dc: HDC, r: &RECT, color: COLORREF) {
    unsafe {
        let brush = BrushGuard(CreateSolidBrush(color));
        let _ = FillRect(dc, r, brush.0);
    }
}

fn label(dc: HDC, mut r: RECT, text: &str, font: HFONT, center: bool) {
    unsafe {
        let _select = SelectObjectGuard {
            dc,
            prev: SelectObject(dc, HGDIOBJ(font.0)),
        };
        let _ = SetBkMode(dc, TRANSPARENT);
        let _ = SetTextColor(dc, rgb(248, 250, 252));
        let mut flags = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
        if center {
            flags |= DT_CENTER;
        }
        let _ = DrawTextW(
            dc,
            &mut text.encode_utf16().collect::<Vec<_>>(),
            &mut r,
            flags,
        );
    }
}

fn paint(hwnd: HWND, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rect = RECT::default();
        if !dc.is_invalid() && GetClientRect(hwnd, &mut rect).is_ok() {
            draw(dc, rect);
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

/// # Safety
/// 只供外框窗口的消息循环调用，`GWLP_USERDATA` 保存颜色值而非指针。
unsafe extern "system" fn border_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                let color = COLORREF(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as u32);
                fill(dc, &r, color);
                // 色键挖空的内部严格等于选区，四条外框不占用成图的边缘像素。
                fill(
                    dc,
                    &RECT {
                        left: BORDER,
                        top: BORDER,
                        right: r.right - BORDER,
                        bottom: r.bottom - BORDER,
                    },
                    KEY,
                );
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// # Safety
/// 由系统分发工具栏消息。非空用户数据在窗口销毁前始终指向由 `Controls` 持有的 `BarView`。
unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const BarView;
    let Some(view) = ptr.as_ref() else {
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_COMMAND | WM_CLOSE => {
            let id = if msg == WM_CLOSE {
                BUTTONS.len()
            } else {
                wp.0 & 0xffff
            };
            let _ = PostMessageW(hwnd, WM_ACTION, WPARAM(id), LPARAM(0));
            LRESULT(0)
        }
        WM_PAINT => {
            paint(hwnd, |dc, r| {
                let p = |v| px(v, view.dpi);
                fill(dc, &r, BG);
                fill(
                    dc,
                    &RECT {
                        left: p(12),
                        top: p(13),
                        right: p(20),
                        bottom: p(21),
                    },
                    view.color.get(),
                );
                let text = RECT {
                    left: p(29),
                    top: p(3),
                    right: r.right - p(10),
                    bottom: p(31),
                };
                label(dc, text, &view.status.borrow(), view.font.0, false);
            });
            LRESULT(0)
        }
        WM_DRAWITEM if lp.0 != 0 => {
            let item = &*(lp.0 as *const DRAWITEMSTRUCT);
            if let Some((command, text)) = BUTTONS.get((item.CtlID as usize).wrapping_sub(1)) {
                let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
                let color = match command {
                    Command::Copy => rgb(3, 110, 158),
                    Command::Cancel => rgb(127, 42, 55),
                    _ => rgb(49, 65, 89),
                };
                fill(
                    item.hDC,
                    &item.rcItem,
                    if pressed { rgb(68, 89, 122) } else { color },
                );
                label(item.hDC, item.rcItem, text, view.button_font.0, true);
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_and_bar_stay_outside_the_region_when_space_permits() {
        let work = RectI::new(-1920, 0, 0, 1040);
        for region in [
            RectI::new(-1800, 50, -520, 780),
            RectI::new(-1800, 550, -100, 1020),
            RectI::new(-1910, 0, -1000, 1040),
        ] {
            let ring = border_rect(region);
            assert_eq!(ring.left + BORDER, region.left);
            assert_eq!(ring.right - BORDER, region.right);
            assert_eq!(ring.top + BORDER, region.top);
            assert_eq!(ring.bottom - BORDER, region.bottom);
            for dpi in [96, 144, 192] {
                let bar = bar_rect(region, work, dpi);
                assert_eq!(bar.intersect(&work), bar);
                assert!(bar.intersect(&ring).is_empty());
            }
        }
    }

    #[test]
    #[ignore = "短暂创建无焦点的测试外框和工具栏；不抓屏或发送系统输入"]
    fn native_controls_exclude_fullscreen_and_survive_dialog_cancel() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, IsWindow, PeekMessageW, SendMessageW, MSG, PM_REMOVE,
        };
        let (work, _) = monitor(RectI::from_xywh(0, 0, 40, 40)).unwrap();
        if !supports_exclusion() {
            assert!(Controls::new(work).is_err());
            return;
        }
        let ui = Controls::new(work).unwrap();
        let (bar, border) = (ui.bar(), ui.border());
        unsafe {
            assert_eq!(
                SendMessageW(bar, WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)).0,
                MA_NOACTIVATE as isize
            );
            let mut affinity = 0;
            GetWindowDisplayAffinity(bar, &mut affinity).unwrap();
            assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0);
            let restore = ui.hide_for_dialog(HWND::default());
            assert!(!IsWindowVisible(bar).as_bool() && !IsWindowVisible(border).as_bool());
            restore();
            assert!(IsWindowVisible(bar).as_bool() && IsWindowVisible(border).as_bool());
            for (index, (action, _)) in BUTTONS.iter().enumerate() {
                SendMessageW(bar, WM_COMMAND, WPARAM(index + 1), LPARAM(0));
                let mut msg = MSG::default();
                assert!(PeekMessageW(&mut msg, bar, WM_ACTION, WM_ACTION, PM_REMOVE).as_bool());
                assert_eq!(ui.command(msg.wParam.0), Some(*action));
            }
            drop(ui);
            assert!(!IsWindow(bar).as_bool() && !IsWindow(border).as_bool());
        }
    }
}
