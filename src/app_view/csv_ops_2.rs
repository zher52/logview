// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! csv_ops 相关

use super::*;

impl AppView {
    /// 删除列:列内还有数据时先二次确认
    pub(super) fn csv_request_delete_column(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let has_data = self
            .csv_doc_of(tab)
            .is_some_and(|d| (0..d.row_count()).any(|r| !d.cell(r, cur.col).is_empty()));
        if has_data {
            let ui = self.csv_ui_mut(tab);
            ui.confirm = Some(CsvConfirm::DeleteColumn(cur.col));
            cx.notify();
            return;
        }
        self.csv_delete_column_now(cur.col, cx);
    }
    /// 立即删除某列(已确认)
    pub(super) fn csv_delete_column_now(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let ok = match self.csv_doc_of_mut(tab) {
            Some(d) => d.delete_column(ix),
            None => return,
        };
        if !ok {
            return;
        }
        if let Some(d) = self.csv_doc_of(tab) {
            let col = ix.min(d.column_count().saturating_sub(1));
            let row = self
                .csv_cursor_cell(tab)
                .map(|c| c.row)
                .unwrap_or(0)
                .min(d.row_count().saturating_sub(1));
            let ui = self.csv_ui_mut(tab);
            ui.cursor = Some(CsvCell { row, col });
            ui.anchor = ui.cursor;
        }
        self.csv_after_edit(tab, cx);
    }
    /// 执行待确认操作
    pub(super) fn csv_confirm_apply(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(pending) = self.csv_ui.get_mut(&tab).and_then(|u| u.confirm.take()) else {
            return;
        };
        match pending {
            CsvConfirm::DeleteRows(ids) => {
                let removed = match self.csv_doc_of_mut(tab) {
                    Some(d) => d.delete_rows(&ids),
                    None => return,
                };
                if removed > 0 {
                    self.csv_clear_selection(tab);
                    self.csv_after_edit(tab, cx);
                } else {
                    cx.notify();
                }
            }
            CsvConfirm::DeleteColumn(ix) => self.csv_delete_column_now(ix, cx),
        }
    }
    /// 打开列重命名输入框
    pub(super) fn csv_begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        // 先把正在编辑的单元格静默提交,避免旧输入框失焦时把焦点抢回根节点
        self.csv_commit_edit_quiet(cx);
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.column_name(cur.col).to_string())
            .unwrap_or_default();
        let ed =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("csv.rename.placeholder")));
        if !init.is_empty() {
            ed.update(cx, |s, cx| s.set_value(init, window, cx));
        }
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.subscribe_in(&ed, window, |v, _e, ev: &InputEvent, w, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                v.csv_commit_rename(w, cx);
            }
        })
        .detach();
        let ui = self.csv_ui_mut(tab);
        ui.rename = Some((cur.col, ed));
        cx.notify();
    }
    /// 提交列重命名(空名自动命名「列N」,重名给出提示)
    pub(super) fn csv_commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((ix, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.rename.take()) else {
            return;
        };
        let mut name = ed.read(cx).value().trim().to_string();
        if name.is_empty() {
            name = i18n::tf("csv.column_unnamed", &[("n", (ix + 1).to_string())]);
        }
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => d.rename_column(ix, &name),
            None => return,
        };
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        match res {
            Ok(()) => self.csv_touch(tab, cx),
            Err(e) => {
                let msg = if e == "duplicate" {
                    i18n::t("csv.column_duplicate").to_string()
                } else {
                    i18n::t("columns.name_required").to_string()
                };
                self.csv_set_err(tab, Some(msg));
                cx.notify();
            }
        }
    }
    /// 取消列重命名
    pub(super) fn csv_cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, tab)) = self.active_csv() {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.rename = None;
            }
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }
    /// 清空选区与光标
    pub(super) fn csv_clear_selection(&mut self, tab: u64) {
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.anchor = None;
            u.cursor = None;
        }
    }
    /// CSV 视图的快捷键:命中返回 true(不再走日志/代码快捷键)
    pub(super) fn csv_handle_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &e.keystroke;
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        let ui_state = self.csv_ui.get(&tab);
        let editing = ui_state.is_some_and(|u| u.editing.is_some());
        let renaming = ui_state.is_some_and(|u| u.rename.is_some());
        // 就地编辑/重命名中:按键交给输入框,只吞 Esc 取消与 ⌘/Ctrl+S 保存;
        // Tab 横向移动由窗口级拦截器处理,Enter 由输入框的 PressEnter 订阅处理
        if editing || renaming {
            if ks.key == "escape" {
                if editing {
                    self.csv_cancel_edit(window, cx);
                } else {
                    self.csv_cancel_rename(window, cx);
                }
                return true;
            }
            if ks.key == "s" && ks.modifiers.secondary(cx) {
                // 先提交进行中的编辑再落盘:否则刚敲入的内容不进文档,会被丢失
                self.csv_commit_edit_quiet(cx);
                let h = self.focus_handle.clone();
                window.focus(&h, cx);
                self.csv_save(window, cx);
                return true;
            }
            // Enter 由输入框自身的 PressEnter 事件驱动(见 csv_begin_edit 的订阅),
            // 此处不再重复处理,避免同一次回车被连推两格
            return false;
        }
        if ks.key == "escape" {
            let has_menu = ui_state.is_some_and(|u| {
                u.delim_menu.is_some()
                    || u.cols_menu.is_some()
                    || u.filter.is_some()
                    || u.ctx.is_some()
                    || u.confirm.is_some()
            });
            let has_sel = ui_state.is_some_and(|u| u.cursor.is_some());
            if self.encoding_menu.is_some() {
                self.close_encoding_menu();
                return true;
            }
            if has_menu {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.ctx = None;
                    u.confirm = None;
                }
                self.csv_close_menus();
                cx.notify();
                return true;
            }
            if has_sel {
                self.csv_clear_selection(tab);
                cx.notify();
                return true;
            }
            return false;
        }
        let sec = ks.modifiers.secondary(cx);
        let shift = ks.modifiers.shift;
        match ks.key.as_str() {
            // 表格内移动单元格(Excel 顺序:行尾折行,末行补行)
            "tab" if !sec => {
                let dir = if shift { -1 } else { 1 };
                self.csv_move_cursor_linear(0, dir, cx);
                true
            }
            "enter" => {
                // 参考 Excel:提交当前格并下移一行(末行补一行)
                let drow = if shift { -1 } else { 1 };
                self.csv_move_cursor_linear(drow, 0, cx);
                true
            }
            "z" if sec => {
                if shift {
                    self.csv_redo(cx);
                } else {
                    self.csv_undo(cx);
                }
                true
            }
            "e" if sec => {
                self.csv_toggle_edit(cx);
                true
            }
            "s" if sec => {
                self.csv_save(window, cx);
                true
            }
            "f" if sec => {
                // 打开并聚焦当前列的过滤输入框
                let (ix, pos) = match (self.csv_cursor_cell(tab), self.csv_ui.get(&tab)) {
                    (Some(cur), Some(u)) => (Some(cur.col), u.last.unwrap_or((260.0, 150.0))),
                    _ => (None, (260.0, 150.0)),
                };
                let ix = ix.or_else(|| {
                    self.csv_doc_of(tab)
                        .and_then(|d| d.visible_columns().first().copied())
                });
                if let Some(ix) = ix {
                    self.csv_open_filter_menu(ix, pos.0, pos.1, window, cx);
                }
                true
            }
            "a" if sec => {
                // 全选:覆盖全部可见行与可见列
                if let Some(d) = self.csv_doc_of(tab) {
                    let (r0, r1) = match (d.visible_rows().first(), d.visible_rows().last()) {
                        (Some(a), Some(b)) => (Some(*a), Some(*b)),
                        _ => (None, None),
                    };
                    let (c0, c1) = match (d.visible_columns().first(), d.visible_columns().last()) {
                        (Some(a), Some(b)) => (Some(*a), Some(*b)),
                        _ => (None, None),
                    };
                    if let (Some(r0), Some(r1), Some(c0), Some(c1)) = (r0, r1, c0, c1) {
                        let ui = self.csv_ui_mut(tab);
                        ui.anchor = Some(CsvCell { row: r0, col: c0 });
                        ui.cursor = Some(CsvCell { row: r1, col: c1 });
                    }
                }
                cx.notify();
                true
            }
            "c" if sec => {
                self.csv_copy(None, cx);
                true
            }
            "v" if sec => {
                self.csv_paste(cx);
                true
            }
            // 方向键在可见行列之间移动(Shift 扩展选区)
            "up" => {
                self.csv_move_cursor(-1, 0, shift, cx);
                true
            }
            "down" => {
                self.csv_move_cursor(1, 0, shift, cx);
                true
            }
            "left" => {
                self.csv_move_cursor(0, -1, shift, cx);
                true
            }
            "right" => {
                self.csv_move_cursor(0, 1, shift, cx);
                true
            }
            _ => {
                // 直接键入进入编辑:以敲入的字符为初值
                if !sec && !ks.modifiers.control && !ks.modifiers.alt {
                    if let Some(ch) = ks.key_char.as_deref() {
                        if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                            if let Some(cur) = self.csv_cursor_cell(tab) {
                                if self.csv_editable(tab) {
                                    self.csv_begin_edit_with(cur, ch, window, cx);
                                    return true;
                                }
                            }
                        }
                    }
                }
                false
            }
        }
    }
    /// 清除全部列过滤
    pub(super) fn csv_clear_filters(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.clear_filters();
        }
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.filter = None;
            u.filter_input = None;
            // 筛选已清空,「新增行被当前筛选隐藏」的反馈不再成立
            u.hint = None;
        }
        self.csv_touch(tab, cx);
    }
    /// 列显隐切换(隐藏列仍写回文件)
    pub(super) fn csv_toggle_column(&mut self, col: crate::csv::ColumnId, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            let hidden = d.is_hidden(col);
            d.set_hidden(col, !hidden);
        }
        self.csv_touch(tab, cx);
    }
    /// 切换当前文档的分隔符(按新分隔符重新解析当前文本)
    pub(super) fn csv_set_delimiter(&mut self, dlm: crate::csv::Delimiter, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                // 文本已重新序列化时不能保留原始字节,否则保存会写回旧内容
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
            ),
            None => return,
        };
        let header = crate::csv::HeaderMode::parse(&self.settings.csv.header);
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                d.delimiter = dlm;
                d.reload(text, bytes, enc, bom, header, max_rows, truncated)
            }
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }
    /// 首行表头开关(按相反策略重新解析)
    pub(super) fn csv_toggle_header(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated, has_header) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
                d.has_header,
            ),
            None => return,
        };
        let header = if has_header {
            crate::csv::HeaderMode::Never
        } else {
            crate::csv::HeaderMode::Always
        };
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => d.reload(text, bytes, enc, bom, header, max_rows, truncated),
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }
    /// 选区矩形(源行区间, 源列区间);无光标时返回 None
    pub(super) fn csv_rect(
        d: &crate::csv::CsvDoc,
        ui: &CsvUi,
    ) -> Option<(usize, usize, usize, usize)> {
        if d.row_count() == 0 || d.column_count() == 0 {
            return None;
        }
        let cur = ui.cursor.or(ui.anchor)?;
        let anc = ui.anchor.unwrap_or(cur);
        let mut r0 = cur.row.min(anc.row);
        let mut r1 = cur.row.max(anc.row);
        let mut c0 = cur.col.min(anc.col);
        let mut c1 = cur.col.max(anc.col);
        r0 = r0.min(d.row_count() - 1);
        r1 = r1.min(d.row_count() - 1);
        c0 = c0.min(d.column_count() - 1);
        c1 = c1.min(d.column_count() - 1);
        Some((r0, r1, c0, c1))
    }
    /// 复制选区为 TSV(只取可见行/列,隐藏列与过滤掉的行不参与)
    pub(super) fn csv_copy(&mut self, at: Option<gpui_kit::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(ui) = self.csv_ui.get(&tab) else {
                return;
            };
            let rect = Self::csv_rect(d, ui);
            rect.map(|(r0, r1, c0, c1)| {
                let rows: Vec<usize> = d
                    .visible_rows()
                    .iter()
                    .copied()
                    .filter(|r| *r >= r0 && *r <= r1)
                    .collect();
                let cols: Vec<usize> = d
                    .visible_columns()
                    .into_iter()
                    .filter(|c| *c >= c0 && *c <= c1)
                    .collect();
                (!rows.is_empty() && !cols.is_empty()).then(|| d.copy_tsv(&rows, &cols))
            })
        })
        .flatten() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }
    /// 以当前单元格为锚点粘贴 TSV(需要编辑态)
    pub(super) fn csv_paste(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(cell) = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.cursor)
            .or(Some(CsvCell { row: 0, col: 0 }))
        else {
            return;
        };
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.paste_tsv(cell.row, cell.col, &text),
            None => return,
        };
        if changed {
            self.csv_after_edit(tab, cx);
        }
    }
}
