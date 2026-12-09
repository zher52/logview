// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 菜单状态

use super::*;

impl AppView {
    /// 开始拖拽列宽
    pub(super) fn csv_begin_resize(
        &mut self,
        col: csv::ColumnId,
        start_x: f32,
        start_w: f32,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        self.csv_resize = Some(CsvResize {
            tab,
            col,
            start_x,
            start_w,
        });
        cx.notify();
    }
    /// 打开分隔符下拉
    pub(super) fn csv_open_delim_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = Some((x, y));
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }
    /// 打开列显隐下拉
    pub(super) fn csv_open_cols_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.cols_menu = Some((x, y));
            ui.delim_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }
    /// 关闭全部 CSV 浮层
    pub(super) fn csv_close_menus(&mut self) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = None;
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
            ui.ctx = None;
        }
    }
    /// 打开列过滤弹层(带上该列已保存的条件)
    pub(super) fn csv_open_filter_menu(
        &mut self,
        ix: usize,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(d) = self.csv_doc_of(tab) else {
            return;
        };
        let Some(col) = d.column_id_at(ix) else {
            return;
        };
        // 弹层回显该列已保存的条件(文本 / 正则 / 大小写敏感),而不是沿用上一次的全局开关
        let (text, regex, cs) = d
            .filters
            .get(&col)
            .map(|f| (f.text.clone(), f.regex, f.case_sensitive))
            .unwrap_or_default();
        // 先把正在编辑的单元格静默提交,避免旧输入框失焦时把焦点抢回根节点
        self.csv_commit_edit_quiet(cx);
        let ed =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("csv.filter.placeholder")));
        if !text.is_empty() {
            ed.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.subscribe_in(&ed, window, |v, _e, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                v.csv_apply_filter(cx);
            }
        })
        .detach();
        // 打开即聚焦,⌘F 可直接输入条件
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        let ui = self.csv_ui_mut(tab);
        ui.filter = Some((col, x, y));
        ui.filter_input = Some(ed);
        ui.filter_regex = regex;
        ui.filter_cs = cs;
        ui.delim_menu = None;
        ui.cols_menu = None;
        cx.notify();
    }
    /// 应用过滤弹层当前条件(立即重算可见行)
    pub(super) fn csv_apply_filter(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(col) = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.filter.map(|(c, _, _)| c))
        else {
            return;
        };
        let text = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.filter_input.clone())
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let regex = self
            .csv_ui
            .get(&tab)
            .map(|u| u.filter_regex)
            .unwrap_or(false);
        let cs = self.csv_ui.get(&tab).map(|u| u.filter_cs).unwrap_or(false);
        let f = csv::ColumnFilter {
            text,
            regex,
            case_sensitive: cs,
        };
        let filter = if f.is_empty() { None } else { Some(f) };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.set_filter(col, filter);
        }
        self.csv_touch(tab, cx);
    }
    /// 按内容重新探测分隔符(「自动」)
    pub(super) fn csv_auto_delimiter(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((text, prefer_tab)) = self.csv_doc_of(tab).map(|d| {
            let path = d.path.display().to_string();
            (
                d.original_text.clone().unwrap_or_else(|| d.to_text()),
                csv::Delimiter::for_path(&path) == Some(csv::Delimiter::Tab),
            )
        }) else {
            return;
        };
        let d = csv::detect_delimiter(&text, prefer_tab);
        self.csv_set_delimiter(d, cx);
    }
    /// 切换换行显示(设置项,重算行高)
    pub(super) fn csv_toggle_wrap(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.wrap = !self.settings.csv.wrap;
        if let Some(tab) = self.active_csv().map(|(_, t)| t) {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.sizes = None;
                u.sig = 0;
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }
    /// 切换行号列显示
    pub(super) fn csv_toggle_row_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.show_row_numbers = !self.settings.csv.show_row_numbers;
        if let Some(tab) = self.active_csv().map(|(_, t)| t) {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.sizes = None;
                u.sig = 0;
                u.layout = None;
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }
}
