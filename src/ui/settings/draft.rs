//! 设置页只编辑内存草稿。无效数字保留原文，避免切换页面时被上次的有效数值静默覆盖。

use super::keys::BINDINGS;
use super::view::{Field, Number, Page};
use crate::config::AppConfig;

pub(super) const THEMES: [&str; 3] = ["system", "light", "dark"];
pub(super) const TARGETS: [(&str, &str); 5] = [
    ("auto", "自动选择"),
    ("zh-CN", "简体中文"),
    ("en", "英语"),
    ("ja", "日语"),
    ("ko", "韩语"),
];

impl Number {
    /// 返回显示名、最小值、最大值和单位；贴图比例在界面上使用百分数。
    pub fn range(self) -> (&'static str, i32, i32, &'static str) {
        match self {
            Self::Quality => ("JPEG 质量", 1, 100, "%"),
            Self::Stroke => ("线宽", 1, 24, "px"),
            Self::Font => ("字号", 10, 96, "px"),
            Self::Mosaic => ("马赛克块", 2, 100, "px"),
            Self::Zoom => ("缩放步长", 2, 50, "%"),
            Self::Opacity => ("透明度步长", 2, 50, "%"),
        }
    }

    fn page(self) -> Page {
        match self {
            Self::Quality => Page::Capture,
            Self::Zoom | Self::Opacity => Page::Pin,
            _ => Page::Annotation,
        }
    }

    pub fn value(self, cfg: &AppConfig) -> f32 {
        match self {
            Self::Quality => cfg.jpeg_quality as f32,
            Self::Stroke => cfg.default_stroke_width,
            Self::Font => cfg.default_font_size,
            Self::Mosaic => cfg.mosaic_block_size as f32,
            Self::Zoom => cfg.pin_zoom_step * 100.0,
            Self::Opacity => cfg.pin_opacity_step * 100.0,
        }
    }

    fn set(self, cfg: &mut AppConfig, value: f32) {
        match self {
            Self::Quality => cfg.jpeg_quality = value as u8,
            Self::Stroke => cfg.default_stroke_width = value,
            Self::Font => cfg.default_font_size = value,
            Self::Mosaic => cfg.mosaic_block_size = value as u32,
            Self::Zoom => cfg.pin_zoom_step = value / 100.0,
            Self::Opacity => cfg.pin_opacity_step = value / 100.0,
        }
    }
}

pub(super) struct Draft {
    pub base: AppConfig,
    pub cfg: AppConfig,
    pub startup: Result<Option<String>, String>,
    pub enable: bool,
    pub repair: bool,
    pub reveal: bool,
    invalid: Vec<(Number, String)>,
}

impl Draft {
    pub fn new(cfg: AppConfig, startup: Result<Option<String>, String>) -> Self {
        Self {
            base: cfg.clone(),
            cfg,
            enable: matches!(startup, Ok(Some(_))),
            startup,
            repair: false,
            reveal: false,
            invalid: Vec::new(),
        }
    }

    pub fn startup_change(&self) -> Option<(Option<String>, bool)> {
        let original = self.startup.as_ref().ok()?;
        (self.repair || self.enable != original.is_some()).then(|| (original.clone(), self.enable))
    }

    pub fn dirty(&self) -> bool {
        !self.invalid.is_empty() || self.base != self.cfg || self.startup_change().is_some()
    }

    pub fn changed(&self, page: Page) -> bool {
        if self.invalid.iter().any(|(number, _)| number.page() == page) {
            return true;
        }
        let a = &self.base;
        let b = &self.cfg;
        match page {
            Page::General => {
                a.theme != b.theme
                    || a.auto_check_updates != b.auto_check_updates
                    || self.startup_change().is_some()
            }
            Page::Hotkeys => BINDINGS.iter().any(|row| (row.get)(a) != (row.get)(b)),
            Page::Capture => {
                a.default_save_format != b.default_save_format || a.jpeg_quality != b.jpeg_quality
            }
            Page::Annotation => {
                a.default_color != b.default_color
                    || a.default_stroke_width != b.default_stroke_width
                    || a.default_font_size != b.default_font_size
                    || a.mosaic_block_size != b.mosaic_block_size
            }
            Page::Pin => {
                a.pin_zoom_step != b.pin_zoom_step || a.pin_opacity_step != b.pin_opacity_step
            }
            Page::Ocr => a.ocr_language != b.ocr_language,
            Page::Translation => {
                a.translate_target_lang != b.translate_target_lang
                    || a.translate_provider != b.translate_provider
                    || a.translate_api_url != b.translate_api_url
                    || a.translate_api_key != b.translate_api_key
                    || a.translate_model != b.translate_model
            }
            Page::About => false,
        }
    }

