// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 正则/chrono 格式串的着色装饰生成

use super::*;

/// 生成一条正则的着色装饰(逐段下发颜色,字面量用默认前景色)
pub fn decorations(src: &str, light: bool) -> Vec<TextDecoration> {
    let cc = theme::code_colors(light);
    let mut out = Vec::new();
    for (range, tok) in tokenize(src) {
        let hex = match tok {
            RxTok::Literal => cc.plain,
            RxTok::Escape => cc.escape,
            RxTok::EscapeLit => cc.escape_lit,
            RxTok::Class => cc.class,
            RxTok::Group => cc.group,
            RxTok::Quant => cc.quant,
            RxTok::Alt => cc.alt,
            RxTok::Anchor => cc.anchor,
            RxTok::Punct => cc.group,
        };
        out.push(TextDecoration::new(
            range,
            HighlightStyle {
                color: Some(theme::hex(hex)),
                ..Default::default()
            },
        ));
    }
    out
}
/// chrono 格式串里的合法指令字符(不含修饰符与前缀)
pub(super) fn is_chrono_spec(c: u8) -> bool {
    // chrono 的格式说明符(修饰符 - _ 0 ^ # : 由调用方先行消费)
    matches!(
        c,
        b'Y' | b'C'
            | b'y'
            | b'm'
            | b'b'
            | b'B'
            | b'h'
            | b'd'
            | b'e'
            | b'a'
            | b'A'
            | b'w'
            | b'u'
            | b'U'
            | b'W'
            | b'V'
            | b'G'
            | b'g'
            | b'j'
            | b'D'
            | b'x'
            | b'F'
            | b'v'
            | b'H'
            | b'k'
            | b'I'
            | b'l'
            | b'P'
            | b'p'
            | b'M'
            | b'S'
            | b'f'
            | b'R'
            | b'T'
            | b'X'
            | b'r'
            | b'Z'
            | b'z'
            | b's'
            | b't'
            | b'n'
            | b'+'
            | b'%'
    )
}
/// 生成一条 chrono 格式串的着色装饰
///
/// `%` 开头的指令串(含 `- _ 0 ^ # :` 修饰符、宽度与 `%.f` 精度)按指令上色;
/// 不认识的指令标红,便于在设置页直接看出写错的格式。
pub fn chrono_decorations(src: &str, light: bool) -> Vec<TextDecoration> {
    let cc = theme::code_colors(light);
    let b = src.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut lit = 0usize;
    while i < n {
        if b[i] != b'%' {
            i += char_len(src, i);
            continue;
        }
        if lit < i {
            out.push(TextDecoration::new(
                lit..i,
                HighlightStyle {
                    color: Some(theme::hex(cc.plain)),
                    ..Default::default()
                },
            ));
        }
        let start = i;
        i += 1;
        // 修饰符可叠加:%- _ 0 ^ # :(如 %-d、%:z、%#z)
        while i < n && matches!(b[i], b'-' | b'_' | b'0' | b'^' | b'#' | b':') {
            i += 1;
        }
        // 精度点与宽度(%.3f / %3f)
        let mut had_dot = false;
        if i < n && b[i] == b'.' {
            had_dot = true;
            i += 1;
        }
        while i < n && b[i].is_ascii_digit() {
            i += 1;
        }
        let valid = if i < n {
            let spec = b[i];
            i += char_len(src, i);
            if had_dot {
                spec == b'f'
            } else {
                is_chrono_spec(spec)
            }
        } else {
            false
        };
        // 合法指令用转义色,写错的指令用分支红,便于一眼发现
        let hex = if valid { cc.escape } else { cc.alt };
        out.push(TextDecoration::new(
            start..i,
            HighlightStyle {
                color: Some(theme::hex(hex)),
                ..Default::default()
            },
        ));
        lit = i;
    }
    if lit < n {
        out.push(TextDecoration::new(
            lit..n,
            HighlightStyle {
                color: Some(theme::hex(cc.plain)),
                ..Default::default()
            },
        ));
    }
    out
}
