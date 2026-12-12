//! 设置中心的绘制与命中协议。坐标均为 DIP，右侧内容已扣除滚动偏移。

use crate::types::RectI;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    General,
    Hotkeys,
    Capture,
    Annotation,
    Pin,
    Ocr,
    Translation,
    About,
}

impl Page {
    pub const ALL: [Page; 8] = [
        Self::General,
        Self::Hotkeys,
        Self::Capture,
        Self::Annotation,
        Self::Pin,
        Self::Ocr,
        Self::Translation,
        Self::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "通用",
            Self::Hotkeys => "快捷键",
            Self::Capture => "截图与保存",
            Self::Annotation => "标注工具",
            Self::Pin => "桌面贴图",
            Self::Ocr => "文字识别",
            Self::Translation => "翻译服务",
            Self::About => "关于 Glimpt",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Number {
    Quality,
    Stroke,
    Font,
    Mosaic,
    Zoom,
    Opacity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Number(Number),
    Color,
    Url,
    Model,
    ApiKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Navigate(Page),
    Mascot,
    Defaults,
    ResetAll,
    Save,
    Cancel,
    Open,
    Reload,
    Theme(u8),
    Startup,
    Repair,
    Update,
    Record(usize),
    ResetKey(usize),
    Jpeg(bool),
    Slide(Number),
    Edit(Field),
    Color(u32),
    ChooseColor,
    Language,
    Languages,
    Target,
    Provider(bool),
    Reveal,
    Clear,
    Project,
    Feedback,
    Upstream,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Style {
    Title,
    Heading,
    Body,
    Hint,
    Accent,
    Warning,
    Success,
    Brand,
}

pub(super) enum Kind {
    Card,
    Divider,
    Nav(Page, bool),
    Mascot,
    Text(String, Style),
    Button(String, bool),
    Switch(f32),
    Slider(f32),
    Segment(String, bool),
    Theme(u8, bool),
    Key(String, bool),
    Field(String),
    Select(String),
    Swatch(u32, bool),
    Preview(u32, f32, f32, i32),
    Scroll,
}

pub(super) struct Element {
    pub rect: RectI,
    pub kind: Kind,
    pub hover: f32,
    pub pressed: bool,
    pub focus: bool,
    pub enabled: bool,
    pub action: Option<Action>,
}

#[derive(Default)]
pub(super) struct View {
    pub width: i32,
    pub height: i32,
    pub dark: bool,
    pub page: Page,
    pub frame: usize,
    pub open: f32,
    pub slide: f32,
    pub nav_y: f32,
    pub body_clip: RectI,
    pub chrome: Vec<Element>,
    pub body: Vec<Element>,
    pub scroll_max: i32,
}
