//! 绘制视图中的控件。按压和悬停只改变控件表面，保持命中框、焦点框和编辑器位置一致。

use super::*;

impl Painter {
    /// `body` 区分可滚动页面和固定栏，关于页只有页面内容需要居中。
    pub(super) fn element(&mut self, v: &View, el: &Element, r: Rect, body: bool) {
        let p = self.palette;
        let hover = if el.enabled { el.hover } else { 0.0 };
        let over = if el.pressed { 1.0 } else { hover };
        let x = (r.left + r.right) * 0.5;
        let y = (r.top + r.bottom) * 0.5;
        match &el.kind {
            Kind::Card => {
                self.fill(shift(r, 0.0, 1.0), 12.0, fade(Color::BLACK, 0.035));
                self.fill(r, 12.0, p.card);
                self.border(inset(r, 0.5), 11.5, 1.0, p.rule);
            }
            Kind::Divider => self.fill(r, 0.0, p.rule),
            Kind::Nav(page, dirty) => {
                if *page != v.page && over > 0.0 {
                    self.fill(
                        r,
                        8.0,
                        fade(p.text, over * if el.pressed { 0.10 } else { 0.06 }),
                    );
                }
                self.icon(*page, r.left + 19.0, y);
                // 导航胶囊滑过文字时在相交部分反白，避免中间页的深色字被蓝底吞掉。
                let label = rect_f(r.left + 40.0, r.top, r.right - 18.0, r.bottom);
                let marker = disc(r.right - 13.0, y, 3.0);
                let font = Font::new(13.5);
                if r.top != v.nav_y {
                    self.text(label, page.title(), font, p.text);
                    if *dirty {
                        self.fill(marker, 3.0, p.blue);
                    }
                }
                if r.top < v.nav_y + 38.0 && r.bottom > v.nav_y {
                    self.clip(rect_f(r.left, v.nav_y, r.right, v.nav_y + 38.0));
                    self.text(label, page.title(), font, Color::WHITE);
                    if *dirty {
                        self.fill(marker, 3.0, Color::WHITE);
                    }
                    self.unclip();
                }
            }
            Kind::Mascot => self.mascot(r, v.frame),
            Kind::Text(value, style) => {
                let (font, ink) = match style {
                    Style::Title => (Font::new(21.0).bold(), p.text),
                    Style::Heading if !body && r.bottom - r.top > 26.0 => {
                        (Font::new(16.0).bold(), p.text)
                    }
                    Style::Heading => (Font::new(13.5).bold(), p.text),
                    Style::Body => (Font::new(13.5), p.text),
                    Style::Hint => (Font::new(12.0), p.muted),
                    Style::Accent => (Font::new(13.0), p.link),
                    Style::Warning => (
                        Font::new(12.0),
                        rgb(if p.dark { 0xff827e } else { 0xc62c2c }),
                    ),
                    Style::Success => (
                        Font::new(12.0),
                        rgb(if p.dark { 0x59da88 } else { 0x177941 }),
                    ),
                    Style::Brand => (Font::new(29.0).bold(), p.text),
                };
                let font = if body && v.page == Page::About {
                    font.center()
                } else {
                    font
                };
                if el.action == Some(Action::Upstream) {
                    self.fill(r, 7.0, fade(p.blue, 0.09 * over));
                }
                self.text(r, value, font, ink);
            }
            Kind::Button(label, primary) => self.button(r, el, label, *primary, over),
            Kind::Switch(value) => {
                let rail = blend(
                    if p.dark { rgb(0x5c5d64) } else { rgb(0xcfd0d7) },
                    p.blue,
                    *value,
                );
                let radius = (r.bottom - r.top) * 0.5;
                self.fill(r, radius, blend(rail, p.text, over * 0.055));
                let center = r.left + radius + (r.right - r.left - radius * 2.0) * value;
                self.knob(center, y, radius - if el.pressed { 1.0 } else { 2.0 });
            }
            Kind::Slider(value) => {
                let pos = r.left + 10.0 + (r.right - r.left - 20.0) * value;
                self.fill(
                    rect_f(r.left + 8.0, y - 2.0, r.right - 8.0, y + 2.0),
                    2.0,
                    p.edge,
                );
                self.fill(rect_f(r.left + 8.0, y - 2.0, pos, y + 2.0), 2.0, p.blue);
                self.knob(pos, y, 8.0 + over);
            }
            Kind::Segment(label, active) => {
                // 两段共用连续的胶囊底板，内侧留白来自按钮与底板的缩进而不是分离的圆角。
                let first = matches!(
                    el.action,
                    Some(Action::Jpeg(false) | Action::Provider(false))
                );
                if first {
                    let base = rect_f(r.left, r.top, r.right + (r.right - r.left) + 2.0, r.bottom);
                    self.fill(base, 7.0, p.inset);
                }
                if *active {
                    let face = inset(r, 2.0);
                    self.fill(shift(face, 0.0, 1.0), 5.0, fade(Color::BLACK, 0.09));
                    self.fill(face, 5.0, p.button);
                    self.border(inset(face, 0.5), 4.5, 1.0, fade(p.text, 0.08));
                } else if over > 0.0 {
                    self.fill(inset(r, 2.0), 5.0, fade(p.text, 0.06 * over));
                }
                self.text(
                    r,
                    label,
                    Font::new(12.5).center(),
                    if *active { p.text } else { p.muted },
                );
            }
            Kind::Theme(mode, active) => self.theme(r, *mode, *active, over),
            Kind::Key(value, recording) => {
                let base = if *recording { p.blue } else { p.edge };
                let face = if *recording {
                    blend(p.button, p.blue, 0.13)
                } else {
                    p.button
                };
                self.fill(r, 7.0, base);
                let cap = rect_f(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 2.5);
                self.fill(cap, 6.0, blend(face, p.blue, 0.10 * over));
                self.text(
                    cap,
                    value,
                    Font::new(12.0).center().bold(),
                    if *recording { p.link } else { p.text },
                );
            }
            Kind::Field(value) => {
                self.fill(r, 7.0, p.inset);
                self.border(inset(r, 0.5), 6.5, 1.0, blend(p.rule, p.edge, over));
                self.text(
                    rect_f(r.left + 9.0, r.top, r.right - 9.0, r.bottom),
                    value,
                    Font::new(13.0),
                    p.text,
                );
            }
            Kind::Select(value) => {
                self.button_face(r, false, over, el.pressed);
                self.text(
                    rect_f(r.left + 10.0, r.top, r.right - 30.0, r.bottom),
                    value,
                    Font::new(13.0),
                    p.text,
                );
                let cx = r.right - 15.0;
                self.fill(disc(cx, y, 9.0), 5.0, p.blue);
                for sign in [-1.0, 1.0] {
                    let py = y + 1.7 * sign;
                    self.path(
                        &[(cx - 3.0, py), (cx, py + 2.6 * sign), (cx + 3.0, py)],
                        1.5,
                        Color::WHITE,
                    );
                }
            }
            Kind::Swatch(value, selected) => {
                let color = rgba(*value);
                let radius = (r.bottom - r.top).min(r.right - r.left) * 0.5 - 2.0;
                let circle = disc(x, y, radius);
                if color.a < 255 {
                    self.fill(circle, radius, Color::WHITE);
                    self.clip(rect_f(x, r.top, r.right, r.bottom));
                    self.fill(circle, radius, rgb(0xb6b7bf));
                    self.unclip();
                }
                self.fill(circle, radius, color);
                self.border(inset(circle, 0.5), radius - 0.5, 1.0, fade(p.text, 0.14));
                if *selected || over > 0.0 {
                    let ink = if *selected {
                        p.blue
                    } else {
                        fade(p.text, over * 0.35)
                    };
                    self.border(inset(circle, -2.0), radius + 2.0, 1.8, ink);
                }
            }
            Kind::Preview(value, stroke, size, block) => {
                self.preview(r, rgba(*value), *stroke, *size, *block)
            }
            Kind::Scroll => self.fill(r, 4.0, fade(p.muted, 0.4 + over * 0.35)),
        }

        if !el.enabled {
            self.fill(r, 5.0, fade(if body { p.card } else { p.canvas }, 0.55));
        } else if el.focus {
            let radius = match el.kind {
                Kind::Switch(_) | Kind::Swatch(..) => (r.bottom - r.top) * 0.5 + 2.0,
                _ => 9.0,
            };
            self.border(inset(r, -2.0), radius, 2.0, fade(p.blue, 0.65));
        }
    }

