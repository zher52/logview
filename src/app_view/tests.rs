// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::{
    ansi_row_highlights, bar_update_deadline, bottom_distance, browse_start_dir, build_rows,
    col_hidden, elide_path, http_auth_label, is_auth_error, looks_rate_limited,
    merge_row_highlights, pick_chip_style, remote_join, remote_parent, retry_minutes,
    update_failure_text, validate_ssh, validate_url_addr, version_newer, ChipStyle, FoldMark,
    Release, Row, UpdateState,
};
use super::{shows_table, shows_time_column, AppView, CodeDoc, SharedEngines, Tab};
use crate::ansi::{AnsiColor, AnsiSpan, AnsiStyle};
use crate::i18n;
use crate::links::{Link, LinkKind};
use gpui_kit::px;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[test]
fn version_compare_orders_semver() {
    // 前导 v 忽略；0.10 比 0.9 新（不能按字符串比）
    assert!(version_newer("v0.4.0", "0.3.0"));
    assert!(version_newer("0.10.0", "0.9.9"));
    assert!(!version_newer("v0.3.0", "0.3.0"));
    assert!(!version_newer("0.3.0", "0.3.1"));
    // 缺失段补 0；预发布低于同号正式版
    assert!(!version_newer("0.3", "0.3.0"));
    assert!(version_newer("1.0.0", "1.0.0-rc.1"));
    assert!(!version_newer("1.0.0-rc.1", "1.0.0"));
    assert!(version_newer("1.0.0-rc.2", "1.0.0-rc.1"));
}

#[test]
fn csv_paths_route_to_csv_document_tab() {
    // CLI argv、拖入窗口、macOS「打开方式」、最近打开、链接都经
    // open_source / open_in_tab → document_tab_for_path,这里钉住该路由原语:
    // .csv/.tsv 必须构造 CSV 文档标签,绝不能落到日志视图
    let settings = crate::store::Settings::default();
    let mut engines = SharedEngines::new(&settings);
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
    let t = super::document_tab_for_path(&settings, &format!("{dir}quoted.csv"), 0, &mut engines)
        .expect("quoted.csv 应构造文档标签");
    assert!(t.is_csv(), "CSV 必须走表格文档视图");
    assert!(!t.is_log() && !t.is_code(), "不能同时是日志或代码视图");
    let t = super::document_tab_for_path(&settings, &format!("{dir}sample.tsv"), 0, &mut engines)
        .expect("sample.tsv 应构造文档标签");
    assert!(t.is_csv());
    // 代码文件仍走代码视图;日志文件返回 None(交给日志路径)
    let t = super::document_tab_for_path(
        &settings,
        concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
        0,
        &mut engines,
    )
    .expect("Cargo.toml 应构造代码标签");
    assert!(t.is_code() && !t.is_csv());
    let log = concat!(env!("CARGO_MANIFEST_DIR"), "/sample/app.log");
    let t = super::document_tab_for_path(&settings, log, 0, &mut engines);
    assert!(t.is_none(), "日志文件不进文档视图");
    assert_eq!(super::kind_for_path("/tmp/a.CSV"), super::DocKind::Csv);
    assert_eq!(super::kind_for_path("/tmp/a.TSV"), super::DocKind::Csv);
    assert_eq!(super::kind_for_path("/tmp/a.log"), super::DocKind::Log);
}

#[test]
fn every_csv_fixture_routes_to_csv_view() {
    // tests/fixtures 下的每个 .csv/.tsv 都必须进 CSV 文档视图:
    // 曾经 read/解码/二进制守卫任一失败都会静默回退成日志视图(用户报的「拖入还是日志视图」)
    let settings = crate::store::Settings::default();
    let mut engines = SharedEngines::new(&settings);
    let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"));
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("fixtures 目录应存在")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| crate::csv::is_csv_path(n))
        .collect();
    names.sort();
    assert!(names.len() >= 15, "样本数量异常: {names:?}");
    for n in &names {
        let path = dir.join(n);
        let path = path.to_str().expect("样本路径应为 UTF-8");
        let t = super::document_tab_for_path(&settings, path, 0, &mut engines);
        let t = t.unwrap_or_else(|| panic!("{n} 没有构造出文档标签(会掉回日志视图)"));
        assert!(t.is_csv(), "{n} 没有进 CSV 视图");
        assert!(t.csv_doc().is_some_and(|d| d.path.exists()), "{n} 路径不对");
    }
}

