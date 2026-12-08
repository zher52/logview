// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV/TSV 文档:分隔符/表头/换行探测、解析、行列模型、编辑、撤销与保存。
//!
//! 与日志视图完全独立:数据是自己的行列模型(稳定 [`RowId`] / [`ColumnId`]),
//! 不经过 `LineStore`;界面只负责渲染与交互,一切结构性修改都在这里完成,
//! 从而保证 `rows[].cells.len() == columns.len()` 恒成立。
//!
//! 保存语义:
//! - 无修改 → 直接写回打开时的原始字节(文件字节级一致);
//! - 有修改 → 按当前分隔符/引号/换行/表头序列化,再按原编码回写。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gpui_kit::base::input::EditorState;
use gpui_kit::Entity;
use regex::Regex;

/// 行标识(稳定:插入/删除/筛选后仍指向同一记录)
pub type RowId = u32;
/// 列标识(稳定:重命名/重排/隐藏/筛选都用它)
pub type ColumnId = u32;

/// 撤销栈上限
pub const UNDO_LIMIT: usize = 200;
/// 自动加载的行数上限(可在设置里调整)
pub const DEFAULT_MAX_ROWS: usize = 200_000;
/// 单元格宽度估算的采样行数(取前 N 行算平均字符数)
const WIDTH_SAMPLE: usize = 200;

// ---------- 分隔符 / 换行 / 表头 ----------

/// 支持的分隔符
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Delimiter {
    Comma,
    Tab,
    Semicolon,
    Pipe,
}

impl Delimiter {
    pub const ALL: [Delimiter; 4] = [
        Delimiter::Comma,
        Delimiter::Tab,
        Delimiter::Semicolon,
        Delimiter::Pipe,
    ];

    pub fn byte(self) -> u8 {
        match self {
            Delimiter::Comma => b',',
            Delimiter::Tab => b'\t',
            Delimiter::Semicolon => b';',
            Delimiter::Pipe => b'|',
        }
    }

    /// 设置文件里的名字(`CsvSettings::delimiter`)
    pub fn key(self) -> &'static str {
        match self {
            Delimiter::Comma => "comma",
            Delimiter::Tab => "tab",
            Delimiter::Semicolon => "semicolon",
            Delimiter::Pipe => "pipe",
        }
    }

    /// 界面按钮上的显示字符(制表符用可见转义)
    pub fn label(self) -> &'static str {
        match self {
            Delimiter::Comma => ",",
            Delimiter::Tab => "\\t",
            Delimiter::Semicolon => ";",
            Delimiter::Pipe => "|",
        }
    }

    pub fn parse(s: &str) -> Option<Delimiter> {
        match s.trim().to_ascii_lowercase().as_str() {
            "comma" => Some(Delimiter::Comma),
            "tab" => Some(Delimiter::Tab),
            "semicolon" => Some(Delimiter::Semicolon),
            "pipe" => Some(Delimiter::Pipe),
            _ => None,
        }
    }

    /// 按扩展名给出默认分隔符(`.tsv` → 制表符)
    pub fn for_path(path: &str) -> Option<Delimiter> {
        let ext = std::path::Path::new(path)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())?;
        match ext.as_str() {
            "tsv" => Some(Delimiter::Tab),
            "csv" => Some(Delimiter::Comma),
            _ => None,
        }
    }
}

/// 换行风格(保存时原样回写)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineEnding {
    Lf,
    CrLf,
    Cr,
}

impl LineEnding {
    pub fn detect(text: &str) -> LineEnding {
        let bytes = text.as_bytes();
        for i in 0..bytes.len() {
            match bytes[i] {
                b'\r' => {
                    return if bytes.get(i + 1) == Some(&b'\n') {
                        LineEnding::CrLf
                    } else {
                        LineEnding::Cr
                    };
                }
                b'\n' => return LineEnding::Lf,
                _ => {}
            }
        }
        LineEnding::Lf
    }

    pub fn terminator(self) -> csv::Terminator {
        match self {
            LineEnding::Lf => csv::Terminator::Any(b'\n'),
            LineEnding::CrLf => csv::Terminator::CRLF,
            LineEnding::Cr => csv::Terminator::Any(b'\r'),
        }
    }
}

/// 表头策略:自动判定 / 强制有 / 强制无
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HeaderMode {
    Auto,
    Always,
    Never,
}

impl HeaderMode {
    pub fn key(self) -> &'static str {
        match self {
            HeaderMode::Auto => "auto",
            HeaderMode::Always => "always",
            HeaderMode::Never => "never",
        }
    }

    pub fn parse(s: &str) -> HeaderMode {
        match s.trim().to_ascii_lowercase().as_str() {
            "always" | "on" | "true" | "yes" => HeaderMode::Always,
            "never" | "off" | "false" | "no" => HeaderMode::Never,
            _ => HeaderMode::Auto,
        }
    }
}

/// 编辑模式下的两个面板
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CsvPane {
    Table,
    Code,
}

/// 路径是否按 CSV/TSV 文档打开(大小写无关的 `.csv` / `.tsv`)
pub fn is_csv_path(path: &str) -> bool {
    Delimiter::for_path(path).is_some()
}

// ---------- 解析问题 ----------
/// 解析告警:参差行与解析失败都记在这里,状态栏显示条数
#[derive(Clone, PartialEq, Debug)]
pub struct CsvIssue {
    /// 文件里的行号(1 起;字段内换行会让它偏小,仅作定位参考)
    pub line: usize,
    pub kind: CsvIssueKind,
}

