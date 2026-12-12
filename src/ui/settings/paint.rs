//! 设置中心的绘制资源只跟随当前窗口，坐标统一用 DIP。这里只消费已排版的视图，不读取配置或修改草稿。

mod art;
mod controls;

use super::view::*;
use crate::render::d2d::{color_to_d2d, rect_f, rect_i_to_d2d, to_wide, D2DRenderer};
use crate::types::{CapturedImage, ColorRgba as Color, RectI};
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_POINT_2F,
    D2D_RECT_F as Rect, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1LinearGradientBrush, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteTextFormat, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

const fn rgb(hex: u32) -> Color {
    Color::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn fade(color: Color, amount: f32) -> Color {
    Color {
        a: (color.a as f32 * amount.clamp(0.0, 1.0)).round() as u8,
        ..color
    }
}

fn blend(base: Color, target: Color, amount: f32) -> Color {
    let channel =
        |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * amount).round() as u8;
    Color::rgb(
        channel(base.r, target.r),
        channel(base.g, target.g),
        channel(base.b, target.b),
    )
}

fn point(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn inset(r: Rect, margin: f32) -> Rect {
    rect_f(
        r.left + margin,
        r.top + margin,
        r.right - margin,
        r.bottom - margin,
    )
}

fn shift(r: Rect, dx: f32, dy: f32) -> Rect {
    rect_f(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy)
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect,
        radiusX: radius,
        radiusY: radius,
    }
}

fn disc(x: f32, y: f32, radius: f32) -> Rect {
    rect_f(x - radius, y - radius, x + radius, y + radius)
}

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    canvas: Color,
    sidebar: Color,
    card: Color,
    button: Color,
    inset: Color,
    edge: Color,
    rule: Color,
    text: Color,
    muted: Color,
    blue: Color,
    link: Color,
}

