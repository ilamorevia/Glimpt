//! 录制、重置、校验共用同一份键位顺序。前三项由系统派发，后九项由选区或贴图处理。

use crate::config::{parse_hotkey, AppConfig, MOD_ALT, MOD_CONTROL, MOD_WIN};

pub(super) const GLOBAL: usize = 3;

pub(super) struct Binding {
    pub label: &'static str,
    pub get: fn(&AppConfig) -> &str,
    pub set: fn(&mut AppConfig, String),
}

macro_rules! binding {
    ($name:literal, $field:ident) => {
        Binding {
            label: $name,
            get: |cfg| &cfg.$field,
            set: |cfg, key| cfg.$field = key,
        }
    };
}

pub(super) const BINDINGS: [Binding; 12] = [
    binding!("极速截图", capture_hotkey),
    binding!("滚动长截图", scroll_hotkey),
    binding!("贴图（截图优先）", pin_hotkey),
    binding!("OCR 文字识别", ocr_hotkey),
    binding!("OCR 并翻译", translate_hotkey),
    binding!("选区转长截图", overlay_scroll_hotkey),
    binding!("复制像素色值", copy_color_hotkey),
    binding!("复制截图", overlay_copy_hotkey),
    binding!("保存截图", overlay_save_hotkey),
    binding!("选区转为贴图", overlay_pin_hotkey),
    binding!("标注撤销", undo_hotkey),
    binding!("标注重做", redo_hotkey),
];

/// 校验整份键位。只有既有的同一对跨组重复可原样保留，不阻碍用户修改其他设置。
pub(crate) fn validate(old: &AppConfig, new: &AppConfig) -> Result<(), String> {
    let keys = BINDINGS.each_ref().map(|row| parse_hotkey((row.get)(new)));
    for (i, row) in BINDINGS.iter().enumerate() {
        let Some((mods, vk)) = keys[i] else {
            return Err(format!("「{}」的按键无效，请重新录制。", row.label));
        };
        if (i >= GLOBAL && mods & MOD_WIN != 0)
            || vk == 0x1b
            || (mods == MOD_ALT && matches!(vk, 0x09 | 0x73))
            || (mods == MOD_CONTROL | MOD_ALT && vk == 0x2e)
            || (mods == MOD_WIN && vk == 0x4c)
            || (i < GLOBAL && vk == 0x7b)
        {
            return Err(format!("「{}」使用了系统或应用保留键，请更换。", row.label));
        }
        for (j, other) in BINDINGS[..i].iter().enumerate() {
            if keys[i] == keys[j]
                && !(i >= GLOBAL
                    && j < GLOBAL
                    && keys[i] == parse_hotkey((row.get)(old))
                    && keys[j] == parse_hotkey((other.get)(old)))
            {
                return Err(format!(
                    "「{}」与「{}」都使用了 {}，请修改其中一项。",
                    other.label,
                    row.label,
                    (row.get)(new)
                ));
            }
        }
    }
    Ok(())
}

/// 只在新设置会抢占常用快捷键时询问，不重复提醒已有组合。
pub(super) fn system_shortcuts<'a>(old: &AppConfig, new: &'a AppConfig) -> Vec<&'a str> {
    BINDINGS[..GLOBAL]
        .iter()
        .filter_map(|row| {
            let key = (row.get)(new);
            let (mods, vk) = parse_hotkey(key)?;
            let common = mods & MOD_WIN != 0
                || mods == MOD_CONTROL && (0x41..=0x5a).contains(&vk)
                || (mods == 0 && (0x20..=0x5a).contains(&vk));
            (common && parse_hotkey((row.get)(old)) != Some((mods, vk))).then_some(key)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_keys_are_independent_and_legacy_overlap_is_preserved() {
        let base = AppConfig::default();
        assert_eq!(
            BINDINGS.each_ref().map(|r| (r.get)(&base)),
            [
                "F1", "F2", "F3", "O", "T", "L", "C", "Ctrl+C", "Ctrl+S", "Ctrl+T", "Ctrl+Z",
                "Ctrl+Y"
            ]
        );
        for binding in BINDINGS {
            let mut draft = base.clone();
            (binding.set)(&mut draft, "Alt+9".into());
            assert_eq!((binding.get)(&draft), "Alt+9");
            validate(&base, &draft).unwrap();
        }
        let mut draft = base.clone();
        draft.capture_hotkey = "control+c".into();
        assert!(validate(&base, &draft).is_err());
        validate(&draft, &draft).unwrap();
        draft.pin_hotkey = "Ctrl+V".into();
        assert_eq!(system_shortcuts(&base, &draft), ["control+c", "Ctrl+V"]);
        draft.ocr_hotkey = "Ctrl+s".into();
        assert!(validate(&draft, &draft).unwrap_err().contains("保存截图"));
        for key in ["Esc", "Win+A", "NotAKey", "Alt+F4"] {
            draft.ocr_hotkey = key.into();
            assert!(validate(&draft, &draft).is_err());
        }
    }
}