#[derive(Clone, PartialEq, Debug)]
pub enum CsvIssueKind {
    /// 该行字段数与数据区列数不一致(解析时已补空/扩列)
    Ragged { expected: usize, got: usize },
    /// csv 解析器报错(未闭合引号等)
    Parse(String),
    /// 打开阶段的问题(编码/二进制等):按 CSV 视图打开但内容可能不完整
    Open(String),
}

impl CsvIssue {
    /// 状态栏一句话摘要用:不依赖 i18n(调用方负责取词)
    #[cfg(test)]
    pub fn ragged_count(issues: &[CsvIssue]) -> usize {
        issues
            .iter()
            .filter(|i| matches!(i.kind, CsvIssueKind::Ragged { .. }))
            .count()
    }
}

// ---------- 列过滤 ----------

/// 单列过滤条件(多列之间是 AND)
#[derive(Clone, Default, PartialEq, Debug)]
pub struct ColumnFilter {
    pub text: String,
    /// 正则模式(否则按子串包含)
    pub regex: bool,
    pub case_sensitive: bool,
}

impl ColumnFilter {
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }
}

/// 编译后的匹配器:正则编译失败时保留上一次有效结果
#[derive(Clone, Debug)]
enum FilterMatcher {
    /// 未启用
    Off,
    Text {
        needle: String,
        case_sensitive: bool,
    },
    Re(Regex),
}

impl FilterMatcher {
    fn matches(&self, cell: &str) -> bool {
        match self {
            FilterMatcher::Off => true,
            FilterMatcher::Text {
                needle,
                case_sensitive,
            } => {
                if *case_sensitive {
                    cell.contains(needle.as_str())
                } else {
                    cell.to_lowercase().contains(&needle.to_lowercase())
                }
            }
            FilterMatcher::Re(re) => re.is_match(cell),
        }
    }

    fn compile(f: &ColumnFilter) -> Result<FilterMatcher, String> {
        if f.is_empty() {
            return Ok(FilterMatcher::Off);
        }
        if f.regex {
            let pattern = if f.case_sensitive {
                f.text.clone()
            } else {
                format!("(?i){}", f.text)
            };
            Regex::new(&pattern)
                .map(FilterMatcher::Re)
                .map_err(|e| e.to_string())
        } else {
            Ok(FilterMatcher::Text {
                needle: f.text.clone(),
                case_sensitive: f.case_sensitive,
            })
        }
    }
}

// ---------- 模型 ----------

/// 一列:稳定 id + 表头名(空名 = 未命名,界面显示「列N」)
#[derive(Clone, PartialEq, Debug)]
pub struct CsvColumn {
    pub id: ColumnId,
    pub name: String,
}

/// 一行:稳定 id + 与 `columns` 等长的单元格
#[derive(Clone, PartialEq, Debug)]
pub struct CsvRow {
    pub id: RowId,
    pub cells: Vec<Box<str>>,
}

/// 一条可撤销的编辑
#[derive(Clone, PartialEq, Debug)]
pub enum CsvEdit {
    Cell {
        row: RowId,
        col: ColumnId,
        before: String,
        after: String,
    },
    InsertRows {
        at: usize,
        rows: Vec<CsvRow>,
    },
    DeleteRows {
        at: usize,
        rows: Vec<CsvRow>,
    },
    InsertColumn {
        at: usize,
        column: CsvColumn,
        values: Vec<String>,
    },
    DeleteColumn {
        at: usize,
        column: CsvColumn,
        values: Vec<String>,
    },
    RenameColumn {
        id: ColumnId,
        before: String,
        after: String,
    },
    MoveColumn {
        id: ColumnId,
        from: usize,
        to: usize,
    },
}

/// 解析结果(纯函数产出,便于单测)
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ParseOutcome {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub issues: Vec<CsvIssue>,
    /// 触发行数上限被截断
    pub truncated: bool,
    /// 首行被识别为表头(自动判定或强制)
    pub has_header: bool,
}

/// 打开参数
pub struct CsvLoad {
    /// 已解码为 UTF-8 的全文
    pub text: String,
    /// 原始字节(无修改保存时直接写回;None = 不保留)
    pub bytes: Option<Vec<u8>>,
    /// 打开时判定的编码名
    pub encoding: &'static str,
    /// 原文件带 UTF-8 BOM
    pub bom: bool,
    /// 显式分隔符(设置里的默认值);None = 自动探测
    pub delimiter: Option<Delimiter>,
    pub header: HeaderMode,
    pub max_rows: usize,
    /// 扩展名强制优先制表符(`.tsv`)
    pub prefer_tab: bool,
    /// 读取时已按字节上限截断
    pub truncated: bool,
}

/// 磁盘快照(外部修改检测)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DiskState {
    pub mtime: Option<std::time::SystemTime>,
    pub len: u64,
}

