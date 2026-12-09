// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 布局与行高

use super::*;

impl AppView {
    /// 行尺寸缓存签名:可见行数 + 换行/字号/列宽总和(模型变更由 `sizes = None` 直接失效)
    pub(super) fn csv_sizes_sig(rows: usize, wrap: bool, font: f32, total_w: f32) -> u64 {
        let mut h: u64 = rows as u64;
        h = h.wrapping_mul(31).wrapping_add(wrap as u64);
        h = h.wrapping_mul(31).wrapping_add(font.to_bits() as u64);
        h = h.wrapping_mul(31).wrapping_add(total_w.to_bits() as u64);
        h
    }
    // ---------- CSV/TSV 文档视图:几何 ----------

    /// 行号列宽
    pub(super) const CSV_ROWNUM_W: f32 = 52.0;
    /// 计算列几何:可见列宽 + 行号列 + 内容总宽(每帧只算一次)
    pub(super) fn csv_layout(
        d: &csv::CsvDoc,
        row_numbers: bool,
        font: f32,
        row_h: f32,
    ) -> CsvLayout {
        let row_num_w = if row_numbers { Self::CSV_ROWNUM_W } else { 0.0 };
        let mut cols = Vec::with_capacity(d.columns.len());
        let mut x = row_num_w;
        for ix in d.visible_columns() {
            let Some(id) = d.column_id_at(ix) else {
                continue;
            };
            let w = d.column_width(ix);
            cols.push((id, ix, w, x));
            x += w;
        }
        CsvLayout {
            cols,
            row_num_w,
            total_w: x.max(1.0),
            row_h,
            header_h: (row_h + 8.0).max(28.0),
            font,
        }
    }
    /// 单行高:不换行时固定行高,换行时按各单元格估算取最大
    pub(super) fn csv_row_height(
        d: &csv::CsvDoc,
        row_ix: usize,
        layout: &CsvLayout,
        wrap: bool,
    ) -> f32 {
        if !wrap {
            return layout.row_h;
        }
        let char_w = (layout.font * 0.6).max(1.0);
        let mut h = layout.row_h;
        for (_, ix, w, _) in &layout.cols {
            let text = d.cell(row_ix, *ix);
            h = h.max(estimate_row_height(
                text,
                (w - 12.0).max(16.0),
                char_w,
                layout.row_h,
            ));
        }
        h
    }
    /// 计算全部可见行的尺寸(虚拟列表只取高度,宽度统一为内容总宽)
    pub(super) fn csv_compute_sizes(
        &self,
        tab: u64,
        layout: &CsvLayout,
        wrap: bool,
    ) -> Vec<Size<Pixels>> {
        let Some(d) = self.csv_doc_of(tab) else {
            return Vec::new();
        };
        let w = px(layout.total_w);
        d.visible_rows()
            .iter()
            .map(|src| Size {
                width: w,
                height: px(Self::csv_row_height(d, *src, layout, wrap)),
            })
            .collect()
    }
}
