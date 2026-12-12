use std::cell::{Cell, RefCell};
use std::mem::size_of;
use std::rc::Rc;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, InvalidateRect, MonitorFromPoint, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, KillTimer,
    LoadCursorW, LoadIconW, MessageBoxW, RegisterClassExW, SetCursor, SetForegroundWindow,
    SetTimer, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, HTCLIENT, IDC_ARROW, IDC_HAND,
    MB_ICONWARNING, SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOWNORMAL, WINDOW_STYLE, WM_CAPTURECHANGED,
    WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_SYSMENU,
};

use crate::render::d2d::{color_to_d2d, rect_i_to_d2d, to_wide, D2DRenderer};
use crate::types::{CapturedImage, ColorRgba, RectI};

const CLASS: PCWSTR = w!("GlimptAboutWindow");
const TITLE: PCWSTR = w!("关于 Glimpt");
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance(1));
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0);
const WIDTH: i32 = 360;
const HEIGHT: i32 = 368;
const BACKGROUND: ColorRgba = ColorRgba::rgb(249, 249, 255);
const MUTED: ColorRgba = ColorRgba::rgb(99, 97, 132);
const MASCOT: RectI = RectI::from_xywh((WIDTH - 160) / 2, 14, 160, 160);
const FRAME_SIZE: i32 = 160;
const COLUMNS: i32 = 9;
const FRAMES: i32 = 27;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 60;

struct Link {
    label: &'static str,
    url: &'static str,
    bounds: RectI,
    ink: ColorRgba,
    fill: ColorRgba,
    hover: ColorRgba,
}

const LINKS: [Link; 3] = [
    Link {
        label: "项目仓库",
        url: env!("CARGO_PKG_REPOSITORY"),
        bounds: RectI::new(48, 254, 174, 294),
        ink: ColorRgba::rgb(52, 79, 150),
        fill: ColorRgba::rgb(226, 237, 255),
        hover: ColorRgba::rgb(207, 226, 255),
    },
    Link {
        label: "反馈问题",
        url: concat!(env!("CARGO_PKG_REPOSITORY"), "/issues"),
        bounds: RectI::new(186, 254, 312, 294),
        ink: ColorRgba::rgb(151, 55, 91),
        fill: ColorRgba::rgb(255, 230, 239),
        hover: ColorRgba::rgb(255, 212, 228),
    },
    Link {
        label: "源自 HG Prism，感谢原作者 sunshineBoy-code",
        url: "https://github.com/sunshineBoy-code/hg-prism",
        bounds: RectI::new(26, 322, 334, 356),
        ink: MUTED,
        fill: BACKGROUND,
        hover: ColorRgba::rgb(237, 237, 252),
    },
];

struct Artwork {
    renderer: D2DRenderer,
    sheet: ID2D1Bitmap,
    title: IDWriteTextFormat,
}

