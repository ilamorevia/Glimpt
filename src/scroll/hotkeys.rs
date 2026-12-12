//! 只在原窗口位于前台时借用五个输出与取消键。系统通知前台变化时立即归还，保存对话框期间也停用。

use std::cell::Cell;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, VK_ESCAPE,
    VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
};

use super::Command;
use crate::config::{parse_hotkey, AppConfig};
use crate::platform::tray::{HOTKEY_ID_CAPTURE, HOTKEY_ID_PIN, HOTKEY_ID_SCROLL};

const KEYS: [(u32, u32, Command); 5] = [
    (0, VK_ESCAPE.0 as u32, Command::Cancel),
    (0, VK_RETURN.0 as u32, Command::Copy),
    (MOD_CONTROL.0, b'C' as u32, Command::Copy),
    (MOD_CONTROL.0, b'S' as u32, Command::Save),
    (MOD_CONTROL.0, b'T' as u32, Command::Pin),
];

fn conflicts(spec: &str) -> bool {
    parse_hotkey(spec).is_some_and(|(mods, vk)| KEYS.iter().any(|&(m, k, _)| (m, k) == (mods, vk)))
}

/// 仅释放本程序自定义的重叠全局键，避免它们吞掉输出命令。返回真时，调用者须在会话结束后恢复当前配置。
pub(crate) fn suspend_conflicts(controller: HWND, cfg: &AppConfig) -> bool {
    let mut suspended = false;
    for (id, spec) in [
        (HOTKEY_ID_CAPTURE, &cfg.capture_hotkey),
        (HOTKEY_ID_SCROLL, &cfg.scroll_hotkey),
        (HOTKEY_ID_PIN, &cfg.pin_hotkey),
    ] {
        if conflicts(spec) && unsafe { UnregisterHotKey(controller, id) }.is_ok() {
            suspended = true;
        }
    }
    suspended
}

#[derive(Clone, Copy)]
struct Registration {
    target: HWND,
    bar: HWND,
    active: bool,
    registered: [bool; KEYS.len()],
}

impl Registration {
    fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;
        for (index, (mods, key, _)) in KEYS.iter().enumerate() {
            let id = index as i32 + 1;
            if active {
                let flags = HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT.0);
                self.registered[index] =
                    unsafe { RegisterHotKey(self.bar, id, flags, *key) }.is_ok();
            } else if self.registered[index] {
                unsafe {
                    let _ = UnregisterHotKey(self.bar, id);
                }
                self.registered[index] = false;
            }
        }
    }
}

thread_local! {
    // WINEVENT_OUTOFCONTEXT 的通知在注册线程的消息循环内分发，无需全局共享指针。
    static CURRENT: Cell<Option<Registration>> = const { Cell::new(None) };
}

/// # Safety
/// 只作为本线程 `EVENT_SYSTEM_FOREGROUND` 的进程外回调，参数不持有窗口所有权。
unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    sync_foreground();
}

fn sync_foreground() {
    if let Some(mut reg) = CURRENT.get() {
        reg.set_active(unsafe { GetForegroundWindow() } == reg.target);
        CURRENT.set(Some(reg));
    }
}

pub(super) struct Hotkeys(HWINEVENTHOOK);

impl Hotkeys {
    /// 只在会话处理消息时启用。若无法监听前台切换，则不注册全局键，避免误拦截其他应用。
    pub(super) fn new(target: HWND, bar: HWND) -> Self {
        if target.is_invalid() {
            return Self(HWINEVENTHOOK::default());
        }
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(foreground_changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if !hook.is_invalid() {
            CURRENT.set(Some(Registration {
                target,
                bar,
                active: false,
                registered: [false; KEYS.len()],
            }));
            sync_foreground();
        }
        Self(hook)
    }

    /// 丢弃已排队但切换前台后才处理的 `WM_HOTKEY`，也不响应注册失败的组合键。
    pub(super) fn command(&self, id: usize) -> Option<Command> {
        sync_foreground();
        let reg = CURRENT.get()?;
        let index = id.checked_sub(1)?;
        (*reg.registered.get(index)?).then(|| KEYS[index].2)
    }

    /// 供工具栏提示热键冲突。失焦时本来就不应注册，不视为冲突。
    pub(super) fn unavailable(&self) -> bool {
        sync_foreground();
        CURRENT
            .get()
            .is_none_or(|r| r.active && r.registered.contains(&false))
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        if let Some(mut reg) = CURRENT.take() {
            reg.set_active(false);
        }
        if !self.0.is_invalid() {
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_suspends_exact_custom_global_conflicts() {
        for key in ["Ctrl+T", "ctrl+c", "Ctrl+S", "Enter", "Esc"] {
            assert!(conflicts(key));
        }
        for key in [
            "F1",
            "F2",
            "F3",
            "Alt+S",
            "Ctrl+Shift+T",
            "Space",
            "PageDown",
        ] {
            assert!(!conflicts(key));
        }
    }

    #[test]
    fn only_reserves_the_five_capture_commands() {
        let ctrl = MOD_CONTROL.0;
        assert_eq!(
            KEYS,
            [
                (0, 0x1b, Command::Cancel),
                (0, 0x0d, Command::Copy),
                (ctrl, 0x43, Command::Copy),
                (ctrl, 0x53, Command::Save),
                (ctrl, 0x54, Command::Pin),
            ]
        );
    }
}
