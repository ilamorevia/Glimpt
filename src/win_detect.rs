//! Window and UI element rectangle detection for smart hover snapping.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible,
};

use crate::types::RectI;

/// Maximum child rectangles collected per top-level window to keep snapshots <1-2ms.
const MAX_CHILDREN_PER_WINDOW: usize = 256;
/// Maximum total rectangles collected across a single snapshot.
const MAX_TOTAL_RECTS: usize = 2048;

/// A detected window or child-control rectangle in virtual desktop coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRect {
    pub rect: RectI,
    pub is_child: bool,
}

/// Snapshot of visible top-level windows (in Z-order, front-to-back) and their child rects.
#[derive(Debug, Default, Clone)]
pub struct WindowDetector {
    rects: Vec<WindowRect>,
    top_windows: Vec<TopWindow>,
}

/// 覆盖层出现前的顶层窗口。长截图同时核对窗口、线程、进程和物理边界，避免把后来的遮挡物当目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TopWindow {
    pub hwnd: HWND,
    pub rect: RectI,
    thread: u32,
    process: u32,
}

impl TopWindow {
    fn new(hwnd: HWND, rect: RectI) -> Self {
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
        Self {
            hwnd,
            rect,
            thread,
            process,
        }
    }

    #[cfg(test)]
    pub(crate) fn synthetic(rect: RectI) -> Self {
        Self {
            hwnd: HWND::default(),
            rect,
            thread: 0,
            process: 0,
        }
    }

    /// 判断窗口标识与初始边界是否仍一致，关闭、最小化或切换虚拟桌面均视为不可用。
    pub(crate) fn unchanged(&self) -> bool {
        self.thread != 0
            && visible_bounds(self.hwnd).is_some_and(|rect| Self::new(self.hwnd, rect) == *self)
    }
}

struct EnumTopState {
    exclude_hwnd: Option<isize>,
    rects: Vec<WindowRect>,
    top_windows: Vec<TopWindow>,
}

struct EnumChildState<'a> {
    parent_rect: RectI,
    rects: &'a mut Vec<WindowRect>,
    added_for_parent: usize,
}

impl WindowDetector {
    /// Captures a Z-ordered snapshot of visible, non-minimized, non-cloaked top-level
    /// windows and their visible child rectangles (clipped to each parent window).
    pub fn snapshot(exclude_hwnd: Option<isize>) -> Self {
        let mut state = EnumTopState {
            exclude_hwnd,
            rects: Vec::with_capacity(128),
            top_windows: Vec::new(),
        };

        unsafe {
            let _ = EnumWindows(
                Some(enum_top_window_proc),
                LPARAM(&mut state as *mut EnumTopState as isize),
            );
        }

        Self {
            rects: state.rects,
            top_windows: state.top_windows,
        }
    }

    /// 前到后的 Z 序快照，不包含子控件。坐标与屏幕抓图使用相同的物理像素单位。
    pub(crate) fn top_windows(&self) -> &[TopWindow] {
        &self.top_windows
    }

    /// Creates a `WindowDetector` from a pre-built list of rectangles (primarily for testing).
    pub fn from_rects(rects: Vec<WindowRect>) -> Self {
        Self {
            rects,
            top_windows: Vec::new(),
        }
    }

    /// Returns the best matching rectangle containing `(screen_x, screen_y)`.
    ///
    /// Top-level windows (`is_child == false`) are evaluated in Z-order (front-to-back).
    /// For the top-most window containing `(screen_x, screen_y)`, prefers the smallest
    /// child rect (`is_child == true`) belonging to that window that contains the point;
    /// otherwise returns the top-most window rect itself.
    pub fn hit_test(&self, screen_x: i32, screen_y: i32) -> Option<RectI> {
        let mut i = 0;
        let len = self.rects.len();
        let mut orphan_best_child: Option<RectI> = None;

        while i < len {
            let entry = &self.rects[i];
            if entry.is_child {
                if !entry.rect.is_empty() && entry.rect.contains(screen_x, screen_y) {
                    let is_smaller = orphan_best_child
                        .map(|best| entry.rect.area() < best.area())
                        .unwrap_or(true);
                    if is_smaller {
                        orphan_best_child = Some(entry.rect);
                    }
                }
                i += 1;
                continue;
            }

            // Collect the contiguous slice of child rects belonging to this top-level window.
            let children_start = i + 1;
            let mut children_end = children_start;
            while children_end < len && self.rects[children_end].is_child {
                children_end += 1;
            }

            if !entry.rect.is_empty() && entry.rect.contains(screen_x, screen_y) {
                let mut best_child: Option<RectI> = None;
                for child in &self.rects[children_start..children_end] {
                    if !child.rect.is_empty() && child.rect.contains(screen_x, screen_y) {
                        let is_smaller = best_child
                            .map(|best| child.rect.area() < best.area())
                            .unwrap_or(true);
                        if is_smaller {
                            best_child = Some(child.rect);
                        }
                    }
                }
                return Some(best_child.unwrap_or(entry.rect));
            }

            i = children_end;
        }

        orphan_best_child
    }
}

