// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 矩形选区复制与 TSV 粘贴

use super::*;

impl CsvDoc {
    // ---- 复制 / 粘贴 ----

    /// 矩形区域复制为 TSV 文本(与源行下标/列下标对应)
    pub fn copy_tsv(&self, rows: &[usize], cols: &[usize]) -> String {
        let mut wtr = csv::WriterBuilder::new()
            .delimiter(b'\t')
            .quote(b'"')
            .quote_style(csv::QuoteStyle::Necessary)
            .terminator(csv::Terminator::Any(b'\n'))
            .flexible(true)
            .from_writer(Vec::new());
        for r in rows {
            let fields: Vec<&str> = cols.iter().map(|c| self.cell(*r, *c)).collect();
            let _ = wtr.write_record(fields);
        }
        let _ = wtr.flush();
        String::from_utf8(wtr.into_inner().unwrap_or_default()).unwrap_or_default()
    }
    /// 以 `(row_ix, col_ix)` 为锚点粘贴 TSV;越界自动扩展行列
    pub fn paste_tsv(&mut self, row_ix: usize, col_ix: usize, text: &str) -> bool {
        let mut rdr = csv::ReaderBuilder::new()
            .delimiter(b'\t')
            .quote(b'"')
            .has_headers(false)
            .flexible(true)
            .from_reader(text.as_bytes());
        let mut grid: Vec<Vec<String>> = Vec::new();
        for rec in rdr.records().flatten() {
            grid.push(rec.iter().map(|s| s.to_string()).collect());
        }
        if grid.is_empty() {
            return false;
        }
        let want_cols = col_ix + grid.iter().map(|r| r.len()).max().unwrap_or(0);
        while self.columns.len() < want_cols {
            let at = self.columns.len();
            self.insert_column(at, None);
        }
        let want_rows = row_ix + grid.len();
        if self.rows.len() < want_rows {
            let at = self.rows.len();
            self.insert_rows(at, want_rows - self.rows.len());
        }
        let mut changed = false;
        for (dr, cells) in grid.iter().enumerate() {
            for (dc, v) in cells.iter().enumerate() {
                changed |= self.set_cell(row_ix + dr, col_ix + dc, v, true);
            }
        }
        self.end_cell_session();
        changed
    }
}
