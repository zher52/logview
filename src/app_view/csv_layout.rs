// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 布局与行高

use super::*;

/// 单元格可用文本宽度:列宽(BorderBox)减去左右各 6px 内边距与右侧 1px 分隔线。
///
/// 行高估算(`csv_row_height`)与文本渲染(`render_csv_rows`)必须用同一口径:
/// 估算按这个宽度折行,渲染若更宽就会溢出到分隔线下被裁、更窄就会多折一行。
pub(super) const CSV_CELL_PAD: f32 = 13.0;
pub(super) fn csv_cell_text_width(w: f32) -> f32 {
    (w - CSV_CELL_PAD).max(16.0)
}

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
            // 传原文(含字段内嵌换行):渲染换行时同样给原文,行高必须覆盖全部内容
            let text = d.cell(row_ix, *ix);
            h = h.max(estimate_row_height(
                text,
                csv_cell_text_width(*w),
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
                height: px(self.csv_edit_row_height(
                    tab,
                    *src,
                    layout,
                    Self::csv_row_height(d, *src, layout, wrap),
                )),
            })
            .collect()
    }
    /// 就地编辑中的单元格所在行:行高临时放大到能放得下多行输入框。
    ///
    /// 「不换行」时多行单元格只占一行高,而编辑框要有单元格自身的行数那么高,
    /// 否则编辑框会溢出到下一行;退出编辑后由 `CsvUi.sizes` 失效复原。
    pub(super) fn csv_edit_row_height(
        &self,
        tab: u64,
        row_ix: usize,
        layout: &CsvLayout,
        h: f32,
    ) -> f32 {
        let Some((cell, _)) = self.csv_ui.get(&tab).and_then(|u| u.editing.as_ref()) else {
            return h;
        };
        if cell.row != row_ix {
            return h;
        }
        let lines = self
            .csv_doc_of(tab)
            .map(|d| d.cell(row_ix, cell.col).split('\n').count())
            .unwrap_or(1)
            .max(1);
        h.max(lines as f32 * layout.row_h)
    }
}
