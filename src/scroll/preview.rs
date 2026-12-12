//! 手动长截图的无焦点预览。窗口连同阴影都留在选区之外，只缓存缩略图，
//! 不持有拼接器的像素引用；上下滚动都以正常阅读顺序标示当前视区。

use std::cell::RefCell;
use std::mem::size_of;
use std::ptr;
use std::rc::Rc;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, RECT, SIZE,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateSolidBrush, DrawTextW, FillRect, GdiFlush,
    SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER, FW_SEMIBOLD, HDC,
    HGDIOBJ, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DrawIconEx, GetWindowLongPtrW, LoadCursorW,
    LoadIconW, RegisterClassExW, SetWindowLongPtrW, ShowWindow, UpdateLayeredWindow, DI_NORMAL,
    GWLP_USERDATA, IDC_HAND, MA_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_CLOSE,
    WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::{create_ui_font, rgb, BitmapGuard, BrushGuard, MemDcGuard, SelectObjectGuard};
use crate::types::{CapturedImage, RectI};

const CLASS: PCWSTR = w!("GlimptScrollPreview");
const ICON: PCWSTR = PCWSTR(ptr::without_provenance(1));

#[derive(Debug, Clone, Copy)]
struct Dpi(u32);

impl Dpi {
    fn px(self, dip: i32) -> i32 {
        (dip * self.0.max(96) as i32 + 48) / 96
    }
}

// 每个候选区的四边均为硬边界，包含阴影。先尝试常规宽度，再允许横向压缩；
// 如果只有一小块空间，不把预览硬塞到截图内。
fn placement(region: RectI, work: RectI, bar: Option<RectI>, dpi: Dpi) -> Option<RectI> {
    let gap = dpi.px(6);
    let around = |area: RectI, obstacle: RectI| {
        [
            RectI {
                left: obstacle.right + gap,
                ..area
            },
            RectI {
                right: obstacle.left - gap,
                ..area
            },
            RectI {
                bottom: obstacle.top - gap,
                ..area
            },
            RectI {
                top: obstacle.bottom + gap,
                ..area
            },
        ]
        .map(|part| part.intersect(&area))
    };
    let slots = around(work, region);
    let width = dpi.px(160);
    for minimum in [width, dpi.px(106)] {
        for (side, slot) in slots.iter().copied().enumerate() {
            let candidates = match bar {
                Some(bar) => around(slot, bar),
                None => [slot, RectI::default(), RectI::default(), RectI::default()],
            };
            let Some(space) = candidates
                .into_iter()
                .filter(|r| r.width() >= minimum && r.height() >= dpi.px(104))
                .max_by_key(|r| r.width().min(width) * r.height().min(dpi.px(720)))
            else {
                continue;
            };
            let w = width.min(space.width());
            let h = dpi.px(720).min(space.height());
            let left = match side {
                0 => space.left,
                1 => space.right - w,
                _ => (region.left + (region.width() - w) / 2).clamp(space.left, space.right - w),
            };
            let top = region.top.clamp(space.top, space.bottom - h);
            return Some(RectI::from_xywh(left, top, w, h));
        }
    }
    None
}

fn fit(width: u32, height: u32, slot: RectI, dpi: Dpi) -> (i32, i32) {
    // 侧边为阴影和高亮留白，上下保留猫猫标题和分辨率。
    let max_w = slot.width() - dpi.px(32);
    let max_h = slot.height() - dpi.px(76);
    let scale = (max_w as f64 / width as f64)
        .min(max_h as f64 / height as f64)
        .min(1.0);
    let scaled = |v| ((v as f64 * scale).round() as i32).max(1);
    (scaled(width), scaled(height))
}

struct Thumbnail {
    width: i32,
    height: i32,
    pixels: Vec<[u8; 4]>,
    dimensions: String,
    viewport: (i32, i32),
}