/// 保存失败原因
#[derive(Clone, PartialEq, Debug)]
pub enum SaveError {
    /// 目标编码无法表示该字符(定位到单元格)
    Unencodable {
        row: usize,
        col: usize,
        encoding: String,
    },
    Io(String),
}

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
    visible: Vec<usize>,
    filter_cache: BTreeMap<ColumnId, FilterMatcher>,
    /// 正则编译失败的列与原因(弹层里标红)
    pub filter_err: Option<(ColumnId, String)>,
    next_row_id: RowId,
    next_col_id: ColumnId,
    /// 单元格连续编辑会话:同一单元格的连续提交合并成一条撤销记录
    cell_session: Option<(RowId, ColumnId)>,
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
    fn fix_shape(&mut self, ncols: usize) {
        for row in &mut self.rows {
            if row.cells.len() < ncols {
                row.cells.resize(ncols, "".into());
            } else if row.cells.len() > ncols {
                row.cells.truncate(ncols);
            }
        }
    }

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

    pub fn set_column_width(&mut self, id: ColumnId, w: f32) {
        self.widths.insert(id, w.clamp(40.0, 900.0));
    }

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
    fn recompile_filters(&mut self) {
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

    fn row_passes(&self, row: &CsvRow) -> bool {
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

    fn new_row(&mut self) -> CsvRow {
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

    fn new_column(&mut self, name: String, at: usize) -> (CsvColumn, Vec<String>) {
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

    // ---- 撤销 / 重做 ----

    fn push_edit(&mut self, e: CsvEdit) {
        self.undo.push(e);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.cell_session = None;
    }

    /// 编辑后的统一收尾:重建可见行 + 标脏
    fn after_edit(&mut self) {
        self.rebuild_visible();
        self.dirty = !self.undo.is_empty();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(e) = self.undo.pop() else {
            return false;
        };
        self.revert(&e);
        self.redo.push(e);
        self.after_edit();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(e) = self.redo.pop() else {
            return false;
        };
        self.apply(&e);
        self.undo.push(e);
        self.after_edit();
        true
    }

    fn apply(&mut self, e: &CsvEdit) {
        match e {
            CsvEdit::Cell {
                row, col, after, ..
            } => {
                if let (Some(r), Some(c)) = (self.row_index(*row), self.column_index(*col)) {
                    self.rows[r].cells[c] = after.as_str().into();
                }
            }
            CsvEdit::InsertRows { at, rows } => {
                let at = (*at).min(self.rows.len());
                self.rows.splice(at..at, rows.iter().cloned());
            }
            CsvEdit::DeleteRows { at, rows } => {
                let end = (*at + rows.len()).min(self.rows.len());
                if *at < end {
                    self.rows.drain(*at..end);
                }
            }
            CsvEdit::InsertColumn { at, column, .. } => {
                let at = (*at).min(self.columns.len());
                self.columns.insert(at, column.clone());
                for row in &mut self.rows {
                    row.cells.insert(at, "".into());
                }
            }
            CsvEdit::DeleteColumn { at, .. } => {
                if *at < self.columns.len() {
                    self.columns.remove(*at);
                    for row in &mut self.rows {
                        if *at < row.cells.len() {
                            row.cells.remove(*at);
                        }
                    }
                }
            }
            CsvEdit::RenameColumn { id, after, .. } => {
                if let Some(i) = self.column_index(*id) {
                    self.columns[i].name = after.clone();
                }
            }
            CsvEdit::MoveColumn { id, from, to } => {
                let _ = id;
                if *from < self.columns.len() && *to < self.columns.len() {
                    let c = self.columns.remove(*from);
                    self.columns.insert(*to, c);
                    for row in &mut self.rows {
                        let v = row.cells.remove(*from);
                        row.cells.insert(*to, v);
                    }
                }
            }
        }
    }

    fn revert(&mut self, e: &CsvEdit) {
        match e {
            CsvEdit::Cell {
                row, col, before, ..
            } => {
                if let (Some(r), Some(c)) = (self.row_index(*row), self.column_index(*col)) {
                    self.rows[r].cells[c] = before.as_str().into();
                }
            }
            CsvEdit::InsertRows { at, rows } => {
                for _ in rows {
                    if *at < self.rows.len() {
                        self.rows.remove(*at);
                    }
                }
            }
            CsvEdit::DeleteRows { at, rows } => {
                let at = (*at).min(self.rows.len());
                self.rows.splice(at..at, rows.iter().cloned());
            }
            CsvEdit::InsertColumn { at, .. } => {
                if *at < self.columns.len() {
                    self.columns.remove(*at);
                    for row in &mut self.rows {
                        if *at < row.cells.len() {
                            row.cells.remove(*at);
                        }
                    }
                }
            }
            CsvEdit::DeleteColumn { at, column, values } => {
                let at = (*at).min(self.columns.len());
                self.columns.insert(at, column.clone());
                for (i, row) in self.rows.iter_mut().enumerate() {
                    let v = values.get(i).cloned().unwrap_or_default();
                    row.cells.insert(at, v.into());
                }
            }
            CsvEdit::RenameColumn { id, before, .. } => {
                if let Some(i) = self.column_index(*id) {
                    self.columns[i].name = before.clone();
                }
            }
            CsvEdit::MoveColumn { id, from, to } => {
                let _ = id;
                if *to < self.columns.len() && *from < self.columns.len() {
                    let c = self.columns.remove(*to);
                    self.columns.insert(*from, c);
                    for row in &mut self.rows {
                        let v = row.cells.remove(*to);
                        row.cells.insert(*from, v);
                    }
                }
            }
        }
    }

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

// ---------- 磁盘 ----------

/// 读取文件元信息(mtime + 长度)
pub fn disk_state(path: &std::path::Path) -> (Option<std::time::SystemTime>, u64) {
    match std::fs::metadata(path) {
        Ok(m) => (m.modified().ok(), m.len()),
        Err(_) => (None, 0),
    }
}

fn write_atomic(path: &std::path::Path, payload: &[u8]) -> Result<(), String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    let tmp = match dir {
        Some(d) => d.join(format!(
            ".{}.tmp{}",
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "logview".into()),
            std::process::id()
        )),
        None => PathBuf::from(format!("{}.tmp", path.display())),
    };
    if let Err(e) = std::fs::write(&tmp, payload) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    // 复制原文件权限(Unix);Windows 上权限模型不同,忽略失败
    #[cfg(unix)]
    {
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        // Windows 上 rename 不覆盖已存在目标:先删再换(非原子,但保住内容)
        let removed = std::fs::remove_file(path).is_ok();
        if !removed || std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    Ok(())
}

// ---------- 探测与解析 ----------

/// 采样行数(分隔符探测只看前 50 行)
const DETECT_LINES: usize = 50;

/// 在逗号/制表符/分号/竖线中按「前 50 行字段数一致性」评分选择。
///
/// 评分 = 字段数等于众数(>1)的记录占比;同分时字段数多者优先。
/// `prefer_tab`(`.tsv`)只要有稳定的制表符结果就直接采用。
pub fn detect_delimiter(text: &str, prefer_tab: bool) -> Delimiter {
    let sample: String = text
        .lines()
        .take(DETECT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let mut best = (Delimiter::Comma, 0.0f64, 1usize);
    for d in Delimiter::ALL {
        let counts = field_counts(&sample, d);
        if counts.is_empty() {
            continue;
        }
        let mut freq: BTreeMap<usize, usize> = BTreeMap::new();
        for c in &counts {
            *freq.entry(*c).or_insert(0) += 1;
        }
        // 众数:优先字段数多的那个(避免整表都是一列时误判)
        let modal = freq
            .iter()
            .filter(|(n, _)| **n > 1)
            .max_by_key(|(n, c)| (**c, **n))
            .map(|(n, c)| (*n, *c));
        let Some((n, c)) = modal else { continue };
        let score = c as f64 / counts.len() as f64;
        if prefer_tab && d == Delimiter::Tab {
            return Delimiter::Tab;
        }
        if score > best.1 || (score == best.1 && n > best.2) {
            best = (d, score, n);
        }
    }
    best.0
}

/// 用 csv 解析器数每种分隔符下每行的字段数(尊重引号)
fn field_counts(sample: &str, d: Delimiter) -> Vec<usize> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(d.byte())
        .quote(b'"')
        .has_headers(false)
        .flexible(true)
        .from_reader(sample.as_bytes());
    let mut out = Vec::new();
    for rec in rdr.records() {
        match rec {
            Ok(r) => out.push(r.len()),
            Err(_) => break,
        }
    }
    out
}

/// 首行是否像表头:全部非空、互不重复,且与数据行存在类型差异。
pub fn detect_header(records: &[Vec<String>]) -> bool {
    let Some(first) = records.first() else {
        return false;
    };
    if first.is_empty() || first.iter().any(|c| c.trim().is_empty()) {
        return false;
    }
    let mut seen = BTreeSet::new();
    for c in first {
        if !seen.insert(c.as_str()) {
            return false;
        }
    }
    let data = &records[1..];
    if data.is_empty() {
        // 只有一行:无从比较类型,按「看起来像表头」处理
        return true;
    }
    // 任一列满足「表头非数值、数据全为数值」,即认为首行是表头
    for (ci, head) in first.iter().enumerate() {
        if is_numeric(head) {
            continue;
        }
        let mut any = false;
        let mut all_num = true;
        for row in data {
            let Some(cell) = row.get(ci) else { continue };
            if cell.trim().is_empty() {
                continue;
            }
            any = true;
            if !is_numeric(cell) {
                all_num = false;
                break;
            }
        }
        if any && all_num {
            return true;
        }
    }
    // 没有类型差异但首行短于数据行(数据行有更宽的字段):常见于无表头的参差数据
    false
}

fn is_numeric(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    t.parse::<f64>().is_ok()
}

/// 引号是否在文件末尾仍未闭合;返回疑似起始行(1 起)。
///
/// `csv` 解析器对「末尾未闭合引号」是宽容的(会把余下内容当作最后一个字段),
/// 因此这里单独扫一遍:切回表格视图时才能拒绝并定位到出错行。
fn unterminated_quote(text: &str, delim: u8) -> Option<usize> {
    let mut in_quotes = false;
    let mut field_start = true;
    let mut line = 1usize;
    let mut open_line = 1usize;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\n' {
            line += 1;
        }
        if in_quotes {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    // 转义的引号,跳过下一个字符
                    it.next();
                } else {
                    in_quotes = false;
                }
            }
            continue;
        }
        if c == '"' && field_start {
            in_quotes = true;
            open_line = line;
            field_start = false;
            continue;
        }
        field_start = c == '\n' || c as u32 == delim as u32;
    }
    if in_quotes {
        Some(open_line)
    } else {
        None
    }
}

