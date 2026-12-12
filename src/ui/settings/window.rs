//! Win32 窗口生命周期与坐标转换。单实例状态只存在于控制器线程，窗口销毁时连同绘制资源释放。

use super::*;
use std::mem::size_of;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

const CLASS: PCWSTR = w!("GlimptSettingsCenter");
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

// 布局尺寸是客户区 DIP；创建窗口和限制最小尺寸时必须另计系统标题栏与边框的物理像素。
fn outer_size(width: i32, height: i32, dpi: u32) -> POINT {
    let mut rect = RECT {
        right: (width * dpi as i32 + 48) / 96,
        bottom: (height * dpi as i32 + 48) / 96,
        ..Default::default()
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rect, STYLE, false, WS_EX_APPWINDOW, dpi);
    }
    POINT {
        x: rect.right - rect.left,
        y: rect.bottom - rect.top,
    }
}

/// 只告知系统当前的深浅色偏好；旧版 Windows 不支持该属性时保留默认标题栏。
pub(super) fn sync_caption(hwnd: HWND, dark: bool) {
    let dark = i32::from(dark);
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&dark).cast(),
            size_of::<i32>() as u32,
        );
    }
}

fn monitor_info(monitor: HMONITOR) -> MONITORINFO {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info
}

/// 显示或激活同一设置窗口。只有从「关于」进入时才强制切页，不清除其他页草稿。
pub(crate) fn show(owner: HWND, cfg: AppConfig, about: bool) -> Result<(), String> {
    let hwnd = if let Some(hwnd) = with(|s| s.hwnd) {
        if !unsafe { IsWindowEnabled(hwnd).as_bool() } {
            return Ok(());
        }
        if about {
            finish_edit();
            with(|s| {
                s.stop_recording();
                s.navigate(Page::About);
            });
        }
        hwnd
    } else {
        create(owner, cfg, about)?
    };
    unsafe {
        let _ = ShowWindow(
            hwnd,
            if IsIconic(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            },
        );
        let _ = SetForegroundWindow(hwnd);
    }
    with(State::refresh);
    Ok(())
}

fn create(owner: HWND, cfg: AppConfig, about: bool) -> Result<HWND, String> {
    unsafe {
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(module, PCWSTR(tray::EMBEDDED_APP_ICON_ID as *const u16))
                .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let work = monitor_info(monitor).rcWork;
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let size = outer_size(820, 600, dx.max(96));
        let width = size.x.min(work.right - work.left);
        let height = size.y.min(work.bottom - work.top);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Glimpt · 设置中心"),
            STYLE,
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - height) / 2,
            width,
            height,
            owner,
            None,
            module,
            None,
        )
        .map_err(|e| format!("创建设置窗口失败：{e}"))?;
        let mut state = State::new(hwnd, owner, cfg, about);
        state.dpi = GetDpiForWindow(hwnd).max(96);
        sync_caption(hwnd, state.dark());
        let mut client = RECT::default();
        if let Err(e) = GetClientRect(hwnd, &mut client) {
            let _ = DestroyWindow(hwnd);
            return Err(format!("获取设置窗口客户区失败：{e}"));
        }
        state.px = (client.right, client.bottom);
        match Painter::new(hwnd, client.right as u32, client.bottom as u32, state.dpi) {
            Ok(painter) => state.painter = Some(painter),
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        }
        WINDOW.with(|w| w.replace(Some(state)));
        Ok(hwnd)
    }
}

/// 只隐藏原本可见且未最小化的设置窗，等待桌面合成器完成移除后再抓取屏幕。
pub(crate) fn hide_for_capture() -> Option<HWND> {
    let hwnd = with(|s| s.hwnd)?;
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        finish_edit();
        with(|s| {
            s.stop_recording();
            s.stop_timer();
            s.draft.reveal = false;
        });
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = DwmFlush();
    }
    Some(hwnd)
}

/// 恢复截图前的原窗口，不夺取 OCR 结果窗口或贴图的输入焦点。
pub(crate) fn restore_after_capture(hidden: Option<HWND>) {
    if let Some(hwnd) = hidden.filter(|hwnd| with(|s| s.hwnd) == Some(*hwnd)) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        with(State::refresh);
    }
}

