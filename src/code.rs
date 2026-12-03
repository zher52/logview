// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 代码/配置文件识别与语法高亮(syntect 引擎,不引入 WebView/异步栈)
//!
//! 文法包来自 two-face(Sublime 默认集 + 扩展集),覆盖 16 种语言;
//! 逐行解析但用 ParseState 跨行推进,块注释/多行字符串等跨行结构正确着色。
//! 着色按 scope 归入五类(注释/字符串/数字/关键字/键名),映射到主题令牌。

use std::collections::HashMap;
use std::ops::Range;

use crate::i18n;

use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::{Context, HighlightStyle, Hsla, SharedString, Window};
use ropey::Rope;
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// 代码视图的文件大小上限:超过此值按日志文件打开
///
/// 编辑器(带行号/语法着色)面向中小文件;超大文件交给日志视图的虚拟滚动,
/// 避免整份文本进入编辑器和着色扫描。
pub const MAX_CODE_BYTES: u64 = 2 * 1024 * 1024;

/// Markdown 预览的文本上限:超过后只读态回落到源码着色,避免整篇重排卡顿
pub const MAX_PREVIEW_BYTES: u64 = 512 * 1024;

/// 支持高亮的语言(按扩展名识别)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Json,
    Rust,
    Python,
    Js,
    Ts,
    Go,
    C,
    Cpp,
    Java,
    Sh,
    Toml,
    Yaml,
    Markdown,
    Sql,
    Bat,
    Ps1,
}

impl Lang {
    /// 工具栏展示用的名称
    pub fn label(self) -> &'static str {
        match self {
            Lang::Json => "JSON",
            Lang::Rust => "Rust",
            Lang::Python => "Python",
            Lang::Js => "JavaScript",
            Lang::Ts => "TypeScript",
            Lang::Go => "Go",
            Lang::C => "C",
            Lang::Cpp => "C++",
            Lang::Java => "Java",
            Lang::Sh => "Shell",
            Lang::Toml => "TOML",
            Lang::Yaml => "YAML",
            Lang::Markdown => "Markdown",
            Lang::Sql => "SQL",
            Lang::Bat => "Batch",
            Lang::Ps1 => "PowerShell",
        }
    }

    /// 交给 syntect 按扩展名/名称查找文法的 token
    fn token(self) -> &'static str {
        match self {
            Lang::Json => "json",
            Lang::Rust => "rs",
            Lang::Python => "py",
            Lang::Js => "js",
            Lang::Ts => "ts",
            Lang::Go => "go",
            Lang::C => "c",
            Lang::Cpp => "cpp",
            Lang::Java => "java",
            Lang::Sh => "sh",
            Lang::Toml => "toml",
            Lang::Yaml => "yaml",
            Lang::Markdown => "md",
            Lang::Sql => "sql",
            Lang::Bat => "bat",
            Lang::Ps1 => "ps1",
        }
    }
}

/// 高亮类别(渲染时映射为主题色板里的五种颜色)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Comment,
    Str,
    Number,
    Keyword,
    Key,
}

/// 按路径扩展名识别语言;未知/无扩展名返回 None(走日志视图)
pub fn lang_for_path(path: &str) -> Option<Lang> {
    let ext = std::path::Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())?;
    Some(match ext.as_str() {
        "json" => Lang::Json,
        "rs" => Lang::Rust,
        "py" | "pyi" => Lang::Python,
        "js" | "jsx" | "mjs" | "cjs" => Lang::Js,
        "ts" | "tsx" => Lang::Ts,
        "go" => Lang::Go,
        "c" | "h" => Lang::C,
        "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Lang::Cpp,
        "java" => Lang::Java,
        "sh" | "bash" | "zsh" => Lang::Sh,
        "toml" => Lang::Toml,
        "yml" | "yaml" => Lang::Yaml,
        "md" | "markdown" => Lang::Markdown,
        "sql" => Lang::Sql,
        "bat" | "cmd" => Lang::Bat,
        "ps1" | "psm1" | "psd1" => Lang::Ps1,
        _ => return None,
    })
}

