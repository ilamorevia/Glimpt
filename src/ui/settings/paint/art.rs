//! 导航图标、主题缩略图和标注示例全部用 DIP 绘制，避免依赖特定版本系统图标字体。

use super::*;

impl Painter {
    /// 统一 22 DIP 图标底板，字形保留独立颜色，不随侧栏高亮变白。
    pub(super) fn icon(&self, page: Page, x: f32, y: f32) {
        let base = rgb(match page {
            Page::General => 0x858c9a,
            Page::Hotkeys => 0x625cd6,
            Page::Capture => 0x1683ee,
            Page::Annotation => 0xf59319,
            Page::Pin => 0xf04c63,
            Page::Ocr => 0x12aa93,
            Page::Translation => 0x9961d6,
            Page::About => 0x268edb,
        });
        let tile = disc(x, y, 11.0);
        self.fill(tile, 5.5, base);
        self.highlight(tile, 5.5);
        self.border(inset(tile, 0.4), 5.1, 0.8, fade(Color::WHITE, 0.22));
        let white = Color::WHITE;
        let line = |x1, y1, x2, y2| self.path(&[(x + x1, y + y1), (x + x2, y + y2)], 1.5, white);
        match page {
            Page::General => {
                self.border(disc(x, y, 5.2), 5.2, 1.7, white);
                self.border(disc(x, y, 2.1), 2.1, 1.2, white);
                let diagonal = std::f32::consts::FRAC_1_SQRT_2;
                for d in [-1.0, 1.0] {
                    for (dx, dy) in [
                        (d, 0.0),
                        (0.0, d),
                        (diagonal * d, diagonal),
                        (diagonal * d, -diagonal),
                    ] {
                        self.path(
                            &[(x + 5.7 * dx, y + 5.7 * dy), (x + 6.6 * dx, y + 6.6 * dy)],
                            2.1,
                            white,
                        );
                    }
                }
            }
            Page::Hotkeys => {
                self.border(rect_f(x - 7.5, y - 5.0, x + 7.5, y + 5.0), 1.7, 1.35, white);
                for i in -2..=2 {
                    for dy in [-2.4, -0.2] {
                        self.fill(disc(x + 2.55 * i as f32, y + dy, 0.68), 0.36, white);
                    }
                }
                line(-3.3, 2.35, 3.3, 2.35);
            }
            Page::Capture => {
                self.border(rect_f(x - 7.1, y - 4.4, x + 7.1, y + 5.6), 2.0, 1.5, white);
                self.fill(rect_f(x - 3.5, y - 6.6, x + 3.5, y - 4.0), 1.1, white);
                self.border(disc(x, y + 0.5, 2.95), 2.95, 1.4, white);
                self.fill(disc(x + 5.0, y - 2.35, 0.65), 0.65, white);
            }
            Page::Annotation => {
                self.path(
                    &[
                        (x - 6.5, y + 6.5),
                        (x - 5.6, y + 2.8),
                        (x + 3.8, y - 6.6),
                        (x + 6.6, y - 3.8),
                        (x - 2.8, y + 5.6),
                        (x - 6.5, y + 6.5),
                    ],
                    1.5,
                    white,
                );
                line(1.9, -4.7, 4.7, -1.9);
                line(-5.2, 2.7, -2.7, 5.2);
            }
            Page::Pin => {
                line(0.8, -6.8, 6.8, -0.8);
                line(1.8, -5.8, -2.0, -2.0);
                line(5.8, -1.8, 2.0, 2.0);
                self.path(
                    &[
                        (x - 2.0, y - 2.0),
                        (x - 5.4, y - 1.7),
                        (x + 1.7, y + 5.4),
                        (x + 2.0, y + 2.0),
                    ],
                    1.5,
                    white,
                );
                line(-1.8, 1.8, -6.5, 6.5);
            }
            Page::Ocr => {
                for dx in [-6.7, 6.7] {
                    for dy in [-6.5, 6.5] {
                        self.path(
                            &[
                                (x + dx * 0.5, y + dy),
                                (x + dx, y + dy),
                                (x + dx, y + dy * 0.5),
                            ],
                            1.45,
                            white,
                        );
                    }
                }
                line(-3.4, -3.1, 3.4, -3.1);
                line(0.0, -3.0, 0.0, 3.7);
                line(-1.6, 3.7, 1.6, 3.7);
            }
            Page::Translation => {
                line(-7.5, -4.2, 1.0, -4.2);
                line(-3.3, -6.6, -3.3, -4.4);
                self.path(
                    &[(x - 1.1, y - 4.2), (x - 3.4, y), (x - 7.1, y + 2.8)],
                    1.5,
                    white,
                );
                line(-5.5, -1.9, -1.6, 2.3);
                self.path(
                    &[(x, y + 6.0), (x + 3.6, y - 2.6), (x + 7.2, y + 6.0)],
                    1.7,
                    white,
                );
                line(1.3, 3.3, 5.9, 3.3);
            }
            Page::About => {
                self.border(disc(x, y, 6.9), 6.9, 1.5, white);
                self.fill(disc(x, y - 3.35, 1.0), 1.0, white);
                line(-1.25, -0.6, 0.0, -0.6);
                line(0.0, -0.6, 0.0, 3.5);
                line(-1.4, 3.5, 1.4, 3.5);
            }
        }
    }

