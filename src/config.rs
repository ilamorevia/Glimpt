//! 管理设置中心与运行时共用的配置、校验和快捷键语法。配置文件只由 ConfigFile 读写。

mod file;
mod schema;

pub use file::{config_path, ConfigFile};

/// Win32 `RegisterHotKey` modifier flags.
pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

const HOTKEY_DEFAULTS_VERSION: u8 = 1;

/// 各模块使用的配置快照。磁盘上的分组和版本由 schema 统一转换。
#[derive(Clone, PartialEq)]
pub struct AppConfig {
    pub theme: String,
    pub capture_hotkey: String,
    pub scroll_hotkey: String,
    pub pin_hotkey: String,
    /// 旧版没有版本标记。新设置保存后，即使用户主动选回旧组合键也不再迁移。
    pub hotkey_defaults_version: u8,
    pub ocr_hotkey: String,
    pub translate_hotkey: String,
    pub overlay_scroll_hotkey: String,
    pub copy_color_hotkey: String,
    pub overlay_copy_hotkey: String,
    pub overlay_save_hotkey: String,
    pub overlay_pin_hotkey: String,
    pub undo_hotkey: String,
    pub redo_hotkey: String,
    pub default_save_format: String,
    pub jpeg_quality: u8,
    pub default_color: String,
    pub default_stroke_width: f32,
    pub default_font_size: f32,
    pub mosaic_block_size: u32,
    pub pin_zoom_step: f32,
    pub pin_opacity_step: f32,
    pub ocr_language: String,
    pub translate_provider: String,
    pub translate_target_lang: String,
    pub translate_api_url: String,
    pub translate_api_key: String,
    pub translate_model: String,
    // 旧版自动滚动配置仅供兼容读写。新配置不生成这两项，手动采集不按帧数或滚轮间隔停止。
    pub scroll_max_frames: Option<usize>,
    pub scroll_delay_ms: Option<u32>,
    pub update_repo: String,
    pub update_manifest_url: String,
    pub auto_check_updates: bool,
}

// 诊断、断言失败也不能输出密钥、可能含凭据的 URL 或其他手写配置值。
impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig").finish_non_exhaustive()
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme: "system".to_string(),
            capture_hotkey: "F1".to_string(),
            scroll_hotkey: "F2".to_string(),
            pin_hotkey: "F3".to_string(),
            hotkey_defaults_version: HOTKEY_DEFAULTS_VERSION,
            ocr_hotkey: "O".to_string(),
            translate_hotkey: "T".to_string(),
            overlay_scroll_hotkey: "L".to_string(),
            copy_color_hotkey: "C".to_string(),
            overlay_copy_hotkey: "Ctrl+C".to_string(),
            overlay_save_hotkey: "Ctrl+S".to_string(),
            overlay_pin_hotkey: "Ctrl+T".to_string(),
            undo_hotkey: "Ctrl+Z".to_string(),
            redo_hotkey: "Ctrl+Y".to_string(),
            default_save_format: "png".to_string(),
            jpeg_quality: 92,
            default_color: "#FF3B30".to_string(),
            default_stroke_width: 3.0,
            default_font_size: 18.0,
            mosaic_block_size: 10,
            pin_zoom_step: 0.1,
            pin_opacity_step: 0.1,
            ocr_language: "auto".to_string(),
            translate_provider: "builtin".to_string(),
            translate_target_lang: "auto".to_string(),
            translate_api_url: String::new(),
            translate_api_key: String::new(),
            translate_model: "gpt-4o-mini".to_string(),
            scroll_max_frames: None,
            scroll_delay_ms: None,
            update_repo: String::new(),
            update_manifest_url: String::new(),
            auto_check_updates: false,
        }
    }
}

