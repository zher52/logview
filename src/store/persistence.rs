// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 设置文件读写、版本迁移与旧凭据清理

use super::*;

/// 当前设置结构版本。1:logcat 从全局默认启用改为按来源条件启用
pub(super) const SCHEMA_VERSION: u32 = 1;
pub(super) fn config_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("logview").join("settings.json"))
}
pub fn load() -> Settings {
    let Some(p) = config_path() else {
        return Settings::default();
    };
    let mut s: Settings = match std::fs::read_to_string(&p) {
        Ok(txt) => serde_json::from_str(&txt).unwrap_or_default(),
        Err(_) => Settings::default(),
    };
    // 命令查找目录:去空白、去重、保持用户顺序(旧配置无此字段时为空)
    let mut seen = std::collections::HashSet::new();
    s.command_path_dirs = s
        .command_path_dirs
        .iter()
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty() && seen.insert(d.clone()))
        .collect();
    // 迁移:新版本新增的内置配置(按 id 判重)追加到已有配置之后
    for b in builtin_configs() {
        if !s.configs.iter().any(|c| c.id == b.id) {
            s.configs.push(b);
        }
    }
    // 时间格式配置同样按 id 补齐
    for b in builtin_ts_configs() {
        if !s.ts_configs.iter().any(|c| c.id == b.id) {
            s.ts_configs.push(b);
        }
    }
    // 扩展列配置同样按 id 补齐(内置列随升级新增)
    crate::columns::restore_builtin(&mut s.column_configs);
    // 命令预设同样按 id 补齐:用户自定义的保留,内置的新增项追加
    for p in builtin_presets() {
        if !s.command_presets.iter().any(|c| c.id == p.id) {
            s.command_presets.push(p);
        }
    }
    backfill_builtin_preset_fields(&mut s);
    migrate_secrets(&mut s);
    migrate_highlight(&mut s);
    if migrate_schema(&mut s) {
        save(&s);
    }
    s
}
/// 内置预设升级后新增的字段(扩展列引用 / 字典映射)补进老配置。
///
/// 按 id 合并只能处理「新增预设」,已存在的预设不会更新,新能力对老用户永远
/// 用不上。仅在用户尚未自定义过(字段为空)时补默认值,不覆盖用户改动。
pub(super) fn backfill_builtin_preset_fields(s: &mut Settings) {
    let defaults = builtin_presets();
    for p in s.command_presets.iter_mut().filter(|p| p.builtin) {
        let Some(def) = defaults.iter().find(|d| d.id == p.id) else {
            continue;
        };
        if !p.columns_customized
            && p.column_config_ids.is_empty()
            && !def.column_config_ids.is_empty()
        {
            p.column_config_ids = def.column_config_ids.clone();
        }
        if p.map_specs.is_empty() && !def.map_specs.is_empty() {
            p.map_specs = def.map_specs.clone();
        }
        if p.level_config_id.is_none() {
            p.level_config_id = def.level_config_id.clone();
        }
    }
}
/// 一次性迁移旧设置文件:
/// 旧版把 Android logcat 当作全局默认配置启用,导致普通文件也带 logcat 规则;
/// 现在改为只在命令源确实是 logcat 时由标签页自动启用。
pub(super) fn migrate_schema(s: &mut Settings) -> bool {
    let mut dirty = false;
    if s.schema_version < 1 {
        if let Some(c) = s
            .configs
            .iter_mut()
            .find(|c| c.id == "builtin-android-logcat")
        {
            c.enabled = false;
        }
        s.schema_version = 1;
        dirty = true;
    }
    dirty
}
/// 旧默认高亮色对比不足(紫罗兰)或与 WARN 级别色过近(琥珀);
/// 仅当两项都还是旧默认值时替换为新默认,避免覆盖用户自选色。
pub(super) fn migrate_highlight(s: &mut Settings) {
    let old = matches!(
        (s.highlight_dark.as_str(), s.highlight_light.as_str()),
        ("#e8a33d", "#ffd54f") | ("#4a3f7a", "#e6ddff")
    );
    if old {
        let d = Settings::default();
        s.highlight_dark = d.highlight_dark;
        s.highlight_light = d.highlight_light;
    }
}
/// 把旧版设置文件里的明文凭据迁移到系统钥匙串,并立刻把文件改写为不含秘密的形态。
/// 钥匙串不可用时同样移除明文,退回「仅内存 + 手动输入」,避免秘密长期留在磁盘。
pub(super) fn migrate_secrets(s: &mut Settings) {
    let mut dirty = false;
    for r in &mut s.recents {
        if !r.params.has_secret() {
            continue;
        }
        // 私钥正文无法安全放入钥匙串(Windows 单条 2560 字节上限),保留原样提示用户改用文件
        if matches!(
            &r.params,
            SourceParams::Ssh {
                auth: SshAuth::KeyText { .. },
                ..
            }
        ) {
            s.cred_notice = Some(i18n::t("error.keychain.private_key_text").to_string());
            continue;
        }
        let Some(key) = crate::secrets::key_of(&r.params) else {
            continue;
        };
        let secret = crate::secrets::Secret::from_params(&r.params);
        if secret.is_empty() {
            continue;
        }
        match crate::secrets::save(&key, &secret) {
            Ok(()) => r.remembered = true,
            Err(e) => {
                r.remembered = false;
                s.cred_notice = Some(i18n::tf("error.keychain.migrated", &[("e", e)]));
            }
        }
        r.params = r.params.sanitized();
        dirty = true;
    }
    if dirty {
        save(s);
    }
}
pub fn save(s: &Settings) {
    let Some(p) = config_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(txt) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(p, txt);
    }
}
