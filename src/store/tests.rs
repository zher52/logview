// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

#[test]
fn saved_host_port_defaults_to_22() {
    let h: SavedHost = serde_json::from_str(r#"{"host":"h","user":"u"}"#).unwrap();
    assert_eq!(h.port, 22);
    assert!(h.name.is_empty());
}

#[test]
fn settings_without_command_path_dirs_still_loads() {
    // 旧版设置文件没有 command_path_dirs 字段,必须能反序列化(空列表)
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("command_path_dirs");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert!(s.command_path_dirs.is_empty());
}

#[test]
fn settings_without_ssh_hosts_still_loads() {
    // 旧版设置文件没有 ssh_hosts 字段,必须能反序列化(空列表)
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("ssh_hosts");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert!(s.ssh_hosts.is_empty());
}

#[test]
fn settings_without_ts_configs_use_builtins() {
    // 旧设置文件没有时间格式配置:补齐内置配置
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("ts_configs");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert_eq!(s.ts_configs.len(), builtin_ts_configs().len());
    assert!(s.ts_configs.iter().all(|c| c.built_in));
}

#[test]
fn settings_without_show_timestamps_defaults_off() {
    // 旧设置文件没有该字段:时间戳默认不开启
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("show_timestamps");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert!(!s.show_timestamps);
    assert!(!Settings::default().show_timestamps);
}

#[test]
fn csv_header_defaults_to_always() {
    // CSV 表头策略默认「总是有表头」,即首行作为表头;旧设置缺字段时同样回退到该默认
    assert_eq!(CsvSettings::default().header, "always");
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut()
        .unwrap()
        .get_mut("csv")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("header");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert_eq!(s.csv.header, "always");
}

#[test]
fn multiline_settings_fall_back_to_defaults() {
    // 旧设置文件没有这三个字段:跟随上一条级别与折叠默认开启,折叠行数默认 3
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    let obj = v.as_object_mut().unwrap();
    obj.remove("follow_prev_level");
    obj.remove("fold_multiline");
    obj.remove("fold_lines");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert!(s.follow_prev_level);
    assert!(s.fold_multiline);
    assert_eq!(s.fold_lines, 3);
}

#[test]
fn recents_settings_fall_back_to_defaults() {
    // 旧设置文件没有这两个字段:条数默认 50、删除 URL 记录时清凭据默认开启
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    let obj = v.as_object_mut().unwrap();
    obj.remove("recents_limit");
    obj.remove("recents_purge_creds");
    let s: Settings = serde_json::from_value(v).unwrap();
    assert_eq!(s.recents_limit, 50);
    assert!(s.recents_purge_creds);
}

#[test]
fn builtin_preset_new_fields_are_backfilled_on_load() {
    // 老配置里的内置预设(升级前写入)字段为空:载入后应补上扩展列与字典映射,
    // 否则 0.8.0 的包名列能力对老用户永远不生效。
    let mut s = Settings::default();
    // 模拟旧版:内置 logcat 预设存在但没有新字段
    for p in s.command_presets.iter_mut().filter(|p| p.builtin) {
        p.column_config_ids.clear();
        p.map_specs.clear();
    }
    // 用户自定义过某项(不该被覆盖)
    if let Some(p) = s
        .command_presets
        .iter_mut()
        .find(|p| p.id == "adb-logcat-all")
    {
        p.map_specs = vec![crate::command::MapSpec {
            key: "user-own".into(),
            argv: vec!["echo".into()],
        }];
    }

    backfill_builtin_preset_fields(&mut s);

    let all = s
        .command_presets
        .iter()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    assert_eq!(
        all.column_config_ids,
        vec![
            "builtin-logcat-pid".to_string(),
            "builtin-logcat-pkg".to_string(),
            "builtin-logcat-tag".to_string()
        ],
        "空字段应补上内置列引用"
    );
    assert_eq!(all.map_specs.len(), 1, "用户已自定义的不覆盖");
    assert_eq!(all.map_specs[0].key, "user-own");
}

#[test]
fn user_cleared_builtin_columns_are_not_backfilled() {
    // 用户在内置预设行内取消勾选全部列后,列表同样为空;若只看「为空就补」,
    // 升级补默认会把用户的选择灌回来。columns_customized 置位即不再干预。
    let mut s = Settings::default();
    let target = s
        .command_presets
        .iter_mut()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    target.column_config_ids.clear();
    target.columns_customized = true;

    backfill_builtin_preset_fields(&mut s);

    let all = s
        .command_presets
        .iter()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    assert!(
        all.column_config_ids.is_empty(),
        "用户清空并标记后不该被回灌默认列"
    );
    assert!(all.columns_customized, "标记应保持置位");
}

#[test]
fn customized_builtin_preset_keeps_user_columns() {
    // 用户在内置预设里只留了一个列:该选择应保留(不因列表非空而补,也不被清空)
    let mut s = Settings::default();
    let target = s
        .command_presets
        .iter_mut()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    target.column_config_ids = vec!["builtin-logcat-pid".into()];
    target.columns_customized = true;

    backfill_builtin_preset_fields(&mut s);

    let all = s
        .command_presets
        .iter()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    assert_eq!(
        all.column_config_ids,
        vec!["builtin-logcat-pid".to_string()]
    );
}

#[test]
fn builtin_column_configs_are_migrated_in() {
    // 旧配置没有 column_configs:载入时补内置列(否则预设引用的列找不到定义)
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("column_configs");
    let mut s: Settings = serde_json::from_value(v).unwrap();
    assert!(s.column_configs.is_empty(), "移除后从空开始");
    crate::columns::restore_builtin(&mut s.column_configs);
    assert!(s
        .column_configs
        .iter()
        .any(|c| c.id == "builtin-logcat-pkg"));
}

#[test]
fn legacy_settings_disable_global_logcat_config() {
    // 旧设置文件把 logcat 当全局默认启用:迁移后关闭,改由 logcat 命令标签自动启用
    let mut v = serde_json::to_value(Settings::default()).unwrap();
    v.as_object_mut().unwrap().remove("schema_version");
    let mut s: Settings = serde_json::from_value(v).unwrap();
    assert_eq!(s.schema_version, 0);
    for c in &mut s.configs {
        if c.id == "builtin-android-logcat" {
            c.enabled = true;
        }
    }
    assert!(migrate_schema(&mut s));
    assert_eq!(s.schema_version, 1);
    let logcat = s
        .configs
        .iter()
        .find(|c| c.id == "builtin-android-logcat")
        .unwrap();
    assert!(!logcat.enabled);
    // 再跑一次是幂等的
    assert!(!migrate_schema(&mut s));
}

#[test]
fn legacy_highlight_defaults_are_migrated() {
    // 紫罗兰旧默认对比不足 → 迁移;用户自选色保持不动
    let mut s = Settings {
        highlight_dark: "#4a3f7a".into(),
        highlight_light: "#e6ddff".into(),
        ..Settings::default()
    };
    migrate_highlight(&mut s);
    let d = Settings::default();
    assert_eq!(s.highlight_dark, d.highlight_dark);
    assert_eq!(s.highlight_light, d.highlight_light);

    s.highlight_dark = "#123456".into();
    s.highlight_light = "#fedcba".into();
    migrate_highlight(&mut s);
    assert_eq!(s.highlight_dark, "#123456");
    assert_eq!(s.highlight_light, "#fedcba");
}

#[test]
fn shortcuts_default_override_and_reset() {
    let mut s = Settings::default();
    assert_eq!(s.shortcut("new_tab"), "secondary+t");
    s.shortcuts
        .insert("new_tab".into(), "secondary+alt+t".into());
    assert_eq!(s.shortcut("new_tab"), "secondary+alt+t");
    s.shortcuts.remove("new_tab");
    assert_eq!(s.shortcut("new_tab"), "secondary+t");
}

#[test]
fn default_shortcuts_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for (a, _) in SHORTCUT_ACTIONS {
        assert!(seen.insert(default_shortcut(a)), "重复绑定: {a}");
    }
}