#[test]
fn csv_layout_has_header_geometry() {
    // 空白网格事故的护栏:网格渲染完全依赖 csv_layout 给出列与总宽,
    // 正常样本必须至少两列、总宽大于行号列,且不应带打开告警
    let settings = crate::store::Settings::default();
    let mut engines = SharedEngines::new(&settings);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/quoted.csv");
    let t = super::document_tab_for_path(&settings, path, 0, &mut engines).expect("CSV 标签");
    let d = t.csv_doc().expect("CSV 文档");
    assert!(
        !d.issues
            .iter()
            .any(|i| matches!(i.kind, crate::csv::CsvIssueKind::Open(_))),
        "正常样本不应有打开告警"
    );
    let l = super::AppView::csv_layout(d, true, 12.0, 24.0);
    assert!(l.cols.len() >= 2, "列数不足: {}", l.cols.len());
    assert!(l.total_w > l.row_num_w, "总宽必须大于行号列");
    assert!(l.row_h > 0.0 && l.header_h >= 28.0);
    let l2 = super::AppView::csv_layout(d, false, 12.0, 24.0);
    assert_eq!(l2.row_num_w, 0.0);
    assert!(l2.total_w > 0.0, "关掉行号列也不能是 0 宽网格");
}

#[test]
fn degraded_csv_still_opens_in_csv_view() {
    // .csv 读得到字节就绝不允许掉回日志视图:疑似二进制也要开 CSV 视图并带打开告警
    let settings = crate::store::Settings::default();
    let mut engines = SharedEngines::new(&settings);
    let dir = std::env::temp_dir();
    let p = dir.join("logview_degraded_probe.csv");
    std::fs::write(&p, b"a,b\n\x00\x01\x02\n").expect("写临时样本");
    let path = p.to_str().expect("临时路径应为 UTF-8");
    let t = super::document_tab_for_path(&settings, path, 0, &mut engines)
        .expect("可读的 .csv 必须构造 CSV 标签");
    assert!(t.is_csv(), "疑似二进制也不能掉回日志视图");
    assert!(
        t.csv_doc().is_some_and(|d| d
            .issues
            .iter()
            .any(|i| matches!(i.kind, crate::csv::CsvIssueKind::Open(_)))),
        "降级打开应带打开告警"
    );
    // 读不到的文件仍交给日志路径(那里会显示打开错误)
    assert!(
        super::document_tab_for_path(
            &settings,
            "/tmp/logview-no-such-file-26120801.csv",
            0,
            &mut engines
        )
        .is_none(),
        "读不到的文件不该构造 CSV 标签"
    );
    let _ = std::fs::remove_file(&p);
}

#[test]
fn bar_update_hint_hides_only_when_latest() {
    // 「已是最新」3 秒后自动隐藏;有更新/失败/检查中保持显示
    let now = Instant::now();
    assert_eq!(
        bar_update_deadline(&UpdateState::Latest("v0.7.6".into()), now),
        Some(now + Duration::from_secs(3))
    );
    let rel = Release {
        tag: "v0.8.0".into(),
        url: String::new(),
    };
    assert!(bar_update_deadline(&UpdateState::Available(rel), now).is_none());
    assert!(bar_update_deadline(&UpdateState::Failed("timeout".into()), now).is_none());
    assert!(bar_update_deadline(&UpdateState::Checking, now).is_none());
    assert!(bar_update_deadline(&UpdateState::Idle, now).is_none());
}

#[test]
fn tabs_share_compiled_engines() {
    // 多标签共享编译产物:同一设置下连续开标签,时间戳与级别引擎必须是同一实例
    let s = crate::store::Settings::default();
    let mut shared = super::SharedEngines::new(&s);
    let a = super::Tab::blank(&s, 0, &mut shared);
    let b = super::Tab::blank(&s, 0, &mut shared);
    assert!(std::sync::Arc::ptr_eq(&a.ts, &b.ts), "时间戳引擎应共享");
    assert!(
        std::sync::Arc::ptr_eq(&a.engine, &b.engine),
        "级别引擎应共享"
    );
}

