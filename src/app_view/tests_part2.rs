// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// app_view 单元测试(第二部分)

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
    let row = |line: u32| Row {
        line,
        fold: None,
        kind: RowKind::Line,
    };
    let mark = |expanded: bool| FoldMark {
        start: 1,
        hidden: 1,
        expanded,
    };
    let no_mem: HashMap<u64, bool> = HashMap::new();
    let hash = |i: u32| i as u64;

    // 默认折叠:保留前 3 行(行上不再挂图标),被隐藏行位置插入一条占位行(整行可点展开)
    let collapsed = build_rows(
        &view, raw_of, inh_of, true, true, 3, &HashMap::new(), &no_mem, hash,
    );
    assert_eq!(
        collapsed,
        vec![
            row(0),
            row(1),
            row(2),
            row(3),
            Row {
                line: 3,
                fold: Some(mark(false)),
                kind: RowKind::FoldGap,
            },
            row(5),
        ]
    );

    // 展开态:原折叠位置改为「收起」行(图标朝下),续行照常输出,组尾再留一条「收起」行(图标朝上)
    let mut state = HashMap::new();
    state.insert(1, true);
    let expanded = build_rows(&view, raw_of, inh_of, true, true, 3, &state, &no_mem, hash);
    assert_eq!(
        expanded,
        vec![
            row(0),
            row(1),
            row(2),
            row(3),
            Row {
                line: 3,
                fold: Some(mark(true)),
                kind: RowKind::FoldHead,
            },
            row(4),
            Row {
                line: 4,
                fold: Some(mark(true)),
                kind: RowKind::FoldTail,
            },
            row(5),
        ]
    );

    // 默认不折叠:直接是展开态(顶部「收起」行 + 续行 + 组尾「收起」行)
    let default_open = build_rows(
        &view, raw_of, inh_of, true, false, 3, &HashMap::new(), &no_mem, hash,
    );
    assert_eq!(default_open, expanded);

    // 折叠状态记忆(组首行文本 hash):清屏/重载后 fold_state 清空,仍按记忆展开/收起
    let mut mem_open = HashMap::new();
    mem_open.insert(hash(1), true);
    let remembered_open = build_rows(
        &view, raw_of, inh_of, true, true, 3, &HashMap::new(), &mem_open, hash,
    );
    assert_eq!(remembered_open, expanded);
    let mut mem_closed = HashMap::new();
    mem_closed.insert(hash(1), false);
    let remembered_closed = build_rows(
        &view, raw_of, inh_of, true, false, 3, &HashMap::new(), &mem_closed, hash,
    );
    assert_eq!(remembered_closed, collapsed);

    // 恰好等于折叠行数 → 完整显示;未开启跟随(继承级别为 NONE)不折叠
    let exact = build_rows(
        &view[..4], raw_of, inh_of, true, true, 3, &HashMap::new(), &no_mem, hash,
    );
    assert_eq!(exact, vec![row(0), row(1), row(2), row(3)]);
    let no_inherit = build_rows(
        &view[..5],
        raw_of,
        |_| 6,
        true,
        true,
        3,
        &HashMap::new(),
        &no_mem,
        hash,
    );
    assert_eq!(
        no_inherit,
        (0..5).map(row).collect::<Vec<_>>(),
        "没有可跟随的级别时不折叠"
    );

    // 关闭跟随:不显示折叠标记
    let off = build_rows(
        &view, raw_of, inh_of, false, true, 3, &HashMap::new(), &no_mem, hash,
    );
    assert_eq!(off, (0..6).map(row).collect::<Vec<_>>());

    // 折叠记忆键:同文本同 hash,不同文本不同 hash
    assert_eq!(fold_line_hash("  at foo"), fold_line_hash("  at foo"));
    assert_ne!(fold_line_hash("  at foo"), fold_line_hash("  at bar"));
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

#[test]
fn log_copy_routes_multi_row_drag_to_full_lines() {
    let dragged = "ts碎片\n消息A\n消息B";
    let sel = || Some("完整行A\n完整行B".to_string());
    // 跨多行拖选:复制完整原始行(行选区),拖选的碎片拼接文本不参与
    assert_eq!(
        log_copy_text(dragged, Some((5, 9)), sel()),
        Some("完整行A\n完整行B".to_string())
    );
    // 倒着拖(松开行 < 按下行)同样算跨行
    assert_eq!(
        log_copy_text(dragged, Some((9, 5)), sel()),
        Some("完整行A\n完整行B".to_string())
    );
    // 行内拖选:仍复制选中的片段
    assert_eq!(
        log_copy_text(dragged, Some((5, 5)), sel()),
        Some(dragged.to_string())
    );
    // 没有拖选:给行选区(点击 / Shift 扩选路径)
    assert_eq!(
        log_copy_text("", None, sel()),
        Some("完整行A\n完整行B".to_string())
    );
    // 拖选只有空白:视同没有拖选
    assert_eq!(
        log_copy_text("  \n", Some((5, 5)), sel()),
        Some("完整行A\n完整行B".to_string())
    );
    // 跨行拖选但行文本为空(全空行):交回默认处理
    assert_eq!(log_copy_text(dragged, Some((5, 9)), None), None);
    // 无拖选无选区:交回默认处理(向上传播)
    assert_eq!(log_copy_text("", None, None), None);
}