impl AppConfig {
    /// 校验配置格式和取值范围，不联网、不写盘。热键冲突须结合已生效配置和系统注册结果另行判断。
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            return Err("外观应为 system、light 或 dark。".into());
        }
        if !matches!(self.default_save_format.as_str(), "png" | "jpeg") {
            return Err("截图格式应为 png 或 jpeg。".into());
        }
        if !(1..=100).contains(&self.jpeg_quality) {
            return Err("JPEG 质量应为 1～100。".into());
        }
        let hex = self
            .default_color
            .strip_prefix('#')
            .unwrap_or(&self.default_color);
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("标注颜色应为 #RRGGBB 或 #RRGGBBAA。".into());
        }
        if !(1.0..=24.0).contains(&self.default_stroke_width) {
            return Err("标注线宽应为 1～24。".into());
        }
        if !(10.0..=96.0).contains(&self.default_font_size) {
            return Err("标注字号应为 10～96。".into());
        }
        if !(2..=100).contains(&self.mosaic_block_size) {
            return Err("马赛克块大小应为 2～100。".into());
        }
        if !(0.02..=0.5).contains(&self.pin_zoom_step)
            || !(0.02..=0.5).contains(&self.pin_opacity_step)
        {
            return Err("贴图缩放和透明度步长应为 2%～50%。".into());
        }
        if self.ocr_language.trim().is_empty() || self.ocr_language.contains(char::is_control) {
            return Err("请选择自动或指定 OCR 语言。".into());
        }
        if !matches!(
            self.translate_target_lang.as_str(),
            "auto" | "zh-CN" | "en" | "ja" | "ko"
        ) {
            return Err("翻译目标语言应为 auto、zh-CN、en、ja 或 ko。".into());
        }
        match self.translate_provider.as_str() {
            "builtin" => {}
            "custom" => {
                if !web_url(&self.translate_api_url, true) {
                    return Err("请填写有效的自定义翻译地址（http:// 或 https://）。".into());
                }
                if self.translate_model.trim().is_empty()
                    || self.translate_model.contains(char::is_control)
                {
                    return Err("请填写自定义翻译模型名。".into());
                }
            }
            _ => return Err("翻译服务应为 builtin 或 custom。".into()),
        }
        if self.translate_api_key.contains(char::is_control) {
            return Err("翻译 API Key 不能包含换行或控制字符。".into());
        }
        let repo = self.update_repo.trim();
        let url = self.update_manifest_url.trim();
        if !repo.is_empty() && crate::updater::validate_repo_slug(repo).is_err() {
            return Err("更新仓库应为 owner/repo。".into());
        }
        if !url.is_empty() && !web_url(url, false) {
            return Err("更新清单应使用有效的 HTTPS 地址。".into());
        }
        if self.auto_check_updates && repo.is_empty() && url.is_empty() {
            return Err("请先在配置文件中指定更新源，再开启启动检查。".into());
        }
        for (label, spec) in self
            .global_hotkeys()
            .into_iter()
            .chain(self.overlay_hotkeys())
        {
            if parse_hotkey(spec).is_none() {
                return Err(format!("「{label}」快捷键格式无效。"));
            }
        }
        Ok(())
    }
}

fn web_url(url: &str, allow_http: bool) -> bool {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme == "https" || (allow_http && scheme == "http"))
        && !host.is_empty()
        && !host.starts_with(':')
        && !host.contains('@')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Parses a human-readable hotkey specification (e.g. `"F1"`, `"Ctrl+Shift+A"`, `"Alt+F3"`)
/// into `(modifiers, vk_code)` suitable for Win32 `RegisterHotKey`.
///
/// Returns `None` if the specification is empty, contains unknown tokens, has no key,
/// or specifies more than one non-modifier key.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut modifiers: u32 = 0;
    let mut vk: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let token = raw_part.trim().to_ascii_uppercase();
        if token.is_empty() {
            return None;
        }
        match token.as_str() {
            "CTRL" | "CONTROL" => modifiers |= MOD_CONTROL,
            "ALT" => modifiers |= MOD_ALT,
            "SHIFT" => modifiers |= MOD_SHIFT,
            "WIN" | "SUPER" | "META" => modifiers |= MOD_WIN,
            other => {
                if vk.is_some() {
                    return None;
                }
                vk = Some(parse_vk_code(other)?);
            }
        }
    }

    vk.map(|code| (modifiers, code))
}

fn parse_vk_code(token: &str) -> Option<u32> {
    if let Some(rest) = token.strip_prefix('F') {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            let num: u32 = rest.parse().ok()?;
            if (1..=24).contains(&num) {
                return Some(0x70 + (num - 1));
            }
        }
    }

    if token.len() == 1 {
        let b = token.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some(b as u32);
        }
    }

    match token {
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "ENTER" | "RETURN" => Some(0x0D),
        "ESC" | "ESCAPE" => Some(0x1B),
        "BACKSPACE" | "BACK" => Some(0x08),
        "PRINTSCREEN" | "PRTSC" | "SNAPSHOT" => Some(0x2C),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "LEFT" => Some(0x25),
        "UP" => Some(0x26),
        "RIGHT" => Some(0x27),
        "DOWN" => Some(0x28),
        _ => None,
    }
}

