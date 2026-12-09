// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令行文本解析与图形化编辑辅助

use super::*;

/// 拆分本机命令行:支持单/双引号与反斜杠转义,不展开变量与通配符
pub fn split_argv(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    // 双引号内允许 \" 与 \\,其余反斜杠按字面保留
                    match chars.peek() {
                        Some('"') | Some('\\') => {
                            cur.push(chars.next().unwrap());
                        }
                        _ => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
                has = true;
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                        has = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                }
                c => {
                    cur.push(c);
                    has = true;
                }
            },
        }
    }
    if let Some(q) = quote {
        return Err(i18n::tf(
            "error.command.unclosed_quote",
            &[("q", q.to_string())],
        ));
    }
    if has {
        out.push(cur);
    }
    Ok(out)
}
/// 单引号引用(远端命令用):内部单引号按 POSIX 规则拼接
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,^~".contains(c))
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}
/// 展示用命令行:未求值的占位符显示为 …
pub fn display(argv: &[String]) -> String {
    let parts: Vec<String> = argv
        .iter()
        .map(|a| {
            if a.contains("${") {
                let mut s = a.clone();
                while let Some(b) = s.find("${") {
                    let Some(e) = s[b..].find('}') else { break };
                    s.replace_range(b..b + e + 1, "…");
                }
                s
            } else {
                a.clone()
            }
        })
        .collect();
    parts.join(" ")
}
/// 图形化编辑:参数列表 → 文本(一行一个参数)
pub fn argv_to_text(argv: &[String]) -> String {
    argv.join("\n")
}
/// 图形化编辑:文本 → 参数列表(逐行 trim,忽略空行)
pub fn argv_from_text(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}
/// 预设校验错误:由 UI 映射为三语文案
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetError {
    Name,
    Argv,
    Scope,
}
/// 校验图形化编辑后的预设:名称、首个参数、至少一种执行方式
pub fn validate(preset: &CommandPreset) -> Result<(), PresetError> {
    if preset.name.trim().is_empty() {
        return Err(PresetError::Name);
    }
    if preset.argv.first().is_none_or(|a| a.trim().is_empty()) {
        return Err(PresetError::Argv);
    }
    if !preset.local && !preset.ssh {
        return Err(PresetError::Scope);
    }
    Ok(())
}
/// 生成不与现有预设冲突的自定义 id
pub fn next_custom_id(existing: &[CommandPreset]) -> String {
    let mut n = 1usize;
    loop {
        let id = format!("custom-{n}");
        if !existing.iter().any(|p| p.id == id) {
            return id;
        }
        n += 1;
    }
}
