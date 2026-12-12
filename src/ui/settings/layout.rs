//! 以同一份布局进行绘制、命中和键盘导航。只有 body 参与滚动，标题、侧栏与底栏始终固定。

use super::draft::{Draft, TARGETS, THEMES};
use super::keys::{BINDINGS, GLOBAL};
use super::view::*;
use super::State;
use crate::types::{ColorRgba, RectI};

pub(super) const NAV_TOP: i32 = 66;
pub(super) const NAV_STEP: i32 = 43;

impl View {
    pub fn hit(&self, x: i32, y: i32) -> Option<Action> {
        let hit = |e: &Element| e.enabled && e.action.is_some() && e.rect.contains(x, y);
        self.chrome
            .iter()
            .rev()
            .find(|e| hit(e))
            .or_else(|| {
                if self.body_clip.contains(x, y) {
                    self.body.iter().rev().find(|e| hit(e))
                } else {
                    None
                }
            })
            .and_then(|e| e.action)
    }

    pub fn bounds(&self, action: Action) -> Option<RectI> {
        self.body
            .iter()
            .chain(&self.chrome)
            .find(|e| e.action == Some(action))
            .map(|e| e.rect)
    }

    pub fn tab_order(&self) -> Vec<Action> {
        let items =
            |e: &Element| e.enabled && !matches!(e.action, Some(Action::Mascot | Action::Scroll));
        self.chrome
            .iter()
            .filter(|e| matches!(e.action, Some(Action::Navigate(_))))
            .chain(&self.body)
            .chain(
                self.chrome
                    .iter()
                    .filter(|e| !matches!(e.action, Some(Action::Navigate(_)))),
            )
            .filter(|e| items(e))
            .filter_map(|e| e.action)
            .collect()
    }
}

#[derive(Default)]
struct Group(Vec<Element>);

impl Group {
    fn add(
        &mut self,
        xywh: [i32; 4],
        kind: Kind,
        action: impl Into<Option<Action>>,
    ) -> &mut Element {
        let [x, y, w, h] = xywh;
        self.0.push(Element {
            rect: RectI::from_xywh(x, y, w, h),
            kind,
            hover: 0.0,
            pressed: false,
            focus: false,
            enabled: true,
            action: action.into(),
        });
        self.0.last_mut().unwrap()
    }

    fn label(&mut self, area: [i32; 4], text: impl Into<String>, style: Style) {
        self.add(area, Kind::Text(text.into(), style), None);
    }

    fn button(&mut self, x: i32, y: i32, width: i32, text: &str, action: Action) -> &mut Element {
        self.add(
            [x, y, width, 30],
            Kind::Button(text.into(), action == Action::Save),
            action,
        )
    }
}