impl Artwork {
    unsafe fn new(hwnd: HWND) -> Option<Self> {
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        let renderer = D2DRenderer::new(hwnd, client.right as u32, client.bottom as u32).ok()?;
        let dpi = GetDpiForWindow(hwnd) as f32;
        renderer.rt.SetDpi(dpi, dpi);
        let mut image = CapturedImage::decode_png(include_bytes!("../../assets/about.png")).ok()?;
        if image.width != (COLUMNS * FRAME_SIZE) as u32
            || image.height != (FRAMES / COLUMNS * FRAME_SIZE) as u32
        {
            return None;
        }
        let backdrop = [BACKGROUND.b, BACKGROUND.g, BACKGROUND.r];
        for pixel in image.bgra.as_chunks_mut::<4>().0 {
            let alpha = u16::from(pixel[3]);
            for (channel, background) in pixel.iter_mut().zip(backdrop) {
                *channel =
                    ((u16::from(*channel) * alpha + u16::from(background) * (255 - alpha) + 127)
                        / 255) as u8;
            }
            pixel[3] = 255;
        }
        let sheet = renderer.create_bitmap_from_bgra(&image).ok()?;
        let title = renderer
            .dwrite
            .CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                32.0,
                w!("zh-cn"),
            )
            .ok()?;
        title.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
        title
            .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
            .ok()?;
        Some(Self {
            renderer,
            sheet,
            title,
        })
    }

    unsafe fn draw(&self, state: &AboutWindow) -> bool {
        let renderer = &self.renderer;
        let target = &renderer.rt;
        let text = |label: &str, bounds: RectI, font: &IDWriteTextFormat, color: ColorRgba| {
            renderer.set_brush_color(color);
            target.DrawText(
                &to_wide(label),
                font,
                &rect_i_to_d2d(bounds),
                &renderer.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        };
        target.BeginDraw();
        target.Clear(Some(&color_to_d2d(BACKGROUND)));
        let frame = state.frame.get();
        let source = RectI::from_xywh(
            frame % COLUMNS * FRAME_SIZE,
            frame / COLUMNS * FRAME_SIZE,
            FRAME_SIZE,
            FRAME_SIZE,
        );
        target.DrawBitmap(
            &self.sheet,
            Some(&rect_i_to_d2d(MASCOT)),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            Some(&rect_i_to_d2d(source)),
        );
        text(
            "Glimpt",
            RectI::new(0, 174, WIDTH, 216),
            &self.title,
            ColorRgba::rgb(65, 60, 102),
        );
        text(
            concat!("v", env!("CARGO_PKG_VERSION")),
            RectI::new(0, 216, WIDTH, 239),
            &renderer.ui_text_bold_center,
            MUTED,
        );
        renderer.set_brush_color(ColorRgba::rgb(229, 229, 244));
        target.FillRectangle(
            &rect_i_to_d2d(RectI::new(36, 311, WIDTH - 36, 312)),
            &renderer.brush,
        );
        for (index, link) in LINKS.iter().enumerate() {
            let hovered = state.hover.get() == Some(Hit::Link(index));
            let pressed = hovered && state.pressed.get() == Some(index);
            let shape = D2D1_ROUNDED_RECT {
                rect: rect_i_to_d2d(link.bounds),
                radiusX: 12.0,
                radiusY: 12.0,
            };
            renderer.set_brush_color(if hovered { link.hover } else { link.fill });
            target.FillRoundedRectangle(&shape, &renderer.brush);
            if pressed || state.focus.get() == Some(index) {
                renderer.set_brush_color(link.ink);
                target.DrawRoundedRectangle(&shape, &renderer.brush, 1.5, None);
            }
            let font = if index == 2 {
                &renderer.ui_text_center
            } else {
                &renderer.ui_text_bold_center
            };
            text(link.label, link.bounds, font, link.ink);
        }
        target.EndDraw(None, None).is_ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Mascot,
    Link(usize),
}

thread_local! {
    static ACTIVE: RefCell<Option<Rc<AboutWindow>>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct AboutWindow {
    hwnd: HWND,
    art: Cell<Option<Artwork>>,
    hover: Cell<Option<Hit>>,
    pressed: Cell<Option<usize>>,
    focus: Cell<Option<usize>>,
    frame: Cell<i32>,
}

impl AboutWindow {
    unsafe fn hit(&self, position: LPARAM) -> Option<Hit> {
        let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
        let left = (position.0 as i16 as i32 * 96).div_euclid(dpi);
        let top = ((position.0 >> 16) as i16 as i32 * 96).div_euclid(dpi);
        if MASCOT.contains(left, top) {
            return Some(Hit::Mascot);
        }
        LINKS
            .iter()
            .position(|link| link.bounds.contains(left, top))
            .map(Hit::Link)
    }

    unsafe fn set_hover(&self, hit: Option<Hit>) {
        let previous = self.hover.replace(hit);
        if previous == hit {
            return;
        }
        if hit.is_some() {
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                ..Default::default()
            });
        }
        if hit == Some(Hit::Mascot) {
            SetTimer(self.hwnd, FRAME_TIMER, FRAME_MS, None);
        } else if previous == Some(Hit::Mascot) {
            let _ = KillTimer(self.hwnd, FRAME_TIMER);
            self.frame.set(0);
        }
        let _ = InvalidateRect(self.hwnd, None, false);
    }

    unsafe fn set_cursor(&self) {
        let cursor = if matches!(self.hover.get(), Some(Hit::Link(_))) {
            IDC_HAND
        } else {
            IDC_ARROW
        };
        SetCursor(LoadCursorW(None, cursor).unwrap_or_default());
    }

    unsafe fn open(&self, index: usize) {
        let url = HSTRING::from(LINKS[index].url);
        let result = ShellExecuteW(self.hwnd, w!("open"), &url, None, None, SW_SHOWNORMAL);
        if result.0 as isize <= 32 {
            let message = HSTRING::from(format!(
                "无法打开浏览器，请手动访问：\n{}",
                LINKS[index].url
            ));
            MessageBoxW(self.hwnd, &message, TITLE, MB_ICONWARNING);
        }
    }
}