unsafe extern "system" fn enum_top_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumTopState);
    if state.rects.len() >= MAX_TOTAL_RECTS {
        return BOOL(0);
    }

    if let Some(excluded) = state.exclude_hwnd {
        if hwnd.0 as isize == excluded {
            return BOOL(1);
        }
    }

    let Some(parent_rect) = visible_bounds(hwnd) else {
        return BOOL(1);
    };

    state.top_windows.push(TopWindow::new(hwnd, parent_rect));
    state.rects.push(WindowRect {
        rect: parent_rect,
        is_child: false,
    });

    let mut child_state = EnumChildState {
        parent_rect,
        rects: &mut state.rects,
        added_for_parent: 0,
    };
    let _ = EnumChildWindows(
        hwnd,
        Some(enum_child_window_proc),
        LPARAM(&mut child_state as *mut EnumChildState<'_> as isize),
    );

    BOOL(1)
}

unsafe extern "system" fn enum_child_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut EnumChildState<'_>);
    if state.added_for_parent >= MAX_CHILDREN_PER_WINDOW || state.rects.len() >= MAX_TOTAL_RECTS {
        return BOOL(0);
    }

    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    let mut raw = RECT::default();
    if GetWindowRect(hwnd, &mut raw).is_err() {
        return BOOL(1);
    }

    let clipped =
        RectI::new(raw.left, raw.top, raw.right, raw.bottom).intersect(&state.parent_rect);
    if clipped.is_empty() || clipped == state.parent_rect {
        return BOOL(1);
    }

    state.rects.push(WindowRect {
        rect: clipped,
        is_child: true,
    });
    state.added_for_parent += 1;

    BOOL(1)
}

/// 读取可见顶层窗口的实际边界，排除隐身、最小化窗口和不可见的调整大小边框。
pub(crate) fn visible_bounds(hwnd: HWND) -> Option<RectI> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || is_window_cloaked(hwnd) {
            return None;
        }
        get_window_frame_rect(hwnd).filter(|rect| !rect.is_empty())
    }
}

unsafe fn is_window_cloaked(hwnd: HWND) -> bool {
    let mut cloaked: u32 = 0;
    let res = DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut c_void,
        size_of::<u32>() as u32,
    );
    res.is_ok() && cloaked != 0
}

unsafe fn get_window_frame_rect(hwnd: HWND) -> Option<RectI> {
    let mut rect = RECT::default();
    let dwm_ok = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut rect as *mut RECT as *mut c_void,
        size_of::<RECT>() as u32,
    )
    .is_ok();

    if !dwm_ok && GetWindowRect(hwnd, &mut rect).is_err() {
        return None;
    }

    Some(RectI::new(rect.left, rect.top, rect.right, rect.bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_test_respects_z_order() {
        let front = RectI::new(100, 100, 400, 400);
        let back = RectI::new(0, 0, 500, 500);
        let detector = WindowDetector::from_rects(vec![
            WindowRect {
                rect: front,
                is_child: false,
            },
            WindowRect {
                rect: back,
                is_child: false,
            },
        ]);

        // Inside overlap -> front window wins.
        assert_eq!(detector.hit_test(200, 200), Some(front));
        // Outside front, inside back -> back window wins.
        assert_eq!(detector.hit_test(50, 50), Some(back));
        // Outside all -> None.
        assert_eq!(detector.hit_test(600, 600), None);
    }

    #[test]
    fn hit_test_prefers_smallest_child_of_topmost_window() {
        let front_win = RectI::new(100, 100, 500, 500);
        let front_panel = RectI::new(120, 120, 480, 480);
        let front_button = RectI::new(150, 150, 230, 190);

        let back_win = RectI::new(0, 0, 800, 800);
        // A tiny child in the back window that overlaps the front window's coordinates
        // must NOT win when the front window is on top.
        let back_tiny_child = RectI::new(295, 295, 305, 305);

        let detector = WindowDetector::from_rects(vec![
            WindowRect {
                rect: front_win,
                is_child: false,
            },
            WindowRect {
                rect: front_panel,
                is_child: true,
            },
            WindowRect {
                rect: front_button,
                is_child: true,
            },
            WindowRect {
                rect: back_win,
                is_child: false,
            },
            WindowRect {
                rect: back_tiny_child,
                is_child: true,
            },
        ]);

        // Inside front_button (which is also inside front_panel and front_win) -> smallest child.
        assert_eq!(detector.hit_test(160, 160), Some(front_button));
        // Inside front_panel, overlapping back_tiny_child -> front_panel wins, NOT back_tiny_child.
        assert_eq!(detector.hit_test(300, 300), Some(front_panel));
        // Inside front_win border (outside front_panel) -> front_win itself.
        assert_eq!(detector.hit_test(105, 105), Some(front_win));
        // Outside front_win, inside back_win -> back_win.
        assert_eq!(detector.hit_test(10, 10), Some(back_win));
    }

    #[test]
    fn hit_test_ignores_empty_rects_and_handles_empty_detector() {
        let empty = WindowDetector::default();
        assert_eq!(empty.hit_test(10, 10), None);

        let valid = RectI::new(0, 0, 100, 100);
        let detector = WindowDetector::from_rects(vec![
            WindowRect {
                rect: RectI::new(0, 0, 0, 100),
                is_child: false,
            },
            WindowRect {
                rect: valid,
                is_child: false,
            },
            WindowRect {
                rect: RectI::new(10, 10, 10, 10),
                is_child: true,
            },
        ]);
        assert_eq!(detector.hit_test(10, 10), Some(valid));
    }
}
