//! 在运行时字段与分组 TOML 间转换。只操作已知键，沿用原文档中的注释、未知字段和旧滚动参数。

use super::AppConfig;
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

const VERSION: i64 = 2;

/// 调用方只能在解析、升级、取值校验全部成功后写回补全的文档。
pub(super) struct Parsed {
    pub cfg: AppConfig,
    pub doc: DocumentMut,
    pub changed: bool,
}

/// 解析错误只报告位置，不展示可能含有 API Key 的原文或底层解析器错误。
pub(super) fn parse(text: &str) -> Result<Parsed, String> {
    let mut doc = text.parse::<DocumentMut>().map_err(|error| {
        let offset = error.span().map_or(0, |span| span.start);
        let line = text.bytes().take(offset).filter(|&b| b == b'\n').count() + 1;
        format!("config.toml 第 {line} 行附近的 TOML 语法错误，请修正后重新加载。")
    })?;
    let legacy = match doc.get("config_version").map(Item::as_integer) {
        None | Some(Some(1)) => true,
        Some(Some(VERSION)) => false,
        _ => return Err("无法识别 config_version，请核对配置版本。".into()),
    };
    let mut cfg = AppConfig::default();
    let mut changed = legacy;
    if legacy {
        let marker = optional_integer::<u8>(&doc, "hotkey_defaults_version")?.unwrap_or(0);
        // 仅未标记且完整匹配旧默认热键时升级，保留单项定制和用户主动选回的旧组合。
        if marker == 0
            && doc.get("capture_hotkey").and_then(Item::as_str) == Some("Ctrl+Alt+F1")
            && doc.get("scroll_hotkey").and_then(Item::as_str) == Some("Ctrl+Alt+F2")
            && doc.get("pin_hotkey").and_then(Item::as_str) == Some("Ctrl+Alt+F3")
        {
            replace(&mut doc["capture_hotkey"], cfg.capture_hotkey.clone());
            replace(&mut doc["scroll_hotkey"], cfg.scroll_hotkey.clone());
            replace(&mut doc["pin_hotkey"], cfg.pin_hotkey.clone());
        }
        replace(&mut doc["config_version"], VERSION);
    }

    cfg.scroll_max_frames = optional_integer(&doc, "scroll_max_frames")?;
    cfg.scroll_delay_ms = optional_integer(&doc, "scroll_delay_ms")?;
    // 旧版填写地址即走自定义服务。缺 provider 时也不得把用户内容意外发送给公共服务。
    let old_url = doc.get("translate_api_url").filter(|_| legacy);
    let url = old_url.or_else(|| doc.get("translation")?.get("api_url"));
    if url
        .and_then(Item::as_str)
        .is_some_and(|url| !url.trim().is_empty())
    {
        cfg.translate_provider = "custom".into();
    }
    changed |= fields(&mut doc, &mut cfg, Mode::Read { legacy })?;
    let format = cfg.default_save_format.trim().to_ascii_lowercase();
    let format = if format == "jpg" {
        "jpeg".into()
    } else {
        format
    };
    if cfg.default_save_format != format {
        cfg.default_save_format = format;
        changed = true;
    }
    if legacy {
        // 旧版翻译模块接受过语言别名，统一为设置页可选的五个值。
        cfg.translate_target_lang = match cfg
            .translate_target_lang
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "" | "auto" => "auto",
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-hans-cn" | "chinese" => "zh-CN",
            "en" | "en-us" | "en_us" | "en-gb" | "english" => "en",
            "ja" | "jp" | "ja-jp" | "japanese" => "ja",
            "ko" | "kr" | "ko-kr" | "korean" => "ko",
            _ => return Err("旧配置中的翻译目标语言无法识别。".into()),
        }
        .into();
    }
    cfg.validate()?;
    if changed {
        write(&mut doc, &cfg)?;
    }
    Ok(Parsed { cfg, doc, changed })
}

fn optional_integer<T: TryFrom<i64>>(doc: &DocumentMut, key: &str) -> Result<Option<T>, String> {
    doc.get(key)
        .map(|item| {
            item.as_integer()
                .and_then(|n| T::try_from(n).ok())
                .ok_or_else(|| format!("{key} 必须为有效的非负整数。"))
        })
        .transpose()
}

