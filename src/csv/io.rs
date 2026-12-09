// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 序列化、代码面板文本与磁盘保存

use super::*;

impl CsvDoc {
    // ---- 序列化与保存 ----

    /// 按当前模型序列化为文本(表头按 `has_header` 决定是否写出)
    pub fn to_text(&self) -> String {
        let mut wtr = csv::WriterBuilder::new()
            .delimiter(self.delimiter.byte())
            .quote(self.quote)
            .quote_style(csv::QuoteStyle::Necessary)
            .terminator(self.line_ending.terminator())
            .flexible(true)
            .from_writer(Vec::new());
        if self.has_header {
            let head: Vec<&str> = self.columns.iter().map(|c| c.name.as_str()).collect();
            let _ = wtr.write_record(head);
        }
        for row in &self.rows {
            let _ = wtr.write_record(row.cells.iter().map(|c| &**c));
        }
        let _ = wtr.flush();
        let bytes = wtr.into_inner().unwrap_or_default();
        String::from_utf8(bytes).unwrap_or_default()
    }
    /// 代码面板的初始文本:无修改时给原始文本,有修改时给序列化结果
    pub fn editor_text(&self) -> String {
        match (&self.original_text, self.dirty) {
            (Some(t), false) => t.clone(),
            _ => self.to_text(),
        }
    }
    /// 用代码面板的内容替换模型(解析失败时返回错误,调用方保留代码面板)
    pub fn replace_from_text(&mut self, text: &str) -> Result<(), String> {
        let mode = if self.has_header {
            HeaderMode::Always
        } else {
            HeaderMode::Never
        };
        let parsed = parse_text(text, self.delimiter, mode, usize::MAX);
        if let Some(CsvIssue {
            line,
            kind: CsvIssueKind::Parse(msg),
        }) = parsed
            .issues
            .iter()
            .find(|i| matches!(i.kind, CsvIssueKind::Parse(_)))
        {
            return Err(format!("{}|{}", line, msg));
        }
        // 重建模型(保持列 id 稳定:按顺序复用旧 id,多出的列分配新 id)
        let old_ids: Vec<(ColumnId, String)> = self
            .columns
            .iter()
            .map(|c| (c.id, c.name.clone()))
            .collect();
        let mut next_col = self.next_col_id;
        let columns: Vec<CsvColumn> = parsed
            .columns
            .iter()
            .map(|name| {
                // 按表头名匹配旧列,同名按出现顺序配对
                let id = old_ids
                    .iter()
                    .find(|(_, n)| n == name)
                    .map(|(id, _)| *id)
                    .unwrap_or_else(|| {
                        let id = next_col;
                        next_col += 1;
                        id
                    });
                CsvColumn {
                    id,
                    name: name.clone(),
                }
            })
            .collect();
        // 去重:同一旧 id 只允许用一次
        let mut seen: BTreeSet<ColumnId> = BTreeSet::new();
        let mut columns: Vec<CsvColumn> = columns
            .into_iter()
            .map(|mut c| {
                if !seen.insert(c.id) {
                    c.id = next_col;
                    next_col += 1;
                }
                c
            })
            .collect();
        for c in columns.iter_mut() {
            // 未命名的列保持空名(界面显示「列N」)
            if c.name.is_empty() {
                c.name = String::new();
            }
        }
        let mut next_row = self.next_row_id;
        let rows: Vec<CsvRow> = parsed
            .rows
            .into_iter()
            .map(|cells| {
                let id = next_row;
                next_row += 1;
                CsvRow {
                    id,
                    cells: cells.into_iter().map(|c| c.into_boxed_str()).collect(),
                }
            })
            .collect();
        self.next_col_id = next_col;
        self.next_row_id = next_row;
        self.columns = columns;
        self.rows = rows;
        self.issues = parsed.issues;
        // 代码面板改过内容 = 模型与磁盘不一致;清空表格撤销栈(两侧各自独立)
        self.undo.clear();
        self.redo.clear();
        self.cell_session = None;
        self.dirty = true;
        let n = self.columns.len();
        self.fix_shape(n);
        let live: BTreeSet<ColumnId> = self.columns.iter().map(|c| c.id).collect();
        self.hidden.retain(|id| live.contains(id));
        self.filters.retain(|id, _| live.contains(id));
        self.widths.retain(|id, _| live.contains(id));
        self.recompile_filters();
        self.rebuild_visible();
        Ok(())
    }
    /// 序列化后的文本里首个无法用目标编码表示的字符位置(行下标, 列下标)
    pub fn first_unencodable_cell(&self) -> Option<(usize, usize)> {
        if self.encoding == "UTF-8" {
            return None;
        }
        for (ri, row) in self.rows.iter().enumerate() {
            for (ci, cell) in row.cells.iter().enumerate() {
                if crate::encoding::first_unencodable(self.encoding, cell).is_some() {
                    return Some((ri, ci));
                }
            }
        }
        None
    }
    /// 序列化(无修改时直接给原始字节)
    pub fn payload(&self) -> Vec<u8> {
        if !self.dirty {
            if let Some(b) = &self.original_bytes {
                return b.clone();
            }
        }
        crate::encoding::encode_bytes(self.encoding, &self.to_text(), self.bom)
    }
    /// 写回磁盘:同目录临时文件 + 原子替换,保留原文件权限
    pub fn save(&mut self) -> Result<(), SaveError> {
        if let Some((row, col)) = self.first_unencodable_cell() {
            return Err(SaveError::Unencodable {
                row,
                col,
                encoding: self.encoding.to_string(),
            });
        }
        let payload = self.payload();
        write_atomic(&self.path, &payload).map_err(SaveError::Io)?;
        let (mtime, len) = disk_state(&self.path);
        self.disk = DiskState { mtime, len };
        self.original_bytes = Some(payload);
        self.original_text = Some(self.to_text());
        self.undo.clear();
        self.redo.clear();
        self.cell_session = None;
        self.dirty = false;
        Ok(())
    }
    /// 磁盘上是否已被外部修改
    pub fn externally_modified(&self) -> bool {
        let (mtime, len) = disk_state(&self.path);
        DiskState { mtime, len } != self.disk && self.disk.len > 0
    }
}