fn window_size(dpi: u32) -> (i32, i32) {
    let scale = |value: i32| (value * dpi as i32 + 48) / 96;
    let mut rect = RECT {
        right: scale(WIDTH),
        bottom: scale(HEIGHT),
        ..Default::default()
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rect, STYLE, false, WS_EX_APPWINDOW, dpi);
    }
    (rect.right - rect.left, rect.bottom - rect.top)
}

pub fn show_about_window(owner: HWND) {
    unsafe {
        if let Some(active) = ACTIVE.with_borrow(Clone::clone) {
            let _ = ShowWindow(active.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(active.hwnd);
            return;
        }
        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(about_proc),
            hInstance: instance.into(),
            hIcon: LoadIconW(instance, APP_ICON).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
        if class == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            MessageBoxW(owner, w!("无法注册关于窗口。"), TITLE, MB_ICONWARNING);
            return;
        }
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let work = info.rcWork;
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let (width, height) = window_size(dpi);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            TITLE,
            STYLE,
            work.left + (work.right - work.left - width).max(0) / 2,
            work.top + (work.bottom - work.top - height).max(0) / 2,
            width,
            height,
            owner,
            None,
            instance,
            None,
        ) else {
            MessageBoxW(owner, w!("无法创建关于窗口。"), TITLE, MB_ICONWARNING);
            return;
        };
        ACTIVE.set(Some(Rc::new(AboutWindow {
            hwnd,
            ..Default::default()
        })));
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
}

unsafe extern "system" fn about_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(state) = ACTIVE
        .with_borrow(Clone::clone)
        .filter(|state| state.hwnd == hwnd)
    else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };

    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut paint);
            let mut art = state.art.take();
            if !art.as_ref().is_some_and(|view| view.draw(&state)) {
                art = Artwork::new(hwnd).filter(|view| view.draw(&state));
            }
            let _ = EndPaint(hwnd, &paint);
            if art.is_none() {
                let _ = DestroyWindow(hwnd);
                MessageBoxW(None, w!("无法绘制关于窗口。"), TITLE, MB_ICONWARNING);
            } else {
                state.art.set(art);
            }
        }
        WM_DPICHANGED => {
            let suggested = &*(lparam.0 as *const RECT);
            let (width, height) = window_size(wparam.0 as u16 as u32);
            state.art.take();
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_SETCURSOR if lparam.0 as u16 as u32 == HTCLIENT => {
            state.set_cursor();
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let hit = state.hit(lparam);
            if state.hover.get() != hit {
                state.set_hover(hit);
                state.set_cursor();
            }
        }
        WM_MOUSELEAVE => state.set_hover(None),
        WM_TIMER if wparam.0 == FRAME_TIMER => {
            if state.hover.get() != Some(Hit::Mascot) || state.frame.get() == FRAMES - 1 {
                let _ = KillTimer(hwnd, FRAME_TIMER);
                state.frame.set(0);
            } else {
                state.frame.set(state.frame.get() + 1);
            }
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_LBUTTONDOWN => {
            state.focus.set(None);
            if let Some(Hit::Link(index)) = state.hit(lparam) {
                state.pressed.set(Some(index));
                SetCapture(hwnd);
            }
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_LBUTTONUP => {
            if let Some(index) = state.pressed.take() {
                let _ = ReleaseCapture();
                if state.hit(lparam) == Some(Hit::Link(index)) {
                    state.open(index);
                }
            }
        }
        WM_CAPTURECHANGED => {
            state.pressed.set(None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_KILLFOCUS => {
            state.focus.set(None);
            let _ = InvalidateRect(hwnd, None, false);
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
            VK_ESCAPE => {
                let _ = DestroyWindow(hwnd);
            }
            VK_TAB => {
                let count = LINKS.len();
                let next = if GetKeyState(VK_SHIFT.0 as i32) < 0 {
                    (state.focus.get().unwrap_or(0) + count - 1) % count
                } else {
                    (state.focus.get().unwrap_or(count - 1) + 1) % count
                };
                state.focus.set(Some(next));
                let _ = InvalidateRect(hwnd, None, false);
            }
            VK_RETURN | VK_SPACE if lparam.0 & (1 << 30) == 0 => {
                if let Some(index) = state.focus.get() {
                    state.open(index);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
        },
        WM_NCDESTROY => {
            let _ = KillTimer(hwnd, FRAME_TIMER);
            ACTIVE.set(None);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}
