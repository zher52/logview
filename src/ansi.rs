// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行内 ANSI 解析:剥离 CSI/OSC 控制序列,记录可应用到文本区间的 SGR 样式。
//!
//! 行文本入库前调用 [`parse`],这样检索、复制、链接识别与级别判定都只看纯文本;
//! 解析出的 [`AnsiSpan`] 用干净的字节区间保存,渲染时再按当前主题解析颜色。

const ESC: u8 = 0x1b;

/// ANSI 颜色:0–15 为基础色/亮色,16–255 为 xterm 256 色,`Rgb` 为 24 位真彩色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnsiColor {
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// `fg`/`bg` 的打包值:未设置为 `COLOR_NONE`,`Indexed(n)` 即 n,`Rgb` 为 `0x01RRGGBB`
const COLOR_NONE: u32 = u32::MAX;

fn encode_color(c: Option<AnsiColor>) -> u32 {
    match c {
        None => COLOR_NONE,
        Some(AnsiColor::Indexed(n)) => n as u32,
        Some(AnsiColor::Rgb(r, g, b)) => {
            0x0100_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
        }
    }
}

fn decode_color(v: u32) -> Option<AnsiColor> {
    if v == COLOR_NONE {
        return None;
    }
    if v & 0x0100_0000 == 0 {
        Some(AnsiColor::Indexed(v as u8))
    } else {
        Some(AnsiColor::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }
}

/// 字形标志位(测试构造样式时也用)
pub const F_BOLD: u8 = 1;
pub const F_DIM: u8 = 1 << 1;
pub const F_ITALIC: u8 = 1 << 2;
pub const F_UNDERLINE: u8 = 1 << 3;
pub const F_STRIKE: u8 = 1 << 4;
pub const F_INVERSE: u8 = 1 << 5;

/// 一条 SGR 序列累积出的样式。颜色打包成 u32、字形打包成位标志,
/// 单个 span 从 40B 压到 20B(彩色日志一行可能有多个 span)。
/// 渲染时通过 `fg()`/`bg()` 取色,按暗/亮主题解析实际色值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnsiStyle {
    fg: u32,
    bg: u32,
    flags: u8,
}

impl Default for AnsiStyle {
    fn default() -> Self {
        Self {
            fg: COLOR_NONE,
            bg: COLOR_NONE,
            flags: 0,
        }
    }
}

impl AnsiStyle {
    pub fn fg(&self) -> Option<AnsiColor> {
        decode_color(self.fg)
    }

    pub fn bg(&self) -> Option<AnsiColor> {
        decode_color(self.bg)
    }

    fn set_fg(&mut self, c: Option<AnsiColor>) {
        self.fg = encode_color(c);
    }

    fn set_bg(&mut self, c: Option<AnsiColor>) {
        self.bg = encode_color(c);
    }

    pub fn bold(&self) -> bool {
        self.flags & F_BOLD != 0
    }

    pub fn dim(&self) -> bool {
        self.flags & F_DIM != 0
    }

    pub fn italic(&self) -> bool {
        self.flags & F_ITALIC != 0
    }

    pub fn underline(&self) -> bool {
        self.flags & F_UNDERLINE != 0
    }

    pub fn strikethrough(&self) -> bool {
        self.flags & F_STRIKE != 0
    }

    pub fn inverse(&self) -> bool {
        self.flags & F_INVERSE != 0
    }

    fn set_flag(&mut self, bit: u8, on: bool) {
        if on {
            self.flags |= bit;
        } else {
            self.flags &= !bit;
        }
    }

    /// 链式构造:设置前景色(测试构造期望样式用)
    #[cfg(test)]
    pub fn with_fg(mut self, c: AnsiColor) -> Self {
        self.fg = encode_color(Some(c));
        self
    }

    /// 链式构造:设置背景色(测试构造期望样式用)
    #[cfg(test)]
    pub fn with_bg(mut self, c: AnsiColor) -> Self {
        self.bg = encode_color(Some(c));
        self
    }

    /// 链式构造:置字形位(测试构造期望样式用)
    #[cfg(test)]
    pub fn with_flag(mut self, bit: u8) -> Self {
        self.flags |= bit;
        self
    }

    fn is_plain(self) -> bool {
        self.fg == COLOR_NONE && self.bg == COLOR_NONE && self.flags == 0
    }
}

/// 纯文本上的样式区间,`start..end` 为 UTF-8 字节偏移(u32 足够:单行文本远小于 4GB)。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnsiSpan {
    pub start: u32,
    pub end: u32,
    pub style: AnsiStyle,
}

