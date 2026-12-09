// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 行列增删/重命名

use super::*;

impl AppView {
    /// 插入行:`at = None` 追加到末尾,否则插到该模型下标之前
    pub(super) fn csv_insert_row(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let ix = at.unwrap_or_else(|| self.csv_doc_of(tab).map(|d| d.row_count()).unwrap_or(0));
        let added = match self.csv_doc_of_mut(tab) {
            Some(d) => d.insert_rows(ix, 1),
            None => return,
        };
        if added.is_empty() {
            return;
        }
        // 新增行若被当前筛选隐藏,状态栏给出提示(否则用户以为没插入成功)
        let hidden_by_filter = added
            .first()
            .and_then(|id| self.csv_doc_of(tab).and_then(|d| d.row_index(*id)))
            .is_some_and(|rix| self.csv_doc_of(tab).is_some_and(|d| !d.row_visible(rix)));
        self.csv_ui_mut(tab).hint = if hidden_by_filter {
            Some(CsvHint::RowHidden)
        } else {
            None
        };
        // 新行落在插入点,跟随光标到该行首列
        if let (Some(new), Some(d)) = (added.first().copied(), self.csv_doc_of(tab)) {
            if let Some(rix) = d.row_index(new) {
                let col = self
                    .csv_cursor_cell(tab)
                    .map(|c| c.col)
                    .unwrap_or(0)
                    .min(d.column_count().saturating_sub(1));
                let ui = self.csv_ui_mut(tab);
                ui.cursor = Some(CsvCell { row: rix, col });
                ui.anchor = ui.cursor;
            }
        }
        self.csv_after_edit(tab, cx);
    }
    /// 删除选中行:多行先二次确认
    pub(super) fn csv_request_delete_rows(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let ids = self.csv_selected_row_ids(tab);
        if ids.is_empty() {
            return;
        }
        if ids.len() == 1 {
            let removed = match self.csv_doc_of_mut(tab) {
                Some(d) => d.delete_rows(&ids),
                None => return,
            };
            if removed > 0 {
                self.csv_clear_selection(tab);
                self.csv_after_edit(tab, cx);
            }
            return;
        }
        let ui = self.csv_ui_mut(tab);
        ui.confirm = Some(CsvConfirm::DeleteRows(ids));
        cx.notify();
    }
    /// 插入列:插到选中列左侧 / 右侧
    pub(super) fn csv_insert_column(&mut self, left: bool, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let at = if left { cur.col } else { cur.col + 1 };
        let (id, ix) = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                let id = d.insert_column(at, None);
                (id, d.column_index(id))
            }
            None => return,
        };
        // 新列默认空表头:按「列N」自动命名(与列显隐菜单的展示口径一致)
        if let Some(ix) = ix {
            let name = i18n::tf("csv.column_unnamed", &[("n", (ix + 1).to_string())]);
            if let Some(d) = self.csv_doc_of_mut(tab) {
                let _ = d.rename_column(ix, &name);
            }
            let ui = self.csv_ui_mut(tab);
            ui.cursor = Some(CsvCell {
                row: cur.row,
                col: ix,
            });
            ui.anchor = ui.cursor;
        }
        let _ = id;
        self.csv_after_edit(tab, cx);
    }
    /// 左移 / 右移选中列(`dir` 为 -1 / +1)
    pub(super) fn csv_move_column(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let to = cur.col as i32 + dir;
        if to < 0 {
            return;
        }
        let to = to as usize;
        let moved = match self.csv_doc_of_mut(tab) {
            Some(d) => to < d.column_count() && d.move_column(cur.col, to),
            None => return,
        };
        if !moved {
            return;
        }
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.cursor = Some(CsvCell {
                row: cur.row,
                col: to,
            });
            u.anchor = u.cursor;
        }
        self.csv_after_edit(tab, cx);
    }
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
        // 列名同样走单行输入框:表头含 \n/\r/\t 时就地重命名会被静默删掉,提示到代码面板改
        if self
            .csv_doc_of(tab)
            .is_some_and(|d| d.column_name(cur.col).contains(['\n', '\r', '\t']))
        {
            let ui = self.csv_ui_mut(tab);
            ui.rename = None;
            ui.hint = Some(CsvHint::CodePaneOnly);
            cx.notify();
            return;
        }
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
}
