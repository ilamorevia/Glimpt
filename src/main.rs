//! Entry point for Glimpt — lightweight native Windows screenshot, annotation, OCR, and pin tool.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod annotation;
pub mod capture;
mod capture_output;
pub mod config;
pub mod ocr;
pub mod overlay;
pub mod pin;
pub mod platform;
pub mod render;
pub mod scroll;
pub mod translate;
pub mod types;
pub mod ui;
pub mod updater;
pub mod win_detect;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, IsWindow, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetWindowLongPtrW, TranslateMessage, CREATESTRUCTW, GWLP_USERDATA, IDYES, MB_ICONERROR,
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_YESNO, MESSAGEBOX_RESULT,
    MESSAGEBOX_STYLE, MSG, WM_APP, WM_COMMAND, WM_CONTEXTMENU, WM_DESTROY, WM_HOTKEY,
    WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCCREATE, WM_NCDESTROY, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::capture_output::CaptureOutput;
use crate::config::{AppConfig, ConfigFile};
use crate::overlay::OverlayAction;
use crate::pin::PinManager;
use crate::platform::tray::{
    TrayIcon, HOTKEY_ID_CAPTURE, HOTKEY_ID_PIN, HOTKEY_ID_SCROLL, IDM_CAPTURE, IDM_CHECK_UPDATE,
    IDM_CLOSE_ALL_PINS, IDM_DISABLE_CLICKTHROUGH, IDM_EXIT, IDM_PIN, IDM_PIN_CLIPBOARD,
    IDM_SCROLL_CAPTURE, IDM_SETTINGS, WM_TRAY_ICON,
};
use crate::platform::{clipboard, tray};
use crate::types::CapturedImage;
use crate::ui::result_window::WM_PIN_TEXT_REQUEST;
use crate::ui::settings;
use crate::updater::{UpdateCheckOutcome, UpdateInfo};
use crate::win_detect::WindowDetector;

const CONTROLLER_WINDOW_CLASS: PCWSTR = w!("GlimptControllerWindow");
const SINGLE_INSTANCE_MUTEX: PCWSTR = w!("Local\\GlimptSingleInstanceMutex");
const WM_UPDATE_CHECK_DONE: u32 = WM_APP + 310;
const WM_UPDATE_APPLY_DONE: u32 = WM_APP + 311;
const RELEASE_NOTES_MAX_CHARS: usize = 400;

struct UpdateCheckCompletion {
    silent: bool,
    result: Result<UpdateCheckOutcome, String>,
}

static PENDING_UPDATE_CHECKS: OnceLock<Mutex<VecDeque<UpdateCheckCompletion>>> = OnceLock::new();
static PENDING_UPDATE_APPLY: OnceLock<Mutex<Option<Result<(), String>>>> = OnceLock::new();

fn pending_update_checks() -> &'static Mutex<VecDeque<UpdateCheckCompletion>> {
    PENDING_UPDATE_CHECKS.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn pending_update_apply() -> &'static Mutex<Option<Result<(), String>>> {
    PENDING_UPDATE_APPLY.get_or_init(|| Mutex::new(None))
}

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn init() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    fn acquire() -> Option<Self> {
        unsafe {
            let handle = CreateMutexW(None, false, SINGLE_INSTANCE_MUTEX).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self { handle })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[derive(Default)]
struct ControllerState {
    config: AppConfig,
    file: Option<ConfigFile>,
    tray: Option<TrayIcon>,
    pin_manager: PinManager,
    in_capture: bool,
    last_capture: Option<PinImage>,
    update_in_progress: bool,
    applying_update: bool,
    shutting_down: Arc<AtomicBool>,
    taskbar_created_msg: u32,
}

impl ControllerState {
    fn finish_capture(&mut self, delivered: Option<PinImage>) {
        self.in_capture = false;
        // 只保留本次运行最后一次成功输出的图像；取消、失败、OCR 和取色均不替换它。
        if let Some(image) = delivered {
            self.last_capture = Some(image);
            if let Some(tray) = self.tray.as_mut() {
                tray.play_shutter();
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn show_message_box(
    hwnd: HWND,
    title: &str,
    text: &str,
    flags: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
    let title_w = to_wide_null(title);
    let text_w = to_wide_null(text);
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(text_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            flags | MB_SETFOREGROUND,
        )
    }
}

fn has_update_source(cfg: &AppConfig) -> bool {
    !cfg.update_repo.trim().is_empty() || !cfg.update_manifest_url.trim().is_empty()
}

fn truncate_release_notes(notes: &str, max_chars: usize) -> String {
    let trimmed = notes.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut chars = trimmed.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}

fn is_markdown_hr(trimmed: &str) -> bool {
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() < 3 {
        return false;
    }
    let first = compact.chars().next().unwrap_or_default();
    matches!(first, '-' | '*' | '_') && compact.chars().all(|c| c == first)
}

fn format_release_notes_for_dialog(raw: &str, max_chars: usize) -> String {
    let mut cleaned_lines: Vec<String> = Vec::new();
    let mut in_code_fence = false;
    let mut prev_blank = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();

        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }

        if is_markdown_hr(trimmed) {
            break;
        }

        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            if heading.starts_with("下载") {
                break;
            }
            let heading_key = heading.trim_end_matches(['：', ':']).trim();
            if heading_key.is_empty() || heading_key == "更新内容" || heading_key == "更新说明"
            {
                continue;
            }
            let stripped = heading.replace("**", "").replace("__", "").replace('`', "");
            if !stripped.is_empty() {
                cleaned_lines.push(stripped);
                prev_blank = false;
            }
            continue;
        }

        if trimmed.is_empty() {
            if !cleaned_lines.is_empty() && !prev_blank {
                cleaned_lines.push(String::new());
                prev_blank = true;
            }
            continue;
        }

        let line_body = if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            format!("• {}", rest.trim())
        } else {
            trimmed.to_string()
        };

        let stripped = line_body
            .replace("**", "")
            .replace("__", "")
            .replace('`', "");
        if !stripped.is_empty() {
            cleaned_lines.push(stripped);
            prev_blank = false;
        }
    }

    while cleaned_lines.last().is_some_and(|l| l.is_empty()) {
        cleaned_lines.pop();
    }

    if cleaned_lines.is_empty() {
        return String::new();
    }

    let mut result = String::new();
    let mut used_chars = 0usize;
    let mut truncated = false;

    for line in cleaned_lines {
        let line_chars = line.chars().count();
        let sep_chars = if result.is_empty() { 0 } else { 1 };
        if used_chars + sep_chars + line_chars > max_chars {
            if result.is_empty() {
                return truncate_release_notes(&line, max_chars);
            }
            truncated = true;
            break;
        }
        if !result.is_empty() {
            result.push('\n');
            used_chars += 1;
        }
        result.push_str(&line);
        used_chars += line_chars;
    }

    let result = result.trim_end().to_string();
    if truncated {
        format!("{result}\n...")
    } else {
        result
    }
}