/// Converts a Win32 modifier bitmask (`MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN`) and
/// virtual-key code into a canonical display string such as `"F1"`, `"Ctrl+Shift+A"`,
/// `"Alt+Q"`, `"O"`, or `"PrintScreen"`.
///
/// Rejects bare modifier keys (`VK_SHIFT`, `VK_CONTROL`, `VK_MENU`, `VK_LWIN`, `VK_RWIN`,
/// and their left/right variants) as well as standalone `VK_ESCAPE` so pressing a modifier
/// alone or Escape does not overwrite a recorded hotkey.
pub fn format_hotkey(modifiers: u32, vk: u32) -> Option<String> {
    let mods = modifiers & (MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN);

    // Reject bare modifier keys and standalone Escape.
    match vk {
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5 => return None,
        0x1B if mods == 0 => return None,
        _ => {}
    }

    let key_name: String = match vk {
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x41..=0x5A | 0x30..=0x39 => (vk as u8 as char).to_string(),
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Esc".to_string(),
        0x08 => "Backspace".to_string(),
        0x2C => "PrintScreen".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x25 => "Left".to_string(),
        0x26 => "Up".to_string(),
        0x27 => "Right".to_string(),
        0x28 => "Down".to_string(),
        _ => return None,
    };

    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if (mods & MOD_CONTROL) != 0 {
        parts.push("Ctrl");
    }
    if (mods & MOD_ALT) != 0 {
        parts.push("Alt");
    }
    if (mods & MOD_SHIFT) != 0 {
        parts.push("Shift");
    }
    if (mods & MOD_WIN) != 0 {
        parts.push("Win");
    }
    parts.push(&key_name);
    Some(parts.join("+"))
}

/// Checks whether a local key event (`vk` + Ctrl/Shift/Alt state) matches a hotkey `spec`.
///
/// `MOD_WIN` is ignored for local window keys unless explicitly required by `spec`
/// (in which case a local key event without `Win` does not match).
pub fn matches_hotkey(spec: &str, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
    let Some((mods, expected_vk)) = parse_hotkey(spec) else {
        return false;
    };
    if (mods & MOD_WIN) != 0 {
        return false;
    }
    expected_vk == vk
        && ((mods & MOD_CONTROL) != 0) == ctrl
        && ((mods & MOD_SHIFT) != 0) == shift
        && ((mods & MOD_ALT) != 0) == alt
}

impl AppConfig {
    fn global_hotkeys(&self) -> [(&str, &str); 3] {
        [
            ("极速截图", &self.capture_hotkey),
            ("滚动长截图", &self.scroll_hotkey),
            ("贴图（截图优先）", &self.pin_hotkey),
        ]
    }

    fn overlay_hotkeys(&self) -> [(&str, &str); 9] {
        [
            ("OCR 文字识别", &self.ocr_hotkey),
            ("OCR 并翻译", &self.translate_hotkey),
            ("选区转长截图", &self.overlay_scroll_hotkey),
            ("复制像素色值", &self.copy_color_hotkey),
            ("复制截图", &self.overlay_copy_hotkey),
            ("保存截图", &self.overlay_save_hotkey),
            ("选区转为贴图", &self.overlay_pin_hotkey),
            ("标注撤销", &self.undo_hotkey),
            ("标注重做", &self.redo_hotkey),
        ]
    }
}

/// 按全局和选区两组分别查重，返回冲突的两个功能名和规范化快捷键。
pub fn find_hotkey_conflicts(cfg: &AppConfig) -> Vec<(String, String, String)> {
    let mut conflicts = Vec::new();
    collect_group_conflicts(&cfg.global_hotkeys(), &mut conflicts);
    collect_group_conflicts(&cfg.overlay_hotkeys(), &mut conflicts);
    conflicts
}

