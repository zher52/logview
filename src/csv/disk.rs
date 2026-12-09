// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 文件元信息快照与原子写入

use super::*;

// ---------- 磁盘 ----------

/// 读取文件元信息(mtime + 长度)
pub fn disk_state(path: &std::path::Path) -> (Option<std::time::SystemTime>, u64) {
    match std::fs::metadata(path) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    }
}
pub(super) fn write_atomic(path: &std::path::Path, payload: &[u8]) -> Result<(), String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    let tmp = match dir {
        Some(d) => d.join(format!(
            ".{}.tmp{}",
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "logview".into()),
            std::process::id()
        )),
        None => PathBuf::from(format!("{}.tmp", path.display())),
    };
    if let Err(e) = std::fs::write(&tmp, payload) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    // 复制原文件权限(Unix);Windows 上权限模型不同,忽略失败
    #[cfg(unix)]
    {
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        // Windows 上 rename 不覆盖已存在目标:先删再换(非原子,但保住内容)
        let removed = std::fs::remove_file(path).is_ok();
        if !removed || std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    Ok(())
}
