// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 按键处理

use super::*;

impl AppView {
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
}