fn collect_group_conflicts(entries: &[(&str, &str)], out: &mut Vec<(String, String, String)>) {
    let parsed: Vec<Option<(u32, u32)>> =
        entries.iter().map(|(_, spec)| parse_hotkey(spec)).collect();

    for i in 0..entries.len() {
        let Some((mods_i, vk_i)) = parsed[i] else {
            continue;
        };
        for j in (i + 1)..entries.len() {
            let Some((mods_j, vk_j)) = parsed[j] else {
                continue;
            };
            if mods_i == mods_j && vk_i == vk_j {
                let display =
                    format_hotkey(mods_i, vk_i).unwrap_or_else(|| entries[i].1.trim().to_string());
                out.push((entries[i].0.to_string(), entries[j].0.to_string(), display));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn test_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("glimpt_config_{}_{id}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn distribution_template_matches_defaults() {
        // 完整比较 TOML 结构，额外字段、未知分组、非空 Key 或缺项都应阻止打包。
        // 失败时不打印模板内容、解析器错误或断言两侧的值。
        let mut expected = toml_edit::DocumentMut::new();
        assert!(schema::write(&mut expected, &AppConfig::default()).is_ok());
        let template = file::TEMPLATE.parse::<toml::Table>().ok();
        assert!(template.is_some() && template == expected.to_string().parse::<toml::Table>().ok());
        assert!(schema::parse(file::TEMPLATE).is_ok_and(|document| {
            !document.changed
                && document.cfg == AppConfig::default()
                && document.cfg.translate_api_key.is_empty()
        }));
    }

    #[test]
    fn default_config_values() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.theme, "system");
        assert_eq!(cfg.capture_hotkey, "F1");
        assert_eq!(cfg.scroll_hotkey, "F2");
        assert_eq!(cfg.pin_hotkey, "F3");
        assert_eq!(cfg.ocr_hotkey, "O");
        assert_eq!(cfg.translate_hotkey, "T");
        assert_eq!(cfg.overlay_scroll_hotkey, "L");
        assert_eq!(cfg.copy_color_hotkey, "C");
        assert_eq!(cfg.overlay_copy_hotkey, "Ctrl+C");
        assert_eq!(cfg.overlay_save_hotkey, "Ctrl+S");
        assert_eq!(cfg.overlay_pin_hotkey, "Ctrl+T");
        assert_eq!(cfg.undo_hotkey, "Ctrl+Z");
        assert_eq!(cfg.redo_hotkey, "Ctrl+Y");
        assert_eq!(cfg.default_save_format, "png");
        assert_eq!(cfg.jpeg_quality, 92);
        assert_eq!(cfg.default_color, "#FF3B30");
        assert!((cfg.default_stroke_width - 3.0).abs() < 1e-6);
        assert!((cfg.default_font_size - 18.0).abs() < 1e-6);
        assert_eq!(cfg.mosaic_block_size, 10);
        assert!((cfg.pin_zoom_step - 0.1).abs() < 1e-6);
        assert!((cfg.pin_opacity_step - 0.1).abs() < 1e-6);
        assert_eq!(cfg.ocr_language, "auto");
        assert_eq!(cfg.translate_target_lang, "auto");
        assert_eq!(cfg.translate_api_url, "");
        assert_eq!(cfg.translate_api_key, "");
        assert_eq!(cfg.translate_provider, "builtin");
        assert_eq!(cfg.translate_model, "gpt-4o-mini");
        assert_eq!(cfg.scroll_max_frames, None);
        assert_eq!(cfg.scroll_delay_ms, None);
        assert!(
            !file::TEMPLATE.contains("scroll_max_frames")
                && !file::TEMPLATE.contains("scroll_delay_ms")
        );
        assert!(cfg.update_repo.is_empty());
        assert_eq!(cfg.update_manifest_url, "");
        assert!(!cfg.auto_check_updates);
    }

    #[test]
    fn config_roundtrip_and_partial_toml() {
        let cfg = AppConfig {
            capture_hotkey: "Ctrl+Shift+A".to_string(),
            scroll_hotkey: "Alt+F2".to_string(),
            pin_hotkey: "Shift+F3".to_string(),
            jpeg_quality: 85,
            ocr_language: "zh-Hans-CN".to_string(),
            translate_provider: "custom".into(),
            translate_target_lang: "en".to_string(),
            translate_api_url: "https://api.example.com/v1/chat/completions".to_string(),
            translate_api_key: "secret-key".to_string(),
            update_repo: "owner/glimpt".to_string(),
            update_manifest_url: "https://example.com/glimpt/latest.json".to_string(),
            auto_check_updates: true,
            ..Default::default()
        };

        let dir = test_dir();
        let path = dir.join("config.toml");
        let mut file = ConfigFile::open(&path).unwrap();
        assert!(fs::read_to_string(&path).unwrap() == file::TEMPLATE);
        file.save(&cfg).expect("save config");

        let loaded = ConfigFile::open(&path).unwrap().cfg;
        assert_eq!(loaded, cfg);

        // 缺项只补默认值，保留已指定的热键，也不能因此开启自动更新。
        fs::write(&path, "capture_hotkey = \"F4\"\npin_hotkey = \"F5\"\n").expect("write partial");
        let partial = ConfigFile::open(&path).unwrap().cfg;
        assert_eq!(partial.capture_hotkey, "F4");
        assert_eq!(partial.scroll_hotkey, "F2");
        assert_eq!(partial.pin_hotkey, "F5");
        assert_eq!(partial.ocr_hotkey, "O");
        assert_eq!(partial.translate_hotkey, "T");
        assert_eq!(partial.overlay_scroll_hotkey, "L");
        assert_eq!(partial.copy_color_hotkey, "C");
        assert_eq!(partial.overlay_copy_hotkey, "Ctrl+C");
        assert_eq!(partial.overlay_save_hotkey, "Ctrl+S");
        assert_eq!(partial.overlay_pin_hotkey, "Ctrl+T");
        assert_eq!(partial.undo_hotkey, "Ctrl+Z");
        assert_eq!(partial.redo_hotkey, "Ctrl+Y");
        assert_eq!(partial.jpeg_quality, 92);
        assert_eq!(partial.ocr_language, "auto");
        assert_eq!(partial.translate_target_lang, "auto");
        assert_eq!(partial.translate_api_url, "");
        assert_eq!(partial.translate_api_key, "");
        assert_eq!(partial.scroll_max_frames, None);
        assert_eq!(partial.scroll_delay_ms, None);
        assert!(partial.update_repo.is_empty());
        assert_eq!(partial.update_manifest_url, "");
        assert!(!partial.auto_check_updates);

        let _ = fs::remove_file(path);
        let _ = fs::remove_dir(dir);
    }

    #[test]
    fn only_unversioned_factory_hotkeys_are_upgraded() {
        let dir = test_dir();
        let path = dir.join("config.toml");
        let legacy = r#"capture_hotkey = "Ctrl+Alt+F1"
scroll_hotkey = "Ctrl+Alt+F2"
pin_hotkey = "Ctrl+Alt+F3"
jpeg_quality = 83
"#;
        fs::write(&path, legacy).unwrap();
        let upgraded = ConfigFile::open(&path).unwrap().cfg;
        assert_eq!(upgraded.capture_hotkey, "F1");
        assert_eq!(upgraded.scroll_hotkey, "F2");
        assert_eq!(upgraded.pin_hotkey, "F3");
        assert_eq!(upgraded.jpeg_quality, 83);
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("config_version = 2"));

        fs::write(&path, legacy.replace("Ctrl+Alt+F1", "F4")).unwrap();
        let mut file = ConfigFile::open(&path).unwrap();
        let mut custom = file.cfg.clone();
        assert_eq!(custom.capture_hotkey, "F4");
        assert_eq!(custom.scroll_hotkey, "Ctrl+Alt+F2");
        assert_eq!(custom.pin_hotkey, "Ctrl+Alt+F3");

        custom.capture_hotkey = "Ctrl+Alt+F1".to_string();
        file.save(&custom).unwrap();
        assert_eq!(ConfigFile::open(&path).unwrap().cfg, custom);
        fs::write(&path, format!("hotkey_defaults_version = 1\n{legacy}")).unwrap();
        assert_eq!(ConfigFile::open(&path).unwrap().cfg, custom);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn migration_preserves_unknown_fields_comments_and_original() {
        let dir = test_dir();
        let source = dir.join("old.toml");
        let destination = dir.join("config.toml");
        let original = r#"# 用户手写的注释
capture_hotkey = "F6" # 个人快捷键
default_save_format = "JPG"
translate_api_key = "synthetic-key"
translate_api_url = "https://example.org/v1/chat/completions"
scroll_delay_ms = 320
scroll_max_frames = 45
other = 123
[plugin]
mode = "quiet"
[annotation]
unknown = 321
stroke_width = 4 # 个人线宽
"#;
        fs::write(&source, original).unwrap();
        // 开发阶段允许预先初始化干净模板；存在个人修改时不得覆盖。
        fs::write(&destination, file::TEMPLATE).unwrap();
        ConfigFile::migrate(&source, &destination).unwrap();
        let mut file = ConfigFile::open(&destination).unwrap();
        assert_eq!(file.cfg.capture_hotkey, "F6");
        assert_eq!(file.cfg.default_save_format, "jpeg");
        assert_eq!(file.cfg.translate_provider, "custom");
        assert!(file.cfg.translate_api_key == "synthetic-key");
        assert_eq!(file.cfg.scroll_delay_ms, Some(320));
        assert_eq!(file.cfg.scroll_max_frames, Some(45));
        assert_eq!(file.cfg.default_stroke_width, 4.0);
        let mut edited = file.cfg.clone();
        edited.default_stroke_width = 5.0;
        edited.capture_hotkey = "F7".into();
        file.save(&edited).unwrap();
        let updated = fs::read_to_string(&destination).unwrap();
        for token in [
            "# 用户手写的注释",
            "# 个人快捷键",
            "# 个人线宽",
            "other = 123",
            "[plugin]",
            "mode = \"quiet\"",
            "unknown = 321",
        ] {
            assert!(updated.contains(token), "缺少已知测试标记：{token}");
        }
        assert!(!updated.contains("capture_hotkey"));
        assert_eq!(ConfigFile::open(&destination).unwrap().cfg, edited);
        assert!(ConfigFile::migrate(&source, &destination).is_err());
        assert!(fs::read_to_string(&destination).unwrap() == updated);
        assert!(fs::read_to_string(&source).unwrap() == original);
        fs::remove_file(source).unwrap();
        fs::remove_file(destination).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn legacy_target_language_aliases_are_migrated_once() {
        for (alias, canonical) in [
            ("", "auto"),
            ("AUTO", "auto"),
            ("zh", "zh-CN"),
            ("zh-Hans-CN", "zh-CN"),
            ("en-US", "en"),
            (" English ", "en"),
            ("ja-JP", "ja"),
            ("jp", "ja"),
            ("ko-KR", "ko"),
            ("Korean", "ko"),
        ] {
            let legacy = format!("translate_target_lang = '{alias}' # 原目标语言\n");
            let parsed = schema::parse(&legacy).unwrap();
            assert_eq!(parsed.cfg.translate_target_lang, canonical);
            let upgraded = parsed.doc.to_string();
            assert!(upgraded.contains("# 原目标语言"));
            let reloaded = schema::parse(&upgraded).unwrap();
            assert_eq!(reloaded.cfg.translate_target_lang, canonical);
            assert!(!reloaded.changed);
        }
        assert!(schema::parse("translate_target_lang = 'bad-language'").is_err());
    }

    #[test]
    fn v2_rejects_legacy_root_keys_without_rewriting_or_exposing_values() {
        let dir = test_dir();
        let path = dir.join("config.toml");
        for (flat, value, grouped) in [
            (
                "translate_api_url",
                "https://example.org/synthetic-key",
                "translation.api_url",
            ),
            ("translate_api_key", "synthetic-key", "translation.api_key"),
            ("translate_provider", "custom", "translation.provider"),
            ("capture_hotkey", "F4", "hotkeys.global.capture"),
        ] {
            for section in ["", "[translation]\nprovider = 'builtin'\napi_key = ''\n"] {
                let content = format!("config_version = 2\n{flat} = '{value}'\n{section}");
                fs::write(&path, &content).unwrap();
                assert!(ConfigFile::open(&path).is_err_and(|error| {
                    error.contains(flat)
                        && error.contains(grouped)
                        && !error.contains("synthetic-key")
                }));
                assert!(fs::read_to_string(&path).unwrap() == content);
            }
        }
        // 同名扩展键不在根表，仍由扩展自己管理。
        let extension = "config_version = 2\n[plugin]\ntranslate_api_url = 'custom'\n";
        let parsed = schema::parse(extension).unwrap();
        assert_eq!(
            parsed.doc["plugin"]["translate_api_url"].as_str(),
            Some("custom")
        );
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn malformed_or_incompatible_file_is_not_replaced_or_logged() {
        let dir = test_dir();
        let path = dir.join("config.toml");
        for content in [
            "translate_api_key = 'synthetic-key",
            "translate_api_key = ['synthetic-key']",
            "config_version = 99",
            "config_version = '2'",
            "general = false",
            "jpeg_quality = -5",
            "jpeg_quality = 101",
            "default_stroke_width = nan",
            "default_color = '中文'",
            "capture_hotkey = 'F4'\n[hotkeys.global]\ncapture = 'F5'",
            "[translation]\nprovider = 'custom'\napi_url = 'synthetic-key'",
        ] {
            fs::write(&path, content).unwrap();
            let result = ConfigFile::open(&path);
            assert!(result.is_err_and(|err| !err.contains("synthetic-key")));
            assert!(fs::read_to_string(&path).unwrap() == content);
            assert!(ConfigFile::migrate(&path, &dir.join("new.toml")).is_err());
        }
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn save_rejects_concurrent_edit_deletion_and_readonly_target() {
        let dir = test_dir();
        let path = dir.join("config.toml");
        let mut file = ConfigFile::open(&path).unwrap();
        let mut draft = file.cfg.clone();
        draft.theme = "dark".into();

        let original = fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly).unwrap();
        assert!(file.save(&draft).is_err());
        assert!(fs::read_to_string(&path).unwrap() == file::TEMPLATE);
        fs::set_permissions(&path, original).unwrap();

        let external = format!("{}\n# 外部编辑\n", file::TEMPLATE);
        fs::write(&path, &external).unwrap();
        assert!(file.save(&draft).is_err());
        assert!(fs::read_to_string(&path).unwrap() == external);
        fs::remove_file(&path).unwrap();
        assert!(file.save(&draft).is_err());
        assert!(!path.exists());
        assert_eq!(file.cfg, AppConfig::default());
        fs::remove_dir(dir).unwrap();
    }

    // 仅限确认旧应用已退出后由维护者显式执行。默认测试、便携版及程序运行均不探测旧目录。
    #[cfg(not(feature = "portable"))]
    #[test]
    #[ignore = "必须显式指定旧配置路径，执行一次性开发迁移"]
    fn migrate_local_config_once() -> Result<(), String> {
        let source = std::env::var_os("GLIMPT_MIGRATE_SOURCE")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .ok_or("请用 GLIMPT_MIGRATE_SOURCE 指定原配置的绝对路径。")?;
        let destination = config_path();
        // 运行测试时也争用与旧程序相同的互斥量，避免编译期间旧程序重新启动。
        let _guard = crate::SingleInstanceGuard::acquire().ok_or("请先退出 Glimpt。")?;
        let metadata = fs::symlink_metadata(&source).map_err(|e| format!("无法检查原配置：{e}"))?;
        if metadata.is_symlink() || !metadata.is_file() {
            return Err("原配置必须为普通文件，拒绝使用符号链接。".into());
        }
        ConfigFile::migrate(&source, &destination)
    }

    #[test]
    fn parse_hotkey_valid_and_invalid() {
        assert_eq!(parse_hotkey("F1"), Some((0, 0x70)));
        assert_eq!(parse_hotkey("F2"), Some((0, 0x71)));
        assert_eq!(parse_hotkey("F3"), Some((0, 0x72)));
        assert_eq!(parse_hotkey("f12"), Some((0, 0x7B)));
        assert_eq!(
            parse_hotkey("Ctrl+Shift+A"),
            Some((MOD_CONTROL | MOD_SHIFT, b'A' as u32))
        );
        assert_eq!(
            parse_hotkey("  alt + win + 5 "),
            Some((MOD_ALT | MOD_WIN, b'5' as u32))
        );
        assert_eq!(parse_hotkey("Ctrl+PrintScreen"), Some((MOD_CONTROL, 0x2C)));

        assert_eq!(parse_hotkey(""), None);
        assert_eq!(parse_hotkey("Ctrl+Shift"), None);
        assert_eq!(parse_hotkey("Ctrl+A+B"), None);
        assert_eq!(parse_hotkey("F25"), None);
        assert_eq!(parse_hotkey("Ctrl++A"), None);
        assert_eq!(parse_hotkey("UnknownKey"), None);
    }

    #[test]
    fn config_path_ignores_working_directory() {
        let path = config_path();
        assert!(path.is_absolute());
        #[cfg(feature = "portable")]
        assert_eq!(
            path,
            std::env::current_exe()
                .unwrap()
                .with_file_name("config.toml")
        );
        #[cfg(not(feature = "portable"))]
        assert_eq!(
            path,
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("config.toml")
        );
    }

    #[test]
    fn format_hotkey_roundtrips_with_parse_hotkey() {
        let cases: &[(u32, u32, &str)] = &[
            (0, 0x70, "F1"),
            (0, 0x7B, "F12"),
            (0, 0x87, "F24"),
            (0, b'O' as u32, "O"),
            (0, b'5' as u32, "5"),
            (MOD_CONTROL, b'C' as u32, "Ctrl+C"),
            (MOD_CONTROL | MOD_SHIFT, b'A' as u32, "Ctrl+Shift+A"),
            (MOD_ALT, b'Q' as u32, "Alt+Q"),
            (
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN,
                0x2C,
                "Ctrl+Alt+Shift+Win+PrintScreen",
            ),
            (0, 0x20, "Space"),
            (0, 0x09, "Tab"),
            (0, 0x0D, "Enter"),
            (MOD_CONTROL, 0x1B, "Ctrl+Esc"),
            (0, 0x08, "Backspace"),
            (0, 0x2D, "Insert"),
            (0, 0x2E, "Delete"),
            (0, 0x24, "Home"),
            (0, 0x23, "End"),
            (0, 0x21, "PageUp"),
            (0, 0x22, "PageDown"),
            (0, 0x25, "Left"),
            (0, 0x26, "Up"),
            (0, 0x27, "Right"),
            (0, 0x28, "Down"),
        ];

        for &(mods, vk, expected) in cases {
            let formatted = format_hotkey(mods, vk).expect("expected valid hotkey");
            assert_eq!(formatted, expected);
            assert_eq!(parse_hotkey(&formatted), Some((mods, vk)));
        }

        // Bare modifiers and standalone Escape must be rejected.
        for &vk in &[
            0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5,
        ] {
            assert_eq!(format_hotkey(0, vk), None);
            assert_eq!(format_hotkey(MOD_CONTROL, vk), None);
        }
        assert_eq!(format_hotkey(0, 0x1B), None);
        // Unsupported VK code must return None.
        assert_eq!(format_hotkey(0, 0xFF), None);
    }

    #[test]
    fn matches_hotkey_checks_exact_vk_and_modifiers() {
        assert!(matches_hotkey("O", b'O' as u32, false, false, false));
        assert!(!matches_hotkey("O", b'O' as u32, true, false, false));
        assert!(!matches_hotkey("O", b'O' as u32, false, true, false));
        assert!(!matches_hotkey("O", b'O' as u32, false, false, true));

        assert!(matches_hotkey("Ctrl+C", b'C' as u32, true, false, false));
        assert!(!matches_hotkey("Ctrl+C", b'C' as u32, false, false, false));
        assert!(!matches_hotkey("Ctrl+C", b'C' as u32, true, true, false));
        assert!(!matches_hotkey("Ctrl+C", b'S' as u32, true, false, false));

        assert!(matches_hotkey(
            "ctrl + shift + alt + F5",
            0x74,
            true,
            true,
            true
        ));
        assert!(!matches_hotkey("Win+C", b'C' as u32, false, false, false));
        assert!(!matches_hotkey(
            "InvalidKey",
            b'C' as u32,
            false,
            false,
            false
        ));
    }

    #[test]
    fn find_hotkey_conflicts_detects_within_groups_only() {
        let default_cfg = AppConfig::default();
        assert!(find_hotkey_conflicts(&default_cfg).is_empty());

        // Same key across global group and feature group is allowed (no conflict).
        let cross_group = AppConfig {
            capture_hotkey: "F1".to_string(),
            ocr_hotkey: "F1".to_string(),
            ..Default::default()
        };
        assert!(find_hotkey_conflicts(&cross_group).is_empty());

        // Duplicate within global group (case-insensitive / canonicalized).
        let global_dup = AppConfig {
            capture_hotkey: "ctrl+shift+a".to_string(),
            pin_hotkey: "Shift+Ctrl+A".to_string(),
            ..Default::default()
        };
        let conflicts = find_hotkey_conflicts(&global_dup);
        assert_eq!(
            conflicts,
            vec![(
                "极速截图".to_string(),
                "贴图（截图优先）".to_string(),
                "Ctrl+Shift+A".to_string()
            )]
        );

        // Duplicate within overlay/feature group.
        let feature_dup = AppConfig {
            ocr_hotkey: "Ctrl+C".to_string(),
            ..Default::default()
        };
        let conflicts = find_hotkey_conflicts(&feature_dup);
        assert_eq!(
            conflicts,
            vec![(
                "OCR 文字识别".to_string(),
                "复制截图".to_string(),
                "Ctrl+C".to_string()
            )]
        );
    }
}
