// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 撤销/重做栈与编辑应用、回滚

use super::*;

impl CsvDoc {
    // ---- 撤销 / 重做 ----

    pub(super) fn push_edit(&mut self, e: CsvEdit) {
        self.undo.push(e);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.cell_session = None;
    }
    /// 编辑后的统一收尾:重建可见行 + 标脏
    pub(super) fn after_edit(&mut self) {
        self.rebuild_visible();
        self.dirty = !self.undo.is_empty();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        self.revert(&e);
        self.redo.push(e);
        self.after_edit();
        true
    }
    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        self.apply(&e);
        self.undo.push(e);
        self.after_edit();
        true
    }
    pub(super) fn apply(&mut self, e: &CsvEdit) {
        match e {
            CsvEdit::Cell {
                row, col, after, ..
            } => {
                if let (Some(r), Some(c)) = (self.row_index(*row), self.column_index(*col)) {
                    self.rows[r].cells[c] = after.as_str().into();
                }
            }
            CsvEdit::InsertRows { at, rows } => {
                let at = (*at).min(self.rows.len());
                self.rows.splice(at..at, rows.iter().cloned());
            }
            CsvEdit::DeleteRows { at, rows } => {
                let end = (*at + rows.len()).min(self.rows.len());
                if *at < end {
                    self.rows.drain(*at..end);
                }
            }
            CsvEdit::InsertColumn { at, column, .. } => {
                let at = (*at).min(self.columns.len());
                self.columns.insert(at, column.clone());
                for row in &mut self.rows {
                    row.cells.insert(at, "".into());
                }
            }
            CsvEdit::DeleteColumn { at, .. } => {
                if *at < self.columns.len() {
                    self.columns.remove(*at);
                    for row in &mut self.rows {
                        if *at < row.cells.len() {
                            row.cells.remove(*at);
                        }
                    }
                }
            }
            CsvEdit::RenameColumn { id, after, .. } => {
                if let Some(i) = self.column_index(*id) {
                    self.columns[i].name = after.clone();
                }
            }
            CsvEdit::MoveColumn { id, from, to } => {
                let _ = id;
                if *from < self.columns.len() && *to < self.columns.len() {
                    let c = self.columns.remove(*from);
                    self.columns.insert(*to, c);
                    for row in &mut self.rows {
                        let v = row.cells.remove(*from);
                        row.cells.insert(*to, v);
                    }
                }
            }
        }
    }
    pub(super) fn revert(&mut self, e: &CsvEdit) {
        match e {
            CsvEdit::Cell {
                row, col, before, ..
            } => {
                if let (Some(r), Some(c)) = (self.row_index(*row), self.column_index(*col)) {
                    self.rows[r].cells[c] = before.as_str().into();
                }
            }
            CsvEdit::InsertRows { at, rows } => {
                for _ in rows {
                    if *at < self.rows.len() {
                        self.rows.remove(*at);
                    }
                }
            }
            CsvEdit::DeleteRows { at, rows } => {
                let at = (*at).min(self.rows.len());
                self.rows.splice(at..at, rows.iter().cloned());
            }
            CsvEdit::InsertColumn { at, .. } => {
                if *at < self.columns.len() {
                    self.columns.remove(*at);
                    for row in &mut self.rows {
                        if *at < row.cells.len() {
                            row.cells.remove(*at);
                        }
                    }
                }
            }
            CsvEdit::DeleteColumn { at, column, values } => {
                let at = (*at).min(self.columns.len());
                self.columns.insert(at, column.clone());
                for (i, row) in self.rows.iter_mut().enumerate() {
                    let v = values.get(i).cloned().unwrap_or_default();
                    row.cells.insert(at, v.into());
                }
            }
            CsvEdit::RenameColumn { id, before, .. } => {
                if let Some(i) = self.column_index(*id) {
                    self.columns[i].name = before.clone();
                }
            }
            CsvEdit::MoveColumn { id, from, to } => {
                let _ = id;
                if *to < self.columns.len() && *from < self.columns.len() {
                    let c = self.columns.remove(*to);
                    self.columns.insert(*from, c);
                    for row in &mut self.rows {
                        let v = row.cells.remove(*to);
                        row.cells.insert(*from, v);
                    }
                }
            }
        }
    }
}
