// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 文档模型:CsvDoc 定义与加载/重建

use super::*;

/// CSV 文档
pub struct CsvDoc {
    pub path: PathBuf,
    pub delimiter: Delimiter,
    pub quote: u8,
    pub line_ending: LineEnding,
    pub has_header: bool,
    pub columns: Vec<CsvColumn>,
    pub rows: Vec<CsvRow>,
    /// 隐藏列(仍在 `columns`/`rows` 中,保存时完整写出)
    pub hidden: BTreeSet<ColumnId>,
    /// 每列过滤条件(原始输入,供 popover 回显)
    pub filters: BTreeMap<ColumnId, ColumnFilter>,
    /// 列宽(文档内存态)
    pub widths: BTreeMap<ColumnId, f32>,
    pub editing: bool,
    pub pane: CsvPane,
    pub dirty: bool,
    pub undo: Vec<CsvEdit>,
    pub redo: Vec<CsvEdit>,
    /// 代码面板的编辑器(首次切到代码面板时创建)
    pub code_editor: Option<Entity<EditorState>>,
    pub encoding: &'static str,
    pub bom: bool,
    pub encoding_choice: Option<String>,
    /// 打开时的原始字节(无修改保存直接写回)
    pub original_bytes: Option<Vec<u8>>,
    /// 打开时的原始文本(表格无修改时代码面板显示它)
    pub original_text: Option<String>,
    pub issues: Vec<CsvIssue>,
    /// 打开时的磁盘快照
    pub disk: DiskState,
    /// 因行数/内存上限被截断(只读,编辑入口禁用)
    pub truncated: bool,
    /// 可见行缓存(筛选后的源行下标)
    pub(super) visible: Vec<usize>,
    pub(super) filter_cache: BTreeMap<ColumnId, FilterMatcher>,
    /// 正则编译失败的列与原因(弹层里标红)
    pub filter_err: Option<(ColumnId, String)>,
    pub(super) next_row_id: RowId,
    pub(super) next_col_id: ColumnId,
    /// 单元格连续编辑会话:同一单元格的连续提交合并成一条撤销记录
    pub(super) cell_session: Option<(RowId, ColumnId)>,
}
impl CsvDoc {
    /// 由已经解码好的文本构造文档(不做任何磁盘 IO)
    pub fn load(path: PathBuf, load: CsvLoad) -> CsvDoc {
        let CsvLoad {
            text,
            bytes,
            encoding,
            bom,
            delimiter,
            header,
            max_rows,
            prefer_tab,
            truncated,
        } = load;
        let line_ending = LineEnding::detect(&text);
        let delimiter = delimiter.unwrap_or_else(|| detect_delimiter(&text, prefer_tab));
        let ParseOutcome {
            columns: col_names,
            rows: cell_rows,
            issues,
            truncated: rows_truncated,
            has_header,
        } = parse_text(&text, delimiter, header, max_rows);
        let mut next_row_id: RowId = 1;
        let mut next_col_id: ColumnId = 1;
        let columns: Vec<CsvColumn> = col_names
            .into_iter()
            .map(|name| {
                let id = next_col_id;
                next_col_id += 1;
                CsvColumn { id, name }
            })
            .collect();
        let rows: Vec<CsvRow> = cell_rows
            .into_iter()
            .map(|cells| {
                let id = next_row_id;
                next_row_id += 1;
                CsvRow {
                    id,
                    cells: cells.into_iter().map(|c| c.into_boxed_str()).collect(),
                }
            })
            .collect();
        let ncols = columns.len();
        let mut doc = CsvDoc {
            path,
            delimiter,
            quote: b'"',
            line_ending,
            has_header,
            columns,
            rows,
            hidden: BTreeSet::new(),
            filters: BTreeMap::new(),
            widths: BTreeMap::new(),
            editing: false,
            pane: CsvPane::Table,
            dirty: false,
            undo: Vec::new(),
            redo: Vec::new(),
            code_editor: None,
            encoding,
            bom,
            encoding_choice: None,
            original_bytes: bytes,
            original_text: Some(text),
            issues,
            disk: DiskState::default(),
            truncated: truncated || rows_truncated,
            visible: Vec::new(),
            filter_cache: BTreeMap::new(),
            filter_err: None,
            next_row_id,
            next_col_id,
            cell_session: None,
        };
        doc.fix_shape(ncols);
        doc.rebuild_visible();
        doc
    }
    /// 用新读到的文本重建模型(编码切换 / 外部重新加载)
    ///
    /// 保留分隔符、表头策略、列顺序以外的显示态:隐藏列、筛选条件与列宽按
    /// **表头名**匹配迁移(同名表头按出现顺序一一对应,REQ 2.4.31)。
    /// 撤销栈、脏标记与代码编辑缓冲一并重置;解析失败时模型保持不变。
    #[allow(clippy::too_many_arguments)]
    pub fn reload(
        &mut self,
        text: String,
        bytes: Option<Vec<u8>>,
        encoding: &'static str,
        bom: bool,
        header: HeaderMode,
        max_rows: usize,
        truncated: bool,
    ) -> Result<(), String> {
        // 先按名字记下显示态,重建后再按名字贴回去
        let old_hidden: Vec<String> = self
            .columns
            .iter()
            .filter(|c| self.hidden.contains(&c.id))
            .map(|c| c.name.clone())
            .collect();
        let old_filters: Vec<(String, ColumnFilter)> = self
            .columns
            .iter()
            .filter_map(|c| self.filters.get(&c.id).map(|f| (c.name.clone(), f.clone())))
            .collect();
        let old_widths: Vec<(String, f32)> = self
            .columns
            .iter()
            .filter_map(|c| self.widths.get(&c.id).map(|w| (c.name.clone(), *w)))
            .collect();

        let line_ending = LineEnding::detect(&text);
        let delimiter = self.delimiter;
        let ParseOutcome {
            columns: col_names,
            rows: cell_rows,
            issues,
            truncated: rows_truncated,
            has_header,
        } = parse_text(&text, delimiter, header, max_rows);
        if let Some(issue) = issues
            .iter()
            .find(|i| matches!(i.kind, CsvIssueKind::Parse(_)))
        {
            let msg = match &issue.kind {
                CsvIssueKind::Parse(m) => m.clone(),
                CsvIssueKind::Open(m) => m.clone(),
                CsvIssueKind::Ragged { .. } => String::new(),
            };
            return Err(format!("{}|{}", issue.line, msg));
        }
        let mut next_row_id: RowId = 1;
        let mut next_col_id: ColumnId = 1;
        let columns: Vec<CsvColumn> = col_names
            .into_iter()
            .map(|name| {
                let id = next_col_id;
                next_col_id += 1;
                CsvColumn { id, name }
            })
            .collect();
        let rows: Vec<CsvRow> = cell_rows
            .into_iter()
            .map(|cells| {
                let id = next_row_id;
                next_row_id += 1;
                CsvRow {
                    id,
                    cells: cells.into_iter().map(|c| c.into_boxed_str()).collect(),
                }
            })
            .collect();
        // 按名字把显示态迁到新列 id 上
        let mut hidden = BTreeSet::new();
        let mut filters = BTreeMap::new();
        let mut widths = BTreeMap::new();
        for col in &columns {
            if old_hidden.contains(&col.name) {
                hidden.insert(col.id);
            }
            if let Some((_, f)) = old_filters.iter().find(|(n, _)| n == &col.name) {
                filters.insert(col.id, f.clone());
            }
            if let Some((_, w)) = old_widths.iter().find(|(n, _)| n == &col.name) {
                widths.insert(col.id, *w);
            }
        }
        self.line_ending = line_ending;
        self.has_header = has_header;
        self.columns = columns;
        self.rows = rows;
        self.hidden = hidden;
        self.filters = filters;
        self.widths = widths;
        self.issues = issues;
        self.encoding = encoding;
        self.bom = bom;
        self.encoding_choice = None;
        self.original_bytes = bytes;
        self.original_text = Some(text);
        self.dirty = false;
        self.undo.clear();
        self.redo.clear();
        self.cell_session = None;
        self.editing = false;
        self.code_editor = None;
        self.filter_err = None;
        self.filter_cache.clear();
        self.truncated = truncated || rows_truncated;
        self.next_row_id = next_row_id;
        self.next_col_id = next_col_id;
        let ncols = self.columns.len();
        self.fix_shape(ncols);
        self.rebuild_visible();
        Ok(())
    }
    /// 保证每行单元格数与列数一致(结构性修改后兜底)
    pub(super) fn fix_shape(&mut self, ncols: usize) {
        for row in &mut self.rows {
            if row.cells.len() < ncols {
                row.cells.resize(ncols, "".into());
            } else if row.cells.len() > ncols {
                row.cells.truncate(ncols);
            }
        }
    }
}
