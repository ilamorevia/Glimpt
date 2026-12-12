//! 手动长截图会话。取帧与用户输入解耦，只把原窗口内可靠的画面交给拼接器，直到明确取消或输出成功。

mod controls;
mod hotkeys;
mod preview;
mod stitch;
mod target;

use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PostQuitMessage, TranslateMessage, IDYES, MB_DEFBUTTON2,
    MB_ICONWARNING, MB_OK, MB_YESNO, MSG, WM_HOTKEY, WM_TIMER,
};

use crate::capture::gdi::{BitmapGuard, MemDcGuard, SelectObjectGuard};
use crate::capture_output::CaptureOutput;
use crate::types::{CapturedImage, RectI};
use crate::win_detect::TopWindow;
use controls::{create_ui_font, rgb, BrushGuard, Controls, TIMER, WM_ACTION};
pub(crate) use hotkeys::suspend_conflicts;
use hotkeys::Hotkeys;
use preview::Preview;
use stitch::{max_height_for_width, ScrollStitcher, StitchOutcome};
use target::Target;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Copy,
    Save,
    Pin,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Ready,
    Lost,
    Unavailable,
    Limit,
    Recovered(Instant),
}

impl Status {
    fn next(self, result: Option<StitchOutcome>, now: Instant) -> Self {
        match result {
            None => Self::Unavailable,
            Some(StitchOutcome::NoOverlap) => Self::Lost,
            Some(StitchOutcome::Limit) => Self::Limit,
            Some(_) => match self {
                Self::Lost | Self::Unavailable | Self::Limit => {
                    Self::Recovered(now + Duration::from_millis(850))
                }
                Self::Recovered(until) if now < until => self,
                _ => Self::Ready,
            },
        }
    }

    fn color(self) -> COLORREF {
        match self {
            Self::Ready => rgb(34, 211, 238),
            Self::Lost | Self::Limit => rgb(251, 156, 47),
            Self::Unavailable => rgb(148, 163, 184),
            Self::Recovered(_) => rgb(52, 211, 153),
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Ready => "手动滚动 · 可上下调整终点",
            Self::Lost => "未能拼接 · 请回滚到上一段",
            Self::Limit => "已达上限 · 可回滚或输出",
            Self::Unavailable => "采集暂停 · 请恢复原窗口并移开遮挡",
            Self::Recovered(_) => "已恢复拼接 · 可继续滚动",
        }
    }
}

// 等待连续两次稳定采样，而不是在按键的那一刻封存可能仍在惯性滚动的末帧。
struct Pending {
    action: Command,
    since: Instant,
    previous: Option<Option<StitchOutcome>>,
}

impl Pending {
    fn new(action: Command) -> Self {
        Self {
            action,
            since: Instant::now(),
            previous: None,
        }
    }

    fn settled(&mut self, outcome: Option<StitchOutcome>) -> bool {
        let previous = self.previous.replace(outcome);
        !matches!(
            outcome,
            Some(StitchOutcome::FirstFrame | StitchOutcome::Changed)
        ) && previous == Some(outcome)
    }
}

struct Session {
    stitcher: ScrollStitcher,
    region: RectI,
    status: Status,
    pending: Option<Pending>,
    retry_hint_until: Option<Instant>,
}

impl Session {
    fn new(region: RectI) -> Self {
        Self {
            stitcher: ScrollStitcher::new(),
            region,
            status: Status::Ready,
            pending: None,
            retry_hint_until: None,
        }
    }

    fn status_text(&self, keys_unavailable: bool) -> String {
        let hint = if self.pending.is_some() {
            "正在确认最后画面 · 请停止滚动"
        } else if self
            .retry_hint_until
            .is_some_and(|until| Instant::now() < until)
            && matches!(self.status, Status::Ready | Status::Recovered(_))
        {
            "画面仍在变化 · 请停稳后再试"
        } else if keys_unavailable && matches!(self.status, Status::Ready | Status::Recovered(_)) {
            "部分快捷键被占用 · 请使用下方按钮"
        } else {
            self.status.hint()
        };
        match self.stitcher.image() {
            Some(image) => format!("{hint}    {} × {}", image.width, image.height),
            None => hint.to_string(),
        }
    }

    fn sample(&mut self, frame: Option<CapturedImage>) -> Option<StitchOutcome> {
        let outcome = frame.map(|image| self.stitcher.push_frame(image));
        // 输出等待期间切走，不向新前台突然弹出确认框。已暂停时仍可通过工具栏主动输出已有部分。
        if outcome.is_none() && self.status != Status::Unavailable {
            self.pending = None;
        }
        self.status = self.status.next(outcome, Instant::now());
        outcome
    }