impl State {
    /// 生成当前帧。内容坐标先按页计算，再统一应用裁切和滚动偏移。
    pub(super) fn layout(&self) -> View {
        use Action::*;
        use Style::*;
        let (w, h) = self.size();
        let mut bar = Group::default();
        let mut body = Group::default();
        let width = (w - 242).min(712);
        let left = (w + 190 - width) / 2;
        let right = left + width;
        let clip = RectI::new(190, 66, w, h - 66);
        let dirty = self.draft.dirty();
        let motion = self.motion.sample(self.page);
        bar.label([21, 18, 154, 33], "设置中心", Heading);
        for (i, page) in Page::ALL.into_iter().enumerate() {
            bar.add(
                [12, NAV_TOP + i as i32 * NAV_STEP, 166, 38],
                Kind::Nav(page, self.draft.changed(page)),
                Navigate(page),
            );
        }
        if h >= NAV_TOP + NAV_STEP * Page::ALL.len() as i32 + 79 {
            bar.add([18, h - 71, 52, 52], Kind::Mascot, Mascot);
            bar.label([76, h - 64, 105, 22], "Glimpt", Heading);
            bar.label(
                [76, h - 41, 105, 18],
                concat!("v", env!("CARGO_PKG_VERSION")),
                Hint,
            );
        }
        bar.label([left, 14, width, 41], self.page.title(), Title);
        if self.page != Page::About {
            bar.button(left, h - 48, 116, "恢复本页默认", Defaults);
        }
        bar.button(right - 167, h - 48, 78, "取消", Cancel);
        bar.button(right - 78, h - 48, 78, "保存", Save).enabled = dirty;
        let (note, style) = if self.recording.is_some() {
            ("按键录制中 · Esc 取消", Accent)
        } else if dirty {
            ("有未保存的修改", Hint)
        } else {
            (self.success, Success)
        };
        bar.label([left + 128, h - 48, width - 302, 30], note, style);
        let mut section = Section {
            group: &mut body,
            left,
            width,
            draft: &self.draft,
        };
        let bottom = match self.page {
            Page::General => section.general(self),
            Page::Hotkeys => section.hotkeys(self.recording),
            Page::Capture => section.capture(),
            Page::Annotation => section.annotation(),
            Page::Pin => section.pin(),
            Page::Ocr => section.ocr(self),
            Page::Translation => section.translation(),
            Page::About => section.about(clip.height()),
        };
        let scroll_max = (bottom + 20 - clip.height()).max(0);
        let scroll = self.scroll.clamp(0, scroll_max);
        for e in &mut body.0 {
            e.rect.top += clip.top - scroll;
            e.rect.bottom += clip.top - scroll;
        }
        if scroll_max > 0 {
            let track = clip.height() - 12;
            let thumb = (track * clip.height() / (scroll_max + clip.height())).max(38);
            bar.add(
                [
                    w - 10,
                    clip.top + 6 + scroll * (track - thumb) / scroll_max,
                    5,
                    thumb,
                ],
                Kind::Scroll,
                Action::Scroll,
            );
        }
        for el in bar.0.iter_mut().chain(&mut body.0) {
            if let Some(action) = el.action {
                el.hover = motion.hover(action, self.hover);
                el.pressed = self.pressed == Some(action);
                el.focus = self.focus == Some(action);
                if let Kind::Switch(t) = &mut el.kind {
                    *t = motion.toggle(action, *t);
                }
            }
        }
        View {
            width: w,
            height: h,
            dark: self.dark(),
            page: self.page,
            frame: motion.frame,
            open: motion.open,
            slide: motion.slide,
            nav_y: motion.nav_y,
            body_clip: clip,
            chrome: bar.0,
            body: body.0,
            scroll_max,
        }
    }
}

struct Section<'a> {
    group: &'a mut Group,
    left: i32,
    width: i32,
    draft: &'a Draft,
}

