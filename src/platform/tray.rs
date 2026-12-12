//! System tray icon, global hotkeys, Windows autostart, balloon notifications, and Save As dialog.

use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::ptr;
use std::time::Instant;

use windows::core::{w, Owned, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    BOOL, ERROR_FILE_NOT_FOUND, HINSTANCE, HWND, LPARAM, POINT, SYSTEMTIME, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST,
    OPENFILENAMEW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIIF_WARNING, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyMenu, GetCursorPos, GetSystemMetrics,
    KillTimer, LoadImageW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow, SetTimer,
    TrackPopupMenu, HICON, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, SM_CXSMICON, SM_CYSMICON, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_RIGHTBUTTON, WM_NULL,
};

use crate::config::{parse_hotkey, AppConfig};
use crate::types::{CapturedImage, RectI};

/// Custom window message sent by the system tray icon.
pub const WM_TRAY_ICON: u32 = 0x8000 + 101;

/// Global hotkey ID for starting a screen capture.
pub const HOTKEY_ID_CAPTURE: i32 = 1;
/// 优先贴出最近截图，没有截图时使用剪贴板图片或文字。
pub const HOTKEY_ID_PIN: i32 = 2;
/// Global hotkey ID for starting a scrolling long-screenshot capture.
pub const HOTKEY_ID_SCROLL: i32 = 3;

/// Tray context menu command IDs.
pub const IDM_CAPTURE: u32 = 1001;
pub const IDM_PIN_CLIPBOARD: u32 = 1002;
pub const IDM_DISABLE_CLICKTHROUGH: u32 = 1003;
pub const IDM_CLOSE_ALL_PINS: u32 = 1004;
pub const IDM_OPEN_CONFIG: u32 = 1005;
pub const IDM_EXIT: u32 = 1006;
pub const IDM_AUTOSTART: u32 = 1007;
pub const IDM_RELOAD_CONFIG: u32 = 1008;
pub const IDM_SCROLL_CAPTURE: u32 = 1009;
pub const IDM_CHECK_UPDATE: u32 = 1010;
pub const IDM_HOTKEY_SETTINGS: u32 = 1011;
pub const IDM_ABOUT: u32 = 1012;
pub const IDM_PIN: u32 = 1013;

pub const SHUTTER_TIMER_ID: usize = 101;
const SHUTTER_DURATION_MS: u32 = 400;
const SHUTTER_FRAME_MS: u32 = 50;
const SHUTTER_LAST_FRAME: u32 = SHUTTER_DURATION_MS / SHUTTER_FRAME_MS;
const TRAY_ICON_UID: u32 = 1;
const EMBEDDED_APP_ICON_ID: usize = 1;
const RUN_REG_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_REG_VALUE_NAME: PCWSTR = w!("Glimpt");

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(lpSystemTime: *mut SYSTEMTIME);
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        ..Default::default()
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    idle: Owned<HICON>,
    shutter_frames: Vec<Owned<HICON>>,
    shutter_started: Option<Instant>,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Result<Self, String> {
        let size = unsafe {
            GetSystemMetrics(SM_CXSMICON)
                .max(GetSystemMetrics(SM_CYSMICON))
                .max(16)
        };
        let strip = load_shutter_strip(size as u32);
        let idle = load_embedded_tray_icon(size)
            .or_else(|error| create_frame_icon(strip.as_ref().ok_or(error)?, 0))?;
        let shutter_frames = strip
            .and_then(|strip| {
                (1..SHUTTER_LAST_FRAME)
                    .map(|index| create_frame_icon(&strip, index))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()
            })
            .unwrap_or_default();

        let mut nid = tray_data(hwnd);
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY_ICON;
        nid.hIcon = *idle;
        copy_str_to_utf16_buf("Glimpt - 极速截图·贴图·OCR·翻译", &mut nid.szTip);

        let ok = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
        if !ok.as_bool() {
            return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
        }

        Ok(Self {
            hwnd,
            idle,
            shutter_frames,
            shutter_started: None,
        })
    }

    fn set_icon(&self, icon: HICON) -> bool {
        let mut nid = tray_data(self.hwnd);
        nid.uFlags = NIF_ICON;
        nid.hIcon = icon;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() }
    }

    pub fn play_shutter(&mut self) {
        self.stop_shutter();
        if !self.shutter_frames.is_empty() {
            self.shutter_started = Some(Instant::now());
            self.tick_shutter();
        }
    }

    pub fn tick_shutter(&mut self) {
        let Some(started) = self.shutter_started else {
            return;
        };
        let elapsed = started.elapsed().as_millis();
        if elapsed >= u128::from(SHUTTER_DURATION_MS) {
            self.stop_shutter();
            return;
        }
        let frame = elapsed as u32 / SHUTTER_FRAME_MS;
        let delay = SHUTTER_FRAME_MS - elapsed as u32 % SHUTTER_FRAME_MS;
        if unsafe { SetTimer(self.hwnd, SHUTTER_TIMER_ID, delay, None) } == 0
            || (frame > 0 && !self.set_icon(*self.shutter_frames[frame as usize - 1]))
        {
            self.stop_shutter();
        }
    }

    pub fn stop_shutter(&mut self) {
        if self.shutter_started.take().is_some() {
            let _ = unsafe { KillTimer(self.hwnd, SHUTTER_TIMER_ID) };
            self.set_icon(*self.idle);
        }
    }

    /// Displays the tray context menu at the current cursor position.
    pub fn show_context_menu(&self, hwnd: HWND) {
        show_tray_context_menu(hwnd);
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.shutter_started.is_some() {
            let _ = unsafe { KillTimer(self.hwnd, SHUTTER_TIMER_ID) };
        }
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &tray_data(self.hwnd)) };
    }
}

