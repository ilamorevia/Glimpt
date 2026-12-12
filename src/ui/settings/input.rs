//! 把键盘、原生文本框和鼠标统一映射到页面操作。录制与编辑互斥，失焦先恢复系统热键。

use super::*;
use crate::config::{format_hotkey, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use crate::types::RectI;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};

fn modifiers() -> u32 {
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) < 0 };
    let mut result = 0;
    for (key, mask) in [
        (VK_CONTROL, MOD_CONTROL),
        (VK_SHIFT, MOD_SHIFT),
        (VK_MENU, MOD_ALT),
        (VK_LWIN, MOD_WIN),
        (VK_RWIN, MOD_WIN),
    ] {
        if down(key) {
            result |= mask;
        }
    }
    result
}

impl State {
    pub(super) fn start_editor(&mut self, field: Field) -> Result<(), String> {
        let action = Action::Edit(field);
        self.focus_action(action);
        let rect = self.layout().bounds(action).ok_or("输入框不可用")?;
        let px = RectI::new(
            self.pixel(rect.left),
            self.pixel(rect.top),
            self.pixel(rect.right),
            self.pixel(rect.bottom),
        );
        self.editor = Some(Editor::create(
            self.hwnd,
            px,
            self.dpi,
            field,
            &self.draft.text(field),
            !self.draft.reveal,
            self.dark(),
        )?);
        Ok(())
    }

    fn focus_action(&mut self, action: Action) {
        self.focus = Some(action);
        let view = self.layout();
        if let Some(e) = view.body.iter().find(|e| e.action == Some(action)) {
            let clip = view.body_clip;
            self.scroll +=
                (e.rect.top - clip.top - 6).min(0) + (e.rect.bottom - clip.bottom + 6).max(0);
            self.scroll = self.scroll.clamp(0, view.scroll_max);
        }
    }

    fn tab(&mut self, reverse: bool) {
        let actions = self.layout().tab_order();
        let count = actions.len();
        let current = actions.iter().position(|a| Some(*a) == self.focus);
        let i = if reverse {
            (current.unwrap_or(0) + count - 1) % count
        } else {
            current.map_or(0, |i| (i + 1) % count)
        };
        self.focus_action(actions[i]);
    }

    fn select_page(&mut self, direction: i32) {
        let pages = Page::ALL;
        let i = (self.page as i32 + direction).rem_euclid(pages.len() as i32);
        self.navigate(pages[i as usize]);
        self.focus = Some(Action::Navigate(self.page));
    }

    fn record(&mut self, index: usize, vk: u32, mods: u32) {
        match vk {
            0x1b => {}
            0x08 | 0x2e => self.reset_key(index),
            _ => {
                let Some(value) = format_hotkey(mods, vk) else {
                    return;
                };
                (BINDINGS[index].set)(&mut self.draft.cfg, value);
            }
        }
        self.stop_recording();
    }

    fn adjust(&mut self, n: Number, value: i32) {
        let (_, lo, hi, _) = n.range();
        self.draft
            .edit(Field::Number(n), value.clamp(lo, hi).to_string());
        self.success = "";
    }

    fn scroll_by(&mut self, delta: i32) {
        self.scroll = (self.scroll + delta).clamp(0, self.layout().scroll_max);
        self.hover = None;
    }
}