impl Palette {
    fn new(dark: bool) -> Self {
        let tone = |light, night| rgb(if dark { night } else { light });
        Self {
            dark,
            canvas: tone(0xf6f6f8, 0x202023),
            sidebar: tone(0xe9ebf0, 0x292a2f),
            card: tone(0xffffff, 0x2d2e32),
            button: tone(0xffffff, 0x45464b),
            inset: tone(0xf1f2f5, 0x242529),
            edge: tone(0xd3d4d9, 0x515258),
            rule: tone(0xe4e4e9, 0x3e3f45),
            text: tone(0x202126, 0xf3f4f6),
            muted: tone(0x676971, 0xacaeb8),
            blue: tone(0x007aff, 0x0a84ff),
            link: tone(0x0067d4, 0x64b1ff),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Font {
    size: f32,
    bold: bool,
    centered: bool,
}

impl Font {
    fn new(size: f32) -> Self {
        Self {
            size,
            bold: false,
            centered: false,
        }
    }

    fn bold(self) -> Self {
        Self { bold: true, ..self }
    }

    fn center(self) -> Self {
        Self {
            centered: true,
            ..self
        }
    }
}

pub(super) struct Painter {
    renderer: D2DRenderer,
    sheet: ID2D1Bitmap,
    gloss: Option<ID2D1LinearGradientBrush>,
    fonts: Vec<(Font, IDWriteTextFormat)>,
    palette: Palette,
}

impl Painter {
    /// 宽高是客户区物理像素；设备失效由调用方重建。资源初始化失败时不保留半成品。
    pub(super) fn new(hwnd: HWND, width: u32, height: u32, dpi: u32) -> Result<Self, String> {
        let renderer = D2DRenderer::new(hwnd, width, height)?;
        unsafe { renderer.rt.SetDpi(dpi as f32, dpi as f32) };
        let sheet = mascot_bitmap(&renderer)?;
        let gloss = highlight_brush(&renderer).ok();
        Ok(Self {
            renderer,
            sheet,
            gloss,
            fonts: Vec::new(),
            palette: Palette::new(false),
        })
    }

    /// 复用字体和位图，按客户区物理像素与目标屏幕 DPI 调整；失败后应重建绘制资源。
    pub(super) fn resize(&mut self, width: u32, height: u32, dpi: u32) -> Result<(), String> {
        self.renderer.resize(width, height)?;
        // 共享渲染器调整尺寸后会回到截图用的 96 DPI，这里必须重新同步窗口的 DIP 比例。
        unsafe { self.renderer.rt.SetDpi(dpi as f32, dpi as f32) };
        Ok(())
    }

    /// 先裁切页面，再叠加固定栏。返回错误表示当前渲染目标不能继续使用，需要重建并重绘。
    pub(super) fn draw(&mut self, v: &View) -> Result<(), String> {
        let p = Palette::new(v.dark);
        self.palette = p;
        let (w, h) = (v.width as f32, v.height as f32);
        let clip = rect_i_to_d2d(v.body_clip);
        unsafe {
            self.renderer.rt.BeginDraw();
            self.renderer.rt.Clear(Some(&color_to_d2d(p.canvas)));
        }
        self.fill(rect_f(0.0, 0.0, 190.0, h), 0.0, p.sidebar);
        self.fill(rect_f(189.0, 0.0, 190.0, h), 0.0, p.edge);
        self.fill(
            rect_f(190.0, clip.bottom, w, clip.bottom + 1.0),
            0.0,
            p.rule,
        );
        let selected = rect_f(12.0, v.nav_y, 178.0, v.nav_y + 38.0);
        self.fill(selected, 8.0, p.blue);
        self.highlight(selected, 8.0);

        self.clip(clip);
        // 位移只作用于页面绘制，滚动条、标题和页脚保持固定，绘制时跳过视口之外的长列表项。
        let slide = 9.0 * (1.0 - v.slide);
        for el in &v.body {
            if el.rect.bottom + 4 >= v.body_clip.top && el.rect.top - 4 <= v.body_clip.bottom {
                let r = shift(rect_i_to_d2d(el.rect), slide, 0.0);
                self.element(v, el, r, true);
            }
        }
        if v.slide < 1.0 {
            self.fill(clip, 0.0, fade(p.canvas, 1.0 - v.slide));
        }
        self.unclip();
        for el in &v.chrome {
            self.element(v, el, rect_i_to_d2d(el.rect), false);
        }
        if v.open < 1.0 {
            self.fill(rect_f(0.0, 0.0, w, h), 0.0, fade(p.canvas, 1.0 - v.open));
        }
        unsafe { self.renderer.rt.EndDraw(None, None) }
            .map_err(|e| format!("设置中心绘制失败：{e}"))
    }

    fn clip(&self, rect: Rect) {
        unsafe {
            self.renderer
                .rt
                .PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED)
        };
    }

    fn unclip(&self) {
        unsafe { self.renderer.rt.PopAxisAlignedClip() };
    }

    fn fill(&self, rect: Rect, radius: f32, color: Color) {
        let d = &self.renderer;
        d.set_brush_color(color);
        unsafe {
            if radius == 0.0 {
                d.rt.FillRectangle(&rect, &d.brush);
            } else {
                d.rt.FillRoundedRectangle(&rounded(rect, radius), &d.brush);
            }
        }
    }

    fn border(&self, rect: Rect, radius: f32, width: f32, color: Color) {
        let d = &self.renderer;
        d.set_brush_color(color);
        unsafe {
            d.rt.DrawRoundedRectangle(&rounded(rect, radius), &d.brush, width, None)
        };
    }

    fn path(&self, vertices: &[(f32, f32)], width: f32, color: Color) {
        let d = &self.renderer;
        d.set_brush_color(color);
        for pair in vertices.windows(2) {
            let ((x1, y1), (x2, y2)) = (pair[0], pair[1]);
            unsafe {
                d.rt.DrawLine(
                    point(x1, y1),
                    point(x2, y2),
                    &d.brush,
                    width,
                    &d.round_stroke,
                )
            };
        }
    }

    fn highlight(&self, rect: Rect, radius: f32) {
        if let Some(brush) = &self.gloss {
            unsafe {
                brush.SetStartPoint(point(rect.left, rect.top));
                brush.SetEndPoint(point(rect.left, rect.bottom));
                self.renderer
                    .rt
                    .FillRoundedRectangle(&rounded(rect, radius), brush);
            }
        }
    }

    fn mascot(&self, rect: Rect, frame: usize) {
        let index = (frame % 27) as i32;
        let source = RectI::from_xywh(index % 9 * 160, index / 9 * 160, 160, 160);
        unsafe {
            self.renderer.rt.DrawBitmap(
                &self.sheet,
                Some(&rect),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&rect_i_to_d2d(source)),
            );
        }
    }

    fn format(&mut self, font: Font) -> &IDWriteTextFormat {
        if let Some(i) = self.fonts.iter().position(|(key, _)| *key == font) {
            return &self.fonts[i].1;
        }
        let d = &self.renderer;
        unsafe {
            let weight = if font.bold {
                DWRITE_FONT_WEIGHT_SEMI_BOLD
            } else {
                DWRITE_FONT_WEIGHT_NORMAL
            };
            let Ok(format) = d.dwrite.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font.size,
                w!("zh-cn"),
            ) else {
                return &d.ui_text_format;
            };
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if font.centered {
                let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            // 路径、键名或用户自定义模型可能超出可用宽度，不让它们换行覆盖相邻字段。
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            if let Ok(ellipsis) = d.dwrite.CreateEllipsisTrimmingSign(&format) {
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                let _ = format.SetTrimming(&trim, &ellipsis);
            }
            self.fonts.push((font, format));
        }
        &self.fonts.last().unwrap().1
    }

    fn text(&mut self, rect: Rect, value: &str, font: Font, color: Color) {
        let format = self.format(font).clone();
        let d = &self.renderer;
        d.set_brush_color(color);
        unsafe {
            d.rt.DrawText(
                &to_wide(value),
                &format,
                &rect,
                &d.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

fn highlight_brush(d: &D2DRenderer) -> windows::core::Result<ID2D1LinearGradientBrush> {
    // 只缓存一把明暗渐变刷，图标与按钮改变边界即可共用，避免动画帧里频繁分配资源。
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.0,
            color: color_to_d2d(fade(Color::WHITE, 0.16)),
        },
        D2D1_GRADIENT_STOP {
            position: 1.0,
            color: color_to_d2d(fade(Color::BLACK, 0.04)),
        },
    ];
    unsafe {
        let collection =
            d.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        d.rt.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: point(0.0, 0.0),
                endPoint: point(0.0, 1.0),
            },
            None,
            &collection,
        )
    }
}

fn mascot_bitmap(d: &D2DRenderer) -> Result<ID2D1Bitmap, String> {
    let mut image = CapturedImage::decode_png(include_bytes!("../../../assets/about.png"))?;
    if (image.width, image.height) != (9 * 160, 3 * 160) {
        return Err("设置中心动画资源尺寸不匹配".into());
    }
    // PNG 为直通 alpha；上传时预乘而不合成固定底色，切换深浅模式不需要重新解码。
    for pixel in image.bgra.as_chunks_mut::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        d.rt.CreateBitmap(
            D2D_SIZE_U {
                width: image.width,
                height: image.height,
            },
            Some(image.bgra.as_ptr().cast()),
            image.stride() as u32,
            &props,
        )
    }
    .map_err(|e| format!("设置中心动画加载失败：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings::layout::{NAV_STEP, NAV_TOP};
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct2D::{
        ID2D1DeviceContext, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ,
        D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_MAP_OPTIONS_READ,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_POPUP,
    };

    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    fn hidden_window() -> Window {
        Window(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                820,
                600,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        })
    }

    #[test]
    #[ignore = "需要 Windows 桌面和 Direct2D；仅在不可见测试窗口绘制合成视图"]
    fn hidden_window_renders_both_themes_after_dpi_change() {
        let window = hidden_window();
        let mut painter = Painter::new(window.0, 820, 600, 96).unwrap();
        let element = |[x, y, w, h]: [i32; 4], kind| Element {
            rect: RectI::from_xywh(x, y, w, h),
            kind,
            action: None,
            enabled: true,
            pressed: false,
            focus: false,
            hover: 0.5,
        };
        let mut view = View {
            width: 820,
            height: 600,
            open: 1.0,
            slide: 1.0,
            nav_y: NAV_TOP as f32,
            body_clip: RectI::new(190, 66, 820, 534),
            chrome: vec![element([18, 529, 52, 52], Kind::Mascot)],
            body: vec![
                element([216, 66, 578, 458], Kind::Card),
                element(
                    [232, 74, 300, 24],
                    Kind::Text("外观".into(), Style::Heading),
                ),
                element([232, 218, 40, 24], Kind::Switch(0.5)),
                element([292, 219, 218, 22], Kind::Slider(1.0)),
                element([524, 215, 120, 30], Kind::Select("简体中文".into())),
                element([662, 215, 108, 30], Kind::Key("Ctrl+F1".into(), false)),
                element([232, 267, 22, 22], Kind::Swatch(0x297ade7f, true)),
                element([267, 263, 180, 30], Kind::Field("••••••••".into())),
                element(
                    [232, 316, 544, 94],
                    Kind::Preview(0x297adeff, 24.0, 96.0, 2),
                ),
                element([696, 458, 78, 30], Kind::Button("保存".into(), true)),
            ],
            ..View::default()
        };
        for (i, page) in Page::ALL.into_iter().enumerate() {
            view.chrome.push(element(
                [12, NAV_TOP + i as i32 * NAV_STEP, 166, 38],
                Kind::Nav(page, i == 0),
            ));
        }
        for i in 0..3 {
            view.body.push(element(
                [232 + i * 180, 103, 168, 92],
                Kind::Theme(i as u8, i == 0),
            ));
        }
        painter.draw(&view).unwrap();
        let cached = painter.fonts.len();
        view.dark = true;
        view.frame = 26;
        painter.resize(1230, 900, 144).unwrap();
        painter.draw(&view).unwrap();
        let size = unsafe { painter.renderer.rt.GetSize() };
        assert!((size.width - 820.0).abs() < 0.1 && (size.height - 600.0).abs() < 0.1);
        assert!(cached > 0 && painter.fonts.len() == cached);
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
    }

    // HWND 后缓冲在 EndDraw 后可能丢弃。把这一帧定向到同设备的专用位图，只读取刚绘制的合成场景。
    fn render_preview(painter: &mut Painter, view: &View) -> CapturedImage {
        let context: ID2D1DeviceContext = painter.renderer.rt.cast().unwrap();
        let size = unsafe { context.GetPixelSize() };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: unsafe { context.GetPixelFormat() },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        assert_eq!(props.pixelFormat.format, DXGI_FORMAT_B8G8R8A8_UNORM);
        let target = unsafe { context.CreateBitmap(size, None, 0, &props).unwrap() };
        let original = unsafe { context.GetTarget().unwrap() };
        unsafe { context.SetTarget(&target) };
        painter.draw(view).unwrap();
        unsafe { context.SetTarget(&original) };
        let read_props = D2D1_BITMAP_PROPERTIES1 {
            bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..props
        };
        let mut image = CapturedImage {
            origin_x: 0,
            origin_y: 0,
            width: size.width,
            height: size.height,
            bgra: Vec::with_capacity((size.width * size.height * 4) as usize),
        };
        unsafe {
            let cpu = context.CreateBitmap(size, None, 0, &read_props).unwrap();
            cpu.CopyFromBitmap(None, &target, None).unwrap();
            let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ).unwrap();
            assert!(!mapped.bits.is_null() && mapped.pitch >= size.width * 4);
            // pitch 包含设备对齐填充；每行只复制真实像素，且在 Unmap 前完成所有读取。
            for y in 0..size.height as usize {
                let row = mapped.bits.add(y * mapped.pitch as usize);
                let bytes = std::slice::from_raw_parts(row, image.stride());
                image.bgra.extend_from_slice(bytes);
            }
            cpu.Unmap().unwrap();
        }
        for pixel in image.bgra.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        assert_eq!(image.sample_pixel(200, 30), Some(painter.palette.canvas));
        image
    }