/// 围栏代码块上的语言标签 → 内置语言(不认识的返回 None,按纯文本处理)
pub fn lang_for_tag(tag: &str) -> Option<Lang> {
    let t = tag.trim().to_ascii_lowercase();
    Some(match t.split(['{', ' ', ',']).next().unwrap_or("") {
        "rust" | "rs" => Lang::Rust,
        "json" | "jsonc" => Lang::Json,
        "python" | "py" => Lang::Python,
        "javascript" | "js" | "jsx" => Lang::Js,
        "typescript" | "ts" | "tsx" => Lang::Ts,
        "go" | "golang" => Lang::Go,
        "c" | "h" => Lang::C,
        "cpp" | "c++" | "cc" | "hpp" => Lang::Cpp,
        "java" => Lang::Java,
        "sh" | "bash" | "zsh" | "shell" | "console" => Lang::Sh,
        "toml" => Lang::Toml,
        "yaml" | "yml" => Lang::Yaml,
        "markdown" | "md" => Lang::Markdown,
        "sql" => Lang::Sql,
        "bat" | "batch" | "cmd" | "dosbatch" => Lang::Bat,
        "powershell" | "ps1" | "pwsh" | "posh" => Lang::Ps1,
        _ => return None,
    })
}

// ---------- syntect 解析引擎 ----------

/// 文法集:反序列化需要几十毫秒,首次使用时加载一次,全局共享
static SYNTAXES: std::sync::LazyLock<SyntaxSet> =
    std::sync::LazyLock::new(two_face::syntax::extra_newlines);

fn syntax_for(lang: Lang) -> Option<&'static SyntaxReference> {
    // find_syntax_by_token 同时匹配名称与扩展名;过滤 "Plain Text" 兜底项
    SYNTAXES
        .find_syntax_by_token(lang.token())
        .filter(|s| s.name != "Plain Text")
}

// ---------- JSON/YAML/TOML 键名识别(syntect 文法不区分键值,轻量前瞻补齐) ----------

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

fn next_non_space(bytes: &[u8], mut i: usize) -> Option<u8> {
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' => i += 1,
            c => return Some(c),
        }
    }
    None
}