/// 在已通过校验的文档上只更新改动的值；写入缺项时使用调用方传入的默认值。
pub(super) fn write(doc: &mut DocumentMut, cfg: &AppConfig) -> Result<(), String> {
    if !doc.contains_key("config_version") {
        doc["config_version"] = toml_edit::value(VERSION);
    }
    fields(doc, &mut cfg.clone(), Mode::Write)?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Mode {
    Read { legacy: bool },
    Write,
}

// 字段名同时是旧版根键。让读取、补全、迁移和保存共享唯一映射，避免新字段单向丢失。
fn fields(doc: &mut DocumentMut, cfg: &mut AppConfig, mode: Mode) -> Result<bool, String> {
    let mut changed = false;
    macro_rules! field {
        ($path:literal, $field:ident) => {
            changed |= sync(doc, mode, $path, stringify!($field), &mut cfg.$field)?;
        };
    }
    field!("general.theme", theme);
    field!("hotkeys.global.capture", capture_hotkey);
    field!("hotkeys.global.scroll", scroll_hotkey);
    field!("hotkeys.global.pin", pin_hotkey);
    field!("hotkeys.overlay.ocr", ocr_hotkey);
    field!("hotkeys.overlay.translate", translate_hotkey);
    field!("hotkeys.overlay.scroll", overlay_scroll_hotkey);
    field!("hotkeys.overlay.copy_color", copy_color_hotkey);
    field!("hotkeys.overlay.copy", overlay_copy_hotkey);
    field!("hotkeys.overlay.save", overlay_save_hotkey);
    field!("hotkeys.overlay.pin", overlay_pin_hotkey);
    field!("hotkeys.overlay.undo", undo_hotkey);
    field!("hotkeys.overlay.redo", redo_hotkey);
    field!("capture.format", default_save_format);
    field!("capture.jpeg_quality", jpeg_quality);
    field!("annotation.color", default_color);
    field!("annotation.stroke_width", default_stroke_width);
    field!("annotation.font_size", default_font_size);
    field!("annotation.mosaic_block_size", mosaic_block_size);
    field!("pin.zoom_step", pin_zoom_step);
    field!("pin.opacity_step", pin_opacity_step);
    field!("ocr.language", ocr_language);
    field!("translation.provider", translate_provider);
    field!("translation.target_language", translate_target_lang);
    field!("translation.api_url", translate_api_url);
    field!("translation.api_key", translate_api_key);
    field!("translation.model", translate_model);
    field!("update.auto_check", auto_check_updates);
    field!("update.repo", update_repo);
    field!("update.manifest_url", update_manifest_url);
    Ok(changed)
}

fn sync<T: Scalar>(
    doc: &mut DocumentMut,
    mode: Mode,
    path: &str,
    flat: &str,
    slot: &mut T,
) -> Result<bool, String> {
    let legacy = match mode {
        Mode::Read { legacy: true } => doc.as_table_mut().remove_entry(flat),
        // v2 不允许把旧根键当作扩展字段忽略，否则可能误走内置翻译或留下无法从界面清除的 Key。
        Mode::Read { legacy: false } if doc.contains_key(flat) => {
            return Err(format!(
                "config_version = 2 不能混用旧版根键 {flat}，请核对并仅保留 {path}。"
            ));
        }
        _ => None,
    };
    let (group, key) = path.rsplit_once('.').expect("配置映射必须指定分组");
    let mut table: &mut dyn TableLike = doc.as_table_mut();
    for segment in group.split('.') {
        let item = table.entry(segment).or_insert_with(|| {
            let mut group = Table::new();
            group.set_implicit(true);
            Item::Table(group)
        });
        table = item
            .as_table_like_mut()
            .ok_or_else(|| format!("{group} 必须是 TOML 表。"))?;
    }
    if let Some((old_key, item)) = legacy {
        if table.contains_key(key) {
            return Err(format!("{flat} 与 {path} 同时存在，请确认后保留一项。"));
        }
        if !item.is_value() {
            return Err(format!("{flat} 类型不正确。"));
        }
        table.insert(key, item);
        if let Some(mut new_key) = table.key_mut(key) {
            *new_key.leaf_decor_mut() = old_key.leaf_decor().clone();
        }
    }
    let Some(item) = table.get_mut(key) else {
        table.insert(key, Item::Value(slot.encode()));
        return Ok(true);
    };
    let current = T::decode(item).ok_or_else(|| format!("{path} 的类型或取值不正确。"))?;
    match mode {
        Mode::Read { .. } => *slot = current,
        Mode::Write if *slot != current => {
            replace(item, slot.encode());
            return Ok(true);
        }
        Mode::Write => {}
    }
    Ok(false)
}

fn replace(item: &mut Item, next: impl Into<Value>) {
    let mut value = next.into();
    if let Some(previous) = item.as_value() {
        *value.decor_mut() = previous.decor().clone();
    }
    *item = Item::Value(value);
}

trait Scalar: Sized + PartialEq {
    fn decode(item: &Item) -> Option<Self>;
    fn encode(&self) -> Value;
}

impl Scalar for String {
    fn decode(item: &Item) -> Option<Self> {
        item.as_str().map(str::to_string)
    }
    fn encode(&self) -> Value {
        self.as_str().into()
    }
}

impl Scalar for bool {
    fn decode(item: &Item) -> Option<Self> {
        item.as_bool()
    }
    fn encode(&self) -> Value {
        (*self).into()
    }
}

impl Scalar for u8 {
    fn decode(item: &Item) -> Option<Self> {
        item.as_integer()?.try_into().ok()
    }
    fn encode(&self) -> Value {
        i64::from(*self).into()
    }
}

impl Scalar for u32 {
    fn decode(item: &Item) -> Option<Self> {
        item.as_integer()?.try_into().ok()
    }
    fn encode(&self) -> Value {
        i64::from(*self).into()
    }
}

impl Scalar for f32 {
    fn decode(item: &Item) -> Option<Self> {
        item.as_float()
            .map(|v| v as f32)
            .or_else(|| item.as_integer().map(|v| v as f32))
    }
    fn encode(&self) -> Value {
        // 直接扩为 f64 会把 10% 步长写成 0.10000000149011612。
        self.to_string()
            .parse::<f64>()
            .unwrap_or(f64::from(*self))
            .into()
    }
}