fn resize(hwnd: HWND) {
    let mut rect = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() || rect.right <= 0 || rect.bottom <= 0 {
        return;
    }
    finish_edit();
    let (w, h) = (rect.right, rect.bottom);
    with(|s| {
        s.px = (w, h);
        s.dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        if s.painter
            .as_mut()
            .is_some_and(|p| p.resize(w as u32, h as u32, s.dpi).is_err())
        {
            s.painter = None;
        }
        s.scroll = s.scroll.min(s.layout().scroll_max);
        s.refresh();
    });
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        let _ = BeginPaint(hwnd, &mut ps);
    }
    let notice = with(|s| {
        let view = s.layout();
        for _ in 0..2 {
            if s.painter.is_none() {
                s.painter = Painter::new(hwnd, s.px.0 as u32, s.px.1 as u32, s.dpi).ok();
            }
            if s.painter.as_mut().is_some_and(|p| p.draw(&view).is_ok()) {
                s.paint_error = false;
                return None;
            }
            s.painter = None;
        }
        let first = !s.paint_error;
        s.paint_error = true;
        first.then_some(s.owner)
    });
    unsafe {
        let _ = EndPaint(hwnd, &ps);
    }
    if let Some(Some(owner)) = notice {
        tray::show_balloon_tip(owner, "设置中心绘制失败", "请尝试重新打开设置中心。");
    }
}