/// Copies a UTF-8 string into a fixed-size UTF-16 buffer, always leaving a terminating NUL.
fn copy_str_to_utf16_buf(text: &str, dst: &mut [u16]) {
    if dst.is_empty() {
        return;
    }
    dst.fill(0);
    let max_units = dst.len() - 1;
    let mut written = 0usize;
    for unit in text.encode_utf16() {
        if written >= max_units {
            break;
        }
        dst[written] = unit;
        written += 1;
    }
    // Avoid leaving an unpaired high surrogate at the end of a truncated buffer.
    if written > 0 && (0xD800..=0xDBFF).contains(&dst[written - 1]) {
        dst[written - 1] = 0;
    }
}

/// Loads embedded icon resource ID `1` at the system small-icon DPI metrics.
fn load_embedded_tray_icon(size: i32) -> Result<Owned<HICON>, String> {
    unsafe {
        let hmodule =
            GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let hinstance: HINSTANCE = hmodule.into();

        let handle = LoadImageW(
            hinstance,
            PCWSTR(EMBEDDED_APP_ICON_ID as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
        .map_err(|e| format!("LoadImageW(resource icon #1) failed: {e}"))?;

        Ok(Owned::new(HICON(handle.0)))
    }
}

/// Displays the Chinese tray context menu at the current cursor position with an explicit
/// autostart check state and dynamic hotkey labels from `config`.
pub fn show_tray_context_menu_with_config(hwnd: HWND, autostart_checked: bool, config: &AppConfig) {
    let capture_label = to_wide_null(&format!("截图 ({})", config.capture_hotkey));
    let scroll_label = to_wide_null(&format!("滚动长截图 ({})", config.scroll_hotkey));
    let pin_label = to_wide_null(&format!("贴图（截图优先） ({})", config.pin_hotkey));
    let check_update_label = to_wide_null(&check_update_menu_label());

    unsafe {
        let Ok(hmenu) = CreatePopupMenu() else {
            return;
        };

        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_CAPTURE as usize,
            PCWSTR(capture_label.as_ptr()),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_SCROLL_CAPTURE as usize,
            PCWSTR(scroll_label.as_ptr()),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_PIN as usize,
            PCWSTR(pin_label.as_ptr()),
        );
        // 已有截图时仍能从托盘直接贴出剪贴板内容，不需要清空最近截图。
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_PIN_CLIPBOARD as usize,
            w!("剪贴板贴图"),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_DISABLE_CLICKTHROUGH as usize,
            w!("恢复所有贴图鼠标穿透"),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_CLOSE_ALL_PINS as usize,
            w!("关闭全部贴图"),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let autostart_flags = MF_STRING
            | if autostart_checked {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
        let _ = AppendMenuW(
            hmenu,
            autostart_flags,
            IDM_AUTOSTART as usize,
            w!("开机自动启动"),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_HOTKEY_SETTINGS as usize,
            w!("快捷键设置..."),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_OPEN_CONFIG as usize,
            w!("打开配置文件"),
        );
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_RELOAD_CONFIG as usize,
            w!("重新加载配置"),
        );
        let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            hmenu,
            MF_STRING,
            IDM_CHECK_UPDATE as usize,
            PCWSTR(check_update_label.as_ptr()),
        );
        let _ = AppendMenuW(hmenu, MF_STRING, IDM_ABOUT as usize, w!("关于 Glimpt"));
        let _ = AppendMenuW(hmenu, MF_STRING, IDM_EXIT as usize, w!("退出"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let _ = TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            None,
        );
        let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(hmenu);
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Displays the Chinese tray context menu at the current cursor position with an explicit
/// autostart check state, using default hotkey labels.
pub fn show_tray_context_menu_with_state(hwnd: HWND, autostart_checked: bool) {
    show_tray_context_menu_with_config(hwnd, autostart_checked, &AppConfig::default());
}

/// Formats the tray menu label for checking application updates using the package version.
fn check_update_menu_label() -> String {
    format!("检查更新 (v{})", env!("CARGO_PKG_VERSION"))
}

/// Displays the Chinese tray context menu at the current cursor position, querying the
/// current Windows autostart registry state automatically.
pub fn show_tray_context_menu(hwnd: HWND) {
    show_tray_context_menu_with_state(hwnd, is_autostart_enabled());
}

/// Returns `true` if `Glimpt` is registered under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_REG_SUBKEY,
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let _guard = RegKeyGuard(hkey);

        let mut reg_type = REG_VALUE_TYPE::default();
        let mut cb_data: u32 = 0;
        let status = RegQueryValueExW(
            hkey,
            RUN_REG_VALUE_NAME,
            None,
            Some(&mut reg_type),
            None,
            Some(&mut cb_data),
        );
        status.is_ok() && reg_type == REG_SZ && cb_data > size_of::<u16>() as u32
    }
}

/// Enables or disables Windows login autostart for the current executable in
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub fn set_autostart_enabled(enable: bool) -> Result<(), String> {
    unsafe {
        let mut hkey = HKEY::default();
        let open_err = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_REG_SUBKEY,
            0,
            KEY_SET_VALUE,
            &mut hkey,
        );
        if open_err.is_err() {
            return Err(format!("failed to open Run registry key: {open_err:?}"));
        }
        let _guard = RegKeyGuard(hkey);

        if enable {
            let exe_path = std::env::current_exe()
                .map_err(|e| format!("failed to resolve current executable path: {e}"))?;
            let command = format!("\"{}\"", exe_path.display());
            let utf16: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
            let byte_slice = std::slice::from_raw_parts(
                utf16.as_ptr() as *const u8,
                utf16.len() * size_of::<u16>(),
            );
            let set_err = RegSetValueExW(hkey, RUN_REG_VALUE_NAME, 0, REG_SZ, Some(byte_slice));
            if set_err.is_err() {
                return Err(format!(
                    "failed to write autostart registry value: {set_err:?}"
                ));
            }
        } else {
            let del_err = RegDeleteValueW(hkey, RUN_REG_VALUE_NAME);
            if del_err.is_err() && del_err != ERROR_FILE_NOT_FOUND {
                return Err(format!(
                    "failed to delete autostart registry value: {del_err:?}"
                ));
            }
        }
    }

    Ok(())
}

