//! 单实例、非模态的设置中心。窗口只保存草稿，控制器负责注册热键、写盘及发布新配置。
//! 任何能进入嵌套消息循环的操作都必须先释放 WINDOW 借用。

mod draft;
mod input;
pub(crate) mod keys;
mod layout;
mod motion;
mod native;
mod paint;
mod view;
mod window;

use crate::config::{config_path, AppConfig, ConfigFile};
use crate::platform::tray;
use crate::show_message_box;
use draft::{Draft, TARGETS, THEMES};
use keys::BINDINGS;
use motion::Motion;
use native::Editor;
use paint::Painter;
use std::cell::RefCell;
use view::*;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::UI::WindowsAndMessaging::*;

pub(crate) use input::handle_key;
pub(crate) use window::{hide_for_capture, restore_after_capture, show};

thread_local! {
    static WINDOW: RefCell<Option<State>> = const { RefCell::new(None) };
}

struct State {
    hwnd: HWND,
    owner: HWND,
    draft: Draft,
    path: String,
    stale: bool,
    languages: Vec<(String, String)>,
    page: Page,
    scroll: i32,
    focus: Option<Action>,
    pressed: Option<Action>,
    hover: Option<Action>,
    drag_origin: (i32, i32),
    recording: Option<usize>,
    editor: Option<Editor>,
    painter: Option<Painter>,
    paint_error: bool,
    system_dark: bool,
    motion: Motion,
    timer: bool,
    success: &'static str,
    px: (i32, i32),
    dpi: u32,
}

impl State {
    fn new(hwnd: HWND, owner: HWND, cfg: AppConfig, about: bool) -> Self {
        let mut s = Self {
            hwnd,
            owner,
            draft: Draft::new(cfg, tray::startup_command()),
            path: config_path().display().to_string(),
            stale: false,
            languages: native::languages(),
            page: if about { Page::About } else { Page::General },
            scroll: 0,
            focus: None,
            pressed: None,
            hover: None,
            drag_origin: (0, 0),
            recording: None,
            editor: None,
            painter: None,
            paint_error: false,
            system_dark: native::dark(),
            motion: Motion::new(native::animate()),
            timer: false,
            success: "",
            px: (820, 600),
            dpi: 96,
        };
        s.check_path();
        s
    }

    fn check_path(&mut self) {
        self.stale = matches!((&self.draft.startup,tray::current_command()), (Ok(Some(old)),Ok(current)) if !old.eq_ignore_ascii_case(&current));
    }

    fn dip(&self, px: i32) -> i32 {
        (px as f32 * 96.0 / self.dpi as f32).round() as i32
    }
    fn pixel(&self, dip: i32) -> i32 {
        (dip * self.dpi as i32 + 48) / 96
    }
    fn size(&self) -> (i32, i32) {
        (self.dip(self.px.0), self.dip(self.px.1))
    }
    fn dark(&self) -> bool {
        match self.draft.cfg.theme.as_str() {
            "dark" => true,
            "light" => false,
            _ => self.system_dark,
        }
    }

    fn navigate(&mut self, page: Page) {
        if page != self.page {
            self.motion.navigate(self.page);
            self.page = page;
            self.scroll = 0;
            self.draft.reveal = false;
            self.focus = None;
            self.hover = None;
        }
    }

    fn stop_recording(&mut self) {
        if self.recording.take().is_some() {
            crate::pause_hotkeys(self.owner, false);
        }
    }

