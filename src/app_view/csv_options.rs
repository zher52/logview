// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 列/分隔符/表头开关

use super::*;

impl AppView {
    /// 清除全部列过滤
    pub(super) fn csv_clear_filters(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.clear_filters();
        }
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.filter = None;
            u.filter_input = None;
            // 筛选已清空,「新增行被当前筛选隐藏」的反馈不再成立
            u.hint = None;
        }
        self.csv_touch(tab, cx);
    }
    /// 列显隐切换(隐藏列仍写回文件)
    pub(super) fn csv_toggle_column(&mut self, col: crate::csv::ColumnId, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            let hidden = d.is_hidden(col);
            d.set_hidden(col, !hidden);
        }
        self.csv_touch(tab, cx);
    }
    /// 切换当前文档的分隔符(按新分隔符重新解析当前文本)
    pub(super) fn csv_set_delimiter(&mut self, dlm: crate::csv::Delimiter, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                // 文本已重新序列化时不能保留原始字节,否则保存会写回旧内容
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
            ),
            None => return,
        };
        let header = crate::csv::HeaderMode::parse(&self.settings.csv.header);
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                d.delimiter = dlm;
                d.reload(text, bytes, enc, bom, header, max_rows, truncated)
            }
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }
    /// 首行表头开关(按相反策略重新解析)
    pub(super) fn csv_toggle_header(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated, has_header) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
                d.has_header,
            ),
            None => return,
        };
        let header = if has_header {
            crate::csv::HeaderMode::Never
        } else {
            crate::csv::HeaderMode::Always
        };
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => d.reload(text, bytes, enc, bom, header, max_rows, truncated),
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }
}
