// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 正则词法切分:把源码切成首尾相接的字节区间

use super::*;

/// 取当前字符在 UTF-8 里的字节长度(越界按 1 处理)
pub(super) fn char_len(src: &str, i: usize) -> usize {
    src[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}
/// 把正则源码切成首尾相接、互不重叠的字节区间
pub fn tokenize(src: &str) -> Vec<(Range<usize>, RxTok)> {
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<(Range<usize>, RxTok)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        let start = i;
        let tok = match b[i] {
            // 转义:按 Escaped 字符归类
            b'\\' => {
                i += 1;
                if i >= n {
                    RxTok::EscapeLit
                } else {
                    let e = b[i];
                    i += char_len(src, i);
                    if e == b'x' {
                        // \x41
                        for _ in 0..2 {
                            if i < n && b[i].is_ascii_hexdigit() {
                                i += 1;
                            }
                        }
                    } else if matches!(e, b'p' | b'P' | b'u' | b'N') && i < n && b[i] == b'{' {
                        // \p{Greek} \u{1F600} \N{...}
                        while i < n && b[i] != b'}' {
                            i += 1;
                        }
                        if i < n {
                            i += 1;
                        }
                    }
                    if matches!(
                        e,
                        b'd' | b'D'
                            | b'w'
                            | b'W'
                            | b's'
                            | b'S'
                            | b'b'
                            | b'B'
                            | b'A'
                            | b'z'
                            | b'Z'
                            | b'p'
                            | b'P'
                    ) {
                        RxTok::Escape
                    } else {
                        RxTok::EscapeLit
                    }
                }
            }
            // 字符类:吃到未转义的 ] 为止(首字符 ] 是字面量)
            b'[' => {
                i += 1;
                if i < n && b[i] == b'^' {
                    i += 1;
                }
                if i < n && b[i] == b']' {
                    i += 1;
                }
                while i < n {
                    match b[i] {
                        b'\\' => {
                            i += 1;
                            if i < n {
                                i += char_len(src, i);
                            }
                        }
                        b']' => {
                            i += 1;
                            break;
                        }
                        // POSIX 字符类 [:alpha:]:整体跳过,仍留在字符类内
                        b'[' if i + 1 < n && b[i + 1] == b':' => {
                            while i < n && b[i] != b']' {
                                i += 1;
                            }
                            if i < n {
                                i += 1;
                            }
                        }
                        _ => i += char_len(src, i),
                    }
                }
                i = i.min(n);
                RxTok::Class
            }
            // 分组:( 连同 (?: (?P<name> 等前缀一起着色
            b'(' => {
                i += 1;
                if i < n && b[i] == b'?' {
                    i += 1;
                    if i < n && b[i] == b'P' {
                        i += 1;
                    }
                    if i < n && b[i] == b'<' {
                        i += 1;
                    }
                    while i < n && !matches!(b[i], b'>' | b'=' | b'!' | b':' | b')' | b'#') {
                        if b[i].is_ascii_whitespace() {
                            break;
                        }
                        i += 1;
                    }
                    if i < n && b[i] == b'>' {
                        i += 1;
                    }
                }
                RxTok::Group
            }
            b')' => {
                i += 1;
                RxTok::Group
            }
            b'*' | b'+' => {
                i += 1;
                if i < n && b[i] == b'?' {
                    i += 1; // 惰性量词
                }
                RxTok::Quant
            }
            b'?' => {
                i += 1;
                if i < n && b[i] == b'?' {
                    i += 1;
                }
                RxTok::Quant
            }
            // 只有 {数字[,数字]} 形式才算量词,否则按字面量
            b'{' => {
                let mut j = i + 1;
                let digits = j;
                while j < n && b[j].is_ascii_digit() {
                    j += 1;
                }
                let mut ok = j > digits;
                if ok && j < n && b[j] == b',' {
                    j += 1;
                    while j < n && b[j].is_ascii_digit() {
                        j += 1;
                    }
                }
                ok = ok && j < n && b[j] == b'}';
                if ok {
                    i = j + 1;
                    if i < n && b[i] == b'?' {
                        i += 1;
                    }
                    RxTok::Quant
                } else {
                    i += 1;
                    RxTok::Literal
                }
            }
            b'|' => {
                i += 1;
                RxTok::Alt
            }
            b'^' | b'$' => {
                i += 1;
                RxTok::Anchor
            }
            b'.' => {
                i += 1;
                RxTok::Punct
            }
            // 普通字面量:一直吃到下一个语法符号
            _ => {
                i += char_len(src, i);
                while i < n
                    && !matches!(
                        b[i],
                        b'\\'
                            | b'['
                            | b'('
                            | b')'
                            | b'*'
                            | b'+'
                            | b'?'
                            | b'{'
                            | b'}'
                            | b'|'
                            | b'^'
                            | b'$'
                            | b'.'
                            | b']'
                    )
                {
                    i += char_len(src, i);
                }
                RxTok::Literal
            }
        };
        out.push((start..i, tok));
    }
    out
}
