// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 光标/行/列复制粘贴

use super::*;

impl AppView {
    /// 当前单元格(优先光标,其次选区左上角)
    pub(super) fn csv_cursor_cell(&self, tab: u64) -> Option<CsvCell> {
        let ui = self.csv_ui.get(&tab)?;
        ui.cursor
    }
    /// 选区覆盖的模型行 id
    pub(super) fn csv_selected_row_ids(&self, tab: u64) -> Vec<crate::csv::RowId> {
        let (Some(d), Some(u)) = (self.csv_doc_of(tab), self.csv_ui.get(&tab)) else {
            return Vec::new();
        };
        match Self::csv_rect(d, u) {
            Some((r0, r1, _, _)) => (r0..=r1).filter_map(|r| d.row_id_at(r)).collect(),
            None => Vec::new(),
        }
    }
    /// 复制命中的整行(按可见列拼 TSV)
    pub(super) fn csv_copy_row(
        &mut self,
        at: Option<gpui_kit::Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(cur) = self.csv_cursor_cell(tab) else {
                return;
            };
            let cols = d.visible_columns();
            (!cols.is_empty()).then(|| d.copy_tsv(&[cur.row], &cols))
        }) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }
    /// 复制命中的整列(按可见行拼 TSV)
    pub(super) fn csv_copy_col(
        &mut self,
        at: Option<gpui_kit::Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(cur) = self.csv_cursor_cell(tab) else {
                return;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            (!rows.is_empty()).then(|| d.copy_tsv(&rows, &[cur.col]))
        }) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }
    /// 选区矩形(源行区间, 源列区间);无光标时返回 None
    pub(super) fn csv_rect(
        d: &crate::csv::CsvDoc,
        ui: &CsvUi,
    ) -> Option<(usize, usize, usize, usize)> {
        if d.row_count() == 0 || d.column_count() == 0 {
            return None;
        }
        let cur = ui.cursor.or(ui.anchor)?;
        let anc = ui.anchor.unwrap_or(cur);
        let mut r0 = cur.row.min(anc.row);
        let mut r1 = cur.row.max(anc.row);
        let mut c0 = cur.col.min(anc.col);
        let mut c1 = cur.col.max(anc.col);
        r0 = r0.min(d.row_count() - 1);
        r1 = r1.min(d.row_count() - 1);
        c0 = c0.min(d.column_count() - 1);
        c1 = c1.min(d.column_count() - 1);
        Some((r0, r1, c0, c1))
    }
    /// 复制选区为 TSV(只取可见行/列,隐藏列与过滤掉的行不参与)
    pub(super) fn csv_copy(&mut self, at: Option<gpui_kit::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(ui) = self.csv_ui.get(&tab) else {
                return;
            };
            let rect = Self::csv_rect(d, ui);
            rect.map(|(r0, r1, c0, c1)| {
                let rows: Vec<usize> = d
                    .visible_rows()
                    .iter()
                    .copied()
                    .filter(|r| *r >= r0 && *r <= r1)
                    .collect();
                let cols: Vec<usize> = d
                    .visible_columns()
                    .into_iter()
                    .filter(|c| *c >= c0 && *c <= c1)
                    .collect();
                (!rows.is_empty() && !cols.is_empty()).then(|| d.copy_tsv(&rows, &cols))
            })
        })
        .flatten() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }
    /// 以当前单元格为锚点粘贴 TSV(需要编辑态)
    pub(super) fn csv_paste(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(cell) = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.cursor)
            .or(Some(CsvCell { row: 0, col: 0 }))
        else {
            return;
        };
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.paste_tsv(cell.row, cell.col, &text),
            None => return,
        };
        if changed {
            self.csv_after_edit(tab, cx);
        }
    }
}