/// 解析文本为行列数据(纯函数)。
///
/// `header` 为 `Auto` 时按 [`detect_header`] 判定;`max_rows` 限制数据行数,
/// 超出后截断并置 `truncated`。
pub fn parse_text(
    text: &str,
    delimiter: Delimiter,
    header: HeaderMode,
    max_rows: usize,
) -> ParseOutcome {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter.byte())
        .quote(b'"')
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut issues: Vec<CsvIssue> = Vec::new();
    let mut truncated = false;
    // csv 解析器对末尾未闭合的引号是宽容的,这里补一条显式错误
    if let Some(line) = unterminated_quote(text, delimiter.byte()) {
        issues.push(CsvIssue {
            line,
            kind: CsvIssueKind::Parse(format!("unterminated quote at line {line}")),
        });
    }
    for rec in rdr.records() {
        match rec {
            Ok(r) => {
                let line = r.position().map(|p| p.line() as usize).unwrap_or(0);
                records.push(r.iter().map(|s| s.to_string()).collect());
                let _ = line;
            }
            Err(e) => {
                let line = e.position().map(|p| p.line() as usize).unwrap_or(0);
                issues.push(CsvIssue {
                    line,
                    kind: CsvIssueKind::Parse(e.to_string()),
                });
            }
        }
    }
    // 去掉完全空白的记录(纯空行):csv 解析器已跳过,这里兜底
    records.retain(|r| !(r.len() == 1 && r[0].is_empty()));
    if records.is_empty() {
        return ParseOutcome {
            columns: vec![String::new()],
            rows: Vec::new(),
            issues,
            truncated,
            has_header: false,
        };
    }
    let mode = match header {
        HeaderMode::Auto => {
            if detect_header(&records) {
                HeaderMode::Always
            } else {
                HeaderMode::Never
            }
        }
        m => m,
    };
    let has_header = mode == HeaderMode::Always;
    let head = if has_header {
        records.first().cloned().unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut data: Vec<Vec<String>> = if has_header {
        records[1.min(records.len())..].to_vec()
    } else {
        records.clone()
    };
    if data.len() > max_rows {
        data.truncate(max_rows);
        truncated = true;
    }
    let ncols = data
        .iter()
        .map(|r| r.len())
        .chain(std::iter::once(head.len()))
        .max()
        .unwrap_or(1)
        .max(1);
    for (i, row) in data.iter().enumerate() {
        if row.len() != ncols {
            issues.push(CsvIssue {
                line: i + 1 + if has_header { 1 } else { 0 },
                kind: CsvIssueKind::Ragged {
                    expected: ncols,
                    got: row.len(),
                },
            });
        }
    }
    let columns: Vec<String> = (0..ncols)
        .map(|i| head.get(i).cloned().unwrap_or_default())
        .collect();
    let mut rows = data;
    for row in &mut rows {
        row.resize(ncols, String::new());
    }
    ParseOutcome {
        columns,
        rows,
        issues,
        truncated,
        has_header,
    }
}

