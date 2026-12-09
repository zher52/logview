// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 编辑器语法着色适配与增量重解析

use super::*;

/// 编辑器着色配色(取自当前主题;主题切换时重建编辑器即可换色)
#[derive(Clone, Copy)]
pub struct CodePalette {
    pub keyword: Hsla,
    pub string: Hsla,
    pub number: Hsla,
    pub key: Hsla,
    pub comment: Hsla,
}
impl CodePalette {
    /// 从主题配色表取一套代码着色颜色
    pub fn from_theme(pal: &crate::theme::Palette) -> Self {
        Self {
            keyword: crate::theme::hex(pal.code_kw),
            string: crate::theme::hex(pal.code_str),
            number: crate::theme::hex(pal.code_num),
            key: crate::theme::hex(pal.code_key),
            comment: crate::theme::hex(pal.code_comment),
        }
    }
    fn color(self, class: Class) -> Hsla {
        match class {
            Class::Comment => self.comment,
            Class::Str => self.string,
            Class::Number => self.number,
            Class::Keyword => self.keyword,
            Class::Key => self.key,
        }
    }
    pub(crate) fn style(self, class: Class) -> HighlightStyle {
        HighlightStyle {
            color: Some(self.color(class)),
            ..Default::default()
        }
    }
}
/// 编辑器着色适配:syntect 逐行缓存 + 编辑后增量重解析
///
/// 编辑器(base 的 code editor 模式)只管编辑与排版,语言着色通过本适配注入。
/// 每行缓存区间与解析状态;编辑只从受影响行起重解析,连续两行状态与旧值一致
/// 时复用旧行缓存(行数不变的前提下),大文件的击键开销为常数级。
pub struct CodeHighlighter {
    pub(super) lang: Lang,
    pub(super) syntax: Option<&'static SyntaxReference>,
    /// PS1 兜底:无跨行状态,逐行独立着色
    pub(super) ps1_fallback: bool,
    pub(super) palette: CodePalette,
    pub(super) text: String,
    /// 每行起始字节偏移;行尾 = 下一个偏移减 1(跳掉 `\n`)
    pub(super) line_starts: Vec<usize>,
    /// 每行的着色区间(行内字节偏移)
    pub(super) spans: Vec<Vec<(u32, u32, Class)>>,
    /// 每行解析结束时的状态;None = 该行出错(状态不可知,增量时跳过收敛复用)
    pub(super) states: Vec<Option<ParseState>>,
}
impl CodeHighlighter {
    pub fn new(lang: Lang, palette: CodePalette) -> Self {
        Self {
            lang,
            syntax: syntax_for(lang),
            ps1_fallback: lang == Lang::Ps1,
            palette,
            text: String::new(),
            line_starts: vec![0],
            spans: Vec::new(),
            states: Vec::new(),
        }
    }
    /// 替换全文并全量重解析(打开/保存时调用,≤2MiB 一次性成本)
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.text.push_str(text);
        self.rebuild_line_starts();
        let (spans, states) = parse_doc_lang(self.lang, &self.text);
        self.spans = spans;
        self.states = states;
    }
    /// 编辑后的增量重解析:受影响行起重扫,状态收敛后复用旧缓存
    pub(super) fn apply_edit(&mut self, text: &str, edit: InputEdit) {
        if self.ps1_fallback {
            self.set_text(text);
            return;
        }
        let old_starts = std::mem::take(&mut self.line_starts);
        let old_spans = std::mem::take(&mut self.spans);
        let old_states = std::mem::take(&mut self.states);
        self.text.clear();
        self.text.push_str(text);
        self.rebuild_line_starts();
        let Some(syntax) = self.syntax else {
            return;
        };
        // 受影响行 = 旧表里包含编辑起点的行;其后旧数据留作收敛比较与尾部复用
        let first_line = old_starts
            .partition_point(|&s| s <= edit.start_byte)
            .saturating_sub(1)
            .min(old_states.len());
        let counts_match = old_starts.len() == self.line_starts.len();
        let mut old_spans = old_spans;
        let mut old_states = old_states;
        let tail_spans = old_spans.split_off(first_line);
        let tail_states = old_states.split_off(first_line);
        let (mut spans, mut states) = (old_spans, old_states);

        // 起始行的初始状态 = 上一行的结束状态(不可知则从头)
        let mut state = match first_line
            .checked_sub(1)
            .and_then(|k| states.get(k))
            .and_then(|s| s.as_ref())
        {
            Some(s) => s.clone(),
            _ => ParseState::new(syntax),
        };
        let mut scopes = ScopeStack::new();
        let mut cache: ScopeCache = HashMap::new();
        let mut stable = 0usize;
        for (li, line) in LinesWithEndings::from(&self.text).enumerate() {
            if li < first_line {
                continue;
            }
            let mut line_out: Vec<(u32, u32, Class)> = Vec::new();
            match state.parse_line(line, &SYNTAXES) {
                Ok(ops) => {
                    let mut cursor = 0usize;
                    for (index, op) in ops {
                        emit_spans(cursor..index, &scopes, &mut cache, &mut line_out);
                        let _ = scopes.apply(&op);
                        cursor = index;
                    }
                    emit_spans(cursor..line.len(), &scopes, &mut cache, &mut line_out);
                    states.push(Some(state.clone()));
                }
                Err(_) => {
                    states.push(None);
                    state = ParseState::new(syntax);
                }
            }
            spans.push(line_out);
            // 收敛:与旧表中同行(编辑点之后对齐)的结束状态一致
            let old_idx = li - first_line;
            if states.last() == tail_states.get(old_idx) {
                stable += 1;
            } else {
                stable = 0;
            }
            if stable >= 2 && counts_match {
                // 连续两行状态一致 ⇒ 后续解析结果不变,整段复用旧缓存
                spans.extend_from_slice(&tail_spans[(old_idx + 1).min(tail_spans.len())..]);
                states.extend_from_slice(&tail_states[(old_idx + 1).min(tail_states.len())..]);
                break;
            }
        }
        self.spans = spans;
        self.states = states;
    }
    /// 当前全文长度(字节);仅测试用于校验样式区间覆盖
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.text.len()
    }
    /// 当前全文;仅测试使用
    #[cfg(test)]
    pub fn text(&self) -> &str {
        &self.text
    }
    fn rebuild_line_starts(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        for (i, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                self.line_starts.push(i + 1);
            }
        }
    }
    /// 计算 `range` 内完整覆盖的样式区间(未着色的缺口用默认样式补齐)
    ///
    /// 编辑器要求返回按起点升序、互不重叠且铺满整个区间的样式段。
    pub fn styles_in(&self, range: Range<usize>) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let len = self.text.len();
        let mut start = range.start.min(len);
        let mut end = range.end.min(len);
        while start < end && !self.text.is_char_boundary(start) {
            start += 1;
        }
        while end > start && !self.text.is_char_boundary(end) {
            end -= 1;
        }
        if start >= end {
            return out;
        }

        let mut cursor = start;
        let mut li = self
            .line_starts
            .partition_point(|&s| s <= start)
            .saturating_sub(1);
        while li < self.line_starts.len() {
            let ls = self.line_starts[li];
            if ls >= end {
                break;
            }
            let le = self
                .line_starts
                .get(li + 1)
                .map(|&n| n - 1)
                .unwrap_or(len)
                .min(len);
            if ls < le && le > start {
                for (a, b, class) in self.spans.get(li).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let a = (ls + *a as usize).max(start);
                    let b = (ls + *b as usize).min(le).min(end);
                    if a >= b {
                        continue;
                    }
                    let a = a.max(cursor);
                    if a > cursor {
                        out.push((cursor..a, HighlightStyle::default()));
                    }
                    if b > a {
                        out.push((a..b, self.palette.style(*class)));
                        cursor = b;
                    }
                }
            }
            li += 1;
        }
        if cursor < end {
            out.push((cursor..end, HighlightStyle::default()));
        }
        out
    }
}
impl InputHighlighter for CodeHighlighter {
    fn language(&self) -> SharedString {
        self.lang.label().into()
    }
    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        match edit {
            Some(e) => self.apply_edit(&text.to_string(), e),
            None => self.set_text(&text.to_string()),
        }
    }
    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.styles_in(range.clone())
    }
    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}