/// # Safety
/// 仅供 Win32 分派已注册的窗口消息；结构指针只在对应消息的回调期间有效。
unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            // 最大化范围、贴靠和边框命中都由 Windows 管理，避免覆盖多显示器下的系统默认值。
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            let min = outer_size(720, 456, GetDpiForWindow(hwnd).max(96));
            let work = monitor_info(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcWork;
            info.ptMinTrackSize = POINT {
                x: min.x.min(work.right - work.left),
                y: min.y.min(work.bottom - work.top),
            };
        }
        WM_SIZE if wp.0 as u32 == SIZE_MINIMIZED => {
            with(State::stop_timer);
        }
        WM_SIZE => resize(hwnd),
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            resize(hwnd);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            finish_edit();
            if let Some(dark) = with(|s| {
                s.system_dark = native::dark();
                s.motion.enabled = native::animate();
                s.refresh();
                s.dark()
            }) {
                sync_caption(hwnd, dark);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_TIMER if wp.0 == 1 => {
            with(State::refresh);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => paint(hwnd),
        WM_ACTIVATE => {
            if wp.0 as u16 as u32 == WA_INACTIVE {
                finish_edit();
                with(|s| {
                    s.stop_recording();
                    s.draft.reveal = false;
                    s.refresh();
                });
            } else {
                with(|s| {
                    if s.page == Page::Ocr {
                        s.languages = native::languages();
                    }
                    s.refresh();
                });
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CAPTURECHANGED => {
            with(|s| {
                s.pressed = None;
                s.refresh();
            });
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            input::pointer(hwnd, msg, wp, lp)
        }
        WM_SETCURSOR if lp.0 as u16 as u32 == HTCLIENT => {
            let cursor = match with(|s| s.hover).flatten() {
                Some(Action::Edit(_)) => IDC_IBEAM,
                Some(_) => IDC_HAND,
                None => IDC_ARROW,
            };
            SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
            return LRESULT(1);
        }
        WM_COMMAND if (wp.0 >> 16) as u32 == EN_CHANGE => {
            with(|s| {
                if let Some(editor) = s.editor.as_ref().filter(|e| e.hwnd.0 as isize == lp.0) {
                    s.draft.edit(editor.field, editor.text());
                    s.success = "";
                    s.refresh();
                }
            });
        }
        WM_CTLCOLOREDIT => {
            if let Some(brush) =
                with(|s| s.editor.as_ref().map(|e| e.colors(HDC(wp.0 as _)))).flatten()
            {
                return LRESULT(brush.0 as isize);
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        WM_CLOSE => {
            request_close();
        }
        WM_DESTROY => {
            with(|s| {
                s.stop_timer();
                s.stop_recording();
            });
            let previous = WINDOW.with(|window| window.borrow_mut().take());
            drop(previous);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "仅用合成设置短暂显示无焦点 Windows 窗口，不写磁盘或系统启动项"]
    fn native_settings_lifecycle() {
        let _com = crate::ComGuard::init();
        let hwnd = create(HWND::default(), AppConfig::default(), false).unwrap();
        struct Guard(HWND);
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe {
                    if IsWindow(self.0).as_bool() {
                        let _ = DestroyWindow(self.0);
                    }
                }
                crate::render::d2d::release_thread_factories();
            }
        }
        let _guard = Guard(hwnd);
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        assert_eq!(style & WS_OVERLAPPEDWINDOW.0, WS_OVERLAPPEDWINDOW.0);
        assert_eq!(style & WS_POPUP.0, 0);
        assert!(!unsafe { GetSystemMenu(hwnd, false) }.is_invalid());
        // 焦点停在按钮时，Alt+Space 也必须到达系统菜单，不触发该按钮。
        with(|s| s.focus = Some(Action::Theme(2)));
        assert!(!handle_key(&MSG {
            hwnd,
            message: WM_SYSKEYDOWN,
            wParam: WPARAM(0x20),
            ..Default::default()
        }));
        with(|s| s.motion.enabled = false);
        // 用本窗口的原生 EDIT 模拟编辑，不发送系统键鼠事件，不碰用户剪贴板。
        invoke(Action::Navigate(Page::Annotation));
        invoke(Action::Edit(Field::Color));
        let editor = with(|s| s.editor.as_ref().unwrap().hwnd).unwrap();
        unsafe {
            SetWindowTextW(editor, w!("#ABCDEF80")).unwrap();
        }
        finish_edit();
        assert!(with(|s| s.draft.cfg.default_color == "#ABCDEF80").unwrap());
        invoke(Action::Navigate(Page::Translation));
        invoke(Action::Provider(true));
        with(|s| {
            s.draft.cfg.translate_api_key = "synthetic".into();
            let view = s.layout();
            assert!(view
                .body
                .iter()
                .any(|e| matches!(&e.kind,Kind::Field(text) if text == "••••••••")));
        });
        for (w, h) in [(720, 456), (820, 600), (1120, 810)] {
            let size = with(|s| outer_size(w, h, s.dpi)).unwrap();
            unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    0,
                    0,
                    size.x,
                    size.y,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .unwrap();
            }
            for page in Page::ALL {
                invoke(Action::Navigate(page));
                with(|s| {
                    assert!(!s.timer);
                    let view = s.layout();
                    assert!((view.width - w).abs() <= 1);
                    assert!((view.height - h).abs() <= 1);
                    let controls: Vec<_> =
                        view.body.iter().filter(|e| e.action.is_some()).collect();
                    for (i, a) in controls.iter().enumerate() {
                        assert!(a.rect.left >= 190 && a.rect.right < w && !a.rect.is_empty());
                        for b in &controls[..i] {
                            assert!(
                                a.rect.intersect(&b.rect).is_empty(),
                                "{:?} {:?}",
                                a.action,
                                b.action
                            );
                        }
                    }
                    s.painter.as_mut().unwrap().draw(&view).unwrap();
                    let save = view.bounds(Action::Save).unwrap();
                    s.scroll = view.scroll_max;
                    let scrolled = s.layout();
                    assert_eq!(
                        scrolled.hit(save.left + 4, save.top + 4),
                        Some(Action::Save)
                    );
                    if page == Page::Hotkeys {
                        let last = scrolled.bounds(Action::Record(11)).unwrap();
                        assert!(last.bottom <= scrolled.body_clip.bottom);
                    }
                });
            }
        }
        invoke(Action::Navigate(Page::General));
        invoke(Action::Theme(2));
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNA);
        }
        let hidden = hide_for_capture();
        assert_eq!(hidden, Some(hwnd));
        assert!(!unsafe { IsWindowVisible(hwnd).as_bool() });
        restore_after_capture(hidden);
        assert!(unsafe { IsWindowVisible(hwnd).as_bool() });
        with(|s| {
            assert!(s.dark() && s.draft.changed(Page::Annotation));
            assert_eq!(s.draft.cfg.default_color, "#ABCDEF80");
            s.draft = Draft::new(AppConfig::default(), Ok(None));
        });
        // 走原生关闭按钮的命令链，确认系统消息仍可触发设置中心的关闭流程。
        unsafe {
            SendMessageW(hwnd, WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
        }
        assert!(!unsafe { IsWindow(hwnd).as_bool() });
        assert!(with(|s| s.hwnd).is_none());
    }
}