/// 字符串字面量的结束位置(含引号);未闭合时到行尾
fn scan_string(bytes: &[u8], start: usize) -> usize {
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
fn key_lang(lang: Lang) -> bool {
    matches!(lang, Lang::Json | Lang::Yaml | Lang::Toml)
}

/// 一次整份解析的产出:每行着色区间 + 每行结束时的解析状态
type ParseDoc = (Vec<Vec<(u32, u32, Class)>>, Vec<Option<ParseState>>);

/// scope → 类别/键名 的查找缓存(Scope 名全局不变,可安全复用)
type ScopeCache = HashMap<Scope, Option<(Class, bool)>>;

/// 对一行的 syntect 着色做键名修正:引号字符串/裸字后跟 `:`/`=` 的判为键名,
/// 覆盖同区间的字符串着色(区间保持升序不重叠)
fn refine_keys(lang: Lang, line: &str, spans: &mut Vec<(u32, u32, Class)>) {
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

fn ps1_patterns() -> &'static [regex::Regex; 5] {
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
fn ps1_line_spans(line: &str) -> Vec<(u32, u32, Class)> {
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
fn parse_doc_lang(lang: Lang, text: &str) -> ParseDoc {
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
fn classify(scope: &str) -> Option<(Class, bool)> {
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
fn span_class(scopes: &ScopeStack, cache: &mut ScopeCache) -> Option<Class> {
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
fn emit_spans(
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
fn parse_doc(syntax: &'static SyntaxReference, text: &str) -> ParseDoc {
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

/// 整份代码文件的行级高亮缓存:只读视图按行取用,区间为行内字节偏移
#[derive(Debug, Default)]
pub struct DocSpans {
    lines: Vec<Vec<(u32, u32, Class)>>,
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

/// `%20` 这类 URL 转义解码;非法转义原样保留
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 图片语法:alt + 目标(可带标题)
fn image_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"!\[([^\]]*)\]\(\s*([^)\s]+)(?:\s+"[^"]*")?\s*\)"#).expect("图片正则")
    })
}

/// 把指向「不存在的本地文件」的图片改写为一行提示(含源码路径)
///
/// 组件不提供图片错误态渲染,这样至少能让人看到缺的是哪张图;
/// 围栏代码块内的内容保持原样,http(s)/data 图片不动。
pub fn stub_missing_images(md: &str, base_dir: &std::path::Path) -> String {
    let re = image_re();
    let mut out = String::with_capacity(md.len());
    let mut in_fence = false;
    for line in md.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(line);
            continue;
        }
        if in_fence || !line.contains("![") {
            out.push_str(line);
            continue;
        }
        let replaced = re.replace_all(line, |caps: &regex::Captures| {
            let whole = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let alt = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if raw.starts_with("http://")
                || raw.starts_with("https://")
                || raw.starts_with("data:")
                || raw.is_empty()
            {
                return whole.to_string();
            }
            let p = raw.strip_prefix("file://").unwrap_or(raw);
            let p = p.split(['#', '?']).next().unwrap_or(p);
            let decoded = percent_decode(p);
            let path = std::path::Path::new(&decoded);
            let full = if path.is_absolute() {
                path.to_path_buf()
            } else {
                base_dir.join(path)
            };
            if full.is_file() {
                whole.to_string()
            } else if alt.is_empty() {
                i18n::tf("error.markdown.image_missing", &[("decoded", decoded)])
            } else {
                i18n::tf(
                    "error.markdown.image_missing_alt",
                    &[("decoded", decoded), ("alt", alt.to_string())],
                )
            }
        });
        out.push_str(&replaced);
    }
    out
}

/// 代码块着色使用的全局配色:主题切换时由渲染路径刷新
static HL_PALETTE: std::sync::OnceLock<std::sync::RwLock<CodePalette>> = std::sync::OnceLock::new();

fn hl_palette() -> &'static std::sync::RwLock<CodePalette> {
    HL_PALETTE.get_or_init(|| {
        std::sync::RwLock::new(CodePalette::from_theme(crate::theme::palette(false)))
    })
}

/// 主题变化时更新代码块着色配色(预览每帧调用,开销可忽略)
pub fn set_highlight_palette(palette: CodePalette) {
    if let Ok(mut guard) = hl_palette().write() {
        *guard = palette;
    }
}

/// 围栏代码块着色入口:按语言标签解析 + 当前主题配色产出样式区间
///
/// 供 Text View 实例级(`with_code_block_highlighter`)注入使用。
pub fn highlight_code_block(cb: &CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(lang) = cb.lang().as_deref().and_then(lang_for_tag) else {
        return Vec::new();
    };
    let palette = hl_palette()
        .read()
        .map(|p| *p)
        .unwrap_or_else(|e| *e.into_inner());
    highlight_text(lang, &cb.code(), palette)
}

/// 安装全局 Text View 默认项:围栏代码块按语言着色
///
/// 注意:组件层的 `Theme::sync_base` 会在每次主题推送时重装全局
/// `TextViewDefaults`(且其代码块高亮器被 tree-sitter/syntect feature 门控,
/// 本项目未启用,重装后即为 None)。全局安装只作首帧兜底,
/// 真正的保障是预览标签用 `TextView::with_code_block_highlighter` 实例级注入。
pub fn install_code_block_highlighter(cx: &mut gpui_kit::App) {
    let _ = HL_PALETTE.set(std::sync::RwLock::new(CodePalette::from_theme(
        crate::theme::palette(false),
    )));
    gpui_kit::base::TextViewDefaults::new()
        .with_code_block_highlighter(highlight_code_block)
        .install(cx);
}

/// 无规则的级别引擎:代码文件不参与级别分析
pub fn no_level_engine() -> crate::level::Engine {
    crate::level::Engine::compile_selected(&[], &[])
}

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
    lang: Lang,
    syntax: Option<&'static SyntaxReference>,
    /// PS1 兜底:无跨行状态,逐行独立着色
    ps1_fallback: bool,
    palette: CodePalette,
    text: String,
    /// 每行起始字节偏移;行尾 = 下一个偏移减 1(跳掉 `\n`)
    line_starts: Vec<usize>,
    /// 每行的着色区间(行内字节偏移)
    spans: Vec<Vec<(u32, u32, Class)>>,
    /// 每行解析结束时的状态;None = 该行出错(状态不可知,增量时跳过收敛复用)
    states: Vec<Option<ParseState>>,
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
    fn apply_edit(&mut self, text: &str, edit: InputEdit) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::base::input::Point;

    fn test_palette() -> CodePalette {
        CodePalette::from_theme(crate::theme::palette(true))
    }

    /// 行内区间是否覆盖了指定类别(按范围重叠判定,容忍精确边界差异)
    fn classes_overlapping(spans: &[(u32, u32, Class)], range: (usize, usize)) -> Vec<Class> {
        spans
            .iter()
            .filter(|(a, b, _)| (*a as usize) < range.1 && (*b as usize) > range.0)
            .map(|(_, _, c)| *c)
            .collect()
    }

    #[test]
    fn detects_language_by_extension() {
        assert_eq!(lang_for_path("a/b/main.rs"), Some(Lang::Rust));
        assert_eq!(lang_for_path("config.JSON"), Some(Lang::Json));
        assert_eq!(lang_for_path("x.yaml"), Some(Lang::Yaml));
        assert_eq!(lang_for_path("app.log"), None);
        assert_eq!(lang_for_path("Makefile"), None);
        assert_eq!(lang_for_path("query.sql"), Some(Lang::Sql));
        assert_eq!(lang_for_path("setup.bat"), Some(Lang::Bat));
        assert_eq!(lang_for_path("run.cmd"), Some(Lang::Bat));
        assert_eq!(lang_for_path("deploy.ps1"), Some(Lang::Ps1));
        assert_eq!(lang_for_path("mod.psm1"), Some(Lang::Ps1));
    }

    #[test]
    fn json_line_highlights_key_string_number() {
        let spans = doc_spans(Lang::Json, r#"  "name": "logview", "n": 42, "ok": true"#);
        let row = spans.row(0);
        assert!(
            classes_overlapping(row, (2, 8)).contains(&Class::Key),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (10, 19)).contains(&Class::Str),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (26, 28)).contains(&Class::Number),
            "{row:?}"
        );
        assert!(row.iter().any(|s| s.2 == Class::Keyword), "{row:?}");
    }

    #[test]
    fn rust_line_highlights_keyword_fn_and_comment() {
        let spans = doc_spans(Lang::Rust, "pub fn main() { // 入口");
        let row = spans.row(0);
        assert!(
            classes_overlapping(row, (0, 3)).contains(&Class::Keyword),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (4, 6)).contains(&Class::Keyword),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (16, 18)).contains(&Class::Comment),
            "{row:?}"
        );
    }

    #[test]
    fn python_comment_and_string() {
        let spans = doc_spans(Lang::Python, "def f(x):  # 注释");
        let row = spans.row(0);
        assert_eq!(
            classes_overlapping(row, (0, 3)).first(),
            Some(&Class::Keyword)
        );
        assert!(
            classes_overlapping(row, (11, 13)).contains(&Class::Comment),
            "{row:?}"
        );
    }

    #[test]
    fn sql_keywords_and_strings() {
        let spans = doc_spans(
            Lang::Sql,
            "SELECT name, age FROM users WHERE id = 1; -- 备注",
        );
        let row = spans.row(0);
        assert!(
            classes_overlapping(row, (0, 6)).contains(&Class::Keyword),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (39, 40)).contains(&Class::Number),
            "{row:?}"
        );
        assert!(
            classes_overlapping(row, (42, 44)).contains(&Class::Comment),
            "{row:?}"
        );
    }

    #[test]
    fn bat_and_powershell_have_comments() {
        // Batch 文法把 REM 词本身标为关键字,注释从其后开始
        let bat = doc_spans(Lang::Bat, "REM 初始化\n@echo off");
        assert!(
            classes_overlapping(bat.row(0), (4, 8)).contains(&Class::Comment),
            "{:?}",
            bat.row(0)
        );
        let ps1 = doc_spans(Lang::Ps1, "# 注释\nGet-Process");
        assert!(
            classes_overlapping(ps1.row(0), (0, 2)).contains(&Class::Comment),
            "{:?}",
            ps1.row(0)
        );
        assert!(!ps1.row(1).is_empty(), "PowerShell 函数应有任意着色");
    }

    /// Markdown 预览围栏着色入口:代码块对象 + 语言标签 → 非空样式区间
    #[test]
    fn code_block_highlighter_colors_fenced_sql() {
        let cb = CodeBlock::from_code("SELECT 1; -- 备注", Some("sql"));
        let spans = highlight_code_block(&cb);
        assert!(!spans.is_empty(), "围栏代码块应着色");
        assert!(spans.iter().all(|(_, st)| st.color.is_some()));
    }

    /// 未知语言的围栏返回空区间(按纯文本),不 panic
    #[test]
    fn code_block_highlighter_ignores_unknown_language() {
        let cb = CodeBlock::from_code("plain text", Some("no-such-lang"));
        assert!(highlight_code_block(&cb).is_empty());
        let cb = CodeBlock::from_code("plain text", Option::<&str>::None);
        assert!(highlight_code_block(&cb).is_empty());
    }

    /// syntect 升级的核心收益:块注释跨行延续(旧逐行实现做不到)
    #[test]
    fn block_comment_spans_lines() {
        let text = "let a = 1; /* 多行\n注释继续 */\nlet b = 2;\n";
        let spans = doc_spans(Lang::Rust, text);
        assert!(
            classes_overlapping(spans.row(1), (0, 5)).contains(&Class::Comment),
            "第二行应整体在注释内:{:?}",
            spans.row(1)
        );
        assert!(
            classes_overlapping(spans.row(2), (0, 3)).contains(&Class::Keyword),
            "注释结束后的行应恢复正常着色:{:?}",
            spans.row(2)
        );
    }

    fn test_edit(start: usize, old_end: usize, new_end: usize) -> InputEdit {
        InputEdit {
            start_byte: start,
            old_end_byte: old_end,
            new_end_byte: new_end,
            start_position: Point { row: 0, column: 0 },
            old_end_position: Point { row: 0, column: 0 },
            new_end_position: Point { row: 0, column: 0 },
        }
    }

    /// 样式区间必须升序、不重叠且铺满请求区间
    fn assert_cover(hl: &CodeHighlighter, range: Range<usize>) {
        let seg = hl.styles_in(range.clone());
        assert_eq!(seg.first().map(|(r, _)| r.start), Some(range.start));
        assert_eq!(seg.last().map(|(r, _)| r.end), Some(range.end));
        let mut pos = range.start;
        for (r, _) in &seg {
            assert_eq!(r.start, pos, "{seg:?}");
            assert!(r.end > r.start, "{seg:?}");
            pos = r.end;
        }
    }

    #[test]
    fn highlighter_styles_cover_the_whole_range() {
        let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
        hl.set_text("fn main() { // 中文注释 🚀\nlet x = 1;\n}\n");
        assert_cover(&hl, 0..hl.len());
    }

    #[test]
    fn highlighter_incremental_edit_keeps_coverage() {
        let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
        hl.set_text("aaa\nbbb\nccc\n");
        // 把 "bbb" 改成 "bxx /* c" 并在下一行延续注释:跨行状态必须随之更新
        let new_text = "aaa\nbxx /* c\nd */\nccc\n";
        hl.apply_edit(new_text, test_edit(4, 7, 14));
        assert_eq!(hl.text(), new_text);
        assert_cover(&hl, 0..hl.len());
        let spans = &hl.spans;
        assert!(
            spans
                .get(1)
                .map(|s| s.iter().any(|(_, _, c)| *c == Class::Comment))
                == Some(true),
            "编辑行应有注释:{:?}",
            spans.get(1)
        );
    }

    #[test]
    fn highlighter_multibyte_ranges_never_panic() {
        let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
        hl.set_text("fn main() { let 变量 = \"值\"; // 🚀\n}\n");
        // 任意区间(含字符中间)都不 panic 且落在字符边界
        for start in 0..hl.len() {
            let seg = hl.styles_in(start..hl.len());
            if let Some((r, _)) = seg.first() {
                assert!(hl.text().is_char_boundary(r.start), "start={start}");
            }
        }
    }

    /// 回归:注释/字符串之外的裸多字节字符不得 panic
    #[test]
    fn bare_multibyte_outside_strings_and_comments_is_safe() {
        let cases = [
            (Lang::Python, "日志 = get_logger()"),
            (Lang::Yaml, "title: 中文值"),
            (Lang::Rust, "let 变量 = 1; // 注释 🚀"),
            (Lang::Toml, "name = 张三"),
            (Lang::Sh, "echo 你好"),
            (Lang::Js, "const x = 变量; // λ"),
            (Lang::Markdown, "这是**普通**文本段落"),
            (Lang::Sql, "SELECT 备注 FROM 日志表;"),
            (Lang::Bat, "echo 你好 > log.txt"),
            (Lang::Ps1, "Write-Host 中文消息"),
        ];
        for (lang, line) in cases {
            let spans = doc_spans(lang, line);
            for (a, b, _) in spans.row(0) {
                assert!(
                    line.is_char_boundary(*a as usize) && line.is_char_boundary(*b as usize),
                    "{lang:?} {line:?} 区间 {a}..{b} 切进字符中间"
                );
            }
            let _ = highlight_text(lang, line, test_palette());
        }
    }

    #[test]
    fn percent_decoding_handles_spaces_and_utf8() {
        assert_eq!(percent_decode("a%20b.png"), "a b.png");
        assert_eq!(percent_decode("%E4%B8%AD%20x"), "中 x");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }

    #[test]
    fn fence_tags_map_to_languages() {
        assert_eq!(lang_for_tag("rust"), Some(Lang::Rust));
        assert_eq!(lang_for_tag("JS"), Some(Lang::Js));
        assert_eq!(lang_for_tag("bash"), Some(Lang::Sh));
        assert_eq!(lang_for_tag("sql"), Some(Lang::Sql));
        assert_eq!(lang_for_tag("bat"), Some(Lang::Bat));
        assert_eq!(lang_for_tag("powershell"), Some(Lang::Ps1));
        assert_eq!(lang_for_tag("no-such-lang"), None);
    }

    #[test]
    fn missing_local_images_become_hint_text() {
        let dir = std::env::temp_dir();
        let md = "![图](./no-such-file-xyz.png)\n![](https://example.com/a.png)\n```\n![x](./no-such.png)\n```\n";
        let out = stub_missing_images(md, &dir);
        // 提示文案跟随界面语言，用同一个 i18n 入口生成期望值，避免测试并行切换 locale 时误判
        let expected = crate::i18n::tf(
            "error.markdown.image_missing_alt",
            &[
                ("decoded", "./no-such-file-xyz.png".to_string()),
                ("alt", "图".to_string()),
            ],
        );
        assert!(out.contains(&expected), "{out}");
        assert!(out.contains("https://example.com/a.png"), "{out}");
        assert_eq!(out.matches('⚠').count(), 1, "围栏内不应改写:{out}");
    }

    #[test]
    fn code_block_highlights_use_absolute_offsets() {
        let pal = test_palette();
        let spans = highlight_text(Lang::Rust, "let a = 1;\nfn b() {}\n", pal);
        assert!(
            spans
                .iter()
                .any(|(r, st)| r.start >= 11 && st.color == Some(pal.keyword)),
            "{spans:?}"
        );
    }
}