/// 在 TranslateMessage 前拦截设置窗口专用按键；其它窗口、IME 与文本框编辑使用系统默认处理。
pub(crate) fn handle_key(msg: &MSG) -> bool {
    if !matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
        return false;
    }
    let Some((hwnd, recording, editor)) =
        with(|s| (s.hwnd, s.recording, s.editor.as_ref().map(|e| e.hwnd)))
    else {
        return false;
    };
    if msg.hwnd != hwnd && Some(msg.hwnd) != editor {
        return false;
    }
    // 非录制时让 Windows 处理 Alt+Space 等系统键，避免把窗口菜单误当作激活焦点控件。
    if msg.message == WM_SYSKEYDOWN && recording.is_none() {
        return false;
    }
    let vk = msg.wParam.0 as u32;
    let mods = modifiers();
    // 位 30 表示按键未松开。避免长按 Enter 启动录制后又录入 Enter，或 Esc 退出两层。
    if msg.lParam.0 & (1 << 30) != 0
        && (recording.is_some()
            || matches!(vk, 0x0d | 0x1b)
            || (editor.is_none() && vk == 0x20)
            || (vk == 0x53 && mods == MOD_CONTROL))
    {
        return true;
    }
    if let Some(index) = recording {
        with(|s| {
            s.record(index, vk, mods);
            s.refresh();
        });
        return true;
    }
    if vk == 0x53 && mods == MOD_CONTROL {
        invoke(Action::Save);
        return true;
    }
    if editor.is_some() {
        if !matches!(vk, 0x09 | 0x0d | 0x1b) {
            return false;
        }
        finish_edit();
        unsafe {
            let _ = SetFocus(hwnd);
        }
        if vk != 0x09 {
            with(State::refresh);
            return true;
        }
    }
    let shift = mods & MOD_SHIFT != 0;
    let Some(result) = with(|s| {
        let action = match (vk, s.focus) {
            (0x1b, _) => Some(Action::Cancel),
            (0x09, _) => {
                if mods & MOD_CONTROL != 0 {
                    s.select_page(if shift { -1 } else { 1 });
                } else {
                    s.tab(shift);
                }
                None
            }
            (0x0d | 0x20, Some(a)) => Some(a),
            (0x25..=0x28, Some(Action::Slide(n))) => {
                s.adjust(
                    n,
                    n.value(&s.draft.cfg).round() as i32
                        + if matches!(vk, 0x25 | 0x28) { -1 } else { 1 },
                );
                None
            }
            (0x26 | 0x28, Some(Action::Navigate(_)) | None) => {
                s.select_page(if vk == 0x26 { -1 } else { 1 });
                None
            }
            (0x21 | 0x22, _) => {
                s.scroll_by((s.size().1 - 160) * if vk == 0x21 { -1 } else { 1 });
                None
            }
            (0x23 | 0x24, _) => {
                s.scroll = if vk == 0x23 { s.layout().scroll_max } else { 0 };
                None
            }
            _ => return None,
        };
        s.refresh();
        Some(action)
    })
    .flatten() else {
        return false;
    };
    if let Some(a) = result {
        invoke(a);
    }
    true
}

impl State {
    fn drag(&mut self, x: i32, y: i32) {
        let Some(action @ (Action::Slide(_) | Action::Scroll)) = self.pressed else {
            return;
        };
        let view = self.layout();
        let Some(rect) = view.bounds(action) else {
            return;
        };
        if let Action::Slide(n) = action {
            let (_, lo, hi, _) = n.range();
            let p = (x - rect.left - 10) as f32 / (rect.width() - 20).max(1) as f32;
            self.adjust(
                n,
                lo + (p.clamp(0.0, 1.0) * (hi - lo) as f32).round() as i32,
            );
        } else {
            let range = (view.body_clip.height() - 12 - rect.height()).max(1);
            self.scroll = (self.drag_origin.1 + (y - self.drag_origin.0) * view.scroll_max / range)
                .clamp(0, view.scroll_max);
        }
    }

    fn hover(&mut self, next: Option<Action>) {
        if self.hover != next {
            self.motion.hover(self.hover, next);
            self.hover = next;
            self.refresh();
        }
    }
}

pub(super) fn pointer(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
    if msg == WM_MOUSELEAVE {
        with(|s| s.hover(None));
        return;
    }
    if msg == WM_MOUSEWHEEL {
        finish_edit();
        with(|s| {
            s.stop_recording();
            s.scroll_by(-((wp.0 >> 16) as i16 as i32) * 48 / 120);
            s.refresh();
        });
        return;
    }
    let Some((x, y, hit)) = with(|s| {
        let x = s.dip(lp.0 as i16 as i32);
        let y = s.dip((lp.0 >> 16) as i16 as i32);
        (x, y, s.layout().hit(x, y))
    }) else {
        return;
    };
    match msg {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                ..Default::default()
            };
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            with(|s| {
                s.hover(hit);
                if s.pressed.is_some() {
                    s.drag(x, y);
                    s.refresh();
                }
            });
        }
        WM_LBUTTONDOWN => {
            finish_edit();
            unsafe {
                let _ = SetFocus(hwnd);
                if hit.is_some() {
                    SetCapture(hwnd);
                }
            }
            with(|s| {
                s.stop_recording();
                s.pressed = hit;
                s.focus = None;
                s.drag_origin = (y, s.scroll);
                s.drag(x, y);
                s.refresh();
            });
        }
        WM_LBUTTONUP => {
            let clicked = with(|s| {
                let down = s.pressed.take();
                s.refresh();
                down.filter(|a| Some(*a) == hit)
            })
            .flatten();
            unsafe {
                let _ = ReleaseCapture();
            }
            if let Some(action) = clicked {
                invoke(action);
            }
        }
        _ => {}
    }
}
