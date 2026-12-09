// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 代码/配置文件识别与语法高亮(syntect 引擎,不引入 WebView/异步栈)
//!
//! 文法包来自 two-face(Sublime 默认集 + 扩展集),覆盖 16 种语言;
//! 逐行解析但用 ParseState 跨行推进,块注释/多行字符串等跨行结构正确着色。
//! 着色按 scope 归入五类(注释/字符串/数字/关键字/键名),映射到主题令牌。

use crate::i18n;
use gpui_kit::base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
};
use gpui_kit::base::text::CodeBlock;
use gpui_kit::{Context, HighlightStyle, Hsla, SharedString, Window};
use ropey::Rope;
use std::collections::HashMap;
use std::ops::Range;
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

mod code_block;
mod doc_spans;
mod editor;
mod markdown;
mod syntax;
#[cfg(test)]
mod tests;
pub(crate) use code_block::*;
pub(crate) use doc_spans::*;
pub(crate) use editor::*;
pub(crate) use markdown::*;
use syntax::*;