    // 事件回调只投递命令，统一在本线程取出后执行；窗口过程不保留会话借用。
    fn wait_for_sample(&mut self, controls: &Controls, keys: &Hotkeys) -> Result<bool, String> {
        let mut msg = MSG::default();
        loop {
            match unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 {
                0 => {
                    unsafe {
                        PostQuitMessage(msg.wParam.0 as i32);
                    }
                    return Ok(false);
                }
                -1 => return Err("长截图窗口消息读取失败".into()),
                _ => {}
            }
            if msg.hwnd == controls.bar() {
                let command = match msg.message {
                    WM_TIMER if msg.wParam.0 == TIMER => return Ok(true),
                    WM_HOTKEY => keys.command(msg.wParam.0),
                    WM_ACTION => controls.command(msg.wParam.0),
                    _ => None,
                };
                if let Some(action) = command {
                    if action == Command::Cancel {
                        return Ok(false);
                    }
                    if self.pending.is_none() {
                        self.retry_hint_until = None;
                        self.pending = Some(Pending::new(action));
                    }
                    continue;
                }
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn attempt(
        &self,
        action: Command,
        confirm_partial: impl FnOnce() -> bool,
        deliver: impl FnOnce(CaptureOutput) -> Result<Option<Rc<CapturedImage>>, String>,
    ) -> Result<Option<Rc<CapturedImage>>, String> {
        if action == Command::Cancel {
            return Ok(None);
        }
        if self.stitcher.image().is_none() {
            return Err("还没有可用画面，请先恢复原窗口。".into());
        }
        if matches!(self.status, Status::Lost | Status::Unavailable) && !confirm_partial() {
            return Ok(None);
        }
        let image = self
            .stitcher
            .snapshot()
            .ok_or("内存不足，无法生成输出副本。请回滚缩短长图后重试。")?;
        let output = match action {
            Command::Copy => CaptureOutput::CopyToClipboard(image),
            Command::Save => CaptureOutput::SaveToFile(image),
            Command::Pin => CaptureOutput::PinToScreen {
                image,
                screen_x: self.region.left + self.region.width() / 2,
                screen_y: self.region.top + self.region.height() / 2,
            },
            Command::Cancel => unreachable!(),
        };
        deliver(output)
    }
}

/// 在虚拟桌面物理像素选区内运行手动长截图。`windows` 和 `screen` 是框选前的 Z 序快照与定格画面。
/// `deliver` 只有成功时才返回原图；取消保存和写入错误都不会消费会话。主动退出返回 `Ok(None)`。
pub(crate) fn run_scroll_capture(
    region: RectI,
    windows: &[TopWindow],
    screen: CapturedImage,
    deliver: impl FnMut(CaptureOutput) -> Result<Option<Rc<CapturedImage>>, String>,
) -> Result<Option<Rc<CapturedImage>>, String> {
    let region = region.normalized();
    if region.width() < 16 || region.height() < 16 {
        return Err("长截图选区至少需要 16 × 16 像素".into());
    }
    if region.height() as u32 > max_height_for_width(region.width() as u32) {
        return Err("选区已超过长图高度或内存上限，请缩小选区".into());
    }
    let target = Target::lock(windows, region)?;
    let initial = target.initial_frame(&screen);
    drop(screen);
    run_session(
        region,
        initial,
        target.hwnd(),
        |overlays| {
            if !target.ready(overlays) {
                return None;
            }
            crate::capture::capture_region(region)
                .ok()
                .filter(|_| target.ready(overlays))
        },
        deliver,
    )
}

fn run_session(
    region: RectI,
    initial: Option<CapturedImage>,
    target: HWND,
    mut capture: impl FnMut([HWND; 3]) -> Option<CapturedImage>,
    mut deliver: impl FnMut(CaptureOutput) -> Result<Option<Rc<CapturedImage>>, String>,
) -> Result<Option<Rc<CapturedImage>>, String> {
    let mut session = Session::new(region);
    let controls = Controls::new(region)?;
    let bar = controls.bar();
    let mut preview = Preview::new(region, controls.work, Some(controls.bounds), controls.dpi)?;
    let mut keys = Hotkeys::new(target, bar);
    if let Some(image) = initial {
        preview.update(&image, 0, image.height, false);
        session.sample(Some(image));
    }
    // 等待选区覆盖层从 DWM 合成画面消失，再与定格首屏匹配。
    unsafe {
        let _ = DwmFlush();
    }
    loop {
        let frame = capture([controls.border(), bar, preview.hwnd()]);
        let old_status = session.status;
        let old_direction = session.stitcher.bottom_up();
        let outcome = session.sample(frame);
        if matches!(
            outcome,
            Some(StitchOutcome::FirstFrame | StitchOutcome::Changed)
        ) || (session.status == Status::Limit && old_status != Status::Limit)
            || old_direction != session.stitcher.bottom_up()
        {
            let st = &session.stitcher;
            if let Some(image) = st.image() {
                preview.update(
                    image,
                    st.viewport_top(),
                    region.height() as u32,
                    st.bottom_up(),
                );
            }
        }
        controls.update(
            session.status.color(),
            session.status_text(keys.unavailable()),
        );

        if let Some(pending) = &mut session.pending {
            if pending.settled(outcome) {
                let action = pending.action;
                session.pending = None;
                // 对话框会运行嵌套消息循环。先释放会话快捷键，Esc 只关闭对话框，不丢弃截图。
                drop(keys);
                let restore = controls.hide_for_dialog(preview.hwnd());
                let result = session.attempt(
                    action,
                    || {
                        crate::show_message_box(
                            bar,
                            "Glimpt · 手动长截图",
                            "当前画面尚未匹配。是否仅输出已经成功拼接的部分？\n选择“否”可继续调整。",
                            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
                        ) == IDYES
                    },
                    &mut deliver,
                );
                match result {
                    Ok(Some(image)) => return Ok(Some(image)),
                    Ok(None) => {}
                    Err(err) => {
                        crate::show_message_box(
                            bar,
                            "Glimpt · 输出失败",
                            &format!("{err}\n\n长截图已保留，可重试或选择其他输出方式。"),
                            MB_OK | MB_ICONWARNING,
                        );
                    }
                }
                restore();
                keys = Hotkeys::new(target, bar);
            } else if pending.since.elapsed() >= Duration::from_secs(2) {
                // 快速滚动持续不停时不偷偷截断，也不锁死输出或取消入口。
                session.pending = None;
                session.retry_hint_until = Some(Instant::now() + Duration::from_secs(2));
            }
        }

        if !session.wait_for_sample(&controls, &keys)? {
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod tests;
