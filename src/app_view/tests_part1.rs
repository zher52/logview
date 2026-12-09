// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// app_view 单元测试(第一部分)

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
fn estimate_row_height_counts_hard_newlines() {
    // CSV 引号字段里的 \n 是硬换行:一段文本出现 n 个 \n 就必须按 n+1 行算高。
    // 修复前它不占宽度也不换行,行高按 1 行算,换行视图里第二行被裁掉。
    let (w, cw, rh) = (1000.0, 6.0, 24.0);
    assert_eq!(estimate_row_height("abc", w, cw, rh), 24.0);
    assert_eq!(estimate_row_height("abc\ndef", w, cw, rh), 48.0);
    assert_eq!(estimate_row_height("a\nb\nc\nd", w, cw, rh), 96.0);
    // 硬换行与软折行叠加:窄列宽下第 2 行自身还要再折一行
    assert_eq!(estimate_row_height("abcdefgh\ni", 30.0, 6.0, rh), 72.0);
    // 无效宽度保护不变(宽/字宽不足时按单行返回)
    assert_eq!(estimate_row_height("abc\ndef", 0.0, cw, rh), 24.0);
    assert_eq!(estimate_row_height("abc\ndef", w, 0.0, rh), 24.0);
}

#[test]
fn csv_wrapped_row_height_covers_multiline_cells() {
    // 护栏:换行打开时含内嵌换行字段的行高必须按行数增长,且行内渲染给的是
    // 同一段原文——只加高不给文本,第二行永远看不到(用户报的现象)。
    let settings = crate::store::Settings::default();
    let mut engines = SharedEngines::new(&settings);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/quoted.csv");
    let t = super::document_tab_for_path(&settings, path, 0, &mut engines).expect("CSV 标签");
    let d = t.csv_doc().expect("CSV 文档");
    let (row, col) = (0..d.row_count())
        .flat_map(|r| (0..d.column_count()).map(move |c| (r, c)))
        .find(|(r, c)| d.cell(*r, *c).contains('\n'))
        .expect("样本 quoted.csv 应含内嵌换行字段");
    let raw = d.cell(row, col);
    let l = super::AppView::csv_layout(d, true, 12.0, 24.0);
    assert_eq!(
        super::AppView::csv_row_height(d, row, &l, false),
        l.row_h,
        "不换行时行高固定"
    );
    assert!(
        super::AppView::csv_row_height(d, row, &l, true) >= l.row_h * 2.0,
        "含内嵌换行的字段换行后至少要两行高"
    );
    // 换行:渲染原文(含 \n,交给文本布局折行);不换行:只渲染首行 + ⏎ 标记
    assert_eq!(super::csv_grid::csv_cell_display_text(raw, true), raw);
    assert_eq!(
        super::csv_grid::csv_cell_display_text(raw, false),
        format!("{} ⏎", raw.split('\n').next().unwrap_or(""))
    );
    // 行高估算与文本渲染必须共用同一可用宽度,否则渲染比估算多折一行、末行被裁
    assert_eq!(
        super::csv_layout::csv_cell_text_width(100.0),
        87.0,
        "单元格文本宽度 = 列宽减去左右各 6px 内边距与右侧 1px 分隔线"
    );
    assert!(super::csv_layout::csv_cell_text_width(4.0) >= 16.0);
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
fn csv_edit_commit_value_ignores_single_line_normalization() {
    // GPUI 单行输入会把 \n/\r/\t 直接删掉:只差这些字符的提交视为未修改,保留原值
    assert_eq!(super::csv_edit::csv_edit_commit_value("a\nb", "ab"), None);
    assert_eq!(super::csv_edit::csv_edit_commit_value("a\tb", "ab"), None);
    assert_eq!(super::csv_edit::csv_edit_commit_value("a\r\nb", "ab"), None);
    // 原值等于提交值时同样不改动
    assert_eq!(super::csv_edit::csv_edit_commit_value("ab", "ab"), None);
    // 真实改动仍要写回(含清空、改文本、以及换行内容被改成别的文本)
    assert_eq!(
        super::csv_edit::csv_edit_commit_value("ab", "abc"),
        Some("abc".to_string())
    );
    assert_eq!(
        super::csv_edit::csv_edit_commit_value("ab", ""),
        Some(String::new())
    );
    assert_eq!(
        super::csv_edit::csv_edit_commit_value("a\nb", "a\nc"),
        Some("a\nc".to_string())
    );
}

/// 含换行 / 制表符的单元格必须走多行输入框,否则单行输入会把它们删掉
#[test]
fn csv_cell_needs_textarea_only_for_line_breaks_and_tabs() {
    assert!(super::csv_edit::csv_cell_needs_textarea("a\nb"));
    assert!(super::csv_edit::csv_cell_needs_textarea("a\r\nb"));
    assert!(super::csv_edit::csv_cell_needs_textarea("a\tb"));
    assert!(!super::csv_edit::csv_cell_needs_textarea(""));
    assert!(!super::csv_edit::csv_cell_needs_textarea("a b"));
    assert!(!super::csv_edit::csv_cell_needs_textarea("Line one ⏎ Line two"));
}