    /// 默认值只覆盖 UI 可编辑项；保留 Key、自启、手写更新源和旧版兼容字段。
    pub fn reset(&mut self, page: Page) {
        self.invalid.retain(|(n, _)| n.page() != page);
        let defaults = AppConfig::default();
        let cfg = &mut self.cfg;
        match page {
            Page::General => {
                cfg.theme = defaults.theme;
                cfg.auto_check_updates = false;
            }
            Page::Hotkeys => {
                for row in BINDINGS {
                    (row.set)(cfg, (row.get)(&defaults).into());
                }
            }
            Page::Capture => {
                cfg.default_save_format = defaults.default_save_format;
                cfg.jpeg_quality = defaults.jpeg_quality;
            }
            Page::Annotation => {
                cfg.default_color = defaults.default_color;
                cfg.default_stroke_width = defaults.default_stroke_width;
                cfg.default_font_size = defaults.default_font_size;
                cfg.mosaic_block_size = defaults.mosaic_block_size;
            }
            Page::Pin => {
                cfg.pin_zoom_step = defaults.pin_zoom_step;
                cfg.pin_opacity_step = defaults.pin_opacity_step;
            }
            Page::Ocr => cfg.ocr_language = defaults.ocr_language,
            Page::Translation => {
                cfg.translate_provider = defaults.translate_provider;
                cfg.translate_target_lang = defaults.translate_target_lang;
                cfg.translate_model = defaults.translate_model;
                cfg.translate_api_url.clear();
                self.reveal = false;
            }
            Page::About => {}
        }
    }

    /// 仅供本地 EDIT 初始化，调用方必须对 API Key 使用密码框。
    pub fn text(&self, field: Field) -> String {
        match field {
            Field::Number(n) => self
                .invalid
                .iter()
                .find(|(k, _)| *k == n)
                .map(|(_, t)| t.clone())
                .unwrap_or_else(|| ((n.value(&self.cfg) * 100.0).round() / 100.0).to_string()),
            Field::Color => self.cfg.default_color.clone(),
            Field::Url => self.cfg.translate_api_url.clone(),
            Field::Model => self.cfg.translate_model.clone(),
            Field::ApiKey => self.cfg.translate_api_key.clone(),
        }
    }

    pub fn edit(&mut self, field: Field, text: String) {
        match field {
            Field::Number(n) => {
                self.invalid.retain(|(k, _)| *k != n);
                let (_, min, max, _) = n.range();
                if let Some(v) = text.trim().parse::<f32>().ok().filter(|v| {
                    (min as f32..=max as f32).contains(v)
                        && (!matches!(n, Number::Quality | Number::Mosaic) || v.fract() == 0.0)
                }) {
                    n.set(&mut self.cfg, v);
                } else {
                    self.invalid.push((n, text));
                }
            }
            Field::Color => self.cfg.default_color = text.trim().into(),
            Field::Url => self.cfg.translate_api_url = text.trim().into(),
            Field::Model => self.cfg.translate_model = text.trim().into(),
            Field::ApiKey => self.cfg.translate_api_key = text,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some((n, _)) = self.invalid.first() {
            let (name, lo, hi, unit) = n.range();
            return Err(format!(
                "{}：请为{name}输入 {lo}～{hi} {unit} 的有效值。",
                n.page().title()
            ));
        }
        self.cfg.validate()?;
        super::keys::validate(&self.base, &self.cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_edits_and_reset_preserve_private_and_external_values() {
        let cfg = AppConfig {
            translate_api_key: "synthetic".into(),
            update_repo: "org/app".into(),
            scroll_max_frames: Some(101),
            ..Default::default()
        };
        let mut draft = Draft::new(cfg.clone(), Ok(Some("old.exe".into())));
        draft.edit(Field::Number(Number::Opacity), "26".into());
        draft.edit(Field::Number(Number::Quality), "301".into());
        assert_eq!(draft.cfg.pin_opacity_step, 0.26);
        assert_eq!(draft.text(Field::Number(Number::Quality)), "301");
        assert!(draft.changed(Page::Pin) && draft.changed(Page::Capture));
        assert!(draft.validate().is_err());
        draft.reset(Page::Capture);
        draft.validate().unwrap();
        assert_eq!(draft.cfg.pin_opacity_step, 0.26);
        draft.cfg.translate_provider = "custom".into();
        draft.cfg.theme = "dark".into();
        for page in Page::ALL {
            draft.reset(page);
        }
        assert_eq!(draft.cfg, cfg);
        assert!(draft.enable);
        assert!(!draft.dirty());
        draft.repair = true;
        assert!(draft.changed(Page::General));
        assert_eq!(draft.startup_change(), Some((Some("old.exe".into()), true)));
    }

    #[test]
    fn arbitrary_pasted_text_cannot_break_color_preview() {
        use crate::types::ColorRgba;
        assert!(ColorRgba::from_hex("中文").is_none());
        assert!(ColorRgba::from_hex("#ABCDEF88").is_some());
    }
}
