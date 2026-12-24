// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! tab_open 相关

use super::*;

impl Tab {
    pub(super) fn open(
        settings: &Settings,
        params: SourceParams,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let plan = command_plan(settings, &params);
        let (tx, rx) = tail::spawn(
            params.clone(),
            plan,
            settings.poll_ms,
            settings.initial_mb << 20,
            settings.tail_mb << 20,
            None, // 编码自动识别
        );
        let title = params.label();
        let mut enabled_ids = Self::default_enabled(settings);
        // 命令源按条件启用对应级别配置:
        //  1) 预设声明的格式(如 Android logcat);
        //  2) 自定义/重开命令的 argv 含 logcat 时也启用,避免必须选预设才能正确解析。
        for id in Self::command_level_configs(settings, &params) {
            if !enabled_ids.iter().any(|x| x == &id) {
                enabled_ids.push(id);
            }
        }
        shared.set_rev(rev);
        let prefer = prefer_for(&enabled_ids);
        let engine = shared.level_engine(&settings.configs, &enabled_ids, &prefer);
        let stream = matches!(&params, SourceParams::Command { .. });
        let ts = shared.ts.clone();
        let mut store = LineStore::new(settings.max_lines);
        store.max_bytes = settings.max_mb << 20;
        let anchor_ms = source_anchor_ms(&params);
        let stamp = apply_infer_dates(
            Stamper::new(
                ts.clone(),
                Some(anchor_ms),
                crate::timestamps::local_offset_secs(),
            ),
            settings.infer_dates,
        );
        // 扩展列:全局默认启用集 + 预设声明的列(与级别配置的启用逻辑一致)
        let mut enabled_cols = Self::default_enabled_cols(settings);
        for id in Self::command_column_configs(settings, &params) {
            if !enabled_cols.contains(&id) {
                enabled_cols.push(id);
            }
        }
        let preset_column_overrides = Self::command_column_overrides(settings, &params);
        let col_engine = crate::columns::Engine::compile(&settings.column_configs, &enabled_cols);
        Tab {
            id: 0,
            title,
            title_id: None,
            params: Some(params),
            cmd_tx: tx,
            msg_rx: rx,
            worker_handed_off: false,
            store,
            engine,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            filter_mode: false,
            matcher: None,
            match_err: None,
            matched: Vec::new(),
            match_cursor: 0,
            sel_anchor: None,
            sel_focus: None,
            drag_rows: None,
            enabled_ids,
            known_ids: Self::all_config_ids(settings),
            wrap: settings.wrap,
            follow_level: settings.follow_prev_level,
            fold_default: settings.fold_multiline,
            fold_lines: settings.fold_lines,
            rows: Vec::new(),
            rows_dirty: false,
            fold_state: HashMap::new(),
            fold_memory: HashMap::new(),
            heights: Vec::new(),
            heights_w: 0.0,
            hidden: [false; LEVEL_COUNT],
            view: Vec::new(),
            view_gen: 0,
            follow: true,
            paused: false,
            pending_new: 0,
            loading: None,
            no_follow: false,
            err: None,
            tail_banner: None,
            pending_tail_banner: false,
            relevel: None,
            welcome: false,
            settings: false,
            code: None,
            stream,
            pending_scroll_top: false,
            line_window: false,
            exit_note: None,
            encoding: None,
            encoding_choice: None,
            timeline: None,
            agg_src: Vec::new(),
            stamp,
            time_from: None,
            time_to: None,
            ts,
            anchor_ms,
            table: settings.table_view,
            infer_dates: settings.infer_dates,
            preset_column_overrides,
            enabled_cols,
            known_col_ids: settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect(),
            col_engine,
            msg_filter: None,
            col_filters: BTreeMap::new(),
            hidden_cols: Vec::new(),
            dictionary: BTreeMap::new(),
            csv: None,
        }
    }
    /// 空白标签页:不启动 worker,内容为内嵌的「打开日志源」欢迎页
    pub(super) fn blank(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let (tx, _cmd_rx) = crossbeam_channel::unbounded::<Cmd>();
        let (_msg_tx, rx) = crossbeam_channel::unbounded::<Msg>();
        let enabled_ids = Self::default_enabled(settings);
        shared.set_rev(rev);
        let ts = shared.ts.clone();
        let engine = shared.level_engine(&settings.configs, &enabled_ids, &[]);
        let mut store = LineStore::new(settings.max_lines);
        store.max_bytes = settings.max_mb << 20;
        Tab {
            id: 0,
            title: String::new(),
            title_id: Some("tab.new"),
            params: None,
            cmd_tx: tx,
            msg_rx: rx,
            worker_handed_off: false,
            store,
            engine,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            filter_mode: false,
            matcher: None,
            match_err: None,
            matched: Vec::new(),
            match_cursor: 0,
            sel_anchor: None,
            sel_focus: None,
            drag_rows: None,
            enabled_ids,
            known_ids: Self::all_config_ids(settings),
            wrap: settings.wrap,
            follow_level: settings.follow_prev_level,
            fold_default: settings.fold_multiline,
            fold_lines: settings.fold_lines,
            rows: Vec::new(),
            rows_dirty: false,
            fold_state: HashMap::new(),
            fold_memory: HashMap::new(),
            heights: Vec::new(),
            heights_w: 0.0,
            hidden: [false; LEVEL_COUNT],
            view: Vec::new(),
            view_gen: 0,
            follow: true,
            paused: false,
            pending_new: 0,
            loading: None,
            no_follow: false,
            err: None,
            tail_banner: None,
            pending_tail_banner: false,
            relevel: None,
            welcome: true,
            settings: false,
            code: None,
            stream: false,
            pending_scroll_top: false,
            line_window: false,
            exit_note: None,
            encoding: None,
            encoding_choice: None,
            timeline: None,
            agg_src: Vec::new(),
            stamp: apply_infer_dates(
                Stamper::new(ts.clone(), None, crate::timestamps::local_offset_secs()),
                settings.infer_dates,
            ),
            time_from: None,
            time_to: None,
            ts,
            anchor_ms: crate::timestamps::now_ms(),
            table: settings.table_view,
            infer_dates: settings.infer_dates,
            preset_column_overrides: Vec::new(),
            enabled_cols: Self::default_enabled_cols(settings),
            known_col_ids: settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect(),
            col_engine: crate::columns::Engine::compile(
                &settings.column_configs,
                &Self::default_enabled_cols(settings),
            ),
            msg_filter: None,
            col_filters: BTreeMap::new(),
            hidden_cols: Vec::new(),
            dictionary: BTreeMap::new(),
            csv: None,
        }
    }
    /// 时间线标签页:把多个日志源按时间合并到同一视图;没有来源时显示添加引导
    pub(super) fn timeline(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = Some("tab.timeline");
        t.title = String::new();
        t.timeline = Some(Vec::new());
        t.follow = true;
        t
    }
    /// 设置标签页:与空白页相同的占位结构,内容由 AppView.settings_panel 渲染
    pub(super) fn settings(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.title_id = Some("settings.title");
        t.welcome = false;
        t.settings = true;
        t
    }
    /// 纯文本标签页(JSON prettify 等):无 worker,内容一次性灌入行存储
    pub(super) fn text(
        settings: &Settings,
        title: String,
        text: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title = title;
        t.title_id = None;
        t.follow = false;
        t.no_follow = true;
        t.store
            .push_bytes(text.as_bytes(), &t.engine, &t.col_engine, None, None, 0);
        t.rebuild_view();
        t.rebuild_matched();
        t
    }
    /// 代码/文本文件标签页:不启动 worker,按语言逐行高亮(只读;可按需切换编辑)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn code_file(
        settings: &Settings,
        path: &str,
        lang: crate::code::Lang,
        text: &str,
        encoding: &'static str,
        bom: bool,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = None;
        t.title = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        t.follow = false;
        t.no_follow = true;
        // 代码文件不做级别分析,否则会被行内单词误染色
        t.store.push_bytes(
            text.as_bytes(),
            &crate::code::no_level_engine(),
            &Tab::no_cols(),
            None,
            None,
            0,
        );
        t.rebuild_view();
        t.rebuild_matched();
        t.code = Some(CodeDoc {
            path: std::path::PathBuf::from(path),
            lang: Some(lang),
            text: text.to_string(),
            spans: crate::code::doc_spans(lang, text),
            encoding,
            bom,
            encoding_choice: None,
            editor: None,
            editing: false,
        });
        t
    }
    /// 解码后的文本是否像二进制(控制字符占比过高),是则按日志文件打开
    pub(super) fn looks_binary(s: &str) -> bool {
        let mut ctrl = 0usize;
        for &b in s.as_bytes() {
            if b == 0 || (b < 0x20 && b != b'\t' && b != b'\n' && b != b'\r') {
                ctrl += 1;
            }
        }
        ctrl * 20 > s.len().max(1)
    }
    /// 可识别为代码/配置文件时构造代码标签;二进制/无权限返回 None
    ///
    /// 编码自动识别:BOM → 严格 UTF-8 → chardetng;失效后可在工具栏手动切换。
    pub(super) fn try_code_tab(
        settings: &Settings,
        path: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Option<Tab> {
        let lang = crate::code::lang_for_path(path)?;
        let bytes = std::fs::read(path).ok()?;
        // 大文件按日志文件加载:编辑器和整份文本着色不适合超大文件
        if bytes.len() as u64 > crate::code::MAX_CODE_BYTES {
            return None;
        }
        let mut dec = crate::encoding::StreamDecoder::new(None);
        let decoded = dec.push(&bytes, true);
        let encoding = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let text = String::from_utf8(decoded).ok()?;
        if Self::looks_binary(&text) {
            return None;
        }
        Some(Tab::code_file(
            settings, path, lang, &text, encoding, bom, rev, shared,
        ))
    }
}
