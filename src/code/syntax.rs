// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! syntect 文法解析、键名识别与 PowerShell 兜底着色

use super::*;

// ---------- syntect 解析引擎 ----------

/// 文法集:反序列化需要几十毫秒,首次使用时加载一次,全局共享
pub(super) static SYNTAXES: std::sync::LazyLock<SyntaxSet> =
    std::sync::LazyLock::new(two_face::syntax::extra_newlines);
pub(super) fn syntax_for(lang: Lang) -> Option<&'static SyntaxReference> {
    // find_syntax_by_token 同时匹配名称与扩展名;过滤 "Plain Text" 兜底项
    SYNTAXES
        .find_syntax_by_token(lang.token())
        .filter(|s| s.name != "Plain Text")
}
// ---------- JSON/YAML/TOML 键名识别(syntect 文法不区分键值,轻量前瞻补齐) ----------

pub(super) fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}
pub(super) fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}
pub(super) fn next_non_space(bytes: &[u8], mut i: usize) -> Option<u8> {
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            c => return Some(c),
        }
    }
    None
}
/// 字符串字面量的结束位置(含引号);未闭合时到行尾
pub(super) fn scan_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}
/// 键名语言:JSON/YAML 用 `:`,TOML 用 `=`/`:`
pub(super) fn key_lang(lang: Lang) -> bool {
    matches!(lang, Lang::Json | Lang::Yaml | Lang::Toml)
}
/// 一次整份解析的产出:每行着色区间 + 每行结束时的解析状态
pub(super) type ParseDoc = (Vec<Vec<(u32, u32, Class)>>, Vec<Option<ParseState>>);
/// scope → 类别/键名 的查找缓存(Scope 名全局不变,可安全复用)
pub(super) type ScopeCache = HashMap<Scope, Option<(Class, bool)>>;
/// 对一行的 syntect 着色做键名修正:引号字符串/裸字后跟 `:`/`=` 的判为键名,
/// 覆盖同区间的字符串着色(区间保持升序不重叠)
pub(super) fn refine_keys(lang: Lang, line: &str, spans: &mut Vec<(u32, u32, Class)>) {
    if !key_lang(lang) {
        return;
    }
    let bytes = line.as_bytes();
    let sep_ok = |c: Option<u8>| c == Some(b':') || (lang == Lang::Toml && c == Some(b'='));
    let mut i = 0usize;
    while i < bytes.len() {
        let key_end = if bytes[i] == b'"' || bytes[i] == b'\'' {
            scan_string(bytes, i)
        } else if is_ident_start(bytes[i]) {
            let mut j = i + 1;
            while j < bytes.len() && is_ident(bytes[j]) {
                j += 1;
            }
            j
        } else {
            i += 1;
            continue;
        };
        if key_end > i && sep_ok(next_non_space(bytes, key_end)) {
            let (ks, ke) = (i as u32, key_end as u32);
            spans.retain(|(a, b, _)| *b <= ks || *a >= ke);
            let pos = spans.partition_point(|(a, _, _)| *a < ks);
            spans.insert(pos, (ks, ke, Class::Key));
            i = key_end;
            continue;
        }
        i = key_end.max(i + 1);
    }
}
// ---------- PowerShell 兜底着色(fancy-regex 后端不含该文法) ----------

