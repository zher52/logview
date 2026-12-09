// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 列过滤编译与可见行重建

use super::*;

impl CsvDoc {
    // ---- 筛选 ----

    pub fn set_filter(&mut self, col: ColumnId, filter: Option<ColumnFilter>) {
        match filter {
            Some(f) if !f.is_empty() => {
                self.filters.insert(col, f);
            }
            _ => {
                self.filters.remove(&col);
            }
        }
        self.recompile_filters();
        self.rebuild_visible();
    }
    pub fn clear_filters(&mut self) {
        if self.filters.is_empty() {
            return;
        }
        self.filters.clear();
        self.recompile_filters();
        self.rebuild_visible();
    }
    pub fn filters_active(&self) -> bool {
        !self.filters.is_empty()
    }
    /// 重编译全部过滤条件;失败的列保留上一次有效匹配器并记录原因
    pub(super) fn recompile_filters(&mut self) {
        let mut cache: BTreeMap<ColumnId, FilterMatcher> = BTreeMap::new();
        let mut err: Option<(ColumnId, String)> = None;
        let entries: Vec<(ColumnId, ColumnFilter)> =
            self.filters.iter().map(|(k, v)| (*k, v.clone())).collect();
        for (id, f) in entries {
            match FilterMatcher::compile(&f) {
                Ok(m) => {
                    cache.insert(id, m);
                }
                Err(e) => {
                    // 保留上一次有效结果,避免输入到一半时结果整表清空
                    if let Some(prev) = self.filter_cache.get(&id) {
                        cache.insert(id, prev.clone());
                    }
                    err = Some((id, e));
                }
            }
        }
        self.filter_cache = cache;
        self.filter_err = err;
    }
    pub(super) fn row_passes(&self, row: &CsvRow) -> bool {
        for (id, m) in &self.filter_cache {
            let Some(ix) = self.column_index(*id) else {
                continue;
            };
            let cell = row.cells.get(ix).map(|s| &**s).unwrap_or("");
            if !m.matches(cell) {
                return false;
            }
        }
        true
    }
    /// 重建可见行(筛选、单元格提交、结构变更后调用)
    pub fn rebuild_visible(&mut self) {
        if self.filter_cache.is_empty() {
            self.visible.clear();
            self.visible.extend(0..self.rows.len());
            return;
        }
        let mut out = Vec::with_capacity(self.visible.len().max(64));
        for (i, row) in self.rows.iter().enumerate() {
            if self.row_passes(row) {
                out.push(i);
            }
        }
        self.visible = out;
    }
    /// 第 `vix` 个可见行对应的源行下标
    pub fn source_row(&self, vix: usize) -> Option<usize> {
        self.visible.get(vix).copied()
    }
}