impl Section<'_> {
    fn card(&mut self, y: i32, h: i32) {
        self.group
            .add([self.left, y, self.width, h], Kind::Card, None);
    }

    fn rule(&mut self, y: i32) {
        self.group
            .add([self.left + 16, y, self.width - 32, 1], Kind::Divider, None);
    }

    fn text(&mut self, y: i32, text: impl Into<String>, style: Style) {
        self.group
            .label([self.left + 17, y, self.width - 34, 24], text, style);
    }

    fn right(&self) -> i32 {
        self.left + self.width - 17
    }

    fn general(&mut self, state: &State) -> i32 {
        let d = self.draft;
        let (l, r) = (self.left + 17, self.right());
        self.card(0, 141);
        self.text(9, "外观", Style::Heading);
        let span = (r - l + 12) / 3;
        for (i, theme) in THEMES.iter().enumerate() {
            self.group.add(
                [l + i as i32 * span, 37, span - 12, 92],
                Kind::Theme(i as u8, d.cfg.theme == *theme),
                Action::Theme(i as u8),
            );
        }
        self.card(155, 126);
        self.text(164, "登录时启动 Glimpt", Style::Body);
        let stale = state.stale && d.enable && !d.repair;
        let hint = match &d.startup {
            Err(msg) => msg.as_str(),
            _ if stale => "启动项指向旧位置，可修复为当前程序。",
            _ if d.repair => "保存后使用当前程序路径。",
            _ => "仅对当前 Windows 用户生效。",
        };
        self.group.label(
            [l, 187, self.width - 176, 21],
            hint,
            if stale || d.startup.is_err() {
                Style::Warning
            } else {
                Style::Hint
            },
        );
        if stale {
            self.group.button(r - 118, 171, 62, "修复", Action::Repair);
        }
        self.group
            .add(
                [r - 40, 174, 40, 24],
                Kind::Switch(d.enable as u8 as f32),
                Action::Startup,
            )
            .enabled = d.startup.is_ok();
        self.rule(218);
        self.text(227, "启动时检查更新", Style::Body);
        let has_source = crate::has_update_source(&d.cfg);
        self.text(
            248,
            if has_source {
                "下次启动生效。"
            } else {
                "请先在 config.toml 的 [update] 中指定更新源。"
            },
            Style::Hint,
        );
        self.group
            .add(
                [r - 40, 237, 40, 24],
                Kind::Switch(d.cfg.auto_check_updates as u8 as f32),
                Action::Update,
            )
            .enabled = has_source;
        self.card(295, 84);
        self.text(305, "配置文件", Style::Heading);
        self.group.button(r - 156, 304, 60, "打开", Action::Open);
        self.group
            .button(r - 88, 304, 88, "重新加载", Action::Reload);
        self.group
            .label([l, 339, r - l, 26], &state.path, Style::Hint);
        self.group
            .button(self.left, 397, 128, "恢复全部默认…", Action::ResetAll);
        self.group.label(
            [self.left + 140, 397, self.width - 140, 30],
            "保留 API Key、启动项和手动配置的更新源。",
            Style::Hint,
        );
        427
    }

    fn hotkeys(&mut self, recording: Option<usize>) -> i32 {
        self.group.label(
            [self.left, 0, self.width, 22],
            "点击键帽录制，Esc 取消，Backspace 或 Delete 恢复该项默认值。",
            Style::Hint,
        );
        let mut top = 32;
        let r = self.right();
        for (title, range) in [
            ("全局快捷键", 0..GLOBAL),
            ("选区与功能快捷键", GLOBAL..BINDINGS.len()),
        ] {
            self.card(top, 44 + range.len() as i32 * 45);
            self.text(top + 9, title, Style::Heading);
            top += 37;
            for i in range {
                let row = &BINDINGS[i];
                self.rule(top);
                self.text(top + 10, row.label, Style::Body);
                let active = recording == Some(i);
                let key = if active {
                    "请按组合键…"
                } else {
                    (row.get)(&self.draft.cfg)
                };
                self.group.add(
                    [r - 255, top + 8, 189, 30],
                    Kind::Key(key.into(), active),
                    Action::Record(i),
                );
                self.group
                    .button(r - 58, top + 8, 58, "重置", Action::ResetKey(i));
                top += 45;
            }
            top += 21;
        }
        top - 14
    }

    fn slider(&mut self, y: i32, n: Number, enabled: bool) {
        let (label, low, high, unit) = n.range();
        let r = self.right();
        let x = self.left + 137;
        let fraction = (n.value(&self.draft.cfg) - low as f32) / (high - low) as f32;
        self.group.label(
            [self.left + 17, y, 114, 30],
            label,
            if enabled { Style::Body } else { Style::Hint },
        );
        self.group
            .add(
                [x, y + 4, r - x - 102, 22],
                Kind::Slider(fraction),
                Action::Slide(n),
            )
            .enabled = enabled;
        let field = Field::Number(n);
        self.group
            .add(
                [r - 84, y, 58, 30],
                Kind::Field(self.draft.text(field)),
                Action::Edit(field),
            )
            .enabled = enabled;
        self.group.label([r - 21, y, 24, 30], unit, Style::Hint);
    }

    fn pair(&mut self, y: i32, options: [(&str, Action); 2], second: bool) {
        let r = self.right();
        for (i, (label, action)) in options.into_iter().enumerate() {
            self.group.add(
                [r - 214 + 108 * i as i32, y, 106, 30],
                Kind::Segment(label.into(), second == (i == 1)),
                action,
            );
        }
    }

    fn capture(&mut self) -> i32 {
        self.card(0, 126);
        self.text(19, "默认保存格式", Style::Body);
        let jpeg = self.draft.cfg.default_save_format == "jpeg";
        self.pair(
            16,
            [("PNG", Action::Jpeg(false)), ("JPEG", Action::Jpeg(true))],
            jpeg,
        );
        self.rule(62);
        self.slider(78, Number::Quality, jpeg);
        self.text(
            137,
            "PNG 无损保存；切换到 JPEG 后可调整质量，数值越高文件越大。",
            Style::Hint,
        );
        165
    }

    fn annotation(&mut self) -> i32 {
        let cfg = &self.draft.cfg;
        let (l, r) = (self.left + 17, self.right());
        self.card(0, 97);
        self.text(10, "标注颜色", Style::Heading);
        let rgba = ColorRgba::from_hex(&cfg.default_color);
        let color = rgba.unwrap_or(ColorRgba::RED);
        let pack = |c: ColorRgba| u32::from_be_bytes([c.r, c.g, c.b, c.a]);
        for (i, c) in ColorRgba::PALETTE.into_iter().enumerate() {
            self.group.add(
                [l + i as i32 * 30, 50, 22, 22],
                Kind::Swatch(pack(c), rgba == Some(c)),
                Action::Color(pack(c)),
            );
        }
        self.group.add(
            [r - 190, 46, 110, 30],
            Kind::Field(cfg.default_color.clone()),
            Action::Edit(Field::Color),
        );
        self.group
            .button(r - 72, 46, 72, "取色…", Action::ChooseColor);
        self.card(111, 165);
        for (i, n) in [Number::Stroke, Number::Font, Number::Mosaic]
            .into_iter()
            .enumerate()
        {
            let y = 111 + 55 * i as i32;
            if i > 0 {
                self.rule(y);
            }
            self.slider(y + 12, n, true);
        }
        self.card(290, 151);
        self.text(299, "效果预览", Style::Heading);
        self.group.label(
            [l + 90, 299, r - l - 90, 24],
            if rgba.is_some() {
                "颜色支持 #RRGGBB 或 #RRGGBBAA"
            } else {
                "请输入有效的 RGB 或 RGBA 色值"
            },
            if rgba.is_some() {
                Style::Hint
            } else {
                Style::Warning
            },
        );
        self.group.add(
            [l, 332, r - l, 94],
            Kind::Preview(
                pack(color),
                cfg.default_stroke_width,
                cfg.default_font_size,
                cfg.mosaic_block_size as i32,
            ),
            None,
        );
        441
    }

    fn pin(&mut self) -> i32 {
        self.card(0, 126);
        self.slider(16, Number::Zoom, true);
        self.rule(62);
        self.slider(78, Number::Opacity, true);
        self.text(
            137,
            "每次滚轮调节 2%～50%。保存后，已经打开的贴图也会使用新的步长。",
            Style::Hint,
        );
        self.text(161, "当前缩放、位置和透明度保持不变。", Style::Hint);
        190
    }

    fn ocr(&mut self, state: &State) -> i32 {
        let r = self.right();
        self.card(0, 175);
        self.text(19, "识别语言", Style::Body);
        let tag = &self.draft.cfg.ocr_language;
        let selected = state
            .languages
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(tag));
        let label = selected.map(|(_, title)| title.as_str()).unwrap_or(tag);
        self.group.add(
            [r - 236, 16, 236, 30],
            Kind::Select(label.into()),
            Action::Language,
        );
        self.rule(62);
        let (info, style) = if state.languages.len() == 1 {
            (
                "未检测到可用的 OCR 语言，请在系统设置中安装语言包。",
                Style::Warning,
            )
        } else if selected.is_none() {
            (
                "所选语言未安装。识别时将尝试使用系统可用语言。",
                Style::Warning,
            )
        } else {
            (
                "自动选择会优先使用 Windows 用户语言。文字识别在本机完成。",
                Style::Hint,
            )
        };
        self.text(79, info, style);
        self.group.button(
            self.left + 17,
            122,
            166,
            "打开系统语言设置…",
            Action::Languages,
        );
        175
    }

    fn translation(&mut self) -> i32 {
        let d = self.draft;
        let cfg = &d.cfg;
        let r = self.right();
        let custom = cfg.translate_provider == "custom";
        if cfg.translate_provider == "unavailable" {
            self.card(0, 90);
            self.text(15, "翻译服务暂不可用", Style::Warning);
            self.text(
                45,
                "请先修复 config.toml，再到「通用」重新加载。",
                Style::Body,
            );
            return 90;
        }
        self.card(0, 126);
        self.text(19, "目标语言", Style::Body);
        let target = TARGETS
            .iter()
            .find(|(tag, _)| *tag == cfg.translate_target_lang)
            .unwrap_or(&TARGETS[0]);
        self.group.add(
            [r - 214, 16, 214, 30],
            Kind::Select(target.1.into()),
            Action::Target,
        );
        self.rule(62);
        self.text(81, "翻译服务", Style::Body);
        self.pair(
            78,
            [
                ("内置联网", Action::Provider(false)),
                ("自定义", Action::Provider(true)),
            ],
            custom,
        );
        if !custom {
            self.text(
                140,
                "只有主动翻译时，才会将文字发送给内置联网服务。",
                Style::Hint,
            );
            if cfg.translate_api_key.is_empty() {
                return 168;
            }
            self.card(182, 62);
            self.text(201, "本地已保存自定义 API Key（当前未使用）", Style::Body);
            self.group.button(r - 72, 198, 72, "清除", Action::Clear);
            return 244;
        }
        self.card(140, 197);
        self.text(149, "OpenAI 兼容服务", Style::Heading);
        let x = self.left + 112;
        for (field, label, y) in [
            (Field::Url, "请求地址", 184),
            (Field::Model, "模型名称", 233),
            (Field::ApiKey, "API Key", 282),
        ] {
            self.text(y + 3, label, Style::Body);
            let secret = field == Field::ApiKey;
            let value = if secret && !d.reveal && !cfg.translate_api_key.is_empty() {
                "••••••••".into()
            } else {
                d.text(field)
            };
            self.group.add(
                [x, y, r - x - if secret { 126 } else { 0 }, 30],
                Kind::Field(value),
                Action::Edit(field),
            );
        }
        self.group.button(
            r - 118,
            282,
            55,
            if d.reveal { "隐藏" } else { "查看" },
            Action::Reveal,
        );
        self.group
            .button(r - 55, 282, 55, "清除", Action::Clear)
            .enabled = !cfg.translate_api_key.is_empty();
        self.text(
            347,
            "API Key 可留空；填写后将明文保存在 config.toml，请勿分享该文件。",
            Style::Warning,
        );
        self.text(
            372,
            "请填写完整请求地址。仅主动翻译时联网，失败后不会改用公共服务。",
            Style::Hint,
        );
        401
    }

    fn about(&mut self, height: i32) -> i32 {
        let mid = self.left + self.width / 2;
        let y = ((height - 418) / 2).max(0);
        self.group
            .add([mid - 77, y, 154, 154], Kind::Mascot, Action::Mascot);
        self.group
            .label([self.left, y + 156, self.width, 45], "Glimpt", Style::Brand);
        self.text(
            y + 204,
            concat!("版本 ", env!("CARGO_PKG_VERSION"), "  ·  Windows x64"),
            Style::Hint,
        );
        self.text(y + 238, "轻量截图、长截图、桌面贴图与文字识别", Style::Body);
        self.group
            .button(mid - 120, y + 284, 115, "项目主页", Action::Project);
        self.group
            .button(mid + 5, y + 284, 115, "反馈问题", Action::Feedback);
        self.card(y + 342, 59);
        self.group.add(
            [self.left + 10, y + 350, self.width - 20, 42],
            Kind::Text(
                "源自 HG Prism，感谢原作者 sunshineBoy-code  ↗".into(),
                Style::Accent,
            ),
            Action::Upstream,
        );
        y + 401
    }
}