    /// 系统缩略图分别裁切亮、暗两种小窗口，与当前预览主题无关。
    pub(super) fn theme(&mut self, r: Rect, mode: u8, selected: bool, hover: f32) {
        let p = self.palette;
        let mid = (r.left + r.right) * 0.5;
        let half = ((r.right - r.left) * 0.5 - 5.0).min(58.0);
        let screen = rect_f(mid - half, r.top + 4.0, mid + half, r.bottom - 26.0);
        let title = match mode {
            1 => "浅色",
            2 => "深色",
            _ => "跟随系统",
        };
        self.desktop(screen, mode == 2);
        if mode == 0 {
            self.clip(rect_f(mid, screen.top, screen.right, screen.bottom));
            self.desktop(screen, true);
            self.unclip();
        }
        if selected || hover > 0.0 {
            let ring = if selected {
                p.blue
            } else {
                fade(p.muted, hover * 0.65)
            };
            self.border(inset(screen, -2.5), 10.5, 2.5, ring);
        }
        self.text(
            rect_f(r.left, screen.bottom + 6.0, r.right, r.bottom),
            title,
            Font::new(12.0).center(),
            if selected { p.link } else { p.text },
        );
    }

    fn desktop(&self, r: Rect, dark: bool) {
        let p = Palette::new(dark);
        let wallpaper = if dark { rgb(0x25366b) } else { rgb(0x8abff7) };
        self.fill(r, 8.0, wallpaper);
        self.highlight(r, 8.0);
        let window = inset(r, 9.0);
        self.fill(shift(window, 0.0, 2.0), 5.0, fade(Color::BLACK, 0.14));
        self.fill(window, 5.0, p.card);
        let edge = window.left + (window.right - window.left) * 0.32;
        self.clip(rect_f(window.left, window.top + 9.0, edge, window.bottom));
        self.fill(window, 5.0, p.sidebar);
        self.unclip();
        let (x, y) = (window.right - 6.0, window.top + 4.5);
        self.path(&[(x - 17.5, y), (x - 14.5, y)], 0.9, p.muted);
        self.border(disc(x - 8.0, y, 1.5), 0.0, 0.9, p.muted);
        self.path(&[(x - 1.5, y - 1.5), (x + 1.5, y + 1.5)], 0.9, p.muted);
        self.path(&[(x - 1.5, y + 1.5), (x + 1.5, y - 1.5)], 0.9, p.muted);
        for i in 0..3 {
            let y = window.top + 12.0 + i as f32 * 8.0;
            self.fill(
                rect_f(window.left + 3.0, y, edge - 3.0, y + 5.0),
                1.8,
                if i == 0 { p.blue } else { p.edge },
            );
            self.fill(
                rect_f(
                    edge + 6.0,
                    y + 0.5,
                    window.right - 8.0 - i as f32 * 4.0,
                    y + 4.0,
                ),
                1.7,
                p.rule,
            );
        }
    }

    /// 缩略预览采用合成色块而不是屏幕内容，线宽和马赛克块边长仍按草稿的真实 DIP 绘制。
    pub(super) fn preview(&mut self, r: Rect, ink: Color, stroke: f32, size: f32, block: i32) {
        // 极浅、极深色在同色系主题下几乎不可辨；只换示例底色，保留真实油墨颜色和透明度。
        let luma =
            (299 * u32::from(ink.r) + 587 * u32::from(ink.g) + 114 * u32::from(ink.b)) / 1000;
        let p = Palette::new(luma > 193 || (self.palette.dark && luma >= 87));
        self.fill(r, 9.0, p.inset);
        let y = (r.top + r.bottom) * 0.5;
        let third = (r.right - r.left) / 3.0;
        for x in [r.left + third, r.right - third] {
            self.fill(
                rect_f(x, r.top + 12.0, x + 1.0, r.bottom - 12.0),
                0.0,
                p.edge,
            );
        }
        let x = r.left + third * 0.5;
        let h = ((r.bottom - r.top) * 0.5 - 9.0).clamp(8.0, 30.0);
        let w = (third * 0.37).min(57.0);
        let dy = (h - stroke * 0.5).clamp(2.0, 14.0);
        self.path(&[(x - w, y + dy), (x + w, y - dy)], stroke, ink);
        self.path(
            &[
                (x + w - 26.0, y - dy - 9.0),
                (x + w, y - dy),
                (x + w - 17.0, y - dy + 19.0),
            ],
            stroke,
            ink,
        );

        // 36 以上平缓压缩预览比例，让最大字号也可观察到变化。按半 DIP 缓存以限制小数输入的资源开销。
        let sample = rect_f(r.left + third, r.top, r.right - third, r.bottom);
        let scaled = size.min(36.0) + (size - 36.0).max(0.0) * 0.5;
        self.text(
            sample,
            "Aa",
            Font::new((scaled * 2.0).round() * 0.5).bold().center(),
            ink,
        );

        let x = r.right - third * 0.5;
        let sample = rect_f(x - w, y - h, x + w, y + h);
        self.clip(sample);
        // 分数倍率下按整像素覆盖马赛克，避免相邻色块边缘重复抗锯齿产生网格缝。
        let target = &self.renderer.rt;
        let previous = unsafe { target.GetAntialiasMode() };
        unsafe { target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED) };
        let block = block.clamp(2, 100) as f32;
        for row in 0..(2.0 * h / block).ceil() as usize {
            for col in 0..(2.0 * w / block).ceil() as usize {
                let left = sample.left + col as f32 * block;
                let top = sample.top + row as f32 * block;
                let ratio = (left - sample.left) / (4.0 * w) + (top - sample.top) / (4.0 * h);
                let tile = blend(rgb(0x479df9), rgb(0xff91bb), ratio);
                let tint = ((col * 7 + row * 3) % 5) as f32 * 0.09;
                self.fill(
                    rect_f(left, top, left + block, top + block),
                    0.0,
                    blend(tile, Color::WHITE, tint),
                );
            }
        }
        unsafe { target.SetAntialiasMode(previous) };
        self.unclip();
    }
}