/// Displays a Windows system tray balloon notification (`NIF_INFO`) on the registered tray icon.
pub fn show_balloon_tip(hwnd: HWND, title: &str, message: &str) {
    let mut nid = tray_data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = if title.contains("冲突") || title.contains("失败") || title.contains("错误")
    {
        NIIF_WARNING
    } else {
        NIIF_INFO
    };

    copy_str_to_utf16_buf(title, &mut nid.szInfoTitle);
    copy_str_to_utf16_buf(message, &mut nid.szInfo);

    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

/// Registers and returns the Windows `"TaskbarCreated"` broadcast message ID so the controller
/// window can automatically recreate its tray icon if `explorer.exe` restarts.
pub fn register_taskbar_created_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

fn load_shutter_strip(size: u32) -> Option<CapturedImage> {
    const STRIPS: [(u32, &[u8]); 4] = [
        (16, include_bytes!("../../assets/tray-16.png")),
        (20, include_bytes!("../../assets/tray-20.png")),
        (24, include_bytes!("../../assets/tray-24.png")),
        (32, include_bytes!("../../assets/tray-32.png")),
    ];
    let (side, bytes) = STRIPS
        .into_iter()
        .min_by_key(|(side, _)| side.abs_diff(size))?;
    let strip = CapturedImage::decode_png(bytes).ok()?;
    (strip.height == side && strip.width == side * (SHUTTER_LAST_FRAME + 1)).then_some(strip)
}

fn create_frame_icon(strip: &CapturedImage, index: u32) -> Result<Owned<HICON>, String> {
    let side = strip.height as i32;
    let mut frame = strip
        .crop(RectI::from_xywh(side * index as i32, 0, side, side))
        .ok_or("Invalid tray icon frame")?;
    let mask_stride = (side as usize).div_ceil(16) * 2;
    let mut mask = vec![0u8; mask_stride * side as usize];
    for (offset, pixel) in frame.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let alpha = u16::from(pixel[3]);
        if alpha == 0 {
            let row = offset / side as usize;
            let column = offset % side as usize;
            mask[row * mask_stride + column / 8] |= 0x80 >> (column % 8);
        }
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits = ptr::null_mut();
        let color_bitmap = Owned::new(
            CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|error| format!("CreateDIBSection for tray icon failed: {error}"))?,
        );
        if bits.is_null() {
            return Err("CreateDIBSection returned null pixel buffer".to_string());
        }
        ptr::copy_nonoverlapping(frame.bgra.as_ptr(), bits.cast(), frame.bgra.len());

        let mask_bitmap = Owned::new(CreateBitmap(side, side, 1, 1, Some(mask.as_ptr().cast())));
        if mask_bitmap.is_invalid() {
            return Err("CreateBitmap for tray icon mask failed".to_string());
        }

        let icon_info = ICONINFO {
            fIcon: BOOL(1),
            hbmMask: *mask_bitmap,
            hbmColor: *color_bitmap,
            ..Default::default()
        };
        let icon = CreateIconIndirect(&icon_info)
            .map_err(|error| format!("CreateIconIndirect failed: {error}"))?;
        Ok(Owned::new(icon))
    }
}

