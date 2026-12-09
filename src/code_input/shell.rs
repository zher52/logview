// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! Shell 片段的轻量着色(代理命令框)

use super::*;

/// Shell 片段的轻量着色(代理命令框):注释、引号、变量、操作符、选项与命令名
///
/// 只做视觉分层,不校验语法;未覆盖的片段保持输入框默认前景色。
pub fn shell_decorations(src: &str, light: bool) -> Vec<TextDecoration> {
    let cc = theme::code_colors(light);
    let pal = theme::palette(light);
    let b = src.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut push = |range: Range<usize>, color: &'static str| {
        if range.start >= range.end {
            return;
        }
        out.push(TextDecoration::new(
            range,
            HighlightStyle {
                color: Some(theme::hex(color)),
                ..Default::default()
            },
        ));
    };
    // 当前是否处于「命令名」位置(管道/分号/换行之后)
    let mut cmd = true;
    let mut i = 0usize;
    while i < n {
        let c = b[i];
        if c == b'\n' {
            cmd = true;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // 注释:行首或空白后的 #,吃到行尾
        if c == b'#'
            && (i == 0
                || b[i - 1].is_ascii_whitespace()
                || matches!(b[i - 1], b';' | b'|' | b'&' | b'('))
        {
            let start = i;
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            push(start..i, pal.text3);
            continue;
        }
        // 单/双引号字符串(双引号允许反斜杠转义)
        if c == b'\'' || c == b'"' {
            let quote = c;
            let start = i;
            i += 1;
            while i < n {
                if b[i] == b'\\' && quote == b'"' {
                    i = (i + 2).min(n);
                    continue;
                }
                let ch = b[i];
                i += 1;
                if ch == quote {
                    break;
                }
            }
            push(start..i, cc.escape_lit);
            cmd = false;
            continue;
        }
        // 反斜杠转义
        if c == b'\\' {
            let start = i;
            i += 1;
            if i < n {
                i += char_len(src, i);
            }
            push(start..i, cc.escape_lit);
            cmd = false;
            continue;
        }
        // 变量:$NAME / ${...} / $1 / $?
        if c == b'$' {
            let start = i;
            i += 1;
            if i < n && b[i] == b'{' {
                i += 1;
                while i < n && b[i] != b'}' {
                    i += 1;
                }
                if i < n {
                    i += 1;
                }
            } else {
                while i < n
                    && (b[i].is_ascii_alphanumeric()
                        || matches!(b[i], b'_' | b'?' | b'#' | b'@' | b'*' | b'!' | b'-' | b'$'))
                {
                    i += 1;
                }
            }
            push(start..i, cc.quant);
            cmd = false;
            continue;
        }
        // 代理命令占位符 %h / %p / %r
        if c == b'%' && i + 1 < n && matches!(b[i + 1], b'h' | b'p' | b'r' | b'%') {
            let start = i;
            i += 2;
            push(start..i, cc.escape);
            cmd = false;
            continue;
        }
        // 管道、逻辑与、分号、子 shell 括号
        if matches!(c, b'|' | b'&' | b';' | b'(' | b')') {
            let start = i;
            i += 1;
            while i < n && matches!(b[i], b'|' | b'&' | b';') {
                i += 1;
            }
            push(start..i, cc.alt);
            cmd = true;
            continue;
        }
        // 重定向(含 2>&1 这类写法)
        if matches!(c, b'>' | b'<') {
            let start = i;
            i += 1;
            while i < n && matches!(b[i], b'>' | b'<' | b'&') {
                i += 1;
            }
            while i < n && b[i].is_ascii_digit() {
                i += 1;
            }
            push(start..i, cc.alt);
            cmd = false;
            continue;
        }
        // 选项:-x / --long;只在空白或操作符后识别,避免把 - 当选项
        if c == b'-'
            && i + 1 < n
            && !b[i + 1].is_ascii_whitespace()
            && (i == 0
                || b[i - 1].is_ascii_whitespace()
                || matches!(b[i - 1], b'|' | b';' | b'&' | b'('))
        {
            let start = i;
            i += 1;
            while i < n
                && !b[i].is_ascii_whitespace()
                && !matches!(b[i], b'|' | b';' | b'&' | b'<' | b'>' | b'(' | b')')
            {
                i += char_len(src, i);
            }
            push(start..i, cc.anchor);
            continue;
        }
        // 普通单词:命令位用蓝色,其余保持默认色
        let start = i;
        while i < n
            && !b[i].is_ascii_whitespace()
            && !matches!(
                b[i],
                b'|' | b';' | b'&' | b'<' | b'>' | b'(' | b')' | b'\'' | b'"' | b'$' | b'%' | b'\\'
            )
        {
            i += char_len(src, i);
        }
        if i == start {
            i += char_len(src, i);
        }
        if cmd {
            push(start..i, cc.group);
            cmd = false;
        }
    }
    out
}