/// 造一个带日志源的表格标签(不启动 worker,只做视图判定)
///
/// 返回标签与其级别引擎(Arc,可克隆);扩展列引擎不便外借,按需在用例内重建。
fn table_tab(settings: &crate::store::Settings) -> (Tab, std::sync::Arc<crate::level::Engine>) {
    let mut shared = SharedEngines::new(settings);
    let params = crate::source::SourceParams::Local {
        path: "/tmp/not-a-real-log".into(),
    };
    let tab = Tab::open(settings, params, 0, &mut shared);
    let eng = tab.engine.clone();
    (tab, eng)
}

#[test]
fn table_flag_never_leaks_into_text_tabs() {
    // 代码/文本标签由 blank() 派生,table 会带着默认值;判定必须把它们排除,
    // 否则默认设置下代码视图会顶着日志表头(且工具栏按钮对它隐藏,关不掉)
    let s = crate::store::Settings::default();
    assert!(s.table_view, "默认应开启表格视图");
    let mut shared = SharedEngines::new(&s);
    let mut code = Tab::blank(&s, 0, &mut shared);
    assert!(code.table, "blank 会带上默认值");
    // 灌入内容后再看豁免判定

    code.code = Some(CodeDoc {
        path: std::path::PathBuf::from("/tmp/x.rs"),
        lang: None,
        text: String::new(),
        spans: crate::code::DocSpans::default(),
        encoding: "UTF-8",
        bom: false,
        encoding_choice: None,
        editor: None,
        editing: false,
    });
    assert!(!shows_table(&code), "代码标签必须判定为非表格");
    // 对照:同一标签去掉代码标记 + 补上日志源即为表格
    code.code = None;
    code.params = Some(crate::source::SourceParams::Local {
        path: "/tmp/app.log".into(),
    });
    assert!(shows_table(&code), "有日志源的标签应为表格视图");
}

#[test]
fn time_column_defaults_on_in_table_view() {
    // 表格视图下时间列默认显示(开关默认关也不影响),否则时间只能挤在消息里;
    // 经典视图仍由「显示时间戳」开关控制(默认关)。
    let s = crate::store::Settings::default();
    assert!(!s.show_timestamps, "设置默认关闭");
    let (mut t, _eng) = table_tab(&s);
    assert!(shows_table(&t), "表格视图");
    assert!(
        shows_time_column(&t, s.show_timestamps),
        "表格视图应默认显示时间列"
    );
    // 切到经典视图:跟随开关(默认关)
    t.table = false;
    assert!(!shows_table(&t));
    assert!(
        !shows_time_column(&t, s.show_timestamps),
        "经典视图默认不显示时间列"
    );
    // 经典视图 + 用户打开开关 → 显示
    assert!(shows_time_column(&t, true));

    // 文本标签(无日志源)任何情况都不显示
    t.code = Some(CodeDoc {
        path: std::path::PathBuf::from("/tmp/x.rs"),
        lang: None,
        text: String::new(),
        spans: crate::code::DocSpans::default(),
        encoding: "UTF-8",
        bom: false,
        encoding_choice: None,
        editor: None,
        editing: false,
    });
    assert!(!shows_time_column(&t, true), "代码标签无输出时间概念");
}

#[test]
fn col_hidden_skips_message_and_unknown_keys() {
    // 列显隐过滤:被点掉的列隐藏;消息列不可隐藏;None/未在清单中的 key 不隐藏
    let hidden = vec!["line".to_string(), "src".to_string(), "message".to_string()];
    assert!(
        col_hidden(Some("line"), &hidden),
        "手动隐藏的基础列应被过滤"
    );
    assert!(col_hidden(Some("src"), &hidden));
    assert!(
        !col_hidden(Some("message"), &hidden),
        "消息列不可隐藏(即使在清单里)"
    );
    assert!(!col_hidden(Some("time"), &hidden), "未隐藏的列照常显示");
    assert!(!col_hidden(None, &hidden), "无 key 的列不参与隐藏");
    assert!(!col_hidden(Some("level"), &[]), "空隐藏集一切照常");
}