impl Thumbnail {
    fn sample(
        image: &CapturedImage,
        (width, height): (i32, i32),
        top: u32,
        visible: u32,
        bottom_up: bool,
    ) -> Self {
        // 每个目标像素取四个子样本。工作量只取决于预览尺寸，长图不必每帧
        // 全量传给 GDI 或在上滚时先翻转成一份正序原图。
        let pair = |i: i32, len: i32, source: u32| {
            [1, 3].map(|offset| (4 * i as usize + offset) * source as usize / (4 * len as usize))
        };
        let columns: Vec<_> = (0..width).map(|x| pair(x, width, image.width)).collect();
        let source = image.bgra.as_chunks::<4>().0;
        let mut pixels = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            let [a, b] = pair(y, height, image.height).map(|line| {
                let row = if bottom_up {
                    image.height as usize - 1 - line
                } else {
                    line
                };
                &source[row * image.width as usize..]
            });
            for &[x, z] in &columns {
                pixels.push(std::array::from_fn(|c| {
                    ((a[x][c] as u16 + a[z][c] as u16 + b[x][c] as u16 + b[z][c] as u16 + 2) / 4)
                        as u8
                }));
            }
        }
        // 上沿向下取整，下沿向上取整，即使视区只占一个像素也能看到框线。
        let line = |y: u32| y.min(image.height) * height as u32;
        let start = line(top) / image.height;
        let end = line(top.saturating_add(visible)).div_ceil(image.height);
        Self {
            width,
            height,
            pixels,
            dimensions: format!("{} × {}", image.width, image.height),
            viewport: (start as i32, end as i32),
        }
    }

    fn draw(&self, pixels: &mut [[u8; 4]], stride: i32, dpi: Dpi) {
        let left = (stride - self.width) / 2;
        let top = dpi.px(42);
        for (row, line) in self.pixels.chunks_exact(self.width as usize).enumerate() {
            let start = (top as usize + row) * stride as usize + left as usize;
            pixels[start..start + line.len()].copy_from_slice(line);
        }
        // 不可在顶端或底端向内覆盖一小截视区，否则高长比预览只剩色块。
        let accent = [242, 189, 13, 255];
        let (start, end) = self.viewport;
        let stroke = dpi.px(2);
        for y in start - stroke..end + stroke {
            let begin = ((top + y) * stride + left - stroke) as usize;
            let line = &mut pixels[begin..begin + (self.width + 2 * stroke) as usize];
            if y < start || y >= end {
                line.fill(accent);
            } else {
                line[..stroke as usize].fill(accent);
                line[(self.width + stroke) as usize..].fill(accent);
            }
        }
    }
}

struct Panel {
    slot: RectI,
    anchor_top: i32,
    dpi: Dpi,
    folded: bool,
    thumbnail: Option<Thumbnail>,
}

impl Panel {
    fn bounds(&self) -> RectI {
        // 选区靠近屏幕底边时先紧贴选区，长图变高再向上让位。收起时
        // 标题留在原位，便于用户在同一位置再次点击展开。
        let header = self.dpi.px(46);
        let full = self
            .thumbnail
            .as_ref()
            .map_or(header, |thumb| thumb.height + self.dpi.px(76));
        let top = self
            .anchor_top
            .clamp(self.slot.top, self.slot.bottom - full);
        let height = if self.folded { header } else { full };
        RectI::from_xywh(self.slot.left, top, self.slot.width(), height)
    }

    fn draw_labels(&self, dc: HDC, width: i32, height: i32) {
        let px = |dip| self.dpi.px(dip);
        let font = create_ui_font(px(12), FW_SEMIBOLD.0 as i32);
        unsafe {
            let backdrop = BrushGuard(CreateSolidBrush(rgb(249, 249, 255)));
            let full = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(dc, &full, backdrop.0);
            let _font = SelectObjectGuard {
                dc,
                prev: SelectObject(dc, font.0),
            };
            let _ = SetBkMode(dc, TRANSPARENT);
            let text = |label: &str, mut rect: RECT, color: COLORREF| {
                let mut words: Vec<_> = label.encode_utf16().collect();
                SetTextColor(dc, color);
                DrawTextW(
                    dc,
                    &mut words,
                    &mut rect,
                    DT_VCENTER | DT_CENTER | DT_SINGLELINE,
                );
            };
            // LoadIconW 返回共享图标；与托盘、EXE 使用同一只猫猫。
            if let Ok(icon) = LoadIconW(GetModuleHandleW(None).unwrap_or_default(), ICON) {
                let _ = DrawIconEx(dc, px(13), px(11), icon, px(24), px(24), 0, None, DI_NORMAL);
            }
            let header = RECT {
                left: px(36),
                right: width - px(30),
                bottom: px(46),
                top: 0,
            };
            let label = if width < px(124) {
                "预览"
            } else {
                "长图预览"
            };
            text(label, header, rgb(65, 60, 102));
            text(
                if self.folded { "＋" } else { "－" },
                RECT {
                    left: header.right,
                    right: width - px(8),
                    ..header
                },
                rgb(85, 92, 188),
            );
            if let Some(thumb) = self.thumbnail.as_ref().filter(|_| !self.folded) {
                text(
                    &thumb.dimensions,
                    RECT {
                        top: height - px(40),
                        ..full
                    },
                    rgb(86, 83, 121),
                );
            }
            let _ = GdiFlush();
        }
    }

