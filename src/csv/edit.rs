// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元格、行、列的编辑操作与撤销记录

use super::*;

impl CsvDoc {
    // ---- 单元格编辑 ----

    /// 提交一个单元格;`session` 为真时与上一次同一单元格的提交合并成一条撤销记录
    pub fn set_cell(&mut self, row_ix: usize, col_ix: usize, value: &str, session: bool) -> bool {
        let (row_id, col_id) = match (self.row_id_at(row_ix), self.column_id_at(col_ix)) {
            (Some(r), Some(c)) => (r, c),
            _ => return false,
        };
        let before = self.cell(row_ix, col_ix).to_string();
        if before == value {
            return false;
        }
        self.rows[row_ix].cells[col_ix] = value.into();
        let merged = session
            && self.cell_session == Some((row_id, col_id))
            && matches!(self.undo.last(), Some(CsvEdit::Cell { row, col, .. }) if *row == row_id && *col == col_id);
        if merged {
            if let Some(CsvEdit::Cell { after, .. }) = self.undo.last_mut() {
                *after = value.to_string();
            }
        } else {
            self.push_edit(CsvEdit::Cell {
                row: row_id,
                col: col_id,
                before,
                after: value.to_string(),
            });
        }
        self.cell_session = Some((row_id, col_id));
        self.after_edit();
        true
    }
    /// 结束单元格编辑会话(下次提交开新的一条撤销记录)
    pub fn end_cell_session(&mut self) {
        self.cell_session = None;
    }
    // ---- 行操作 ----

    pub(super) fn new_row(&mut self) -> CsvRow {
        let id = self.next_row_id;
        self.next_row_id += 1;
        CsvRow {
            id,
            cells: vec!["".into(); self.columns.len()],
        }
    }
    /// 在第 `at` 行之上插入 `count` 行(模型下标;`at == len` 即末尾追加)
    pub fn insert_rows(&mut self, at: usize, count: usize) -> Vec<RowId> {
        if count == 0 {
            return Vec::new();
        }
        let at = at.min(self.rows.len());
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            rows.push(self.new_row());
        }
        let ids: Vec<RowId> = rows.iter().map(|r| r.id).collect();
        self.rows.splice(at..at, rows.iter().cloned());
        self.push_edit(CsvEdit::InsertRows { at, rows });
        self.after_edit();
        ids
    }
    /// 删除若干行(按 id);连续的一段合并成一条撤销记录。返回实际删除条数
    pub fn delete_rows(&mut self, ids: &[RowId]) -> usize {
        let mut ix: Vec<usize> = ids.iter().filter_map(|id| self.row_index(*id)).collect();
        ix.sort_unstable();
        ix.dedup();
        if ix.is_empty() {
            return 0;
        }
        // 切成连续段:每段一条撤销记录,多行删除一次撤销即可恢复
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for i in ix {
            match runs.last_mut() {
                Some((_, end)) if *end + 1 == i => *end = i,
                _ => runs.push((i, i)),
            }
        }
        // 从后往前删;每段的编辑记录按段起点升序入栈,撤销时自然从后往前恢复
        let n: usize = runs.iter().map(|(s, e)| e - s + 1).sum();
        for (start, end) in runs.iter().rev() {
            let rows: Vec<CsvRow> = self.rows[*start..=*end].to_vec();
            self.rows.drain(*start..=*end);
            self.push_edit(CsvEdit::DeleteRows { at: *start, rows });
        }
        self.after_edit();
        n
    }
    // ---- 列操作 ----

    pub(super) fn new_column(&mut self, name: String, at: usize) -> (CsvColumn, Vec<String>) {
        let id = self.next_col_id;
        self.next_col_id += 1;
        let column = CsvColumn { id, name };
        let values = vec![String::new(); self.rows.len()];
        let _ = at;
        (column, values)
    }
    /// 在第 `at` 列左侧插入一列(空);返回新列 id
    pub fn insert_column(&mut self, at: usize, name: Option<String>) -> ColumnId {
        let at = at.min(self.columns.len());
        let (column, values) = self.new_column(name.unwrap_or_default(), at);
        let id = column.id;
        self.columns.insert(at, column.clone());
        for row in &mut self.rows {
            row.cells.insert(at, "".into());
        }
        self.push_edit(CsvEdit::InsertColumn { at, column, values });
        self.after_edit();
        id
    }
    /// 删除一列(保留数据用于撤销)
    pub fn delete_column(&mut self, ix: usize) -> bool {
        if ix >= self.columns.len() || self.columns.len() <= 1 {
            return false;
        }
        let column = self.columns.remove(ix);
        let values: Vec<String> = self
            .rows
            .iter_mut()
            .map(|r| {
                let v = r.cells.remove(ix);
                v.into_string()
            })
            .collect();
        self.hidden.remove(&column.id);
        self.filters.remove(&column.id);
        self.widths.remove(&column.id);
        self.push_edit(CsvEdit::DeleteColumn {
            at: ix,
            column,
            values,
        });
        self.recompile_filters();
        self.after_edit();
        true
    }
    /// 重命名列;返回 Err 说明名字非法(空或与其它列重名)
    pub fn rename_column(&mut self, ix: usize, name: &str) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("empty".into());
        }
        if self
            .columns
            .iter()
            .enumerate()
            .any(|(i, c)| i != ix && c.name == name)
        {
            return Err("duplicate".into());
        }
        let Some(col) = self.columns.get(ix) else {
            return Err("missing".into());
        };
        let (id, before) = (col.id, col.name.clone());
        if before == name {
            return Ok(());
        }
        self.columns[ix].name = name.clone();
        self.push_edit(CsvEdit::RenameColumn {
            id,
            before,
            after: name,
        });
        self.after_edit();
        Ok(())
    }
    /// 把第 `from` 列移动到 `to` 位置(保存按当前列顺序写出)
    pub fn move_column(&mut self, from: usize, to: usize) -> bool {
        if from >= self.columns.len() || to >= self.columns.len() || from == to {
            return false;
        }
        let id = self.columns[from].id;
        let col = self.columns.remove(from);
        self.columns.insert(to, col);
        for row in &mut self.rows {
            let v = row.cells.remove(from);
            row.cells.insert(to, v);
        }
        self.push_edit(CsvEdit::MoveColumn { id, from, to });
        self.after_edit();
        true
    }
    pub fn set_hidden(&mut self, id: ColumnId, hidden: bool) {
        if hidden {
            self.hidden.insert(id);
        } else {
            self.hidden.remove(&id);
        }
    }
}