/// 解析结果里额外带上「是否识别为表头」
impl ParseOutcome {
    #[cfg(test)]
    pub fn ncols(&self) -> usize {
        self.columns.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str, d: Delimiter, header: HeaderMode) -> CsvDoc {
        CsvDoc::load(
            PathBuf::from("/tmp/test.csv"),
            CsvLoad {
                text: text.to_string(),
                bytes: Some(text.as_bytes().to_vec()),
                encoding: "UTF-8",
                bom: false,
                delimiter: Some(d),
                header,
                max_rows: DEFAULT_MAX_ROWS,
                prefer_tab: d == Delimiter::Tab,
                truncated: false,
            },
        )
    }

    // ---- 5.1 解析 ----

    #[test]
    fn detects_all_four_delimiters() {
        assert_eq!(detect_delimiter("a,b,c\n1,2,3\n", false), Delimiter::Comma);
        assert_eq!(
            detect_delimiter("a\tb\tc\n1\t2\t3\n", false),
            Delimiter::Tab
        );
        assert_eq!(
            detect_delimiter("a;b;c\n1;2;3\n", false),
            Delimiter::Semicolon
        );
        assert_eq!(detect_delimiter("a|b|c\n1|2|3\n", false), Delimiter::Pipe);
    }

    #[test]
    fn tsv_prefers_tab_and_single_column_is_one() {
        assert_eq!(detect_delimiter("a\tb\n1\t2\n", true), Delimiter::Tab);
        let out = parse_text("only\nlines\n", Delimiter::Comma, HeaderMode::Never, 100);
        assert_eq!(out.ncols(), 1);
        assert_eq!(out.rows.len(), 2);
    }

    #[test]
    fn quoted_fields_keep_delimiter_newline_and_escaped_quote() {
        let text = "a,b\n\"x,y\",\"line1\nline2\"\n\"say \"\"hi\"\"\",z\n";
        let out = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
        assert_eq!(out.rows.len(), 2);
        assert_eq!(out.rows[0][0], "x,y");
        assert_eq!(out.rows[0][1], "line1\nline2");
        assert_eq!(out.rows[1][0], "say \"hi\"");
        // 引号内的换行不应被当成新行
        assert_eq!(out.rows[1][1], "z");
    }