/// Registers the configured capture, scroll-capture, and pin global hotkeys for `hwnd`.
/// Attempts every hotkey independently so a single conflict does not prevent the other
/// hotkeys from registering, returning an aggregated error message if any fail.
pub fn register_app_hotkeys(hwnd: HWND, config: &AppConfig) -> Result<(), String> {
    let specs = [
        (HOTKEY_ID_CAPTURE, "截图", config.capture_hotkey.as_str()),
        (
            HOTKEY_ID_SCROLL,
            "滚动长截图",
            config.scroll_hotkey.as_str(),
        ),
        (HOTKEY_ID_PIN, "贴图", config.pin_hotkey.as_str()),
    ];

    let mut errors = Vec::new();
    for (id, label, spec) in specs {
        let Some((mods, vk)) = parse_hotkey(spec) else {
            errors.push(format!("{label}热键无效 ({spec:?})"));
            continue;
        };

        unsafe {
            if let Err(e) = RegisterHotKey(hwnd, id, HOT_KEY_MODIFIERS(mods | MOD_NOREPEAT.0), vk) {
                errors.push(format!("{label}热键 {spec} 注册失败: {e}"));
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("；"))
    }
}

/// Unregisters the application's global hotkeys from `hwnd`.
pub fn unregister_app_hotkeys(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID_CAPTURE);
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID_SCROLL);
        let _ = UnregisterHotKey(hwnd, HOTKEY_ID_PIN);
    }
}