/// 剥离控制序列后的文本与样式区间。
pub struct Parsed {
    pub text: String,
    pub spans: Vec<AnsiSpan>,
}

/// 解析一行中的 ANSI 序列。没有 `ESC` 时返回 `None`,避免无 ANSI 的日志多一次分配。
///
/// 只处理 SGR(`ESC[…m`)的颜色与常见字形;光标移动、清行、OSC 标题/超链接等
/// 控制序列会被剥离但不产生样式。每行从默认样式开始,与日志按行处理的语义一致。
pub fn parse(text: &str) -> Option<Parsed> {
    if !text.as_bytes().contains(&ESC) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut style = AnsiStyle::default();
    let mut seg_start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == ESC {
            let (next, sgr) = scan_escape(bytes, i);
            if let Some(params) = sgr {
                push_span(&mut spans, seg_start as u32, out.len() as u32, style);
                apply_sgr(params, &mut style);
                seg_start = out.len();
            }
            i = next.max(i + 1);
            continue;
        }
        let next = text[i..]
            .find('\x1b')
            .map(|offset| i + offset)
            .unwrap_or(bytes.len());
        out.push_str(&text[i..next]);
        i = next;
    }

    push_span(&mut spans, seg_start as u32, out.len() as u32, style);
    Some(Parsed { text: out, spans })
}

fn push_span(spans: &mut Vec<AnsiSpan>, start: u32, end: u32, style: AnsiStyle) {
    if start >= end || style.is_plain() {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.end == start && last.style == style {
            last.end = end;
            return;
        }
    }
    spans.push(AnsiSpan { start, end, style });
}

/// 返回控制序列结束后的下标,以及 SGR 参数字节(非 `m` 结尾时为 None)。
fn scan_escape(bytes: &[u8], esc: usize) -> (usize, Option<&[u8]>) {
    let Some(&kind) = bytes.get(esc + 1) else {
        return (bytes.len(), None);
    };
    match kind {
        // CSI: 参数/中间字节之后是 0x40..=0x7e 的终止字节
        b'[' => {
            let start = esc + 2;
            let mut j = start;
            while j < bytes.len() {
                let b = bytes[j];
                if (0x40..=0x7e).contains(&b) {
                    let params = (b == b'm').then_some(&bytes[start..j]);
                    return (j + 1, params);
                }
                j += 1;
            }
            (bytes.len(), None)
        }
        // OSC / DCS / SOS / PM / APC: 跳过整段字符串
        b']' | b'P' | b'X' | b'^' | b'_' => (skip_string(bytes, esc + 2), None),
        // 字符集选择等两字节参数序列
        b'(' | b')' | b'*' | b'+' | b'-' | b'.' | b'/' => ((esc + 3).min(bytes.len()), None),
        // 其余单字符 ESC 序列
        _ => ((esc + 2).min(bytes.len()), None),
    }
}

/// 跳过以 BEL 或 ST(`ESC \`)结尾的控制字符串。
fn skip_string(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() {
        if bytes[j] == 0x07 {
            return j + 1;
        }
        if bytes[j] == ESC && bytes.get(j + 1) == Some(&b'\\') {
            return j + 2;
        }
        j += 1;
    }
    bytes.len()
}

