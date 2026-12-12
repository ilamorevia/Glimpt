//! 绑定唯一配置位置与已读取的原文快照；保存前核对外部变更，成功替换后才更新内存。

use super::{schema, AppConfig};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

pub(super) const TEMPLATE: &str = include_str!("../../config.example.toml");

/// 普通构建固定使用仓库根目录；便携版只使用当前 EXE 同目录，不依赖工作目录。
pub fn config_path() -> PathBuf {
    #[cfg(feature = "portable")]
    let path = std::env::current_exe()
        .expect("无法定位 Glimpt.exe，已停止以免读写其他位置的配置")
        .with_file_name("config.toml");
    #[cfg(not(feature = "portable"))]
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.toml");
    path
}

/// 已生效配置和用于并发检查的原文。编辑时克隆 cfg 作草稿，禁止直接修改快照。
pub struct ConfigFile {
    pub cfg: AppConfig,
    path: PathBuf,
    snapshot: String,
}

impl ConfigFile {
    /// 仅当文件缺失时创建默认配置。旧版或缺项文件校验后安全补全，坏文件不覆盖。
    pub fn open(path: &Path) -> Result<Self, String> {
        let (cfg, snapshot) = match fs::read_to_string(path) {
            Ok(text) => {
                let parsed = schema::parse(&text)?;
                let snapshot = if parsed.changed {
                    let updated = parsed.doc.to_string();
                    commit(path, &updated, Some(&text))?;
                    updated
                } else {
                    text
                };
                (parsed.cfg, snapshot)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let parsed = schema::parse(TEMPLATE)?;
                commit(path, TEMPLATE, None)?;
                (parsed.cfg, TEMPLATE.to_owned())
            }
            Err(error) => return Err(format!("读取 config.toml 失败：{error}")),
        };
        Ok(Self {
            cfg,
            path: path.to_owned(),
            snapshot,
        })
    }

    /// 保存通过校验的草稿。文件只读、被删除或外部修改时不写入，也不改变已生效配置。
    pub fn save(&mut self, next: &AppConfig) -> Result<(), String> {
        next.validate()?;
        let mut doc = schema::parse(&self.snapshot)?.doc;
        schema::write(&mut doc, next)?;
        let updated = doc.to_string();
        commit(&self.path, &updated, Some(&self.snapshot))?;
        self.snapshot = updated;
        self.cfg = next.clone();
        Ok(())
    }

    /// 一次性迁移：只接受缺失或逐字节等于发行模板的目标，回读校验后仍保留原件。
    /// 调用方负责确认旧应用已退出及回收原件。
    #[cfg(test)]
    pub fn migrate(source: &Path, destination: &Path) -> Result<(), String> {
        let original = fs::read_to_string(source).map_err(|e| format!("读取原配置失败：{e}"))?;
        let parsed = schema::parse(&original)?;
        let updated = parsed.doc.to_string();
        let expected = match fs::symlink_metadata(destination) {
            Ok(_) => Some(TEMPLATE),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(format!("无法检查迁移目标：{e}")),
        };
        commit(destination, &updated, expected)?;
        let actual =
            fs::read_to_string(destination).map_err(|e| format!("迁移后回读配置失败：{e}"))?;
        if updated != actual || schema::parse(&actual)?.cfg != parsed.cfg {
            return Err("迁移后校验不一致，请保留原配置。".into());
        }
        check_snapshot(source, &original)
    }
}

fn check_snapshot(path: &Path, expected: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("无法确认配置文件是否已变更：{e}"))?;
    if text != expected {
        return Err("配置文件已被外部修改，请重新加载后再保存。".into());
    }
    Ok(())
}

fn commit(path: &Path, text: &str, expected: Option<&str>) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(".config.toml.{}.{id}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| format!("无法在配置目录创建临时文件：{e}"))?;
    let result = (|| {
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|e| format!("写入临时配置失败：{e}"))?;
        drop(file);

        // 首次创建不允许替换并发出现的文件；后续保存尽量在替换前最后一刻核对原文。
        let mut flags = MOVEFILE_WRITE_THROUGH;
        if let Some(snapshot) = expected {
            let metadata =
                fs::symlink_metadata(path).map_err(|e| format!("无法检查配置文件：{e}"))?;
            if !metadata.is_file() || metadata.permissions().readonly() {
                return Err("配置文件只读或不是普通文件，未保存更改。".into());
            }
            check_snapshot(path, snapshot)?;
            flags |= MOVEFILE_REPLACE_EXISTING;
        }
        // 两个 HSTRING 均为本次调用期间有效的绝对路径；同目录移动无需跨卷复制。
        unsafe {
            MoveFileExW(
                &HSTRING::from(temp.as_os_str()),
                &HSTRING::from(path.as_os_str()),
                flags,
            )
        }
        .map_err(|e| format!("无法安全写入 config.toml，请检查目标文件和目录权限：{e}"))
    })();
    if result.is_err() {
        // 只清理本次 create_new 成功的文件，不删除同名已有文件或原配置。
        let _ = fs::remove_file(temp);
    }
    result
}
