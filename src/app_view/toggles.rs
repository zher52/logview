// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 工具栏开关

use super::*;

impl AppView {
    // ---- 检索联动 ----

    pub(super) fn apply_search(&mut self, cx: &mut Context<Self>) {
        let text = self.search_input.read(cx).value().to_string();
        let ti = self.active;
        if let Some(t) = self.tabs.get_mut(ti) {
            if t.query != text {
                t.query = text;
                t.compile_search();
            }
        }
    }
    pub(super) fn toggle_hidden(&mut self, idx: usize) {
        if let Some(t) = self.active_tab_mut() {
            if idx < LEVEL_COUNT {
                t.hidden[idx] = !t.hidden[idx];
                t.rebuild_view();
            }
        }
    }
    /// 配置多选下拉框:切换当前标签页的一项分析配置
    pub(super) fn toggle_tab_config(&mut self, idx: usize) {
        let Some(cfg) = self.settings.configs.get(idx) else {
            return;
        };
        let id = cfg.id.clone();
        let configs = self.settings.configs.clone();
        let rev = self.settings_rev;
        let ti = self.active;
        if let Some(t) = self.tabs.get_mut(ti) {
            t.toggle_config(&configs, &id, rev, &mut self.engines);
        }
        self.rows_cache.invalidate();
    }
    /// 自动换行开关:只影响当前标签页
    pub(super) fn toggle_tab_wrap(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            let on = !t.wrap;
            t.set_wrap(on);
        }
        self.rows_cache.invalidate();
    }
    pub(super) fn open_config_menu(&mut self, x: f32, y: f32) {
        self.config_menu = Some((x, y));
    }
    pub(super) fn close_config_menu(&mut self) {
        self.config_menu = None;
    }
    pub(super) fn open_encoding_menu(&mut self, x: f32, y: f32) {
        self.encoding_menu = Some((x, y));
    }
    pub(super) fn close_encoding_menu(&mut self) {
        self.encoding_menu = None;
    }
    /// 日期推算开关:立即生效(需重建各标签 Stamper 并重算已有行的时间)
    pub(super) fn toggle_infer_dates(&mut self, cx: &mut Context<Self>) {
        self.settings.infer_dates = !self.settings.infer_dates;
        let allow = self.settings.infer_dates;
        // 各标签重建 Stamper(沿用现有锚点)并按新设置重算时间
        for tab in &mut self.tabs {
            tab.infer_dates = allow;
            tab.stamp = apply_infer_dates(tab.stamp.clone(), allow);
            if let Some(members) = &mut tab.timeline {
                for m in members.iter_mut() {
                    m.stamp = apply_infer_dates(m.stamp.clone(), allow);
                }
            }
        }
        let ts = self.engines.ts.clone();
        for tab in &mut self.tabs {
            tab.restamp(ts.clone());
        }
        self.rows_cache.invalidate();
        self.settings_apply(false, cx);
    }
    /// 默认表格视图(新标签页初始值):立即生效
    pub(super) fn toggle_table_default(&mut self, cx: &mut Context<Self>) {
        self.settings.table_view = !self.settings.table_view;
        self.settings_apply(false, cx);
    }
    /// 默认自动换行(新标签页初始值):立即生效
    pub(super) fn toggle_wrap_default(&mut self, cx: &mut Context<Self>) {
        self.settings.wrap = !self.settings.wrap;
        self.settings_apply(false, cx);
    }
    /// CSV 默认分隔符(仅作为新文档默认值):改设置不影响已打开文档
    pub(super) fn set_csv_delimiter(&mut self, key: &str, cx: &mut Context<Self>) {
        self.settings.csv.delimiter = if csv::Delimiter::parse(key).is_some() {
            key.to_string()
        } else {
            "auto".to_string()
        };
        self.settings_apply(false, cx);
    }
    /// CSV 默认表头策略(仅作为新文档默认值)
    pub(super) fn set_csv_header(&mut self, key: &str, cx: &mut Context<Self>) {
        self.settings.csv.header = csv::HeaderMode::parse(key).key().to_string();
        self.settings_apply(false, cx);
    }
    /// CSV 单元格自动换行(默认值,新文档生效)
    pub(super) fn toggle_csv_wrap(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.wrap = !self.settings.csv.wrap;
        self.settings_apply(false, cx);
    }
    /// CSV 行号列(默认值,新文档生效)
    pub(super) fn toggle_csv_row_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.show_row_numbers = !self.settings.csv.show_row_numbers;
        self.settings_apply(false, cx);
    }
    /// CSV 设置恢复默认,并同步回设置页输入框
    pub(super) fn reset_csv_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.csv = crate::store::CsvSettings::default();
        if let Some(d) = self.settings_panel.as_ref() {
            let (f, r, m) = (
                d.csv_font_size.clone(),
                d.csv_max_rows.clone(),
                d.csv_max_mb.clone(),
            );
            let (fv, rv, mv) = (
                format_size(self.settings.csv.font_size),
                self.settings.csv.max_rows.to_string(),
                self.settings.csv.max_mb.to_string(),
            );
            f.update(cx, |s, cx| s.set_value(fv, window, cx));
            r.update(cx, |s, cx| s.set_value(rv, window, cx));
            m.update(cx, |s, cx| s.set_value(mv, window, cx));
        }
        self.settings_apply(false, cx);
    }
    /// 无级别行跟随上一条已知级别:立即重算可见行与计数口径
    pub(super) fn toggle_follow_prev_level(&mut self, cx: &mut Context<Self>) {
        self.settings.follow_prev_level = !self.settings.follow_prev_level;
        self.settings_apply(false, cx);
    }
    /// 多行记录默认折叠(依赖跟随设置):只切换折叠组的初始状态,单组手动状态随之重置
    pub(super) fn toggle_fold_multiline(&mut self, cx: &mut Context<Self>) {
        self.settings.fold_multiline = !self.settings.fold_multiline;
        self.settings_apply(false, cx);
    }
    /// 展开/收起一条多行记录(行首箭头、行尾徽标或占位行触发,行点击不受影响)
    pub(super) fn toggle_fold(&mut self, start: u32, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let expanded = !t.group_expanded(start);
        t.record_fold(start, expanded);
        t.rebuild_rows();
        t.view_gen = t.view_gen.wrapping_add(1);
        self.rows_cache.invalidate();
        cx.notify();
    }
    /// 全部展开 / 全部折叠当前标签页的所有折叠组
    pub(super) fn set_all_folds(&mut self, expanded: bool, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let mut starts: Vec<u32> = Vec::new();
        for r in &t.rows {
            if let Some(m) = r.fold {
                if !starts.contains(&m.start) {
                    starts.push(m.start);
                }
            }
        }
        if starts.is_empty() {
            return;
        }
        for start in starts {
            t.record_fold(start, expanded);
        }
        t.rebuild_rows();
        t.view_gen = t.view_gen.wrapping_add(1);
        self.rows_cache.invalidate();
        cx.notify();
    }
    pub(super) fn set_filter_mode(&mut self, on: bool) {
        if let Some(t) = self.active_tab_mut() {
            if t.filter_mode != on {
                t.filter_mode = on;
                t.compile_search();
            }
        }
    }
    pub(super) fn toggle_regex(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            t.regex = !t.regex;
            t.compile_search();
        }
    }
    pub(super) fn toggle_case(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            t.case_sensitive = !t.case_sensitive;
            t.compile_search();
        }
    }
    // ---- worker 消息轮询 ----

    /// 在鼠标位置上方弹出一条短提示(约 1.2s 后自动消失,由 poll 清理)
    pub(super) fn show_toast(
        &mut self,
        text: impl Into<String>,
        at: gpui_kit::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(Toast {
            text: text.into(),
            at,
            until: Instant::now() + Duration::from_millis(1200),
        });
        cx.notify();
    }
}
