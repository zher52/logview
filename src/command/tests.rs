// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn strip_column_ref_removes_refs_and_marks_customized() {
    // 删除扩展列时应从各预设剔除引用:命中项置 columns_customized(防升级回灌),
    // 未引用该项的预设保持不动(连标记也不置位)。
    let mut presets = builtin_presets();
    // 让「logcat 全部」引用一个待删列,并清掉自定义标记
    let some = presets
        .iter_mut()
        .find(|p| p.id == "adb-logcat-all")
        .unwrap();
    some.column_config_ids = vec!["builtin-logcat-pid".into(), "col-x".into()];
    some.columns_customized = false;

    let n = strip_column_ref(&mut presets, "col-x");
    assert_eq!(n, 1, "只有一个预设引用了 col-x");

    let all = find(&presets, "adb-logcat-all").unwrap();
    assert_eq!(
        all.column_config_ids,
        vec!["builtin-logcat-pid".to_string()]
    );
    assert!(all.columns_customized, "引用被改动后应置位");
    // 其它预设未被触碰
    let pkg = find(&presets, "adb-logcat-package").unwrap();
    assert!(pkg.column_config_ids.is_empty());
    assert!(!pkg.columns_customized, "无关预设不该被置位");
}

#[test]
fn strip_column_ref_noop_when_unreferenced() {
    let mut presets = builtin_presets();
    assert_eq!(strip_column_ref(&mut presets, "no-such-col"), 0);
}

#[test]
fn adb_all_omits_device_flag_when_empty() {
    let presets = builtin_presets();
    let p = find(&presets, "adb-logcat-all").unwrap();
    let pl = plan(p, &values(&[("serial", "")])).unwrap();
    assert_eq!(
        pl.argv,
        vec!["adb", "logcat", "-v", "threadtime"],
        "{:?}",
        pl.argv
    );
    let pl = plan(p, &values(&[("serial", "emulator-5554")])).unwrap();
    assert_eq!(
        pl.argv,
        vec!["adb", "-s", "emulator-5554", "logcat", "-v", "threadtime"]
    );
}

#[test]
fn adb_package_keeps_pid_placeholder_and_resolve() {
    let presets = builtin_presets();
    let p = find(&presets, "adb-logcat-package").unwrap();
    let vals = values(&[("package", "com.example.app"), ("serial", "")]);
    let pl = plan(p, &vals).unwrap();
    assert!(pl.argv.contains(&"${pid}".to_string()));
    assert_eq!(pl.resolve.len(), 1);
    assert_eq!(pl.resolve[0].key, "pid");
    assert_eq!(
        pl.resolve[0].argv,
        vec!["adb", "shell", "pidof", "-s", "com.example.app"]
    );
}

#[test]
fn required_field_is_reported() {
    let presets = builtin_presets();
    let p = find(&presets, "adb-logcat-package").unwrap();
    let err = plan(p, &values(&[("package", "  ")])).unwrap_err();
    assert!(err.contains("包名"), "{err}");
}

