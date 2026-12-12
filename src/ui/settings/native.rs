//! 设置窗口与 Windows 的窄接口：系统偏好、颜色和语言选择、原生单行文本输入。

use super::view::Field;
use crate::types::{ColorRgba, RectI};
use std::mem::size_of;
use windows::core::{w, PCWSTR};
use windows::Media::Ocr::OcrEngine;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::{Dialogs::*, EM_LIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) fn dark() -> bool {
    let mut light = 1_u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut light as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok()
            && light == 0
    }
}

pub(super) fn animate() -> bool {
    let mut enabled = BOOL(0);
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            Default::default(),
        )
        .is_ok()
            && enabled.as_bool()
    }
}

/// 枚举本机已安装的语言，不触发识别或联网；首项始终为系统回退。
pub(super) fn languages() -> Vec<(String, String)> {
    let mut out = vec![("auto".into(), "自动选择".into())];
    if let Ok(languages) = OcrEngine::AvailableRecognizerLanguages() {
        for i in 0..languages.Size().unwrap_or(0) {
            let Ok(lang) = languages.GetAt(i) else {
                continue;
            };
            let Ok(tag) = lang.LanguageTag() else {
                continue;
            };
            let label = lang
                .DisplayName()
                .map(|name| format!("{name} · {tag}"))
                .unwrap_or_else(|_| tag.to_string());
            out.push((tag.to_string(), label));
        }
    }
    out
}

/// 仅打开应用内固定的链接或语言设置；配置文件统一用记事本打开。
pub(super) fn open(hwnd: HWND, target: &str, config: bool) -> Result<(), String> {
    let text = crate::to_wide_null(target);
    unsafe {
        let result = if config {
            let param = crate::to_wide_null(&format!("\"{target}\""));
            ShellExecuteW(
                hwnd,
                w!("open"),
                w!("notepad.exe"),
                PCWSTR(param.as_ptr()),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        } else {
            ShellExecuteW(
                hwnd,
                w!("open"),
                PCWSTR(text.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if result.0 as usize <= 32 {
            return Err("无法打开，请检查系统设置。".into());
        }
    }
    Ok(())
}

/// 下拉菜单直接返回选中项索引，不向主窗口投递会与托盘命令混淆的 WM_COMMAND。
pub(super) fn select(
    hwnd: HWND,
    mut point: POINT,
    labels: &[String],
    selected: Option<usize>,
) -> Option<usize> {
    unsafe {
        let _ = ClientToScreen(hwnd, &mut point);
        let menu = CreatePopupMenu().ok()?;
        for (index, label) in labels.iter().enumerate() {
            let text = crate::to_wide_null(&label.replace('&', "&&"));
            let flags = if selected == Some(index) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(menu, flags, index + 1, PCWSTR(text.as_ptr()));
        }
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            point.x,
            point.y,
            0,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        (choice.0 as usize)
            .checked_sub(1)
            .filter(|i| *i < labels.len())
    }
}

/// 系统取色器只处理 RGB；用户原先指定的 alpha 通道独立保留。
pub(super) fn choose_color(hwnd: HWND, value: &str) -> Option<String> {
    let color = ColorRgba::from_hex(value).unwrap_or(ColorRgba::RED);
    let mut custom = [COLORREF(0xffffff); 16];
    let mut dialog = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: COLORREF(u32::from_le_bytes([color.r, color.g, color.b, 0])),
        lpCustColors: custom.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    if !unsafe { ChooseColorW(&mut dialog).as_bool() } {
        return None;
    }
    let [r, g, b, _] = dialog.rgbResult.0.to_le_bytes();
    let mut hex = ColorRgba::rgb(r, g, b).to_hex();
    if color.a < 255 {
        hex.push_str(&format!("{:02X}", color.a));
    }
    Some(hex)
}

pub(super) struct Editor {
    pub hwnd: HWND,
    pub field: Field,
    font: HFONT,
    brush: HBRUSH,
    dark: bool,
}

impl Editor {
    /// 仅聚焦字段创建 EDIT 子窗口，rect 是已滚动后的物理像素坐标。
    pub fn create(
        parent: HWND,
        rect: RectI,
        dpi: u32,
        field: Field,
        text: &str,
        hidden: bool,
        dark: bool,
    ) -> Result<Self, String> {
        let scale = |dip: i32| (dip * dpi as i32 + 48) / 96;
        let mut style = WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        if field == Field::ApiKey && hidden {
            style |= WINDOW_STYLE(ES_PASSWORD as u32);
        }
        let wide = crate::to_wide_null(text);
        unsafe {
            let hwnd = CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                PCWSTR(wide.as_ptr()),
                style,
                rect.left + scale(8),
                rect.top + scale(5),
                rect.width() - scale(16),
                scale(20),
                parent,
                None,
                None,
                None,
            )
            .map_err(|_| "无法创建文本输入框。")?;
            let font = CreateFontW(
                -scale(13),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                DEFAULT_PITCH.0 as u32,
                w!("Microsoft YaHei UI"),
            );
            let brush = CreateSolidBrush(Self::background(dark));
            SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            SendMessageW(hwnd, EM_LIMITTEXT, WPARAM(32767), LPARAM(0));
            let _ = SetFocus(hwnd);
            SendMessageW(hwnd, EM_SETSEL, WPARAM(0), LPARAM(-1));
            Ok(Self {
                hwnd,
                field,
                font,
                brush,
                dark,
            })
        }
    }

    fn background(dark: bool) -> COLORREF {
        COLORREF(if dark { 0x292524 } else { 0xf5f2f1 })
    }

    pub fn colors(&self, dc: HDC) -> HBRUSH {
        unsafe {
            SetBkColor(dc, Self::background(self.dark));
            SetTextColor(dc, COLORREF(if self.dark { 0xf6f4f3 } else { 0x262120 }));
        }
        self.brush
    }

    pub fn text(&self) -> String {
        unsafe {
            let mut buffer = vec![0u16; GetWindowTextLengthW(self.hwnd) as usize + 1];
            let count = GetWindowTextW(self.hwnd, &mut buffer);
            String::from_utf16_lossy(&buffer[..count as usize])
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = DeleteObject(self.font);
            let _ = DeleteObject(self.brush);
        }
    }
}