    fn present(&self, hwnd: HWND) -> Result<(), String> {
        let rect = self.bounds();
        let (width, height) = (rect.width(), rect.height());
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = MemDcGuard(CreateCompatibleDC(None));
            if dc.0.is_invalid() {
                return Err("无法创建预览绘图设备".into());
            }
            let mut bits = ptr::null_mut();
            let bitmap = BitmapGuard(
                CreateDIBSection(dc.0, &info, DIB_RGB_COLORS, &mut bits, None, 0)
                    .map_err(|e| format!("无法创建预览位图：{e}"))?,
            );
            let selected = SelectObjectGuard {
                dc: dc.0,
                prev: SelectObject(dc.0, HGDIOBJ(bitmap.0 .0)),
            };
            if bits.is_null() || selected.prev.is_invalid() {
                return Err("无法载入预览位图".into());
            }
            self.draw_labels(dc.0, width, height);
            // 顶向下 32 位 DIB 无行尾填充。GDI 绘制已完成，直到提交窗口前
            // 独占像素缓冲区，逐像素合成圆角、阴影与视区。
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), (width * height) as usize);
            round_and_shade(pixels, width, height, self.dpi);
            if let Some(thumb) = self.thumbnail.as_ref().filter(|_| !self.folded) {
                thumb.draw(pixels, width, self.dpi);
            }
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT {
                    x: rect.left,
                    y: rect.top,
                }),
                Some(&SIZE {
                    cx: width,
                    cy: height,
                }),
                dc.0,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                }),
                ULW_ALPHA,
            )
            .map_err(|e| format!("无法显示长图预览：{e}"))
        }
    }
}

// GDI 绘字会清空 Alpha。恢复卡片内的不透明度，外部写入预乘 Alpha，
// 用窗口内的渐变代替可能越过截图边界的系统阴影。
fn round_and_shade(pixels: &mut [[u8; 4]], width: i32, height: i32, dpi: Dpi) {
    let shadow = dpi.px(6);
    let radius = dpi.px(11);
    let extent = radius + shadow;
    for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
        let dy = (extent - (y as i32).min(height - 1 - y as i32)).max(0);
        for (x, pixel) in row.iter_mut().enumerate() {
            let dx = (extent - (x as i32).min(width - 1 - x as i32)).max(0);
            let distance_sq = dx * dx + dy * dy;
            if distance_sq <= radius * radius {
                pixel[3] = 255;
            } else {
                let d = (distance_sq as f32).sqrt() - radius as f32;
                let alpha = (52.0 * (1.0 - d / shadow as f32).max(0.0).powi(2)) as u8;
                *pixel = [alpha / 3, alpha / 8, alpha / 8, alpha];
            }
        }
    }
}

/// 会话持有此值；无安全位置时不创建窗口，结束时自动销毁。
pub(super) struct Preview(Option<Window>);

struct Window {
    hwnd: HWND,
    panel: Rc<RefCell<Panel>>,
}