fn default_save_filename(default_format: &str) -> String {
    let mut st = SYSTEMTIME::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    let ext = if is_jpeg_ext(default_format) {
        "jpg"
    } else {
        "png"
    };
    format!(
        "Glimpt_{:04}{:02}{:02}_{:02}{:02}{:02}.{ext}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

fn is_jpeg_ext(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg")
}

/// Opens a native Windows Save File dialog configured for PNG and JPEG images.
/// Returns the selected `PathBuf`, or `None` if the user cancelled.
pub fn show_save_image_dialog(owner: HWND, default_format: &str) -> Option<PathBuf> {
    let prefer_jpeg = is_jpeg_ext(default_format);
    let default_name = default_save_filename(default_format);

    let mut file_buf = vec![0u16; 1024];
    let name_utf16: Vec<u16> = default_name.encode_utf16().collect();
    let copy_len = name_utf16.len().min(file_buf.len().saturating_sub(1));
    file_buf[..copy_len].copy_from_slice(&name_utf16[..copy_len]);

    let filter: Vec<u16> =
        "PNG 图片 (*.png)\0*.png\0JPEG 图片 (*.jpg;*.jpeg)\0*.jpg;*.jpeg\0所有文件 (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
    let def_ext: Vec<u16> = if prefer_jpeg { "jpg\0" } else { "png\0" }
        .encode_utf16()
        .collect();

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = PCWSTR(filter.as_ptr());
    ofn.nFilterIndex = if prefer_jpeg { 2 } else { 1 };
    ofn.lpstrFile = PWSTR(file_buf.as_mut_ptr());
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrDefExt = PCWSTR(def_ext.as_ptr());
    ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetSaveFileNameW(&mut ofn) };
    if !ok.as_bool() {
        return None;
    }

    let end = file_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(file_buf.len());
    if end == 0 {
        return None;
    }
    let path_str = String::from_utf16_lossy(&file_buf[..end]);
    Some(PathBuf::from(path_str))
}

/// Saves `img` to `path`, encoding as JPEG when the file extension is `.jpg` or `.jpeg`
/// and PNG otherwise.
pub fn save_image_to_file(
    img: &CapturedImage,
    path: &Path,
    jpeg_quality: u8,
) -> Result<(), String> {
    let use_jpeg = path
        .extension()
        .and_then(|s| s.to_str())
        .map(is_jpeg_ext)
        .unwrap_or(false);

    let bytes = if use_jpeg {
        img.encode_jpeg(jpeg_quality)?
    } else {
        img.encode_png()?
    };

    fs::write(path, bytes).map_err(|e| format!("failed to write image to {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ColorRgba;

    #[test]
    fn shutter_strips_animate_and_return_to_the_idle_icon() {
        let icons = read_ico_frames();
        for size in [16, 20, 24, 32] {
            let idle = icons.iter().find(|icon| icon.width == size).unwrap();
            let path =
                Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("assets/tray-{size}.png"));
            let strip = CapturedImage::decode_png(&fs::read(path).unwrap()).unwrap();
            assert_eq!((strip.width, strip.height), (size * 9, size));
            let side = size as i32;
            let frame = |index| {
                strip
                    .crop(RectI::from_xywh(index * side, 0, side, side))
                    .unwrap()
                    .bgra
            };
            assert_eq!(frame(0), idle.bgra, "{size}px first frame");
            assert_eq!(frame(8), idle.bgra, "{size}px final frame");
            assert!(
                (1..8).any(|index| frame(index) != idle.bgra),
                "{size}px strip is static"
            );
            for index in 0..=SHUTTER_LAST_FRAME {
                assert!(!create_frame_icon(&strip, index).unwrap().is_invalid());
            }
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows taskbar"]
    fn shutter_uses_a_short_lived_windows_timer() {
        use std::time::Duration;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, PeekMessageW, MSG, PM_REMOVE, WM_TIMER, WS_POPUP,
        };

        // Use an invisible window, without registering global hotkeys or capturing the desktop.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("Glimpt"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        let mut tray = TrayIcon::new(hwnd).expect("desktop taskbar");
        let started = Instant::now();
        tray.play_shutter();
        let mut message = MSG::default();
        let mut ticks = 0;
        while tray.shutter_started.is_some() && started.elapsed() < Duration::from_secs(2) {
            if unsafe { PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) }.as_bool()
            {
                assert_eq!(message.wParam.0, SHUTTER_TIMER_ID);
                tray.tick_shutter();
                ticks += 1;
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(ticks > 1 && started.elapsed() >= Duration::from_millis(400));
        assert!(tray.shutter_started.is_none());
        assert!(unsafe { KillTimer(hwnd, SHUTTER_TIMER_ID) }.is_err());

        tray.play_shutter();
        tray.stop_shutter();
        assert!(unsafe { KillTimer(hwnd, SHUTTER_TIMER_ID) }.is_err());
        drop(tray);
        unsafe { DestroyWindow(hwnd).unwrap() };
    }

    #[test]
    fn utf16_buffer_copy_null_terminates_and_truncates_safely() {
        let mut buf = [0xFFFFu16; 7];
        copy_str_to_utf16_buf("Glimpt 极速截图", &mut buf);
        assert_eq!(buf[6], 0);
        let decoded = String::from_utf16_lossy(&buf[..6]);
        assert_eq!(decoded, "Glimpt");

        // Surrogate pair (emoji) must not be split across buffer boundary.
        let mut small = [0xFFFFu16; 3];
        copy_str_to_utf16_buf("A😀B", &mut small);
        assert_eq!(small[2], 0);
        let end = small.iter().position(|&c| c == 0).unwrap();
        assert_eq!(String::from_utf16(&small[..end]).unwrap(), "A");
    }

    #[test]
    fn taskbar_created_message_registers_nonzero_id() {
        let msg = register_taskbar_created_message();
        assert_ne!(msg, 0);
    }

    fn read_ico_frames() -> Vec<CapturedImage> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/glimpt.ico");
        let bytes = fs::read(path).expect("read assets/glimpt.ico");
        assert_eq!(&bytes[..6], &[0, 0, 1, 0, 10, 0]);
        bytes[6..6 + 10 * 16]
            .as_chunks::<16>()
            .0
            .iter()
            .map(|entry| {
                let size = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
                let offset = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
                let icon = CapturedImage::decode_png(&bytes[offset..offset + size])
                    .expect("decode ICO PNG");
                assert_eq!(icon.width, icon.height);
                let dimension = if entry[0] == 0 {
                    256
                } else {
                    u32::from(entry[0])
                };
                assert_eq!(entry[0], entry[1]);
                assert_eq!(icon.width, dimension);
                icon
            })
            .collect()
    }

    #[test]
    fn generated_ico_asset_contains_valid_multiresolution_frames() {
        let icons = read_ico_frames();
        let sizes: Vec<_> = icons.iter().map(|icon| icon.width).collect();
        assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
        for icon in icons {
            let pixels = icon.bgra.as_chunks::<4>().0;
            assert!(pixels.iter().any(|pixel| pixel[3] == 0));
            assert!(pixels.iter().any(|pixel| pixel[3] == 255));
        }
    }

    #[test]
    fn coff_resource_object_contains_icons_and_version_info() {
        let obj_path = env!("GLIMPT_RES_OBJ");
        let obj = fs::read(obj_path).expect("read generated COFF resource object");
        assert!(obj.len() > 60);

        // COFF Header: AMD64, 1 section, 1 symbol
        let machine = u16::from_le_bytes([obj[0], obj[1]]);
        let num_sections = u16::from_le_bytes([obj[2], obj[3]]);
        let num_symbols = u32::from_le_bytes(obj[12..16].try_into().unwrap());
        assert_eq!(machine, 0x8664);
        assert_eq!(num_sections, 1);
        assert_eq!(num_symbols, 1);

        // Section Header: ".rsrc\0\0\0"
        assert_eq!(&obj[20..28], b".rsrc\0\0\0");
        let raw_size = u32::from_le_bytes(obj[36..40].try_into().unwrap()) as usize;
        let raw_ptr = u32::from_le_bytes(obj[40..44].try_into().unwrap()) as usize;
        let reloc_ptr = u32::from_le_bytes(obj[44..48].try_into().unwrap()) as usize;
        let num_relocs = u16::from_le_bytes([obj[52], obj[53]]) as usize;
        assert_eq!(num_relocs, 12);
        for index in 0..num_relocs {
            let rbase = reloc_ptr + index * 10;
            let sym_idx = u32::from_le_bytes(obj[rbase + 4..rbase + 8].try_into().unwrap());
            let rel_type = u16::from_le_bytes([obj[rbase + 8], obj[rbase + 9]]);
            assert_eq!(sym_idx, 0);
            assert_eq!(rel_type, 3); // IMAGE_REL_AMD64_ADDR32NB
        }

        // Verify root resource directory lists RT_ICON (3), RT_GROUP_ICON (14), RT_VERSION (16).
        let rsrc = &obj[raw_ptr..raw_ptr + raw_size];
        let id_count = u16::from_le_bytes([rsrc[14], rsrc[15]]);
        assert_eq!(id_count, 3);
        for (entry, (kind, count)) in
            rsrc[16..40]
                .as_chunks::<8>()
                .0
                .iter()
                .zip([(3, 10), (14, 1), (16, 1)])
        {
            assert_eq!(u32::from_le_bytes(entry[..4].try_into().unwrap()), kind);
            let offset = u32::from_le_bytes(entry[4..].try_into().unwrap()) & 0x7FFF_FFFF;
            let directory = &rsrc[offset as usize..];
            assert_eq!(u16::from_le_bytes([directory[14], directory[15]]), count);
        }

        let signature = 0xFEEF_04BDu32.to_le_bytes();
        let fixed = rsrc
            .windows(4)
            .position(|bytes| bytes == signature)
            .expect("VS_FIXEDFILEINFO");
        let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u16>().unwrap();
        let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u16>().unwrap();
        let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u16>().unwrap();
        let numeric: Vec<_> = [minor, major, 0, patch]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(&rsrc[fixed + 8..fixed + 16], numeric, "file version");
        assert_eq!(&rsrc[fixed + 16..fixed + 24], numeric, "product version");

        let utf16 = |text: &str| {
            text.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        for (key, expected) in [
            ("ProductName", "Glimpt"),
            ("FileDescription", env!("CARGO_PKG_DESCRIPTION")),
            ("InternalName", "Glimpt"),
            ("OriginalFilename", "Glimpt.exe"),
            ("FileVersion", env!("CARGO_PKG_VERSION")),
            ("ProductVersion", env!("CARGO_PKG_VERSION")),
        ] {
            let name = utf16(key);
            let offset = rsrc
                .windows(name.len())
                .position(|bytes| bytes == name)
                .expect(key);
            let start = (offset + name.len()).next_multiple_of(4);
            let value = utf16(expected);
            assert_eq!(&rsrc[start..start + value.len()], value, "{key}");
        }
    }

    #[test]
    fn check_update_menu_label_reflects_package_version() {
        assert_eq!(
            check_update_menu_label(),
            format!("检查更新 (v{})", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn default_filename_format_matches_pattern() {
        for (format, extension) in [("png", ".png"), ("JPEG", ".jpg")] {
            let filename = default_save_filename(format);
            let timestamp = filename
                .strip_prefix("Glimpt_")
                .and_then(|name| name.strip_suffix(extension))
                .expect("Glimpt_YYYYMMDD_HHMMSS with the selected extension");
            let (date, time) = timestamp.split_once('_').unwrap();
            assert_eq!((date.len(), time.len()), (8, 6));
            assert!(date
                .bytes()
                .chain(time.bytes())
                .all(|byte| byte.is_ascii_digit()));
        }
    }

    #[test]
    fn save_image_to_file_writes_png_and_jpeg() {
        let c = ColorRgba::BLUE;
        let img = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 2,
            height: 2,
            bgra: [c.b, c.g, c.r, c.a].repeat(4),
        };

        let dir =
            std::env::temp_dir().join(format!("glimpt_tray_save_test_{}", std::process::id()));
        fs::create_dir(&dir).expect("create test directory");

        let png_path = dir.join("out.png");
        save_image_to_file(&img, &png_path, 90).expect("save png");
        let png_bytes = fs::read(&png_path).expect("read png");
        assert_eq!(&png_bytes[0..8], b"\x89PNG\r\n\x1a\n");

        let jpg_path = dir.join("out.JPEG");
        save_image_to_file(&img, &jpg_path, 85).expect("save jpeg");
        let jpg_bytes = fs::read(&jpg_path).expect("read jpeg");
        assert_eq!(&jpg_bytes[0..2], &[0xFF, 0xD8]);

        let _ = fs::remove_dir_all(&dir);
    }
}