fn format_update_available_prompt(info: &UpdateInfo, current_version: &str) -> String {
    let notes = format_release_notes_for_dialog(&info.notes, RELEASE_NOTES_MAX_CHARS);
    if notes.is_empty() {
        format!(
            "发现新版本 v{}（当前 v{}）。\n\n是否立即下载并自动更新重启？",
            info.version, current_version
        )
    } else {
        format!(
            "发现新版本 v{}（当前 v{}）。\n\n更新内容：\n{}\n\n是否立即下载并自动更新重启？",
            info.version, current_version, notes
        )
    }
}

fn with_controller_state<R>(
    hwnd: HWND,
    f: impl FnOnce(&RefCell<ControllerState>) -> R,
) -> Option<R> {
    if unsafe { !IsWindow(hwnd).as_bool() } {
        return None;
    }
    let state_ptr =
        unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ControllerState> };
    if state_ptr.is_null() {
        return None;
    }
    let cell = unsafe { &*state_ptr };
    Some(f(cell))
}

fn spawn_silent_startup_update_check(hwnd: HWND, cfg: AppConfig, shutting_down: Arc<AtomicBool>) {
    let hwnd_raw = hwnd.0 as usize;
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(5));
        if shutting_down.load(Ordering::Acquire) {
            return;
        }
        let result = updater::check_for_updates(&cfg);
        if shutting_down.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut queue) = pending_update_checks().lock() {
            queue.push_back(UpdateCheckCompletion {
                silent: true,
                result,
            });
        } else {
            return;
        }
        let target_hwnd = HWND(hwnd_raw as *mut c_void);
        if !shutting_down.load(Ordering::Acquire) && unsafe { IsWindow(target_hwnd).as_bool() } {
            unsafe {
                let _ = PostMessageW(target_hwnd, WM_UPDATE_CHECK_DONE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

fn trigger_check_for_updates(hwnd: HWND, cell: &RefCell<ControllerState>) {
    let (cfg, shutting_down) = {
        let Ok(mut state) = cell.try_borrow_mut() else {
            return;
        };
        if state.update_in_progress {
            drop(state);
            tray::show_balloon_tip(hwnd, "Glimpt", "正在检查或下载更新，请稍候...");
            return;
        }
        state.update_in_progress = true;
        (state.config.clone(), Arc::clone(&state.shutting_down))
    };

    // 更新源与其他设置一样，只有保存或显式重新加载后才能生效。
    let hwnd_raw = hwnd.0 as usize;
    thread::spawn(move || {
        let result = updater::check_for_updates(&cfg);
        if shutting_down.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut queue) = pending_update_checks().lock() {
            queue.push_back(UpdateCheckCompletion {
                silent: false,
                result,
            });
        } else {
            return;
        }
        let target_hwnd = HWND(hwnd_raw as *mut c_void);
        if !shutting_down.load(Ordering::Acquire) && unsafe { IsWindow(target_hwnd).as_bool() } {
            unsafe {
                let _ = PostMessageW(target_hwnd, WM_UPDATE_CHECK_DONE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

fn start_update_download_and_apply(hwnd: HWND, info: UpdateInfo) {
    let Some(shutting_down) = with_controller_state(hwnd, |cell| {
        cell.try_borrow_mut().ok().map(|mut state| {
            state.applying_update = true;
            Arc::clone(&state.shutting_down)
        })
    })
    .flatten() else {
        return;
    };

    tray::show_balloon_tip(
        hwnd,
        "Glimpt",
        &format!("正在下载更新 v{}...", info.version),
    );

    let hwnd_raw = hwnd.0 as usize;
    thread::spawn(move || {
        let result = updater::download_and_apply_update(&info);
        if shutting_down.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut guard) = pending_update_apply().lock() {
            *guard = Some(result);
        } else {
            return;
        }
        let target_hwnd = HWND(hwnd_raw as *mut c_void);
        if !shutting_down.load(Ordering::Acquire) && unsafe { IsWindow(target_hwnd).as_bool() } {
            unsafe {
                let _ = PostMessageW(target_hwnd, WM_UPDATE_APPLY_DONE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

fn set_update_in_progress(hwnd: HWND, in_progress: bool) {
    let _ = with_controller_state(hwnd, |cell| {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.update_in_progress = in_progress;
            if !in_progress {
                state.applying_update = false;
            }
        }
    });
}

fn handle_update_check_done(hwnd: HWND) {
    loop {
        let next = pending_update_checks()
            .lock()
            .ok()
            .and_then(|mut queue| queue.pop_front());
        let Some(completion) = next else {
            break;
        };

        if completion.silent {
            if let Ok(UpdateCheckOutcome::Available(info)) = completion.result {
                let busy = with_controller_state(hwnd, |cell| {
                    cell.try_borrow()
                        .map(|state| state.update_in_progress)
                        .unwrap_or(false)
                })
                .unwrap_or(false);
                if !busy {
                    tray::show_balloon_tip(
                        hwnd,
                        "Glimpt 发现新版本",
                        &format!(
                            "检测到新版本 v{}（当前 v{}），右键托盘点击「检查更新」即可一键升级。",
                            info.version,
                            updater::CURRENT_VERSION
                        ),
                    );
                }
            }
            continue;
        }

        // 对话框会分派嵌套消息，不能跨窗口调用持有控制器借用。
        match completion.result {
            Ok(UpdateCheckOutcome::NotConfigured) => {
                let resp = show_message_box(
                    hwnd,
                    "Glimpt — 检查更新",
                    "尚未配置更新源。请手动编辑 config.toml 的 [update]，配置可信来源后在设置中心重新加载。\n\n是否打开设置中心？",
                    MB_YESNO | MB_ICONINFORMATION,
                );
                set_update_in_progress(hwnd, false);
                if resp == IDYES {
                    show_settings(hwnd, false);
                }
            }
            Ok(UpdateCheckOutcome::UpToDate { current }) => {
                let _ = show_message_box(
                    hwnd,
                    "Glimpt — 检查更新",
                    &format!("Glimpt 当前已是最新版本 (v{current})。"),
                    MB_OK | MB_ICONINFORMATION,
                );
                set_update_in_progress(hwnd, false);
            }
            Ok(UpdateCheckOutcome::Available(info)) => {
                let prompt = format_update_available_prompt(&info, updater::CURRENT_VERSION);
                let resp = show_message_box(
                    hwnd,
                    "Glimpt — 发现新版本",
                    &prompt,
                    MB_YESNO | MB_ICONINFORMATION,
                );
                // 更新会启动新进程并销毁旧窗口，下载前先让用户决定如何处理未保存的草稿。
                if resp == IDYES && settings::request_close() {
                    start_update_download_and_apply(hwnd, info);
                } else {
                    set_update_in_progress(hwnd, false);
                }
            }
            Err(err) => {
                let _ = show_message_box(
                    hwnd,
                    "Glimpt — 检查更新",
                    &format!("检查更新失败：{err}"),
                    MB_OK | MB_ICONWARNING,
                );
                set_update_in_progress(hwnd, false);
            }
        }
    }
}

fn handle_update_apply_done(hwnd: HWND) {
    let result = pending_update_apply()
        .lock()
        .ok()
        .and_then(|mut guard| guard.take());
    let Some(result) = result else {
        return;
    };

    match result {
        Ok(()) => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        Err(err) => {
            set_update_in_progress(hwnd, false);
            let _ = show_message_box(
                hwnd,
                "Glimpt — 自动更新",
                &format!("自动更新失败：{err}"),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureMode {
    Standard,
    Scrolling,
}

// 贴图比例取决于实际输出方式，不能凭图片纵横比或最初按的是 F1 还是 F2 推断。
#[derive(Clone)]
struct PinImage {
    image: Rc<CapturedImage>,
    mode: CaptureMode,
}

impl PinImage {
    fn standard(image: Rc<CapturedImage>) -> Self {
        Self {
            image,
            mode: CaptureMode::Standard,
        }
    }
}

fn deliver_capture(
    hwnd: HWND,
    cfg: &AppConfig,
    output: CaptureOutput,
    mode: CaptureMode,
) -> Result<Option<Rc<CapturedImage>>, String> {
    output.deliver(
        cfg.jpeg_quality,
        || tray::show_save_image_dialog(hwnd, &cfg.default_save_format),
        |image| clipboard::copy_image_to_clipboard(hwnd, image),
        |image, x, y| {
            with_controller_state(hwnd, |cell| {
                let mut state = cell.try_borrow_mut().map_err(|e| e.to_string())?;
                match mode {
                    CaptureMode::Standard => state.pin_manager.create_pin(image, x, y, cfg),
                    CaptureMode::Scrolling => state.pin_manager.create_scroll_pin(image, x, y, cfg),
                }
            })
            .ok_or_else(|| "截图窗口已关闭".to_string())?
        },
    )
}

fn run_capture(hwnd: HWND, mode: CaptureMode, cfg: &AppConfig) -> Option<PinImage> {
    let detector = WindowDetector::snapshot(None);
    let screen = capture::capture_virtual_screen().ok()?;
    let action = match mode {
        CaptureMode::Standard => overlay::run_capture_overlay(&screen, &detector, cfg).ok()?,
        CaptureMode::Scrolling => OverlayAction::StartScrollCapture {
            region_screen: overlay::run_scroll_region_selector(&screen, &detector, cfg).ok()??,
        },
    };
    match action {
        OverlayAction::Cancelled => None,
        OverlayAction::Output(output) => {
            drop(screen);
            deliver_capture(hwnd, cfg, output, CaptureMode::Standard)
                .ok()
                .flatten()
                .map(PinImage::standard)
        }
        OverlayAction::StartScrollCapture { region_screen } => {
            // 先由长截图会话执行输出，失败时仍能使用原来的拼接基准和预览。
            let suspended = scroll::suspend_conflicts(hwnd, cfg);
            let result = scroll::run_scroll_capture(
                region_screen,
                detector.top_windows(),
                screen,
                |output| deliver_capture(hwnd, cfg, output, CaptureMode::Scrolling),
            );
            if suspended {
                // 会话中可能从托盘重载过配置，恢复时以当前配置为准。
                let current = with_controller_state(hwnd, |cell| {
                    cell.try_borrow().ok().map(|state| state.config.clone())
                });
                if let Some(Some(current)) = current {
                    tray::unregister_app_hotkeys(hwnd);
                    register_hotkeys_with_feedback(hwnd, &current, None);
                }
            }
            match result {
                Ok(output) => output.map(|image| PinImage {
                    image,
                    mode: CaptureMode::Scrolling,
                }),
                Err(err) => {
                    tray::show_balloon_tip(
                        hwnd,
                        "Glimpt 滚动截图",
                        &format!("滚动截图失败：{err}"),
                    );
                    None
                }
            }
        }
        OverlayAction::CopyColor(color_text) => {
            let _ = clipboard::copy_text_to_clipboard(hwnd, &color_text);
            None
        }
        OverlayAction::Ocr {
            image,
            auto_translate,
        } => {
            drop(screen);
            let text = match ocr::recognize_image(&image, &cfg.ocr_language) {
                Ok(t) if !t.trim().is_empty() => t,
                Ok(_) => "未识别到文字".to_string(),
                Err(err) => format!("OCR 识别失败：{err}"),
            };
            ui::result_window::show_ocr_result_window(hwnd, text, auto_translate, cfg.clone());
            None
        }
    }
}

fn trigger_capture(hwnd: HWND, mode: CaptureMode) {
    let Some(cfg) = with_controller_state(hwnd, |cell| {
        let mut state = cell.try_borrow_mut().ok()?;
        if state.in_capture {
            return None;
        }
        state.in_capture = true;
        if let Some(tray) = state.tray.as_mut() {
            tray.stop_shutter();
        }
        Some(state.config.clone())
    })
    .flatten() else {
        return;
    };

    // 选区、滚动和另存为都会处理嵌套消息，保持截图标记但不跨消息循环借用控制器。
    let hidden = settings::hide_for_capture();
    let delivered = run_capture(hwnd, mode, &cfg);
    settings::restore_after_capture(hidden);

    with_controller_state(hwnd, |cell| {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.finish_capture(delivered);
        }
    });
}

fn trigger_pin_ocr_text(cell: &RefCell<ControllerState>) {
    let Some(text) = ui::result_window::take_pending_pin_text() else {
        return;
    };
    let Ok(img) = pin::render_text_to_pin_image(&text) else {
        return;
    };
    pin_at_cursor(cell, PinImage::standard(Rc::new(img)));
}

fn pin_at_cursor(cell: &RefCell<ControllerState>, pin: PinImage) {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    if let Ok(mut state) = cell.try_borrow_mut() {
        let st = &mut *state;
        let img = pin.image;
        let _ = match pin.mode {
            CaptureMode::Standard => {
                let x = pt.x - (img.width as i32) / 2;
                let y = pt.y - (img.height as i32) / 2;
                st.pin_manager.create_pin(img, x, y, &st.config)
            }
            CaptureMode::Scrolling => st
                .pin_manager
                .create_scroll_pin(img, pt.x, pt.y, &st.config),
        };
    }
}

fn register_hotkeys_with_feedback(hwnd: HWND, cfg: &AppConfig, success_msg: Option<&str>) {
    match tray::register_app_hotkeys(hwnd, cfg) {
        Ok(()) => {
            if let Some(msg) = success_msg {
                tray::show_balloon_tip(hwnd, "Glimpt", msg);
            }
        }
        Err(err_msg) => {
            tray::show_balloon_tip(
                hwnd,
                "Glimpt 热键冲突",
                &format!(
                    "部分快捷键注册失败，可能已被其他程序占用：{err_msg}\n请右键托盘打开「设置中心 → 快捷键」。"
                ),
            );
        }
    }
}

enum PinSource {
    LatestOrClipboard,
    Clipboard,
}

fn select_pin_image(
    cell: &RefCell<ControllerState>,
    source: PinSource,
    read_image: impl FnOnce() -> Result<Option<CapturedImage>, String>,
    read_text: impl FnOnce() -> Result<Option<String>, String>,
) -> Option<PinImage> {
    {
        let state = cell.try_borrow().ok()?;
        // 截图过程中不弹出旧贴图，避免滚动采集把它拼进长图。
        if state.in_capture {
            return None;
        }
        if let (PinSource::LatestOrClipboard, Some(image)) = (source, &state.last_capture) {
            return Some(image.clone());
        }
    }
    // 读取剪贴板前释放控制器借用。遇到同时含有图文的内容时优先贴出图片。
    if let Ok(Some(image)) = read_image() {
        return Some(PinImage::standard(Rc::new(image)));
    }
    let text = read_text().ok()??;
    pin::render_text_to_pin_image(&text)
        .ok()
        .map(Rc::new)
        .map(PinImage::standard)
}

fn trigger_pin(cell: &RefCell<ControllerState>, source: PinSource) {
    if let Some(image) = select_pin_image(
        cell,
        source,
        clipboard::read_image_from_clipboard,
        clipboard::read_text_from_clipboard,
    ) {
        pin_at_cursor(cell, image);
    }
}

thread_local! {
    static CONTROLLER: Cell<HWND> = Cell::default();
}

/// 在 UI 线程取得本次操作的配置快照；工作线程或控制器已退出时返回 None。
pub(crate) fn current_config() -> Option<AppConfig> {
    with_controller_state(CONTROLLER.get(), |cell| {
        cell.try_borrow().ok().map(|state| state.config.clone())
    })
    .flatten()
}

fn show_settings(hwnd: HWND, about: bool) {
    let config = with_controller_state(hwnd, |cell| {
        cell.try_borrow()
            .ok()
            .filter(|state| !state.in_capture && !state.applying_update)
            .map(|state| state.config.clone())
    })
    .flatten();
    if let Some(config) = config {
        if let Err(message) = settings::show(hwnd, config, about) {
            tray::show_balloon_tip(hwnd, "设置中心打开失败", &message);
        }
    }
}

/// 设置窗口录制时只暂停本程序自己的三个全局热键。结束时恢复已保存的键位。
fn pause_hotkeys(hwnd: HWND, paused: bool) {
    if paused {
        tray::unregister_app_hotkeys(hwnd);
    } else if let Some(cfg) = current_config() {
        register_hotkeys_with_feedback(hwnd, &cfg, None);
    }
}

/// 切换全局键的注册具有副作用。即便只成功注册了部分新键，也必须整组回退。
fn replace_hotkeys(
    old: &AppConfig,
    next: &AppConfig,
    mut register: impl FnMut(&AppConfig) -> Result<(), String>,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if old.capture_hotkey == next.capture_hotkey
        && old.pin_hotkey == next.pin_hotkey
        && old.scroll_hotkey == next.scroll_hotkey
    {
        return commit();
    }
    if let Err(mut error) = register(next).and_then(|_| commit()) {
        if let Err(restore) = register(old) {
            error.push_str(&format!("\n部分原热键未能恢复：{restore}"));
        }
        return Err(error);
    }
    Ok(())
}

/// 在控制器线程一次发布整份已验证的配置。重载不得写回旧草稿或修改启动项。
fn apply_settings(
    hwnd: HWND,
    next: &AppConfig,
    reload: Option<ConfigFile>,
    startup: Option<(Option<String>, bool)>,
) -> Result<(), String> {
    next.validate()?;
    with_controller_state(hwnd, |cell| {
        let mut state = cell.try_borrow_mut().map_err(|_| "程序正忙，请重试。")?;
        if state.in_capture {
            return Err("请在截图结束后重试。".into());
        }
        let old = state.config.clone();
        settings::keys::validate(&old, next)?;
        replace_hotkeys(
            &old,
            next,
            |cfg| {
                tray::unregister_app_hotkeys(hwnd);
                tray::register_app_hotkeys(hwnd, cfg)
            },
            || {
                if let Some(file) = reload {
                    state.file = Some(file);
                    return Ok(());
                }
                let file = state
                    .file
                    .as_mut()
                    .ok_or("启动时未能载入配置，请先修复并重新加载文件。")?;
                if let Some((previous, enable)) = &startup {
                    if tray::startup_command()? != *previous {
                        return Err("启动项已被其他程序更改，请重新加载。".into());
                    }
                    let command = enable.then(tray::current_command).transpose()?;
                    tray::write_startup(command.as_deref())?;
                }
                // 配置替换是最后一个可能失败的步骤。失败时恢复完整启动命令，包括旧路径。
                if let Err(mut err) = file.save(next) {
                    if let Some((previous, _)) = startup {
                        if let Err(restore) = tray::write_startup(previous.as_deref()) {
                            err.push_str(&format!("\n恢复启动项失败：{restore}"));
                        }
                    }
                    return Err(err);
                }
                Ok(())
            },
        )?;
        state.pin_manager.apply_settings(next);
        state.config = next.clone();
        Ok(())
    })
    .ok_or("控制器已关闭。")?
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = &*(lparam.0 as *const CREATESTRUCTW);
        let state_ptr = cs.lpCreateParams as *mut RefCell<ControllerState>;
        if !state_ptr.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
        }
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ControllerState>;
    if state_ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(state_ptr as *mut RefCell<ControllerState>));
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    // Handle async updater completions before borrowing state_ptr so no &RefCell
    // reference remains alive across modal MessageBoxW loops.
    if msg == WM_UPDATE_CHECK_DONE {
        handle_update_check_done(hwnd);
        return LRESULT(0);
    }
    if msg == WM_UPDATE_APPLY_DONE {
        handle_update_apply_done(hwnd);
        return LRESULT(0);
    }

    let cell = &*state_ptr;

    let taskbar_created_msg = cell
        .try_borrow()
        .map(|s| s.taskbar_created_msg)
        .unwrap_or(0);
    if taskbar_created_msg != 0 && msg == taskbar_created_msg {
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.tray = None;
        }
        let recreated = TrayIcon::new(hwnd).ok();
        if let Ok(mut state) = cell.try_borrow_mut() {
            state.tray = recreated;
        }
        return LRESULT(0);
    }

    match msg {
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HOTKEY_ID_CAPTURE => trigger_capture(hwnd, CaptureMode::Standard),
                HOTKEY_ID_PIN => trigger_pin(cell, PinSource::LatestOrClipboard),
                HOTKEY_ID_SCROLL => trigger_capture(hwnd, CaptureMode::Scrolling),
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == tray::SHUTTER_TIMER_ID => {
            if let Ok(mut state) = cell.try_borrow_mut() {
                if let Some(tray) = state.tray.as_mut() {
                    tray.tick_shutter();
                }
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => trigger_capture(hwnd, CaptureMode::Standard),
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let cfg_opt = cell
                        .try_borrow()
                        .ok()
                        .filter(|s| s.tray.is_some())
                        .map(|s| s.config.clone());
                    if let Some(cfg) = cfg_opt {
                        tray::show_tray_context_menu_with_config(hwnd, &cfg);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = (wparam.0 & 0xFFFF) as u32;
            match cmd {
                IDM_CAPTURE => trigger_capture(hwnd, CaptureMode::Standard),
                IDM_SCROLL_CAPTURE => trigger_capture(hwnd, CaptureMode::Scrolling),
                IDM_PIN => trigger_pin(cell, PinSource::LatestOrClipboard),
                IDM_PIN_CLIPBOARD => trigger_pin(cell, PinSource::Clipboard),
                IDM_DISABLE_CLICKTHROUGH => {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.pin_manager.disable_all_click_through();
                    }
                }
                IDM_CLOSE_ALL_PINS => {
                    if let Ok(mut state) = cell.try_borrow_mut() {
                        state.pin_manager.close_all();
                    }
                }
                IDM_SETTINGS => show_settings(hwnd, false),
                IDM_CHECK_UPDATE => trigger_check_for_updates(hwnd, cell),
                tray::IDM_ABOUT => show_settings(hwnd, true),
                IDM_EXIT if settings::request_close() => {
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_PIN_TEXT_REQUEST => {
            trigger_pin_ocr_text(cell);
            LRESULT(0)
        }
        WM_DESTROY => {
            CONTROLLER.set(HWND::default());
            tray::unregister_app_hotkeys(hwnd);
            if let Ok(mut state) = cell.try_borrow_mut() {
                state.shutting_down.store(true, Ordering::Release);
                state.pin_manager.close_all();
                state.tray = None;
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    // Wait for a replaced previous instance to exit and clean up any leftover `.old` binary
    // before acquiring the single-instance mutex.
    updater::cleanup_old_binary_and_wait_arg();

    // Enable Per-Monitor DPI Awareness v2 before creating any windows.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let _com = ComGuard::init();

    // Enforce single running instance.
    let Some(_instance_guard) = SingleInstanceGuard::acquire() else {
        return;
    };

    // 解析失败时只使用内存默认值；未取得有效快照前不允许从设置页写回。
    let (file, problem) = match ConfigFile::open(&config::config_path()) {
        Ok(file) => (Some(file), None),
        Err(message) => (None, Some(message)),
    };
    // 无法判断原配置是否指定私有服务时，禁用联网翻译，不能把文字发给默认公共服务。
    let cfg = file
        .as_ref()
        .map(|file| file.cfg.clone())
        .unwrap_or_else(|| AppConfig {
            translate_provider: "unavailable".into(),
            ..Default::default()
        });

    let hinstance = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(controller_wnd_proc),
        hInstance: hinstance.into(),
        lpszClassName: CONTROLLER_WINDOW_CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wc) } == 0 {
        return;
    }

    let taskbar_created_msg = tray::register_taskbar_created_message();
    let shutting_down = Arc::new(AtomicBool::new(false));

    let state = Box::new(RefCell::new(ControllerState {
        config: cfg.clone(),
        file,
        shutting_down: Arc::clone(&shutting_down),
        taskbar_created_msg,
        ..Default::default()
    }));
    let state_ptr = Box::into_raw(state);

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CONTROLLER_WINDOW_CLASS,
            w!("Glimpt"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            HWND::default(),
            None,
            hinstance,
            Some(state_ptr as *const c_void),
        )
    };

    let hwnd = match hwnd {
        Ok(h) if !h.is_invalid() => h,
        _ => {
            unsafe { drop(Box::from_raw(state_ptr)) };
            return;
        }
    };

    // Attach system tray icon, bind pin owner HWND, and register global hotkeys.
    unsafe {
        let cell = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<ControllerState>);
        if let Ok(mut st) = cell.try_borrow_mut() {
            st.pin_manager.set_owner(hwnd);
            if let Ok(icon) = TrayIcon::new(hwnd) {
                st.tray = Some(icon);
            }
        }
    }
    CONTROLLER.set(hwnd);
    register_hotkeys_with_feedback(hwnd, &cfg, None);
    if let Some(message) = problem {
        tray::show_balloon_tip(
            hwnd,
            "配置加载失败",
            &format!("暂用默认值，请在设置中心修复后重载。{message}"),
        );
    }

    if cfg.auto_check_updates && has_update_source(&cfg) {
        spawn_silent_startup_update_check(hwnd, cfg.clone(), shutting_down);
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 } {
        if settings::handle_key(&msg) {
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    capture::dxgi::release_thread_session();
    render::d2d::release_thread_factories();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_failure_restores_previous_bindings_before_returning() {
        let old = AppConfig::default();
        let next = AppConfig {
            capture_hotkey: "F8".into(),
            ..old.clone()
        };
        for occupied in [true, false] {
            let mut attempts = Vec::new();
            let mut wrote = false;
            let result = replace_hotkeys(
                &old,
                &next,
                |cfg| {
                    attempts.push(cfg.capture_hotkey.clone());
                    if occupied && *cfg == next {
                        Err("快捷键已占用".into())
                    } else {
                        Ok(())
                    }
                },
                || {
                    wrote = true;
                    Err("配置只读".into())
                },
            );
            assert!(result.is_err());
            assert_eq!(wrote, !occupied);
            assert_eq!(attempts, ["F8", "F1"]);
        }
        let other = AppConfig {
            jpeg_quality: 88,
            ..old.clone()
        };
        replace_hotkeys(&old, &other, |_| unreachable!(), || Ok(())).unwrap();
    }

    fn sample_image(height: u32) -> CapturedImage {
        CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 1,
            height,
            bgra: vec![255; height as usize * 4],
        }
    }

    #[test]
    fn pin_reuses_the_last_success_even_after_cancellation() {
        let cell = RefCell::new(ControllerState::default());
        let pin = || {
            select_pin_image(
                &cell,
                PinSource::LatestOrClipboard,
                || unreachable!(),
                || unreachable!(),
            )
        };
        let first = Rc::new(sample_image(1));
        cell.borrow_mut()
            .finish_capture(Some(PinImage::standard(Rc::clone(&first))));
        assert!(Rc::ptr_eq(&pin().unwrap().image, &first));
        cell.borrow_mut().in_capture = true;
        assert!(pin().is_none());
        cell.borrow_mut().finish_capture(None);
        assert!(Rc::ptr_eq(&pin().unwrap().image, &first));

        let scrolling = Rc::new(sample_image(2048));
        cell.borrow_mut().finish_capture(Some(PinImage {
            image: Rc::clone(&scrolling),
            mode: CaptureMode::Scrolling,
        }));
        assert!(Rc::ptr_eq(&pin().unwrap().image, &scrolling));
        assert_eq!(pin().unwrap().mode, CaptureMode::Scrolling);
        cell.borrow_mut().finish_capture(None);
        let from_menu = select_pin_image(
            &cell,
            PinSource::Clipboard,
            || Ok(Some(sample_image(2))),
            || unreachable!(),
        );
        let menu = from_menu.unwrap();
        assert_eq!(menu.image.height, 2);
        assert_eq!(menu.mode, CaptureMode::Standard);
        assert!(Rc::ptr_eq(&pin().unwrap().image, &scrolling));
        assert_eq!(pin().unwrap().mode, CaptureMode::Scrolling);
        cell.borrow_mut()
            .finish_capture(Some(PinImage::standard(Rc::new(sample_image(2048)))));
        assert_eq!(pin().unwrap().mode, CaptureMode::Standard);
    }

    #[test]
    fn pin_without_capture_uses_clipboard_image_then_text_without_caching_them() {
        let cell = RefCell::new(ControllerState::default());
        let image = select_pin_image(
            &cell,
            PinSource::LatestOrClipboard,
            || Ok(Some(sample_image(3))),
            || unreachable!(),
        );
        assert_eq!(*image.unwrap().image, sample_image(3));
        let card = select_pin_image(
            &cell,
            PinSource::LatestOrClipboard,
            || Ok(None),
            || Ok(Some("剪贴板文字".into())),
        )
        .unwrap();
        assert!(card.image.width > 1 && card.image.height > 1);
        assert!(select_pin_image(
            &cell,
            PinSource::LatestOrClipboard,
            || Ok(None),
            || Ok(None),
        )
        .is_none());
    }

    #[test]
    #[ignore = "需要 Windows 桌面，且 F1、F2、F3 未被其他程序占用"]
    fn windows_default_hotkeys_and_repeated_pins() {
        // 仅在当前测试线程短暂注册热键，不模拟键盘输入、不截取桌面或读写系统剪贴板。
        let cfg = AppConfig::default();
        let registered = tray::register_app_hotkeys(HWND::default(), &cfg);
        tray::unregister_app_hotkeys(HWND::default());
        registered.expect("注册 F1 / F2 / F3");

        let _com = ComGuard::init();
        let cell = RefCell::new(ControllerState::default());
        cell.borrow_mut()
            .finish_capture(Some(PinImage::standard(Rc::new(sample_image(16)))));
        for expected in 1..=2 {
            trigger_pin(&cell, PinSource::LatestOrClipboard);
            assert_eq!(cell.borrow().pin_manager.count(), expected);
        }
        cell.borrow_mut().pin_manager.close_all();
        assert_eq!(cell.borrow().pin_manager.count(), 0);
    }

    #[test]
    fn truncate_release_notes_handles_empty_short_and_multibyte_text() {
        assert_eq!(truncate_release_notes("   ", 10), "");
        assert_eq!(truncate_release_notes("Hello", 10), "Hello");
        assert_eq!(truncate_release_notes("1234567890", 10), "1234567890");
        assert_eq!(truncate_release_notes("12345678901", 10), "1234567890...");
        assert_eq!(
            truncate_release_notes("新增自动更新功能与性能优化", 6),
            "新增自动更新..."
        );
    }

    #[test]
    fn format_release_notes_for_dialog_strips_markdown_and_download_section() {
        let raw = r#"### 更新内容

- **逐屏 HDR 校正**：读取 `SDRWhiteLevel` 动态适配亮度
- *滚动长截图*：接入 __DXGI__ 采集通道

```powershell
Write-Host "should be ignored"
```


- 同步优化自动更新提示体验

---

## 下载与完整性校验

- **Windows 64 位单文件免安装版**：`Glimpt.exe`
- **SHA-256 校验值**：`474466d01ccb586feade450b022e68e9175b99d36c53b41979d8354f7257dfb9`

```powershell
(Get-FileHash .\Glimpt.exe -Algorithm SHA256).Hash.ToLower()
```
"#;
        let formatted = format_release_notes_for_dialog(raw, 400);
        assert_eq!(
            formatted,
            "• 逐屏 HDR 校正：读取 SDRWhiteLevel 动态适配亮度\n\
• *滚动长截图*：接入 DXGI 采集通道\n\n\
• 同步优化自动更新提示体验"
        );
        assert!(!formatted.contains('#'));
        assert!(!formatted.contains("**"));
        assert!(!formatted.contains("__"));
        assert!(!formatted.contains('`'));
        assert!(!formatted.contains("---"));
        assert!(!formatted.contains("下载与完整性校验"));
        assert!(!formatted.contains("Get-FileHash"));
        assert!(!formatted.contains("should be ignored"));
    }

    #[test]
    fn format_release_notes_for_dialog_truncates_at_line_boundary() {
        let raw = "### 更新说明\n- 第一条更新内容\n- 第二条更新内容\n- 第三条更新内容\n";
        let formatted = format_release_notes_for_dialog(raw, 18);
        assert_eq!(formatted, "• 第一条更新内容\n...");
    }

    #[test]
    fn format_update_available_prompt_includes_versions_and_notes() {
        let info = UpdateInfo {
            version: "1.1.0".to_string(),
            notes:
                "### 更新内容\n\n- **修复**若干 `HDR` 问题\n\n---\n\n## 下载与完整性校验\n`hash`"
                    .to_string(),
            download_url: "https://example.com/Glimpt.exe".to_string(),
            sha256_url: None,
            sha256_hex: None,
            html_url: "https://example.com/releases/v1.1.0".to_string(),
        };
        let prompt = format_update_available_prompt(&info, "1.0.0");
        assert!(prompt.contains("v1.1.0"));
        assert!(prompt.contains("v1.0.0"));
        assert!(prompt.contains("更新内容：\n• 修复若干 HDR 问题"));
        assert!(!prompt.contains("**"));
        assert!(!prompt.contains('`'));
        assert!(!prompt.contains("下载与完整性校验"));
        assert!(prompt.contains("是否立即下载并自动更新重启？"));
    }

    #[test]
    fn has_update_source_checks_repo_or_manifest_url() {
        let mut cfg = AppConfig::default();
        cfg.update_repo.clear();
        cfg.update_manifest_url.clear();
        assert!(!has_update_source(&cfg));
        cfg.update_repo = "  ".to_string();
        assert!(!has_update_source(&cfg));
        cfg.update_repo = "owner/glimpt".to_string();
        assert!(has_update_source(&cfg));
        cfg.update_repo.clear();
        cfg.update_manifest_url = "https://example.com/latest.json".to_string();
        assert!(has_update_source(&cfg));
    }
}
