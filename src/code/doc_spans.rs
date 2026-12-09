// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 整份代码文件的行级高亮预计算

use super::*;

/// 整份代码文件的行级高亮缓存:只读视图按行取用,区间为行内字节偏移
#[derive(Debug, Default)]
pub struct DocSpans {
    pub(super) lines: Vec<Vec<(u32, u32, Class)>>,
}
/// 预计算整份文本的行级着色(跨行状态正确)
pub fn doc_spans(lang: Lang, text: &str) -> DocSpans {
    DocSpans {
        lines: parse_doc_lang(lang, text).0,
    }
}
impl DocSpans {
    /// 第 `line` 行(0 起)的着色区间;越界返回空
    pub fn row(&self, line: usize) -> &[(u32, u32, Class)] {
        self.lines.get(line).map(|v| v.as_slice()).unwrap_or(&[])
    }
}
/// 整段文本(多行)的高亮区间:供 Markdown 代码块着色使用(全文偏移)
pub fn highlight_text(
    lang: Lang,
    text: &str,
    palette: CodePalette,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let (lines, _) = parse_doc_lang(lang, text);
    let mut out = Vec::new();
    let mut base = 0usize;
    for (spans, line) in lines.iter().zip(text.split_inclusive('\n')) {
        for (a, b, class) in spans {
            if b > a {
                out.push((
                    base + *a as usize..base + *b as usize,
                    palette.style(*class),
                ));
            }
        }
        base += line.len();
    }
    out
}