    #[test]
    #[ignore = "手工验收：只输出合成的设置中心页面到 target/settings-previews"]
    fn write_synthetic_settings_previews() {
        use super::super::{AppConfig, Draft, Motion, State};
        let window = hidden_window();
        let mut painter = Painter::new(window.0, 820, 600, 96).unwrap();
        // 不调用生产环境的 State::new，保证不会查询注册表、配置文件或本机语言信息。
        let mut state = State {
            hwnd: window.0,
            owner: HWND::default(),
            draft: Draft::new(AppConfig::default(), Ok(None)),
            path: r"D:\Apps\Glimpt\config.toml".into(),
            stale: false,
            languages: Vec::new(),
            page: Page::General,
            scroll: 0,
            focus: None,
            pressed: None,
            hover: None,
            drag_origin: (0, 0),
            recording: None,
            editor: None,
            painter: None,
            paint_error: false,
            system_dark: false,
            motion: Motion::new(false),
            timer: false,
            success: "",
            px: (820, 600),
            dpi: 96,
        };
        let output =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/settings-previews");
        std::fs::create_dir_all(&output).unwrap();
        for (page, name) in [(Page::General, "general"), (Page::About, "about")] {
            state.page = page;
            for (dark, mode) in [(false, "light"), (true, "dark")] {
                state.system_dark = dark;
                let preview = render_preview(&mut painter, &state.layout());
                let path = output.join(format!("{name}-{mode}.png"));
                std::fs::write(path, preview.encode_png().unwrap()).unwrap();
            }
        }
        assert!(!unsafe { IsWindowVisible(window.0) }.as_bool());
    }
}
