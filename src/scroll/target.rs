//! 锁定框选前的顶层窗口。采样前后都检查前台、位置与 Z 序，不把遮挡物或切换后的窗口交给拼接器。

use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow};

use crate::types::{CapturedImage, RectI};
use crate::win_detect::{visible_bounds, TopWindow};

pub(super) struct Target {
    window: TopWindow,
    region: RectI,
    initially_clear: bool,
}

impl Target {
    /// 按快照 Z 序锁定能包含整个选区的最上层窗口；局部遮挡时等待移开，不换绑窗口。
    pub(super) fn lock(windows: &[TopWindow], region: RectI) -> Result<Self, String> {
        let mut initially_clear = true;
        for window in windows {
            let overlap = window.rect.intersect(&region);
            if overlap == region {
                return Ok(Self {
                    window: *window,
                    region,
                    initially_clear,
                });
            }
            if !overlap.is_empty() {
                initially_clear = false;
            }
        }
        Err("请在同一个可滚动窗口内框选内容".into())
    }

    /// 首屏以选区里实际看到的内容为准。若当时已有遮挡，只能等目标恢复后抓取干净的第一帧。
    pub(super) fn initial_frame(&self, screen: &CapturedImage) -> Option<CapturedImage> {
        if !self.initially_clear {
            return None;
        }
        let r = self.region;
        screen
            .crop(RectI::from_xywh(
                r.left - screen.origin_x,
                r.top - screen.origin_y,
                r.width(),
                r.height(),
            ))
            .filter(|image| image.width == r.width() as u32 && image.height == r.height() as u32)
    }

    pub(super) fn hwnd(&self) -> HWND {
        self.window.hwnd
    }

    /// `overlays` 只允许传入本次会话已避让选区或由系统排除的窗口，不能忽略其他贴图。
    pub(super) fn ready(&self, overlays: [HWND; 3]) -> bool {
        self.ready_for(unsafe { GetForegroundWindow() }, overlays)
    }

    fn ready_for(&self, foreground: HWND, overlays: [HWND; 3]) -> bool {
        if foreground != self.hwnd() || !self.window.unchanged() {
            return false;
        }
        let mut probe = VisibilityProbe {
            target: self.hwnd(),
            region: self.region,
            overlays,
            reached: false,
        };
        // 枚举至目标或第一个遮挡物就停止；枚举失败、目标已关闭也不能继续抓屏。
        unsafe {
            let _ = EnumWindows(
                Some(check_window),
                LPARAM(&mut probe as *mut VisibilityProbe as isize),
            );
        }
        probe.reached
    }
}

struct VisibilityProbe {
    target: HWND,
    region: RectI,
    overlays: [HWND; 3],
    reached: bool,
}

/// # Safety
/// `param` 由同步 `EnumWindows` 传入，调用期间必须独占有效的 `VisibilityProbe`。
unsafe extern "system" fn check_window(hwnd: HWND, param: LPARAM) -> BOOL {
    let probe = &mut *(param.0 as *mut VisibilityProbe);
    if hwnd == probe.target {
        probe.reached = true;
        return BOOL(0);
    }
    if !probe.overlays.contains(&hwnd)
        && visible_bounds(hwnd).is_some_and(|rect| !rect.intersect(&probe.region).is_empty())
    {
        return BOOL(0);
    }
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_first_frame_uses_screen_origin_and_rejects_initial_occlusion() {
        let screen = CapturedImage {
            origin_x: -100,
            origin_y: -50,
            width: 128,
            height: 80,
            bgra: (0u8..80)
                .flat_map(|row| [row, 0, 0, 255].repeat(128))
                .collect(),
        };
        let r = RectI::from_xywh(-80, -43, 50, 60);
        let target = TopWindow::synthetic(RectI::from_xywh(-100, -50, 128, 80));
        let popup = TopWindow::synthetic(RectI::from_xywh(-55, -10, 10, 10));
        let outside = TopWindow::synthetic(RectI::from_xywh(0, 0, 10, 10));
        let visible = Target::lock(&[outside, target, popup], r).unwrap();
        let first = visible.initial_frame(&screen).unwrap();
        assert_eq!(
            (first.origin_x, first.origin_y, first.width, first.height),
            (-80, -43, 50, 60)
        );
        assert_eq!(first.bgra[0], 7);
        let covered = Target::lock(&[popup, target], r).unwrap();
        assert!(covered.initial_frame(&screen).is_none());
        assert!(Target::lock(&[popup, outside], r).is_err());
    }

    #[test]
    #[ignore = "使用两个临时无焦点窗口检查 Win32 遮挡和位置变化，不拍摄桌面"]
    fn native_occlusion_and_geometry_require_the_original_target() {
        use crate::win_detect::WindowDetector;
        use windows::core::w;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SetWindowPos, ShowWindow, SWP_NOACTIVATE, SWP_NOZORDER,
            SW_HIDE, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_POPUP,
        };
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let make = |x| unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                x,
                140,
                128,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            TestWindow(hwnd)
        };
        let original = make(140);
        let detector = WindowDetector::snapshot(None);
        let window = detector
            .top_windows()
            .iter()
            .find(|w| w.hwnd == original.0)
            .unwrap();
        let target = Target::lock(&[*window], window.rect).unwrap();
        let none = [HWND::default(); 3];
        // 注入前台标识，不主动激活窗口。位置、可见性和遮挡仍走系统查询。
        assert!(target.ready_for(original.0, none));
        let popup = make(145);
        assert!(!target.ready_for(original.0, none));
        assert!(target.ready_for(original.0, [popup.0, none[1], none[2]]));
        assert!(!target.ready_for(popup.0, [popup.0, none[1], none[2]]));
        drop(popup);
        let position = |x, width| unsafe {
            SetWindowPos(
                original.0,
                None,
                x,
                140,
                width,
                100,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .unwrap();
        };
        position(150, 128);
        assert!(!target.ready_for(original.0, none));
        position(140, 118);
        assert!(!target.ready_for(original.0, none));
        position(140, 128);
        assert!(target.ready_for(original.0, none));
        unsafe {
            let _ = ShowWindow(original.0, SW_HIDE);
        }
        assert!(!target.ready_for(original.0, none));
        drop(original);
        assert!(!target.ready_for(window.hwnd, none));
    }
}