    fn refresh(&mut self) {
        let running = self.motion.sample(self.page).running;
        unsafe {
            if running
                && !self.timer
                && IsWindowVisible(self.hwnd).as_bool()
                && !IsIconic(self.hwnd).as_bool()
            {
                self.timer = SetTimer(self.hwnd, 1, 16, None) != 0;
            } else if !running && self.timer {
                self.stop_timer();
            }
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn stop_timer(&mut self) {
        if self.timer {
            unsafe {
                let _ = KillTimer(self.hwnd, 1);
            }
            self.timer = false;
        }
    }

    fn reset_key(&mut self, i: usize) {
        let row = &BINDINGS[i];
        (row.set)(&mut self.draft.cfg, (row.get)(&AppConfig::default()).into());
    }
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    WINDOW.with(|window| window.try_borrow_mut().ok()?.as_mut().map(f))
}

fn finish_edit() {
    let editor = with(|s| s.editor.take()).flatten();
    drop(editor);
}

fn confirm(hwnd: HWND, question: &str) -> bool {
    show_message_box(
        hwnd,
        "Glimpt · 设置中心",
        question,
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    ) == IDYES
}

fn warn(hwnd: HWND, message: &str) {
    show_message_box(hwnd, "Glimpt · 设置中心", message, MB_OK | MB_ICONWARNING);
}

fn commit(reload: bool) -> bool {
    let Some((hwnd, owner, old, mut next, mut startup, dirty)) = with(|s| {
        (
            s.hwnd,
            s.owner,
            s.draft.base.clone(),
            s.draft.cfg.clone(),
            s.draft.startup_change(),
            s.draft.dirty(),
        )
    }) else {
        return false;
    };
    if !reload && !dirty {
        return true;
    }
    if reload && dirty && !confirm(hwnd, "重新加载将放弃所有页面的未保存修改，是否继续？")
    {
        return false;
    }
    let file = if reload {
        match ConfigFile::open(&config_path()) {
            Ok(file) => {
                next = file.cfg.clone();
                startup = None;
                Some(file)
            }
            Err(err) => {
                warn(hwnd, &err);
                return false;
            }
        }
    } else {
        if let Some(Err(error)) = with(|s| s.draft.validate()) {
            warn(hwnd, &error);
            return false;
        }
        None
    };
    let shortcuts = keys::system_shortcuts(&old, &next).join("、");
    if !shortcuts.is_empty()
        && !confirm(
            hwnd,
            &format!("将 {shortcuts} 设为全局快捷键后，其他应用可能无法使用这些组合。确认继续？"),
        )
    {
        return false;
    }
    match crate::apply_settings(owner, &next, file, startup) {
        Ok(()) => {
            with(|s| {
                s.draft = Draft::new(next, tray::startup_command());
                s.check_path();
                s.success = if reload {
                    "已重新加载"
                } else {
                    "设置已保存"
                };
                s.scroll = s.scroll.min(s.layout().scroll_max);
                s.refresh();
            });
            true
        }
        Err(err) => {
            warn(hwnd, &err);
            false
        }
    }
}

/// 托盘退出和关闭设置共用同一套确认。用户取消、保存失败或弹窗正在处理时阻止退出。
pub(crate) fn request_close() -> bool {
    let Some((hwnd, dirty)) = with(|s| {
        s.stop_recording();
        (s.hwnd, s.draft.dirty())
    }) else {
        return true;
    };
    if !unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(hwnd).as_bool() } {
        return false;
    }
    finish_edit();
    if dirty {
        match show_message_box(
            hwnd,
            "Glimpt · 设置中心",
            "要保存所有页面的修改吗？\n\n是：保存后关闭\n否：不保存并关闭\n取消：继续编辑",
            MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON3,
        ) {
            IDYES if commit(false) => {}
            IDNO => {}
            _ => {
                with(State::refresh);
                return false;
            }
        }
    }
    unsafe { DestroyWindow(hwnd).is_ok() }
}

fn choose_language(action: Action) {
    let Some((hwnd, page, point, choices, selected)) = with(|s| {
        let rect = s.layout().bounds(action)?;
        let point = POINT {
            x: s.pixel(rect.left),
            y: s.pixel(rect.bottom + 2),
        };
        let (choices, selected) = if action == Action::Language {
            s.languages = native::languages();
            (
                s.languages.clone(),
                s.languages
                    .iter()
                    .position(|(k, _)| k.eq_ignore_ascii_case(&s.draft.cfg.ocr_language)),
            )
        } else {
            (
                TARGETS
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                TARGETS
                    .iter()
                    .position(|(k, _)| *k == s.draft.cfg.translate_target_lang),
            )
        };
        Some((s.hwnd, s.page, point, choices, selected))
    })
    .flatten() else {
        return;
    };
    // 原生菜单的嵌套消息可能刷新语言列表；用打开时的快照解析所选项。
    let labels: Vec<_> = choices.iter().map(|(_, label)| label.clone()).collect();
    if let Some((tag, _)) =
        native::select(hwnd, point, &labels, selected).and_then(|i| choices.get(i))
    {
        with(|s| {
            if s.hwnd != hwnd || s.page != page {
                return;
            }
            if action == Action::Language {
                s.draft.cfg.ocr_language = tag.clone();
            } else {
                s.draft.cfg.translate_target_lang = tag.clone();
            }
        });
    }
}

fn invoke(action: Action) {
    use Action::*;
    finish_edit();
    let Some((hwnd, was_dark)) = with(|s| {
        s.stop_recording();
        s.success = "";
        (s.hwnd, s.dark())
    }) else {
        return;
    };
    match action {
        Cancel => {
            request_close();
            return;
        }
        Save | Reload => {
            commit(action == Reload);
        }
        ResetAll => {
            if confirm(
                hwnd,
                "将所有页面恢复为默认值？API Key、开机启动和手动更新源将保留。保存后才会生效。",
            ) {
                with(|s| {
                    for p in Page::ALL {
                        s.draft.reset(p);
                    }
                });
            }
        }
        Open | Languages | Project | Feedback | Upstream => {
            let target = match action {
                Open => config_path().display().to_string(),
                Languages => "ms-settings:regionlanguage".into(),
                Project => env!("CARGO_PKG_REPOSITORY").into(),
                Feedback => concat!(env!("CARGO_PKG_REPOSITORY"), "/issues").into(),
                _ => "https://github.com/sunshineBoy-code/hg-prism".into(),
            };
            if let Err(message) = native::open(hwnd, &target, action == Open) {
                warn(hwnd, &message);
            }
        }
        Language | Target => choose_language(action),
        ChooseColor => {
            let color = with(|s| s.draft.cfg.default_color.clone()).unwrap_or_default();
            if let Some(new) = native::choose_color(hwnd, &color) {
                with(|s| s.draft.cfg.default_color = new);
            }
        }
        Edit(field) => {
            if let Some(Err(message)) = with(|s| s.start_editor(field)) {
                warn(hwnd, &message);
            }
        }
        _ => {
            with(|s| match action {
                Navigate(p) => s.navigate(p),
                Mascot => s.motion.play(),
                Defaults => s.draft.reset(s.page),
                Theme(i) => s.draft.cfg.theme = THEMES[i as usize].into(),
                Startup => {
                    s.draft.enable = !s.draft.enable;
                    s.draft.repair = false;
                    s.motion.toggle(action);
                }
                Repair => s.draft.repair = true,
                Update => {
                    s.draft.cfg.auto_check_updates ^= true;
                    s.motion.toggle(action);
                }
                Record(i) => {
                    s.recording = Some(i);
                    crate::pause_hotkeys(s.owner, true);
                }
                ResetKey(i) => s.reset_key(i),
                Jpeg(jpeg) => {
                    // 无效的临时数字不能留在被禁用的 JPEG 字段中，保留上一次有效的质量。
                    if !jpeg {
                        s.draft.edit(
                            Field::Number(Number::Quality),
                            s.draft.cfg.jpeg_quality.to_string(),
                        );
                    }
                    s.draft.cfg.default_save_format = if jpeg { "jpeg" } else { "png" }.into();
                }
                Color(rgba) => s.draft.cfg.default_color = format!("#{:06X}", rgba >> 8),
                Provider(custom) => {
                    s.draft.cfg.translate_provider =
                        if custom { "custom" } else { "builtin" }.into();
                    s.draft.reveal = false;
                }
                Reveal => s.draft.reveal ^= true,
                Clear => {
                    s.draft.cfg.translate_api_key.clear();
                    s.draft.reveal = false;
                }
                _ => {}
            });
        }
    }
    if let Some(dark) = with(|s| {
        s.scroll = s.scroll.min(s.layout().scroll_max);
        s.refresh();
        s.dark()
    }) {
        if was_dark != dark {
            window::sync_caption(hwnd, dark);
        }
    }
}