    #[test]
    fn identifies_line_endings() {
        assert_eq!(LineEnding::detect("a,b\r\n1,2\r\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a,b\n1,2\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("a,b\r1,2\r"), LineEnding::Cr);
    }

    #[test]
    fn blank_lines_trailing_empty_and_ragged() {
        let text = "a,b,c\n\n1,2,\n3,4,5,6\n";
        let out = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
        assert_eq!(out.ncols(), 4, "长行扩展列");
        assert_eq!(out.rows.len(), 2, "空行被跳过");
        assert_eq!(out.rows[0], vec!["1", "2", "", ""]);
        assert_eq!(out.rows[1], vec!["3", "4", "5", "6"]);
        assert_eq!(CsvIssue::ragged_count(&out.issues), 1);
    }

    #[test]
    fn empty_and_header_only_files() {
        let out = parse_text("", Delimiter::Comma, HeaderMode::Auto, 100);
        assert_eq!(out.ncols(), 1);
        assert!(out.rows.is_empty());

        let out = parse_text("a,b\n", Delimiter::Comma, HeaderMode::Always, 100);
        assert_eq!(out.columns, vec!["a", "b"]);
        assert!(out.rows.is_empty());
    }

    #[test]
    fn header_detection_and_manual_override() {
        // 首行非空、互不重复、且数据列全为数值
        let head = vec![
            vec!["id".to_string(), "name".to_string()],
            vec!["1".to_string(), "2".to_string()],
        ];
        assert!(detect_header(&head));
        // 首行有重复:不是表头
        let dup = vec![
            vec!["id".to_string(), "id".to_string()],
            vec!["1".to_string(), "2".to_string()],
        ];
        assert!(!detect_header(&dup));
        // 首行有空:不是表头
        let empty = vec![
            vec!["id".to_string(), String::new()],
            vec!["1".to_string(), "2".to_string()],
        ];
        assert!(!detect_header(&empty));

        let text = "1,2\n3,4\n";
        let auto = parse_text(text, Delimiter::Comma, HeaderMode::Auto, 100);
        assert!(auto.columns.iter().all(|c| c.is_empty()));
        let always = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
        assert_eq!(always.columns, vec!["1", "2"]);
    }

    #[test]
    fn truncates_at_max_rows() {
        let text: String = (0..10).map(|i| format!("{i}\n")).collect();
        let out = parse_text(&text, Delimiter::Comma, HeaderMode::Never, 4);
        assert_eq!(out.rows.len(), 4);
        assert!(out.truncated);
    }

    #[test]
    fn bold_round_trip_keeps_shape() {
        let text = "a,b\n\"x,y\",\"p\nq\"\n";
        let doc = load(text, Delimiter::Comma, HeaderMode::Always);
        assert_eq!(doc.column_count(), 2);
        assert_eq!(doc.row_count(), 1);
        let again = doc.to_text();
        let reparsed = parse_text(&again, Delimiter::Comma, HeaderMode::Always, 100);
        assert_eq!(reparsed.rows[0][0], "x,y");
        assert_eq!(reparsed.rows[0][1], "p\nq");
    }

    // ---- 5.2 模型与编辑 ----

    #[test]
    fn cell_edit_and_undo_redo() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        assert!(doc.set_cell(0, 0, "9", false));
        assert_eq!(doc.cell(0, 0), "9");
        assert!(doc.can_undo());
        assert!(doc.undo());
        assert_eq!(doc.cell(0, 0), "1");
        assert!(doc.redo());
        assert_eq!(doc.cell(0, 0), "9");
    }

    #[test]
    fn cell_session_coalesces_into_one_edit() {
        let mut doc = load("a\n1\n", Delimiter::Comma, HeaderMode::Always);
        doc.set_cell(0, 0, "12", true);
        doc.set_cell(0, 0, "123", true);
        assert_eq!(doc.undo.len(), 1, "连续输入合并为一条撤销记录");
        doc.undo();
        assert_eq!(doc.cell(0, 0), "1");
        assert!(!doc.can_undo());
    }

    #[test]
    fn row_insert_and_delete_keep_shape() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        let ids = doc.insert_rows(0, 2);
        assert_eq!(doc.row_count(), 3);
        assert!(doc.rows.iter().all(|r| r.cells.len() == 2));
        assert_eq!(doc.delete_rows(&ids), 2);
        assert_eq!(doc.row_count(), 1);
        assert!(doc.undo());
        assert_eq!(doc.row_count(), 3);
    }

    #[test]
    fn column_ops_keep_rows_aligned() {
        let mut doc = load("a,b\n1,2\n3,4\n", Delimiter::Comma, HeaderMode::Always);
        let id = doc.insert_column(1, None);
        assert_eq!(doc.column_count(), 3);
        assert!(doc.rows.iter().all(|r| r.cells.len() == 3));
        doc.rename_column(1, "mid").unwrap();
        assert_eq!(doc.column_name(1), "mid");
        assert_eq!(doc.cell(0, 2), "2", "右侧列右移");
        doc.move_column(1, 2);
        assert_eq!(doc.column_name(2), "mid");
        assert_eq!(doc.cell(0, 0), "1");
        assert_eq!(doc.cell(0, 1), "2");
        assert!(doc.delete_column(0));
        assert_eq!(doc.column_count(), 2);
        assert!(doc.undo());
        assert_eq!(doc.column_count(), 3);
        assert_eq!(doc.cell(0, 0), "1");
        let _ = id;
    }

