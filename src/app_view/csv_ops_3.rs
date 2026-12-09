// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! csv_ops 相关

use super::*;

impl AppView {
    /// 点击单元格:选中并（可选）扩展选区;编辑模式下单击即进入编辑并聚焦输入框
    pub(super) fn csv_click_cell(
        &mut self,
        cell: CsvCell,
        extend: bool,
        start_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 切换单元格即结束上一格的编辑会话(连续编辑同一格才合并撤销)
        let same = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.cursor)
            .is_some_and(|c| c.row == cell.row && c.col == cell.col);
        let editing_cell = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, _)| *c));
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        // 正在编辑别的单元格:先静默提交,避免随后聚焦新输入框时旧框失焦又把焦点抢回根节点
        if editing_cell.is_some_and(|c| c != cell) {
            self.csv_commit_edit_quiet(cx);
        }
        {
            let ui = self.csv_ui_mut(tab);
            if !extend || ui.anchor.is_none() {
                ui.anchor = Some(cell);
            }
            ui.cursor = Some(cell);
        }
        // 单击即编辑(Shift 点击只扩选);已在该格编辑时不重建输入框
        if start_edit && !extend && self.csv_editable(tab) && editing_cell != Some(cell) {
            // 阻止根节点在 mouse down 阶段把焦点从新输入框抢回,
            // 否则单击只会把单元格变成输入框,不聚焦(要再点一下)
            window.prevent_default();
            self.csv_begin_edit(cell, window, cx);
        } else {
            cx.notify();
        }
    }
    /// 结束就地编辑并提交,但不改变输入焦点。
    ///
    /// 在点击其它单元格 / 打开浮层前调用:先把编辑值落盘,再聚焦新输入框,
    /// 否则旧输入框失焦会走提交路径并把焦点抢回根节点,新输入框拿不到焦点。
    pub(super) fn csv_commit_edit_quiet(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((cell, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.editing.take()) else {
            return;
        };
        // 直接键入进入的编辑会预选中原文(整格替换语义):没敲键就离开时不要把原文刷掉
        if ed.read(cx).text().len_chars() == 0 {
            let keep = self
                .csv_doc_of(tab)
                .map(|d| !d.cell(cell.row, cell.col).is_empty())
                .unwrap_or(false);
            if keep {
                cx.notify();
                return;
            }
        }
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cell.row, cell.col, &value, true),
            None => return,
        };
        if changed {
            self.csv_touch(tab, cx);
        }
    }
    /// 单元格就地编辑:进入编辑态
    pub(super) fn csv_begin_edit(
        &mut self,
        cell: CsvCell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        // 已在该格编辑时不重建输入框(否则双击或单击会被重复触发)
        if self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, _)| *c))
            == Some(cell)
        {
            return;
        }
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.cell(cell.row, cell.col).to_string())
            .unwrap_or_default();
        // 从左侧进入(Shift+Tab / 向左)时把光标放到行尾,否则停在开头
        let caret_end = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.prev_cell)
            .is_some_and(|c| c.col < cell.col);
        let ed = cx.new(|cx| InputState::new(window, cx));
        ed.update(cx, |s, cx| {
            s.set_value(init, window, cx);
            if caret_end {
                let n = s.text().len();
                s.set_selected_range(n..n, cx);
            }
        });
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        // 回车提交、失焦提交(取消走 Esc,在 handle_key 里处理)
        cx.subscribe_in(&ed, window, |v, src, ev: &InputEvent, w, cx| match ev {
            // Enter:提交并把输入框移到上/下一行的同列单元格(Shift 反向)
            InputEvent::PressEnter { shift, .. } => {
                let drow = if *shift { -1 } else { 1 };
                v.csv_advance_edit(drow, 0, w, cx);
            }
            InputEvent::Blur => {
                // 仅当失焦的仍是当前编辑的输入框时才提交;Tab/Enter 会复用输入框,
                // 若旧框的 Blur 跑到新框上提交,会把新框内容刷掉并抢走焦点
                let current = v
                    .active_csv()
                    .and_then(|(_, tab)| v.csv_ui.get(&tab))
                    .and_then(|u| u.editing.as_ref())
                    .map(|(_, cur)| cur.entity_id());
                if current == Some(src.entity_id()) {
                    v.csv_commit_edit(w, cx);
                }
            }
            _ => {}
        })
        .detach();
        self.csv_ui_mut(tab).editing = Some((cell, ed));
        cx.notify();
    }
    /// 直接键入进入编辑:以敲入的首个字符作为初值
    pub(super) fn csv_begin_edit_with(
        &mut self,
        cell: CsvCell,
        ch: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.csv_begin_edit(cell, window, cx);
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let ed = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref())
            .filter(|(c, _)| *c == cell)
            .map(|(_, ed)| ed.clone());
        if let Some(ed) = ed {
            // 参考 Excel:直接键入即替换原内容 —— 写入首字符并全选,
            // 继续输入的字符会顶掉它,光标停在内容末尾
            ed.update(cx, |st, cx| {
                st.set_value(ch, window, cx);
                st.select_all(window, cx);
            });
        }
    }
    /// 在 action 分发之前接管 CSV 编辑态的 Tab/Shift+Tab(见构造处的 keystroke 拦截器)。
    /// 返回 true 表示已处理,调用方应阻止输入框自身的 Tab 行为。
    pub(super) fn csv_intercept_tab(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(self.dialog, Dialog::None)
            || self
                .settings_panel
                .as_ref()
                .and_then(|d| d.capture.clone())
                .is_some()
        {
            return false;
        }
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        if self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref())
            .is_none()
        {
            return false;
        }
        let dir: i32 = if shift { -1 } else { 1 };
        self.csv_advance_edit(0, dir, window, cx);
        true
    }
    /// 提交当前就地编辑并把输入框移动到相邻单元格(Excel 式 Tab/Enter 连续编辑)。
    ///
    /// 复用同一个输入框实体:提交值后把输入框挪到新格并刷新内容,焦点始终留在它上面,
    /// 避免提交时把焦点交回根节点、重建成新输入框却拿不到焦点。
    pub(super) fn csv_advance_edit(
        &mut self,
        drow: i32,
        dcol: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 复用同一个输入框:先提交当前值但不销毁它,焦点因此不会离开输入框
        let Some((cur_cell, ed)) = self.csv_ui.get(&tab).and_then(|u| u.editing.clone()) else {
            return;
        };
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cur_cell.row, cur_cell.col, &value, true),
            None => return,
        };
        if changed {
            self.csv_touch(tab, cx);
        }
        // 移动游标;无处可去(且未新建行)时保持当前编辑态
        if !self.csv_move_cursor_linear(drow, dcol, cx) {
            return;
        }
        let Some(cell) = self.csv_cursor_cell(tab) else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        // 把同一个输入框挪到新格:刷新内容后仍持有焦点,可继续直接键入
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.cell(cell.row, cell.col).to_string())
            .unwrap_or_default();
        ed.update(cx, |s, cx| s.set_value(init, window, cx));
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        self.csv_ui_mut(tab).editing = Some((cell, ed));
        cx.notify();
    }
    /// Excel 式顺序移动:Tab 到右侧相邻格,行尾折到下一行行首;
    /// Enter 到下方相邻格,末行自动补一行。`drow` / `dcol` 只会传其中一个。
    /// 返回 false 表示无处可去且没有新建行。
    pub(super) fn csv_move_cursor_linear(
        &mut self,
        drow: i32,
        dcol: i32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        let (rows, cols, cur) = {
            let Some(d) = self.csv_doc_of(tab) else {
                return false;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            let cols = d.visible_columns();
            let cur = self.csv_ui.get(&tab).and_then(|u| u.cursor);
            (rows, cols, cur)
        };
        if cols.is_empty() {
            return false;
        }
        let start = cur.unwrap_or(CsvCell {
            row: rows.first().copied().unwrap_or(0),
            col: cols[0],
        });
        let ci = cols.iter().position(|c| *c == start.col).unwrap_or(0);
        let mut ri = rows.iter().position(|r| *r == start.row).unwrap_or(0);
        let mut new_row = false;
        let target_col = if dcol != 0 {
            let next = ci as i32 + dcol;
            if next >= 0 && (next as usize) < cols.len() {
                next as usize
            } else if dcol > 0 {
                // 行尾向右:折到下一行行首;没有下一行就补一行
                if ri + 1 < rows.len() {
                    ri += 1;
                } else {
                    new_row = true;
                }
                0
            } else {
                // 行首向左:折到上一行末列
                if ri == 0 {
                    return false;
                }
                ri -= 1;
                cols.len() - 1
            }
        } else if drow > 0 {
            if (ri as i32 + drow) < rows.len() as i32 {
                ri += drow as usize;
            } else {
                // 末行再向下:补一行落到新行
                new_row = true;
            }
            ci
        } else {
            if ri == 0 {
                return false;
            }
            ri -= 1;
            ci
        };
        if new_row {
            let ids = match self.csv_doc_of_mut(tab) {
                Some(d) => d.insert_rows(d.row_count(), 1),
                None => return false,
            };
            if ids.is_empty() {
                return false;
            }
            self.csv_after_edit(tab, cx);
            let visible: Vec<usize> = match self.csv_doc_of(tab) {
                Some(d) => d.visible_rows().to_vec(),
                None => return false,
            };
            // 新行可能被当前筛选隐藏:退回最后一个可见行,别把光标落在看不见的格子上
            ri = visible.len().saturating_sub(1);
        }
        let visible: Vec<usize> = match self.csv_doc_of(tab) {
            Some(d) => d.visible_rows().to_vec(),
            None => return false,
        };
        let Some(&row) = visible.get(ri.min(visible.len().saturating_sub(1))) else {
            return false;
        };
        let cell = CsvCell {
            row,
            col: cols[target_col.min(cols.len() - 1)],
        };
        let same = cur.is_some_and(|c| c.row == cell.row && c.col == cell.col);
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        let ui = self.csv_ui_mut(tab);
        ui.prev_cell = cur;
        ui.anchor = Some(cell);
        ui.cursor = Some(cell);
        cx.notify();
        true
    }
    /// 提交就地编辑(保留会话:连续编辑同一单元格合并成一条撤销)
    pub(super) fn csv_commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((cell, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.editing.take()) else {
            return;
        };
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cell.row, cell.col, &value, true),
            None => return,
        };
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        if changed {
            self.csv_touch(tab, cx);
        } else {
            cx.notify();
        }
    }
    /// 取消就地编辑
    pub(super) fn csv_cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.editing = None;
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }
    /// 键盘导航:在可见行列之间移动当前单元格
    pub(super) fn csv_move_cursor(
        &mut self,
        drow: i32,
        dcol: i32,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (rows, cols, cur) = {
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            let cols = d.visible_columns();
            let cur = self.csv_ui.get(&tab).and_then(|u| u.cursor);
            (rows, cols, cur)
        };
        if rows.is_empty() || cols.is_empty() {
            return;
        }
        let start = cur.unwrap_or(CsvCell {
            row: rows[0],
            col: cols[0],
        });
        let ri = rows
            .iter()
            .position(|r| *r == start.row)
            .unwrap_or(0)
            .saturating_add_signed(drow as isize)
            .min(rows.len() - 1);
        let ci = cols
            .iter()
            .position(|c| *c == start.col)
            .unwrap_or(0)
            .saturating_add_signed(dcol as isize)
            .min(cols.len() - 1);
        let cell = CsvCell {
            row: rows[ri],
            col: cols[ci],
        };
        let same = cur.is_some_and(|c| c.row == cell.row && c.col == cell.col);
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        let ui = self.csv_ui_mut(tab);
        if !extend || ui.anchor.is_none() {
            ui.anchor = Some(cell);
        }
        ui.cursor = Some(cell);
        // 让当前行保持在视口内
        if drow != 0 {
            if let Some(u) = self.csv_ui.get(&tab) {
                u.list.scroll_to_item(ri, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }
    /// 行尺寸缓存签名:可见行数 + 换行/字号/列宽总和(模型变更由 `sizes = None` 直接失效)
    pub(super) fn csv_sizes_sig(rows: usize, wrap: bool, font: f32, total_w: f32) -> u64 {
        let mut h: u64 = rows as u64;
        h = h.wrapping_mul(31).wrapping_add(wrap as u64);
        h = h.wrapping_mul(31).wrapping_add(font.to_bits() as u64);
        h = h.wrapping_mul(31).wrapping_add(total_w.to_bits() as u64);
        h
    }
}