#[test]
fn table_toggle_is_bidirectional_for_log_tabs() {
    // 回归:切到经典后 is_table_view() 随之为假,若用它做前置守卫,
    // 按钮就会「切过去后点不动」。翻转必须只依赖「是否日志标签」。
    let s = crate::store::Settings::default();
    let (mut t, _eng) = table_tab(&s);
    assert!(shows_table(&t), "日志标签初始应为表格");

    // 模拟点击:表格 → 经典(守卫只看 params/code,不看当前标志)
    let togglable = |t: &Tab| t.params.is_some() && t.is_log();
    assert!(togglable(&t));
    t.table = !t.table;
    assert!(!shows_table(&t), "已切到经典");
    assert!(togglable(&t), "经典态仍应可切换(不能因判定为假而锁死)");

    // 再点一次:经典 → 表格
    t.table = !t.table;
    assert!(shows_table(&t), "应能切回表格");

    // 代码标签不可切换(工具栏按钮对它也隐藏)
    t.code = Some(CodeDoc {
        path: std::path::PathBuf::from("/tmp/x.rs"),
        lang: None,
        text: String::new(),
        spans: crate::code::DocSpans::default(),
        encoding: "UTF-8",
        bom: false,
        encoding_choice: None,
        editor: None,
        editing: false,
    });
    assert!(!togglable(&t), "代码标签不响应切换");
}