impl Preview {
    /// 使用屏幕像素坐标和当前显示器有效 DPI 定位。注册或创建窗口失败时返回错误；
    /// 窗口先保持隐藏，收到首帧才显示。
    pub(super) fn new(
        region: RectI,
        work_area: RectI,
        bar: Option<RectI>,
        dpi: u32,
    ) -> Result<Self, String> {
        let dpi = Dpi(dpi);
        let Some(slot) = placement(region, work_area, bar, dpi) else {
            return Ok(Self(None));
        };
        let panel = Rc::new(RefCell::new(Panel {
            slot,
            anchor_top: region.top,
            dpi,
            folded: false,
            thumbnail: None,
        }));
        unsafe {
            let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let class = RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(preview_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
                lpszClassName: CLASS,
                ..Default::default()
            });
            if class == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err("无法注册长图预览窗口".into());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                CLASS,
                w!("长图预览 · 点击收起或展开"),
                WS_POPUP,
                slot.left,
                slot.top,
                slot.width(),
                slot.height(),
                None,
                None,
                instance,
                None,
            )
            .map_err(|e| format!("无法创建长图预览窗口：{e}"))?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&panel) as isize);
            Ok(Self(Some(Window { hwnd, panel })))
        }
    }

    /// 返回供遮挡判定排除的窗口句柄。空间不足时返回空句柄。
    pub(super) fn hwnd(&self) -> HWND {
        self.0
            .as_ref()
            .map(|window| window.hwnd)
            .unwrap_or_default()
    }

    /// 从有效拼接结果刷新预览。视区以成图顶端为零点，单位为像素；
    /// `bottom_up` 只表示 BGRA 内存行序。即使收起，也缓存最新缩略图以便原地展开。
    pub(super) fn update(
        &mut self,
        image: &CapturedImage,
        viewport_top: u32,
        viewport_height: u32,
        bottom_up: bool,
    ) {
        let Some(window) = &self.0 else { return };
        let Ok(mut panel) = window.panel.try_borrow_mut() else {
            return;
        };
        if image.width == 0
            || image.height == 0
            || image.bgra.len() != image.stride().saturating_mul(image.height as usize)
        {
            return;
        }
        let size = fit(image.width, image.height, panel.slot, panel.dpi);
        let first = panel.thumbnail.is_none();
        panel.thumbnail = Some(Thumbnail::sample(
            image,
            size,
            viewport_top,
            viewport_height,
            bottom_up,
        ));
        if !panel.folded {
            if panel.present(window.hwnd).is_err() {
                // 不让旧的预览冒充最新结果，下一次有效更新可以重试。
                panel.thumbnail = None;
                unsafe {
                    let _ = ShowWindow(window.hwnd, SW_HIDE);
                }
            } else if first {
                unsafe {
                    let _ = ShowWindow(window.hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// # Safety
/// 仅用于本模块注册的窗口。`GWLP_USERDATA` 非零时必须指向同一 UI 线程上
/// 由 `Window` 持有的 `RefCell<Panel>`，销毁前需先清空指针。
unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => LRESULT(0),
        WM_LBUTTONDOWN => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Panel>;
            if let Some(cell) = ptr.as_ref() {
                if let Ok(mut panel) = cell.try_borrow_mut() {
                    panel.folded = !panel.folded;
                    if panel.present(hwnd).is_err() {
                        panel.folded = !panel.folded;
                    }
                }
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_right_then_left_and_accounts_for_dpi_and_bar() {
        let work = RectI::new(-1920, 0, 0, 1080);
        let region = RectI::new(-1500, 40, -400, 1030);
        let right = placement(region, work, None, Dpi(144)).unwrap();
        assert!(right.left > region.right);
        assert_eq!(right.width(), 240);
        let bar = RectI::new(-390, 0, -5, 1080);
        let left = placement(region, work, Some(bar), Dpi(144)).unwrap();
        assert!(left.right < region.left);
        assert_eq!(left, left.intersect(&work));
        assert!(left.intersect(&bar).is_empty());
    }

    #[test]
    fn shrinks_or_hides_without_covering_the_selection() {
        let work = RectI::new(0, 0, 1920, 1080);
        let region = RectI::new(0, 0, 1780, 1080);
        let side = placement(region, work, None, Dpi(96)).unwrap();
        assert!(side.width() < 160 && side.intersect(&region).is_empty());
        assert_eq!(placement(region, work, None, Dpi(192)), None);
        assert_eq!(placement(work, work, None, Dpi(96)), None);
        let wide = RectI::new(0, 0, 1920, 830);
        let bar = RectI::new(640, 840, 1280, 900);
        let below = placement(wide, work, Some(bar), Dpi(96)).unwrap();
        assert!(below.top >= wide.bottom && below.intersect(&bar).is_empty());
    }

    #[test]
    fn thumbnail_fits_the_complete_image_and_shrinks_on_rollback() {
        let slot = RectI::new(0, 0, 160, 720);
        assert_eq!(fit(1024, 512, slot, Dpi(96)), (128, 64));
        assert_eq!(fit(1024, 16384, slot, Dpi(96)), (40, 644));
        assert_eq!(fit(1024, 2048, slot, Dpi(96)), (128, 256));
    }

    fn sample_image() -> CapturedImage {
        CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: 2,
            height: 100,
            bgra: (0..100)
                .flat_map(|y| [y, 0, 0, 255, y, 0, 0, 255])
                .collect(),
        }
    }

    #[test]
    fn bottom_up_only_reverses_pixels_not_the_viewport() {
        let image = sample_image();
        let up = Thumbnail::sample(&image, (2, 100), 0, 20, true);
        assert_eq!(up.pixels[0], [99, 0, 0, 255]);
        assert_eq!(up.pixels[199], [0, 0, 0, 255]);
        assert_eq!(up.viewport, (0, 20));
        let down = Thumbnail::sample(&image, (1, 10), 99, 1, false);
        assert_eq!(down.pixels.len(), 10);
        assert!(down.pixels[0][0] < down.pixels[9][0]);
        assert_eq!(down.viewport, (9, 10));
    }

    #[test]
    fn highlight_does_not_hide_last_row_or_move_folded_header() {
        let thumb = Thumbnail::sample(&sample_image(), (2, 100), 99, 1, false);
        let mut pixels = vec![[0; 4]; 160 * 176];
        thumb.draw(&mut pixels, 160, Dpi(96));
        let x = 79;
        let y = 42 + 99;
        assert_eq!(pixels[y * 160 + x], [99, 0, 0, 255]);
        assert_eq!(pixels[y * 160 + x - 1], [242, 189, 13, 255]);
        let mut panel = Panel {
            slot: RectI::new(0, 0, 160, 720),
            anchor_top: 630,
            dpi: Dpi(96),
            folded: false,
            thumbnail: Some(thumb),
        };
        let before = panel.bounds();
        assert_eq!(before.bottom, panel.slot.bottom);
        panel.folded = true;
        assert_eq!(before.top, panel.bounds().top);
    }

    #[test]
    #[ignore = "需要 Windows 交互式桌面支持分层窗口，仅使用隐藏窗口和合成图片"]
    fn native_preview_folds_without_activation_and_destroys_cleanly() {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsWindow, IsWindowVisible, SendMessageW,
        };
        let region = RectI::new(0, 0, 800, 600);
        let preview = Preview::new(region, RectI::new(0, 0, 1280, 720), None, 96).unwrap();
        let hwnd = preview.hwnd();
        let panel = &preview.0.as_ref().unwrap().panel;
        panel.borrow_mut().thumbnail =
            Some(Thumbnail::sample(&sample_image(), (2, 100), 0, 20, true));
        panel.borrow().present(hwnd).unwrap();
        unsafe {
            let message = |msg| SendMessageW(hwnd, msg, WPARAM(0), LPARAM(0));
            let height = || {
                let mut rect = RECT::default();
                GetWindowRect(hwnd, &mut rect).unwrap();
                assert!(rect.left >= region.right);
                rect.bottom - rect.top
            };
            assert_eq!(message(WM_MOUSEACTIVATE).0, MA_NOACTIVATE as isize);
            let before = height();
            message(WM_LBUTTONDOWN);
            assert!(height() < before);
            message(WM_LBUTTONDOWN);
            assert_eq!(height(), before);
            assert!(!IsWindowVisible(hwnd).as_bool());
            drop(preview);
            assert!(!IsWindow(hwnd).as_bool());
        }
    }
}
