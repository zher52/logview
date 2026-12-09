// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 模型查询:行列下标、列名与列宽

use super::*;

impl CsvDoc {
    // ---- 查询 ----

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }
    pub fn column_count(&self) -> usize {
        self.columns.len()
    }
    /// 可见行(筛选后的源行下标);无筛选时即 0..rows.len()
    pub fn visible_rows(&self) -> &[usize] {
        &self.visible
    }
    pub fn visible_row_count(&self) -> usize {
        self.visible.len()
    }
    /// 第 `ix` 行在当前列过滤下是否可见(供「新增行被筛选隐藏」提示使用,不重建整个可见集)
    pub fn row_visible(&self, ix: usize) -> bool {
        self.rows.get(ix).is_some_and(|r| self.row_passes(r))
    }
    /// 可见列(按下标,跳过隐藏列)
    pub fn visible_columns(&self) -> Vec<usize> {
        (0..self.columns.len())
            .filter(|i| !self.hidden.contains(&self.columns[*i].id))
            .collect()
    }
    pub fn is_hidden(&self, col: ColumnId) -> bool {
        self.hidden.contains(&col)
    }
    pub fn column_index(&self, id: ColumnId) -> Option<usize> {
        self.columns.iter().position(|c| c.id == id)
    }
    pub fn row_index(&self, id: RowId) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }
    pub fn column_id_at(&self, ix: usize) -> Option<ColumnId> {
        self.columns.get(ix).map(|c| c.id)
    }
    pub fn row_id_at(&self, ix: usize) -> Option<RowId> {
        self.rows.get(ix).map(|r| r.id)
    }
    pub fn cell(&self, row_ix: usize, col_ix: usize) -> &str {
        self.rows
            .get(row_ix)
            .and_then(|r| r.cells.get(col_ix))
            .map(|s| &**s)
            .unwrap_or("")
    }
    /// 显示用列名:空表头回退到「列N」(N 按当前顺序,1 起)
    pub fn column_name(&self, ix: usize) -> &str {
        self.columns.get(ix).map(|c| c.name.as_str()).unwrap_or("")
    }
    /// 列宽:未手动调整过时按内容采样估算
    pub fn column_width(&self, ix: usize) -> f32 {
        if let Some(w) = self.columns.get(ix).and_then(|c| self.widths.get(&c.id)) {
            return *w;
        }
        let mut longest = self.column_name(ix).chars().count();
        for r in self.visible.iter().take(WIDTH_SAMPLE) {
            if let Some(c) = self.rows[*r].cells.get(ix) {
                let n = c.chars().count().min(48);
                longest = longest.max(n);
            }
        }
        (longest as f32 * 7.4 + 24.0).clamp(56.0, 420.0)
    }
    /// 数值列判定:逐列采样最多 `NUMERIC_SAMPLE` 个非空单元格,数值占比 ≥ 80% 即算数值列
    /// (界面据此右对齐文本并用数字配色)。全空列不算数值列;结果按列下标给出(含隐藏列)。
    pub fn numeric_columns(&self) -> Vec<bool> {
        let cols = self.columns.len();
        let mut tested = vec![0usize; cols];
        let mut nums = vec![0usize; cols];
        for row in &self.rows {
            let mut done = true;
            for ci in 0..cols {
                if tested[ci] >= NUMERIC_SAMPLE {
                    continue;
                }
                done = false;
                let Some(cell) = row.cells.get(ci) else {
                    continue;
                };
                let t = cell.trim();
                if t.is_empty() {
                    continue;
                }
                tested[ci] += 1;
                if is_numeric(t) {
                    nums[ci] += 1;
                }
            }
            if done {
                break;
            }
        }
        (0..cols)
            .map(|ci| tested[ci] > 0 && nums[ci] * 5 >= tested[ci] * 4)
            .collect()
    }
    pub fn set_column_width(&mut self, id: ColumnId, w: f32) {
        self.widths.insert(id, w.clamp(40.0, 900.0));
    }
}