fn apply_sgr(params: &[u8], style: &mut AnsiStyle) {
    let raw = std::str::from_utf8(params).unwrap_or_default();
    let values: Vec<Option<u16>> = raw
        .split(';')
        .map(|part| {
            if part.is_empty() {
                Some(0)
            } else {
                part.parse::<u16>().ok()
            }
        })
        .collect();
    let mut i = 0usize;
    while i < values.len() {
        let code = values[i].unwrap_or(0);
        match code {
            0 => *style = AnsiStyle::default(),
            1 => style.set_flag(F_BOLD, true),
            2 => style.set_flag(F_DIM, true),
            3 => style.set_flag(F_ITALIC, true),
            4 | 21 => style.set_flag(F_UNDERLINE, true),
            7 => style.set_flag(F_INVERSE, true),
            9 => style.set_flag(F_STRIKE, true),
            22 => {
                style.set_flag(F_BOLD, false);
                style.set_flag(F_DIM, false);
            }
            23 => style.set_flag(F_ITALIC, false),
            24 => style.set_flag(F_UNDERLINE, false),
            27 => style.set_flag(F_INVERSE, false),
            29 => style.set_flag(F_STRIKE, false),
            30..=37 => style.set_fg(Some(AnsiColor::Indexed((code - 30) as u8))),
            39 => style.set_fg(None),
            40..=47 => style.set_bg(Some(AnsiColor::Indexed((code - 40) as u8))),
            49 => style.set_bg(None),
            90..=97 => style.set_fg(Some(AnsiColor::Indexed((code - 90 + 8) as u8))),
            100..=107 => style.set_bg(Some(AnsiColor::Indexed((code - 100 + 8) as u8))),
            38 | 48 | 58 => {
                // 38/48 = 前景/背景色,58 = 下划线色(解析但忽略)
                match values.get(i + 1).copied().flatten() {
                    Some(5) => {
                        if let Some(n) = values.get(i + 2).copied().flatten() {
                            set_extended_color(style, code, AnsiColor::Indexed(n.min(255) as u8));
                        }
                        i += 3;
                        continue;
                    }
                    Some(2) => {
                        let rgb = (
                            values.get(i + 2).copied().flatten(),
                            values.get(i + 3).copied().flatten(),
                            values.get(i + 4).copied().flatten(),
                        );
                        if let (Some(r), Some(g), Some(b)) = rgb {
                            set_extended_color(
                                style,
                                code,
                                AnsiColor::Rgb(
                                    r.min(255) as u8,
                                    g.min(255) as u8,
                                    b.min(255) as u8,
                                ),
                            );
                        }
                        i += 5;
                        continue;
                    }
                    _ => {
                        i += 1;
                        continue;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn set_extended_color(style: &mut AnsiStyle, code: u16, color: AnsiColor) {
    match code {
        38 => style.set_fg(Some(color)),
        48 => style.set_bg(Some(color)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(text: &str) -> (String, Vec<AnsiSpan>) {
        let parsed = parse(text).expect("应当识别到 ANSI 序列");
        (parsed.text, parsed.spans)
    }

    #[test]
    fn strips_basic_colors_and_resets() {
        let (text, spans) = spans("\x1b[31mred\x1b[0m plain");
        assert_eq!(text, "red plain");
        assert_eq!(
            spans,
            vec![AnsiSpan {
                start: 0,
                end: 3,
                style: AnsiStyle::default().with_fg(AnsiColor::Indexed(1)),
            }]
        );
    }

    #[test]
    fn parses_256_and_truecolor() {
        let (text, spans) = spans("\x1b[38;5;196mA\x1b[48;2;1;2;3mB");
        assert_eq!(text, "AB");
        let first = AnsiStyle::default().with_fg(AnsiColor::Indexed(196));
        let second = AnsiStyle::default()
            .with_fg(AnsiColor::Indexed(196))
            .with_bg(AnsiColor::Rgb(1, 2, 3));
        assert_eq!(
            spans[0],
            AnsiSpan {
                start: 0,
                end: 1,
                style: first,
            }
        );
        assert_eq!(
            spans[1],
            AnsiSpan {
                start: 1,
                end: 2,
                style: second,
            }
        );
    }

    #[test]
    fn parses_styles_and_resets() {
        let (text, spans) = spans("\x1b[1;2;3;4;7;9;31mX\x1b[22;23;24;27;29;39mY");
        assert_eq!(text, "XY");
        let style = AnsiStyle::default()
            .with_fg(AnsiColor::Indexed(1))
            .with_flag(F_BOLD | F_DIM | F_ITALIC | F_UNDERLINE | F_STRIKE | F_INVERSE);
        assert_eq!(
            spans,
            vec![AnsiSpan {
                start: 0,
                end: 1,
                style,
            }]
        );
    }

    #[test]
    fn strips_non_sgr_control_sequences() {
        let (text, spans) = spans("a\x1b[2Kb\x1b]0;title\x07c\x1b(Bd");
        assert_eq!(text, "abcd");
        assert!(spans.is_empty());
    }

    #[test]
    fn keeps_utf8_offsets() {
        let (text, spans) = spans("前\x1b[32m中\x1b[0m后");
        assert_eq!(text, "前中后");
        assert_eq!(
            spans,
            vec![AnsiSpan {
                start: 3,
                end: 6,
                style: AnsiStyle::default().with_fg(AnsiColor::Indexed(2)),
            }]
        );
    }

    #[test]
    fn ignores_malformed_sequences() {
        let (text, spans) = spans("ok\x1b[38;5m!");
        assert_eq!(text, "ok!");
        assert!(spans.is_empty());
        assert!(parse("plain log line").is_none());
    }
}