    #[test]
    fn rename_rejects_empty_and_duplicate() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        assert!(doc.rename_column(0, "").is_err());
        assert!(doc.rename_column(0, "b").is_err());
        assert!(doc.rename_column(0, "c").is_ok());
    }

    #[test]
    fn cannot_delete_last_column() {
        let mut doc = load("a\n1\n", Delimiter::Comma, HeaderMode::Always);
        assert!(!doc.delete_column(0));
    }

    #[test]
    fn hidden_columns_stay_in_model_and_payload() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        let id = doc.column_id_at(1).unwrap();
        doc.set_hidden(id, true);
        assert_eq!(doc.visible_columns(), vec![0]);
        assert_eq!(doc.column_count(), 2);
        let text = doc.to_text();
        assert!(text.contains("a,b"), "隐藏列仍写盘: {text}");
    }

    #[test]
    fn column_reorder_is_reflected_in_output() {
        let mut doc = load("a,b,c\n1,2,3\n", Delimiter::Comma, HeaderMode::Always);
        assert!(doc.move_column(0, 2));
        let text = doc.to_text();
        let first = text.lines().next().unwrap();
        assert_eq!(first, "b,c,a");
    }

    #[test]
    fn filter_maps_to_source_rows() {
        let mut doc = load("a,b\n1,x\n2,y\n3,x\n", Delimiter::Comma, HeaderMode::Always);
        let col = doc.column_id_at(1).unwrap();
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "x".into(),
                regex: false,
                case_sensitive: false,
            }),
        );
        assert_eq!(doc.visible_rows(), &[0, 2]);
        // 编辑命中正确的源行
        assert!(doc.set_cell(2, 1, "z", false));
        assert_eq!(doc.visible_rows(), &[0], "提交后按当前筛选重算可见性");
        assert_eq!(doc.cell(2, 1), "z");
    }

    #[test]
    fn row_visible_matches_visible_rows_without_rebuild() {
        let mut doc = load("a,b\n1,x\n2,y\n3,x\n", Delimiter::Comma, HeaderMode::Always);
        let col = doc.column_id_at(1).unwrap();
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "x".into(),
                regex: false,
                case_sensitive: false,
            }),
        );
        assert_eq!(doc.visible_rows(), &[0, 2]);
        assert!(doc.row_visible(0) && doc.row_visible(2));
        assert!(!doc.row_visible(1));
        assert!(!doc.row_visible(99), "越界行按不可见处理");
        // 新增行按同一谓词判定:被筛选隐藏时要能提示(与 visible_rows 一致)
        let ids = doc.insert_rows(1, 1);
        let ix = doc.row_index(ids[0]).unwrap();
        assert!(!doc.row_visible(ix), "空单元格不匹配列过滤");
        assert!(!doc.visible_rows().contains(&ix));
    }

    #[test]
    fn regex_filter_and_bad_pattern_keeps_last_result() {
        let mut doc = load("a\nfoo\nbar\n", Delimiter::Comma, HeaderMode::Always);
        let col = doc.column_id_at(0).unwrap();
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "^f".into(),
                regex: true,
                case_sensitive: true,
            }),
        );
        assert_eq!(doc.visible_rows(), &[0]);
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "(".into(),
                regex: true,
                case_sensitive: true,
            }),
        );
        assert!(doc.filter_err.is_some());
        assert_eq!(doc.visible_rows(), &[0], "非法正则保留上一次有效结果");
        doc.clear_filters();
        assert_eq!(doc.visible_rows(), &[0, 1]);
    }

    #[test]
    fn case_sensitivity_respected() {
        let mut doc = load("a\nFoo\n", Delimiter::Comma, HeaderMode::Always);
        let col = doc.column_id_at(0).unwrap();
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "foo".into(),
                regex: false,
                case_sensitive: true,
            }),
        );
        assert!(doc.visible_rows().is_empty());
        doc.set_filter(
            col,
            Some(ColumnFilter {
                text: "foo".into(),
                regex: false,
                case_sensitive: false,
            }),
        );
        assert_eq!(doc.visible_rows(), &[0]);
    }

    #[test]
    fn paste_tsv_extends_rows_and_columns() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        assert!(doc.paste_tsv(1, 1, "x\ty\nz\tw\n"));
        assert_eq!(doc.column_count(), 3);
        assert_eq!(doc.row_count(), 3);
        assert_eq!(doc.cell(1, 1), "x");
        assert_eq!(doc.cell(1, 2), "y");
        assert_eq!(doc.cell(2, 1), "z");
        assert_eq!(doc.cell(2, 2), "w");
        assert!(doc.rows.iter().all(|r| r.cells.len() == 3));
    }

    #[test]
    fn copy_tsv_quotes_when_needed() {
        let mut doc = load("a,b\n\"x,y\",z\n", Delimiter::Comma, HeaderMode::Always);
        // 字段内的制表符/换行在 TSV 里必须加引号;普通逗号不需要
        let _ = doc.set_cell(0, 1, "p\tq", false);
        let out = doc.copy_tsv(&[0], &[0, 1]);
        assert_eq!(out, "x,y\t\"p\tq\"\n");
    }

    // ---- 5.3 保存 ----

    #[test]
    fn unchanged_save_writes_original_bytes() {
        let dir = std::env::temp_dir().join(format!("logview-csv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.csv");
        let raw = b"a,b\r\n1,2\r\n";
        std::fs::write(&path, raw).unwrap();
        let text = String::from_utf8(raw.to_vec()).unwrap();
        let mut doc = CsvDoc::load(
            path.clone(),
            CsvLoad {
                text,
                bytes: Some(raw.to_vec()),
                encoding: "UTF-8",
                bom: false,
                delimiter: Some(Delimiter::Comma),
                header: HeaderMode::Always,
                max_rows: 100,
                prefer_tab: false,
                truncated: false,
            },
        );
        doc.disk = DiskState {
            mtime: disk_state(&path).0,
            len: raw.len() as u64,
        };
        doc.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), raw, "字节级一致");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn modified_save_round_trips_and_keeps_shape() {
        let dir = std::env::temp_dir().join(format!("logview-csv2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("b.csv");
        let raw = "a;b\n1;2\n";
        std::fs::write(&path, raw).unwrap();
        let mut doc = CsvDoc::load(
            path.clone(),
            CsvLoad {
                text: raw.to_string(),
                bytes: Some(raw.as_bytes().to_vec()),
                encoding: "UTF-8",
                bom: false,
                delimiter: Some(Delimiter::Semicolon),
                header: HeaderMode::Always,
                max_rows: 100,
                prefer_tab: false,
                truncated: false,
            },
        );
        doc.disk = DiskState {
            mtime: disk_state(&path).0,
            len: raw.len() as u64,
        };
        doc.set_cell(0, 0, "9", false);
        doc.save().unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(saved, "a;b\n9;2\n", "分隔符保持不变");
        assert!(!doc.dirty);
        // 保存后可重新解析且内容一致
        let out = parse_text(&saved, Delimiter::Semicolon, HeaderMode::Always, 100);
        assert_eq!(out.rows[0][0], "9");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn code_pane_text_follows_dirty_state() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        assert_eq!(doc.editor_text(), "a,b\n1,2\n");
        doc.set_cell(0, 0, "9", false);
        assert_eq!(doc.editor_text(), "a,b\n9,2\n");
    }

    #[test]
    fn replace_from_text_rebuilds_model_and_reports_errors() {
        let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
        doc.replace_from_text("a,b\n5,6\n7,8\n").unwrap();
        assert_eq!(doc.row_count(), 2);
        assert_eq!(doc.cell(1, 1), "8");
        assert!(doc.dirty);
        // 未闭合引号:csv 解析器报错,调用方应停留在代码面板
        assert!(doc.replace_from_text("a,b\n\"oops,2\n").is_err());
        assert_eq!(doc.row_count(), 2, "解析失败不改动模型");
    }

    #[test]
    fn auto_column_name_is_empty_in_model() {
        let doc = load("1,2\n3,4\n", Delimiter::Comma, HeaderMode::Never);
        assert!(doc.column_name(0).is_empty());
        assert_eq!(doc.column_count(), 2);
    }

    #[test]
    fn externally_modified_detects_change() {
        let dir = std::env::temp_dir().join(format!("logview-csv3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.csv");
        std::fs::write(&path, "a\n1\n").unwrap();
        let raw = "a\n1\n";
        let mut doc = CsvDoc::load(
            path.clone(),
            CsvLoad {
                text: raw.to_string(),
                bytes: Some(raw.as_bytes().to_vec()),
                encoding: "UTF-8",
                bom: false,
                delimiter: Some(Delimiter::Comma),
                header: HeaderMode::Always,
                max_rows: 100,
                prefer_tab: false,
                truncated: false,
            },
        );
        doc.disk = DiskState {
            mtime: disk_state(&path).0,
            len: raw.len() as u64,
        };
        assert!(!doc.externally_modified());
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(&path, "a\n1\n2\n").unwrap();
        assert!(doc.externally_modified());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unencodable_cell_is_located() {
        let mut doc = load("a\n中文\n", Delimiter::Comma, HeaderMode::Always);
        doc.encoding = "KOI8-R";
        assert_eq!(doc.first_unencodable_cell(), Some((0, 0)));
        doc.encoding = "UTF-8";
        assert_eq!(doc.first_unencodable_cell(), None);
    }

    #[test]
    fn undo_limit_is_bounded() {
        let mut doc = load("a\n0\n", Delimiter::Comma, HeaderMode::Always);
        for i in 0..(UNDO_LIMIT + 20) {
            doc.set_cell(0, 0, &i.to_string(), false);
        }
        assert_eq!(doc.undo.len(), UNDO_LIMIT);
    }

    #[test]
    fn delimiter_for_path_recognises_csv_and_tsv() {
        assert_eq!(Delimiter::for_path("X.CSV"), Some(Delimiter::Comma));
        assert_eq!(Delimiter::for_path("a/b.TsV"), Some(Delimiter::Tab));
        assert_eq!(Delimiter::for_path("a.log"), None);
    }

    #[test]
    fn gb18030_payload_round_trips_and_utf8_bom_is_prepended() {
        // 有修改保存按当前编码回写:GB18030 能无损表示中文,解回与模型文本一致
        let mut doc = load("a,b\n中文,2\n", Delimiter::Comma, HeaderMode::Always);
        doc.encoding = "GB18030";
        doc.bom = false;
        doc.dirty = true;
        let gb = doc.payload();
        let (txt, _, had_errors) = encoding_rs::GB18030.decode(&gb);
        assert!(!had_errors, "GB18030 回写不应丢字");
        assert_eq!(txt.to_string(), doc.to_text());
        // UTF-8 时保留 BOM:payload 前置 EF BB BF
        doc.encoding = "UTF-8";
        doc.bom = true;
        let utf = doc.payload();
        assert_eq!(&utf[..3], &[0xEF, 0xBB, 0xBF]);
    }
}