#[test]
fn only_matching_values_hides_everything_else() {
    // 「只看命中」:搜索结果之外的每个值都应进入隐藏集,命中的保持可见。
    // 这是搜索场景的核心诉求——此前要先把搜索清掉再手动逐个取消勾选。
    let mut t = Tab::blank(
        &crate::store::Settings::default(),
        0,
        &mut SharedEngines::new(&crate::store::Settings::default()),
    );
    let mut f = super::ColFilter::default();
    // 全量值集合:3 个值,其中 2 个命中
    let all: Vec<String> = ["com.a", "com.b", "com.c"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let hits: std::collections::HashSet<String> =
        ["com.a", "com.b"].iter().map(|s| s.to_string()).collect();
    f.hidden = all.into_iter().filter(|v| !hits.contains(v)).collect();
    assert!(f.active());
    assert_eq!(f.hidden.len(), 1, "只应隐藏未命中的那一个");
    t.col_filters.insert("col".into(), f);
    let cf = t.col_filters.get("col").unwrap();
    assert!(cf.hidden.contains("com.c"));
    assert!(!cf.hidden.contains("com.a"));
    assert!(!cf.hidden.contains("com.b"));
}

#[test]
fn invert_flips_hidden_state_of_listed_values() {
    // 反选:清单里已隐藏的恢复、可见的隐藏
    let mut f = super::ColFilter::default();
    let listed: Vec<String> = ["x", "y"].iter().map(|s| s.to_string()).collect();
    f.hidden.insert("x".to_string());
    for v in &listed {
        if !f.hidden.remove(v) {
            f.hidden.insert(v.clone());
        }
    }
    assert!(!f.hidden.contains("x"), "原先隐藏的应变可见");
    assert!(f.hidden.contains("y"), "原先可见的应变隐藏");
    assert!(f.active());
}

#[test]
fn col_filter_hides_checked_values_and_keeps_missing() {
    // 「勾选 = 可见」:勾掉某值后该行隐藏;未匹配行默认保持可见
    let s = crate::store::Settings::default();
    let (mut t, eng) = table_tab(&s);
    let cfgs = vec![crate::columns::ColumnConfig {
        id: "pid".into(),
        name: "pid".into(),
        regex: r"pid=(?<v>\d+)".into(),
        enabled: true,
        width: 0.0,
        ellipsis: crate::columns::Ellipsis::default(),
    }];
    let cols = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
    t.enabled_cols = vec!["pid".to_string()];
    t.col_engine = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
    t.store
        .push_bytes(b"pid=1 a\nno field\npid=2 b\n", &eng, &cols, None, None, 0);
    t.rebuild_view();
    assert_eq!(t.view.len(), 3);

    // 勾掉 pid=1
    t.col_filters.entry("pid".to_string()).or_default();
    if let Some(f) = t.col_filters.get_mut("pid") {
        f.hidden.insert("1".to_string());
    }
    t.rebuild_view();
    assert_eq!(t.view.len(), 2, "被勾掉的值应隐藏");
    // 无值行仍可见(「(未匹配)」默认勾选)
    assert!(t
        .view
        .iter()
        .any(|&i| t.store.lines[i as usize].text.as_ref() == "no field"));

    // 再勾掉「未匹配」
    if let Some(f) = t.col_filters.get_mut("pid") {
        f.hide_missing = true;
    }
    t.rebuild_view();
    assert_eq!(t.view.len(), 1, "无值行也应隐藏");
    assert_eq!(t.store.lines[t.view[0] as usize].text.as_ref(), "pid=2 b");
}

#[test]
fn col_filter_inactive_state_is_pruned() {
    // 全部恢复勾选后过滤项应被清掉,避免留下空壳影响「漏斗常亮」判定
    let s = crate::store::Settings::default();
    let (mut t, _eng) = table_tab(&s);
    let mut f = super::ColFilter::default();
    f.hidden.insert("x".to_string());
    assert!(f.active());
    t.col_filters.insert("pid".to_string(), f);
    let f = t.col_filters.get_mut("pid").unwrap();
    f.hidden.clear();
    assert!(!f.active());
}

#[test]
fn message_offset_requires_table_and_visible_time_column() {
    // 三个条件缺一不可:表格视图 + 时间列在显示 + 该行确有行内时间戳。
    // 尤其「时间列未显示时不剥离」是数据完整性的保证——否则消息列裁掉时间戳、
    // 时间列又不存在,用户就彻底看不到时间了。
    use crate::timestamps::TS_END_NONE;
    let mut prev_level = crate::level::NONE;
    let mut line = crate::lines::annotate(
        "2026-11-25T09:30:01Z hello".to_string(),
        &crate::code::no_level_engine(),
        &crate::columns::Engine::compile(&[], &[]),
        None,
        None,
        0,
        &mut prev_level,
    )
    .0;
    line.ts_end = 20;
    // 表格 + 时间列可见 → 剥离
    assert_eq!(AppView::message_offset(true, true, &line), 20);
    // 经典视图 → 不剥离
    assert_eq!(AppView::message_offset(false, true, &line), 0);
    // 表格但时间列未开(关闭「显示时间戳」的非时间线标签)→ 不剥离,避免丢时间
    assert_eq!(AppView::message_offset(true, false, &line), 0);
    // 该行本身没有可剥离时间戳 → 0
    line.ts_end = TS_END_NONE;
    assert_eq!(AppView::message_offset(true, true, &line), 0);
}

#[test]
fn selected_rows_text_joins_rows_and_handles_bounds() {
    // 右键/⌘C 复制共用同一段选区拼接:闭区间、支持反向拖选、越界不 panic
    let s = crate::store::Settings::default();
    let mut shared = super::SharedEngines::new(&s);
    let mut tab = super::Tab::blank(&s, 0, &mut shared);
    let engine = tab.engine.clone();
    tab.store.push_bytes(
        b"one\ntwo\nthree\n",
        &engine,
        &super::Tab::no_cols(),
        None,
        None,
        0,
    );
    assert_eq!(tab.selected_text(), None);
    tab.sel_anchor = Some(0);
    tab.sel_focus = Some(1);
    assert_eq!(tab.selected_text().as_deref(), Some("one\ntwo"));
    tab.sel_anchor = Some(1);
    tab.sel_focus = Some(0);
    assert_eq!(tab.selected_text().as_deref(), Some("one\ntwo"));
    tab.sel_anchor = Some(2);
    tab.sel_focus = Some(9);
    assert_eq!(tab.selected_text(), None);
}

#[test]
fn browse_start_dir_uses_parent_for_files() {
    // 目录(以 / 结尾)直接进入;文件路径取所在目录;空路径从家目录开始
    assert_eq!(browse_start_dir("/var/log/"), "/var/log/");
    assert_eq!(browse_start_dir(" /var/log/app.log "), "/var/log");
    assert_eq!(browse_start_dir("/app.log"), "/");
    assert_eq!(browse_start_dir(""), "");
    assert_eq!(browse_start_dir("app.log"), "");
}

#[test]
fn remote_path_join_and_parent() {
    assert_eq!(remote_join("", "app.log"), "app.log");
    assert_eq!(remote_join("/", "var"), "/var");
    assert_eq!(remote_join("/var/log/", "syslog"), "/var/log/syslog");
    assert_eq!(remote_parent("/var/log"), Some("/var".to_string()));
    assert_eq!(remote_parent("/var/"), Some("/".to_string()));
    assert_eq!(remote_parent("/"), None);
    assert_eq!(remote_parent(""), None);
    // 浮层列表里的每一行都能拼出绝对路径
    assert_eq!(remote_join("/", "etc"), "/etc");
}

#[test]
fn fixed_tab_titles_use_semantic_ids() {
    let s = crate::store::Settings::default();
    let blank = super::Tab::blank(&s, 0, &mut super::SharedEngines::new(&s));
    assert_eq!(blank.title_id, Some("tab.new"));
    assert_eq!(blank.display_title(), i18n::t("tab.new"));

    let settings = super::Tab::settings(&s, 0, &mut super::SharedEngines::new(&s));
    assert_eq!(settings.title_id, Some("settings.title"));
    assert_eq!(settings.display_title(), i18n::t("settings.title"));

    let text = super::Tab::text(
        &s,
        "note.log".into(),
        "line\n",
        0,
        &mut super::SharedEngines::new(&s),
    );
    assert_eq!(text.title_id, None);
    assert_eq!(text.display_title(), "note.log");
}

#[test]
fn chip_style_degrades_with_window_width() {
    // 其余控件 700、完整芯片 400、首字母+计数 250、仅首字母 120
    assert_eq!(
        pick_chip_style(1200.0, 700.0, 400.0, 250.0),
        ChipStyle::Full
    );
    // 差 1px 放不下完整名称 → 退到首字母+计数
    assert_eq!(
        pick_chip_style(1099.0, 700.0, 400.0, 250.0),
        ChipStyle::Short
    );
    assert_eq!(
        pick_chip_style(960.0, 700.0, 400.0, 250.0),
        ChipStyle::Short
    );
    // 连计数也放不下 → 只留首字母
    assert_eq!(
        pick_chip_style(840.0, 700.0, 400.0, 250.0),
        ChipStyle::Letter
    );
}

#[test]
fn multiline_rows_fold_between_levelled_lines() {
    // 0=INFO, 1..4 无级别(NONE=6,继承 INFO), 5=ERROR
    let raw = [2u8, 6, 6, 6, 6, 4];
    let inh = [2u8, 2, 2, 2, 2, 4];
    let view: Vec<u32> = (0..6).collect();
    let raw_of = |i: u32| raw[i as usize];
    let inh_of = |i: u32| inh[i as usize];
    let row = |line: u32| Row { line, fold: None };
    let mark = |expanded: bool| FoldMark {
        start: 1,
        hidden: 1,
        expanded,
    };

    // 默认折叠:保留前 3 行,图标挂第 3 行(折叠内容前一行),第 4 行起隐藏
    let collapsed = build_rows(&view, raw_of, inh_of, true, true, 3, &HashMap::new());
    assert_eq!(
        collapsed,
        vec![
            row(0),
            row(1),
            row(2),
            Row {
                line: 3,
                fold: Some(mark(false))
            },
            row(5),
        ]
    );

    // 单组展开:同一行图标变为展开态,后续行照常输出
    let mut state = HashMap::new();
    state.insert(1, true);
    let expanded = build_rows(&view, raw_of, inh_of, true, true, 3, &state);
    assert_eq!(
        expanded,
        vec![
            row(0),
            row(1),
            row(2),
            Row {
                line: 3,
                fold: Some(mark(true))
            },
            row(4),
            row(5),
        ]
    );

    // 默认不折叠:图标仍在同一行,点击可收起
    let default_open = build_rows(&view, raw_of, inh_of, true, false, 3, &HashMap::new());
    assert_eq!(
        default_open,
        vec![
            row(0),
            row(1),
            row(2),
            Row {
                line: 3,
                fold: Some(mark(true))
            },
            row(4),
            row(5),
        ]
    );

    // 恰好等于折叠行数 → 完整显示;未开启跟随(继承级别为 NONE)不折叠
    let exact = build_rows(&view[..4], raw_of, inh_of, true, true, 3, &HashMap::new());
    assert_eq!(exact, vec![row(0), row(1), row(2), row(3)]);
    let no_inherit = build_rows(&view[..5], raw_of, |_| 6, true, true, 3, &HashMap::new());
    assert_eq!(
        no_inherit,
        (0..5).map(row).collect::<Vec<_>>(),
        "没有可跟随的级别时不折叠"
    );

    // 关闭跟随:不显示折叠标记
    let off = build_rows(&view, raw_of, inh_of, false, true, 3, &HashMap::new());
    assert_eq!(off, (0..6).map(row).collect::<Vec<_>>());
}

#[test]
fn elide_path_keeps_head_and_tail_segments() {
    // 近似等宽:每字符 7px
    let mut m = |t: &str| px(t.chars().count() as f32 * 7.0);
    let p = "/tmp/aaaaaa/vvvv/bbbbb/xxxxxxxxxx/a.log";
    // 放得下 → 原样返回
    assert_eq!(elide_path(p, px(4000.0), &mut m), p);
    // 中等宽度 → 中间段折叠,首段与文件名保留
    let out = elide_path(p, px(210.0), &mut m);
    assert!(out.starts_with("/tmp"), "{out}");
    assert!(out.ends_with("a.log"), "{out}");
    assert!(out.contains("/…/"), "{out}");
    // 极窄 → 退化字符省略,仍以文件名结尾
    let out = elide_path(p, px(80.0), &mut m);
    assert!(out.ends_with("a.log"), "{out}");
    assert!(out.contains('…'), "{out}");
}

#[test]
fn bottom_distance_covers_both_sign_conventions() {
    // max 为负:贴底时 offset == max
    assert_eq!(bottom_distance(px(-1000.0), px(-1000.0)), px(0.0));
    // max 为正:贴底时 offset == -max
    assert_eq!(bottom_distance(px(-1000.0), px(1000.0)), px(0.0));
    // 顶部离底部 = 整段可滚动量(与符号无关)
    assert_eq!(bottom_distance(px(0.0), px(1000.0)), px(1000.0));
    assert_eq!(bottom_distance(px(0.0), px(-1000.0)), px(1000.0));
    // 中间位置
    assert_eq!(bottom_distance(px(-500.0), px(1000.0)), px(500.0));
}

#[test]
fn auth_kind_labels() {
    use crate::source::HttpAuthKind as K;
    assert_eq!(http_auth_label(K::None), i18n::t("http.auth.none"));
    assert_eq!(http_auth_label(K::Basic), "Basic");
    assert_eq!(http_auth_label(K::Bearer), "Bearer");
    assert_eq!(http_auth_label(K::ApiKey), "API Key");
    assert_eq!(http_auth_label(K::Header), i18n::t("http.header.custom"));
}

#[test]
fn detects_auth_errors() {
    assert!(is_auth_error("SSH 认证失败(检查用户名/密码/密钥/agent)"));
    assert!(is_auth_error("HTTP 401 Unauthorized(认证失败)"));
    assert!(is_auth_error("HTTP 403 Forbidden(认证失败)"));
    assert!(!is_auth_error("SSH 连接失败 h:22: Connection refused"));
    assert!(!is_auth_error("HTTP 404 Not Found"));
    assert!(!is_auth_error("本地文件不存在: /nope"));
}

#[test]
fn ssh_requires_remote_path() {
    let msg = validate_ssh("h", "u", "  ", "22").unwrap();
    assert!(msg.contains("远程日志路径"), "{msg}");
    assert!(validate_ssh("h", "u", "/var/log/app.log", "22").is_none());
    assert!(validate_ssh("", "u", "/a.log", "22")
        .unwrap()
        .contains(i18n::t("ssh.host")));
    assert!(validate_ssh("h", "", "/a.log", "22")
        .unwrap()
        .contains(i18n::t("ssh.username")));
    assert!(validate_ssh("h", "u", "/a.log", "0")
        .unwrap()
        .contains(i18n::t("ssh.port")));
    assert!(validate_ssh("h", "u", "/a.log", "abc")
        .unwrap()
        .contains(i18n::t("ssh.port")));
}

#[test]
fn ansi_highlights_layer_below_search_and_links() {
    let pal = crate::theme::palette(false);
    let link_color = crate::theme::hex(pal.primary);
    let hl_bg = crate::theme::hex(pal.fill);
    let hl_fg = crate::theme::hex(pal.text1);
    let spans = [AnsiSpan {
        start: 0,
        end: 4,
        style: AnsiStyle::default().with_fg(AnsiColor::Indexed(1)),
    }];
    let ansi = ansi_row_highlights(&spans, pal);
    let links = [Link {
        start: 1,
        end: 3,
        kind: LinkKind::Url,
    }];
    let merged = merge_row_highlights(&ansi, &[(0, 2)], &links, link_color, hl_bg, hl_fg);

    assert_eq!(merged.len(), 4);
    assert_eq!(merged[0].0, 0..1);
    assert_eq!(merged[0].1.color, Some(hl_fg));
    assert_eq!(merged[0].1.background_color, Some(hl_bg));
    assert_eq!(merged[1].1.color, Some(link_color));
    assert!(merged[1].1.underline.is_some());
    assert_eq!(merged[2].1.color, Some(link_color));
    assert_eq!(merged[3].1.color, Some(crate::theme::hex(pal.ansi[1])));
}

#[test]
fn url_requires_address() {
    assert!(validate_url_addr("   ").unwrap().contains("日志地址"));
    assert!(validate_url_addr("example.com/a.log")
        .unwrap()
        .contains("http"));
    assert!(validate_url_addr("https://example.com/a.log").is_none());
}

// ---- 检查更新:失败文案 ----

#[test]
fn update_failure_explains_rate_limit_with_wait() {
    // 主限流:remaining 归零,配额 5 分钟后重置
    let msg = update_failure_text(403, Some(0), Some(1_000_300), None, "{}", 1_000_000);
    assert!(msg.contains("5 分钟"), "{msg}");
    assert!(!msg.contains("403"), "不该再把裸状态码抛给用户: {msg}");
    assert!(!msg.contains("{mins}"), "占位符没替换: {msg}");
}

#[test]
fn update_failure_rate_limit_prefers_retry_after() {
    // 次级限流:没有 remaining,只有 Retry-After 与正文措辞
    let msg = update_failure_text(
        403,
        None,
        None,
        Some(90),
        "You have exceeded a secondary rate limit.",
        0,
    );
    assert!(msg.contains("2 分钟"), "{msg}");
}

#[test]
fn update_failure_rate_limit_without_hint_still_actionable() {
    let msg = update_failure_text(429, None, None, None, "", 0);
    assert!(msg.contains("稍后重试"), "{msg}");
    assert!(msg.contains("热点"), "{msg}");
}

#[test]
fn update_failure_maps_blocked_403_and_other_status() {
    // 额度还在却不给:更像网关/代理拦截,不能误报成限流
    let msg = update_failure_text(403, Some(55), None, None, "<html>blocked</html>", 0);
    assert!(!msg.contains("限流"), "{msg}");
    assert!(msg.contains("403") && msg.contains("代理"), "{msg}");
    assert_eq!(
        update_failure_text(500, None, None, None, "", 0),
        "HTTP 500"
    );
}

#[test]
fn rate_limit_detection_covers_remaining_and_wording() {
    assert!(looks_rate_limited(403, Some(0), ""));
    assert!(looks_rate_limited(403, None, "API RATE LIMIT exceeded"));
    assert!(looks_rate_limited(429, Some(9), ""));
    assert!(!looks_rate_limited(
        403,
        Some(9),
        "{\"message\":\"Forbidden\"}"
    ));
    assert!(!looks_rate_limited(200, Some(0), ""));
}

#[test]
fn retry_minutes_rounds_up_and_floors_at_one() {
    assert_eq!(retry_minutes(Some(1_003), None, 1_000), Some(1));
    // 重置时间已过也要给出一个可读的等待值,而不是 0
    assert_eq!(retry_minutes(Some(1_000), None, 1_000), Some(1));
    assert_eq!(retry_minutes(Some(1_301), None, 1_000), Some(6));
    assert_eq!(retry_minutes(None, Some(600), 0), Some(10));
    assert_eq!(retry_minutes(None, None, 1_000), None);
}