pub(super) fn ps1_patterns() -> &'static [regex::Regex; 5] {
    static PATTERNS: std::sync::OnceLock<[regex::Regex; 5]> = std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // 注释:# 到行尾
            regex::Regex::new(r"(?:^|[\s])#.*$").expect("ps1 comment"),
            // 字符串:'…' 与 "…"(含反引号转义的简化处理)
            regex::Regex::new(r#""[^"]*"|'[^']*'"#).expect("ps1 string"),
            // 数字
            regex::Regex::new(r"\b\d[\d_]*(\.\d+)?([kKmMgGtTbB]?)\b").expect("ps1 number"),
            // 关键字
            regex::Regex::new(
                r"(?i)\b(if|else|elseif|foreach|for|while|do|switch|function|filter|param|begin|process|end|try|catch|finally|return|throw|break|continue|in|trap|true|false|null)\b",
            )
            .expect("ps1 keyword"),
            // 常见 Cmdlet(动-名 结构)与内置变量
            regex::Regex::new(r"\b[A-Z][a-z]+-[A-Z][A-Za-z]+|\$\w+").expect("ps1 cmdlet"),
        ]
    })
}
/// PowerShell 行级着色(无跨行状态;here-string 等复杂结构不处理)
pub(super) fn ps1_line_spans(line: &str) -> Vec<(u32, u32, Class)> {
    let classes = [
        Class::Comment,
        Class::Str,
        Class::Number,
        Class::Keyword,
        Class::Keyword,
    ];
    let mut out: Vec<(u32, u32, Class)> = Vec::new();
    for (re, class) in ps1_patterns().iter().zip(classes) {
        for m in re.find_iter(line) {
            let (a, b) = (m.start() as u32, m.end() as u32);
            // 注释优先:行内出现注释后,其后的字符串/数字不再单独着色
            if class == Class::Comment {
                out.retain(|(sa, _, _)| *sa < a);
            }
            if out.iter().any(|(sa, sb, _)| a < *sb && *sa < b) {
                continue;
            }
            out.push((a, b, class));
        }
    }
    out.sort_by_key(|(a, _, _)| *a);
    out
}
/// 按语言解析整份文本:syntect 文法优先,PS1 走行级兜底;返回行区间与每行结束状态
pub(super) fn parse_doc_lang(lang: Lang, text: &str) -> ParseDoc {
    match syntax_for(lang) {
        Some(syntax) => {
            let (mut lines, states) = parse_doc(syntax, text);
            if key_lang(lang) {
                for (spans, line) in lines.iter_mut().zip(LinesWithEndings::from(text)) {
                    let content = line.strip_suffix('\n').unwrap_or(line);
                    refine_keys(lang, content, spans);
                }
            }
            (lines, states)
        }
        None if lang == Lang::Ps1 => {
            let mut lines = Vec::new();
            let mut states = Vec::new();
            for line in text.split_inclusive('\n') {
                let content = line.strip_suffix('\n').unwrap_or(line);
                lines.push(ps1_line_spans(content));
                states.push(None); // 无跨行状态;增量重解析按全行重算
            }
            (lines, states)
        }
        None => (Vec::new(), Vec::new()),
    }
}
/// scope 名 → 类别与是否键名;按包含关系匹配(Sublime scope 命名约定)
///
/// 键名单独标记:键名的 property-name scope 常在栈的外层(内层是
/// string.quoted),分类时键名要跨全栈优先,不能让内层字符串抢先。
pub(super) fn classify(scope: &str) -> Option<(Class, bool)> {
    if scope.contains("comment") {
        return Some((Class::Comment, false));
    }
    // 引号是 punctuation.definition.string,同样落进字符串类
    if scope.contains("string") {
        return Some((Class::Str, false));
    }
    if scope.contains("constant.numeric") {
        return Some((Class::Number, false));
    }
    if scope.contains("property-name")
        || scope.contains("variable.other.key")
        || scope.contains("entity.name.tag")
    {
        return Some((Class::Key, true));
    }
    if scope.contains("keyword")
        || scope.contains("storage")
        || scope.contains("variable.language")
        || scope.contains("constant.language")
        || scope.contains("support.function")
        || scope.contains("support.type")
        || scope.contains("entity.name.function")
        || scope.contains("meta.preprocessor")
    {
        return Some((Class::Keyword, false));
    }
    None
}
/// 栈分类:键名 scope 跨全栈优先,其余内层 scope 优先(带缓存,Scope 名全局不变)
pub(super) fn span_class(scopes: &ScopeStack, cache: &mut ScopeCache) -> Option<Class> {
    let mut general: Option<Class> = None;
    let mut key: Option<Class> = None;
    for s in scopes.as_slice().iter().rev() {
        match cache.entry(*s).or_insert_with(|| classify(&s.to_string())) {
            Some((Class::Key, true)) if key.is_none() => key = Some(Class::Key),
            Some((class, false)) if general.is_none() => general = Some(*class),
            _ => {}
        }
    }
    key.or(general)
}
/// 一行的区间发射:相邻同类合并,偏移为行内字节偏移(含换行符位置)
pub(super) fn emit_spans(
    range: Range<usize>,
    scopes: &ScopeStack,
    cache: &mut ScopeCache,
    out: &mut Vec<(u32, u32, Class)>,
) {
    if range.is_empty() {
        return;
    }
    let Some(class) = span_class(scopes, cache) else {
        return;
    };
    if let Some((_, last_end, last_class)) = out.last_mut() {
        if *last_end == range.start as u32 && *last_class == class {
            *last_end = range.end as u32;
            return;
        }
    }
    out.push((range.start as u32, range.end as u32, class));
}
/// 整份文本逐行解析:返回每行的 (start, end, Class) 区间与每行结束时的解析状态
///
/// ParseState 跨行推进,块注释/多行字符串能正确延续;某行解析失败时该行不着色、
/// 状态重置(None),后续行从头开始。
pub(super) fn parse_doc(syntax: &'static SyntaxReference, text: &str) -> ParseDoc {
    let mut lines: Vec<Vec<(u32, u32, Class)>> = Vec::new();
    let mut states: Vec<Option<ParseState>> = Vec::new();
    let mut state = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut cache: ScopeCache = HashMap::new();
    for line in LinesWithEndings::from(text) {
        let mut spans: Vec<(u32, u32, Class)> = Vec::new();
        match state.parse_line(line, &SYNTAXES) {
            Ok(ops) => {
                let mut cursor = 0usize;
                for (index, op) in ops {
                    emit_spans(cursor..index, &scopes, &mut cache, &mut spans);
                    let _ = scopes.apply(&op);
                    cursor = index;
                }
                emit_spans(cursor..line.len(), &scopes, &mut cache, &mut spans);
                states.push(Some(state.clone()));
            }
            Err(_) => {
                states.push(None);
                state = ParseState::new(syntax);
            }
        }
        lines.push(spans);
    }
    (lines, states)
}