#[test]
fn split_argv_handles_quotes_and_escapes() {
    assert_eq!(
        split_argv("adb logcat -s 'My Tag'").unwrap(),
        vec!["adb", "logcat", "-s", "My Tag"]
    );
    assert_eq!(
        split_argv(r#"tail -F "/var/log/my app.log""#).unwrap(),
        vec!["tail", "-F", "/var/log/my app.log"]
    );
    assert_eq!(split_argv("a\\ b c").unwrap(), vec!["a b", "c"]);
    assert!(split_argv("echo 'unclosed").is_err());
    assert!(split_argv("   ").unwrap().is_empty());
}

#[test]
fn remote_tokens_are_quoted() {
    assert_eq!(shell_quote("nginx.service"), "nginx.service");
    assert_eq!(shell_quote("a b"), "'a b'");
    assert_eq!(shell_quote("it's"), r"'it'\''s'");
}

#[test]
fn argv_text_roundtrip_ignores_blank_lines() {
    let argv = vec![
        "tail".to_string(),
        "-F".to_string(),
        "my log.log".to_string(),
    ];
    assert_eq!(argv_to_text(&argv), "tail\n-F\nmy log.log");
    assert_eq!(argv_from_text("tail\n\n  -F \nmy log.log\n"), argv);
    assert!(argv_from_text("   \n\t\n").is_empty());
}

#[test]
fn custom_preset_validation() {
    let mut p = CommandPreset {
        id: "custom-1".into(),
        name: "mine".into(),
        local: true,
        ssh: false,
        argv: vec!["echo".into(), "hi".into()],
        fields: Vec::new(),
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: false,
        favorite: false,
        disabled: false,
        use_count: 0,
    };
    assert_eq!(validate(&p), Ok(()));
    p.name = "  ".into();
    assert_eq!(validate(&p), Err(PresetError::Name));
    p.name = "mine".into();
    p.argv.clear();
    assert_eq!(validate(&p), Err(PresetError::Argv));
    p.argv = vec!["echo".into()];
    p.local = false;
    assert_eq!(validate(&p), Err(PresetError::Scope));
}

#[test]
fn custom_ids_skip_existing() {
    let existing = vec![
        CommandPreset {
            id: "custom-1".into(),
            name: "a".into(),
            local: true,
            ssh: false,
            argv: vec!["a".into()],
            fields: Vec::new(),
            resolve: Vec::new(),
            level_config_id: None,
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        },
        CommandPreset {
            id: "custom-2".into(),
            name: "b".into(),
            local: true,
            ssh: false,
            argv: vec!["b".into()],
            fields: Vec::new(),
            resolve: Vec::new(),
            level_config_id: None,
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        },
    ];
    assert_eq!(next_custom_id(&existing), "custom-3");
}

#[test]
fn preset_field_suggest_is_optional_in_json() {
    // 旧配置没有 suggest:反序列化不能报错,回写也不能凭空多出字段
    let old: PresetField = serde_json::from_str(
        r#"{"key":"package","label":"包名","default":"","placeholder":"","optional":false}"#,
    )
    .unwrap();
    assert!(old.suggest.is_none());
    let json = serde_json::to_string(&old).unwrap();
    assert!(!json.contains("suggest"), "{json}");

    // 只写 argv 时,前缀与多选取默认值
    let minimal: SuggestSpec = serde_json::from_str(r#"{"argv":["echo"]}"#).unwrap();
    assert!(minimal.strip_prefix.is_empty() && !minimal.multi);

    let full: PresetField = serde_json::from_str(
        r#"{"key":"package","label":"包名","suggest":{"argv":["adb","shell","pm","list","packages"],"strip_prefix":"package:","multi":true}}"#,
    )
    .unwrap();
    let s = full.suggest.expect("应能读回候选命令");
    assert_eq!(s.strip_prefix, "package:");
    assert!(s.multi);
    assert_eq!(s.argv.len(), 5);
}

#[test]
fn display_hides_unresolved_placeholders() {
    let argv = vec![
        "adb".to_string(),
        "logcat".to_string(),
        "--pid".to_string(),
        "${pid}".to_string(),
    ];
    assert_eq!(display(&argv), "adb logcat --pid …");
}

#[test]
fn suggest_expands_without_device_flag_when_empty() {
    let presets = builtin_presets();
    let p = find(&presets, "adb-logcat-package").unwrap();
    let spec = p
        .fields
        .iter()
        .find(|f| f.key == "package")
        .and_then(|f| f.suggest.as_ref())
        .expect("包名字段应带候选命令");
    assert!(spec.multi);
    assert_eq!(spec.strip_prefix, "package:");
    assert_eq!(
        suggest_argv(spec, &values(&[("serial", "")])).unwrap(),
        vec!["adb", "shell", "pm", "list", "packages"]
    );
    assert_eq!(
        suggest_argv(spec, &values(&[("serial", "emulator-5554")])).unwrap(),
        vec![
            "adb",
            "-s",
            "emulator-5554",
            "shell",
            "pm",
            "list",
            "packages"
        ]
    );
}

#[test]
fn suggest_rejects_unresolved_placeholder() {
    let spec = SuggestSpec {
        argv: vec!["echo".into(), "${nope}".into()],
        strip_prefix: String::new(),
        multi: false,
    };
    let err = suggest_argv(&spec, &BTreeMap::new()).unwrap_err();
    assert!(err.contains("${nope}"), "{err}");
}

#[test]
fn candidates_strip_prefix_and_dedup() {
    let out = "package:com.b\npackage:com.a\npackage:com.a\n\n  package:com.c  \n";
    assert_eq!(
        parse_candidates(out, "package:"),
        vec!["com.a", "com.b", "com.c"]
    );
    // 前缀不匹配时保持原样
    assert_eq!(
        parse_candidates("x\napackage:y\n", "package:"),
        vec!["apackage:y", "x"]
    );
    // 不配前缀时只做去空白
    assert_eq!(parse_candidates(" b \n a\n", ""), vec!["a", "b"]);
}

#[test]
fn glob_matching() {
    assert!(glob_match("com.example.*", "com.example.app"));
    assert!(!glob_match("com.example.*", "org.example.app"));
    assert!(glob_match("com.?.app", "com.a.app"));
    assert!(!glob_match("com.?.app", "com.ab.app"));
    assert!(glob_match("*", "anything"));
    assert!(glob_match("com.*.app", "com.example.foo.app"));
    assert!(glob_match("COM.Example.*", "com.example.app"));
    // 全串匹配,不是前缀匹配
    assert!(!glob_match("com.example.app", "com.example.app.extra"));
    assert!(glob_match("com.example.app", "com.example.app"));
    assert!(has_glob("a*") && has_glob("a?") && !has_glob("abc"));
}

#[test]
fn candidate_filter_uses_glob_when_present() {
    let items: Vec<String> = ["com.a", "com.b", "org.c"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let names =
        |q: &str| -> Vec<String> { filter_candidates(&items, q).into_iter().cloned().collect() };
    assert_eq!(names(""), vec!["com.a", "com.b", "org.c"]);
    assert_eq!(names("COM."), vec!["com.a", "com.b"]);
    assert_eq!(names("com.*"), vec!["com.a", "com.b"]);
    assert_eq!(names("org."), vec!["org.c"]);
}

/// 构造测试预设(默认可用于两种目标)
fn preset(id: &str, local: bool, ssh: bool) -> CommandPreset {
    CommandPreset {
        id: id.into(),
        name: id.into(),
        local,
        ssh,
        argv: vec!["tail".into(), "-F".into(), "${path}".into()],
        fields: Vec::new(),
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: false,
        favorite: false,
        disabled: false,
        use_count: 0,
    }
}

#[test]
fn picker_presets_sorts_favorite_then_heat() {
    let mut a = preset("a", true, false);
    let mut b = preset("b", true, false);
    let mut c = preset("c", true, false);
    let d = preset("d", true, false);
    b.favorite = true;
    c.use_count = 5;
    a.use_count = 9;
    // 同热度保持原顺序:e/f 都没热度,e 在前
    let mut e = preset("e", true, false);
    e.use_count = 5;
    let all = [a, b, c, d, e];
    let list = picker_presets(&all, true);
    let ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
    // b(收藏) > a、c、e(热度 9>5>5,c/e 同热度保持原序) > d(0 次)
    assert_eq!(ids, vec!["b", "a", "c", "e", "d"]);
}

#[test]
fn picker_presets_filters_target_and_disabled() {
    let presets = vec![
        preset("local-only", true, false),
        preset("ssh-only", false, true),
        {
            let mut p = preset("off", true, true);
            p.disabled = true;
            p
        },
        preset("ok", true, true),
    ];
    let local: Vec<&str> = picker_presets(&presets, true)
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(local, vec!["local-only", "ok"]);
    let ssh: Vec<&str> = picker_presets(&presets, false)
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ssh, vec!["ssh-only", "ok"]);
}

#[test]
fn find_for_ignores_disabled_but_respects_target() {
    let presets = vec![{
        let mut p = preset("off", true, false);
        p.disabled = true;
        p
    }];
    // 禁用不影响按 id 查找(最近打开/重试仍可运行)
    assert!(find_for(&presets, true, "off").is_some());
    // 目标不匹配仍然拒绝
    assert!(find_for(&presets, false, "off").is_none());
    assert!(find_for(&presets, true, "missing").is_none());
}

#[test]
fn preset_new_fields_survive_roundtrip() {
    let mut p = preset("x", true, true);
    p.favorite = true;
    p.use_count = 3;
    // 序列化包含新字段
    let txt = serde_json::to_string(&p).unwrap();
    assert!(txt.contains("\"use_count\":3"));
    // 旧版设置文件没有这些字段:serde 默认值兜底
    let legacy = serde_json::json!({
        "id": "old", "name": "old", "argv": ["tail", "-F", "${path}"]
    });
    let old: CommandPreset = serde_json::from_value(legacy).unwrap();
    assert!(!old.favorite && !old.disabled && old.use_count == 0);
}
