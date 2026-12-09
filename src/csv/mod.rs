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

use gpui_kit::base::input::EditorState;
use gpui_kit::Entity;
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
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
/// 数值列判定的每列采样数(取前 N 个非空单元格)
const NUMERIC_SAMPLE: usize = 200;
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

mod clipboard;
mod detect;
mod disk;
mod edit;
mod filter;
mod io;
mod model;
mod query;
#[cfg(test)]
mod tests;
mod undo;
pub(crate) use detect::*;
pub(crate) use disk::*;
pub(crate) use model::*;
