// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 分隔符/表头/行尾探测与文本解析

use super::*;

// ---------- 探测与解析 ----------

/// 采样行数(分隔符探测只看前 50 行)
pub(super) const DETECT_LINES: usize = 50;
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
pub(super) fn field_counts(sample: &str, d: Delimiter) -> Vec<usize> {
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
pub(super) fn is_numeric(s: &str) -> bool {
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
pub(super) fn unterminated_quote(text: &str, delim: u8) -> Option<usize> {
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