    fn knob(&self, x: f32, y: f32, radius: f32) {
        let circle = disc(x, y, radius);
        self.fill(shift(circle, 0.0, 1.2), radius, fade(Color::BLACK, 0.14));
        self.fill(circle, radius, Color::WHITE);
        self.border(circle, radius, 0.8, fade(Color::BLACK, 0.13));
    }

    fn button_face(&self, r: Rect, primary: bool, over: f32, pressed: bool) {
        let p = self.palette;
        let base = if primary { p.blue } else { p.button };
        let tint = if pressed {
            Color::BLACK
        } else if primary {
            Color::WHITE
        } else {
            p.blue
        };
        self.fill(shift(r, 0.0, 1.0), 7.0, fade(Color::BLACK, 0.055));
        self.fill(
            r,
            7.0,
            blend(base, tint, over * if pressed { 0.15 } else { 0.085 }),
        );
        if primary {
            self.highlight(r, 7.0);
        } else {
            self.border(inset(r, 0.5), 6.5, 1.0, p.edge);
        }
    }

    fn button(&mut self, r: Rect, el: &Element, label: &str, primary: bool, over: f32) {
        let p = self.palette;
        if matches!(el.action, Some(Action::ResetKey(_))) {
            self.fill(r, 7.0, fade(p.blue, 0.09 * over));
            let ink = blend(p.muted, p.link, over);
            let x = r.left + 14.0;
            let y = (r.top + r.bottom) * 0.5;
            self.border(disc(x, y, 5.3), 5.3, 1.35, ink);
            self.fill(
                rect_f(x - 6.5, y - 2.0, x - 2.5, y + 3.0),
                0.0,
                blend(p.card, p.blue, 0.09 * over),
            );
            self.path(
                &[(x - 1.5, y - 1.6), (x - 5.3, y - 1.6), (x - 5.3, y - 5.4)],
                1.35,
                ink,
            );
            self.text(
                rect_f(r.left + 25.0, r.top, r.right, r.bottom),
                label,
                Font::new(12.0),
                ink,
            );
            return;
        }
        self.button_face(r, primary, over, el.pressed);
        let ink = match el.action {
            Some(Action::ResetAll | Action::Clear) => rgb(if p.dark { 0xff8b84 } else { 0xc13630 }),
            _ if primary => Color::WHITE,
            _ => p.text,
        };
        self.text(r, label, Font::new(13.0).center(), ink);
    }
}

fn rgba(value: u32) -> Color {
    let [r, g, b, a] = value.to_be_bytes();
    Color::new(r, g, b, a)
}
