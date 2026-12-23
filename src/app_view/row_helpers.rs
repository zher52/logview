// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行高/高亮/链接等辅助

use super::*;

/// 日志视图的复制文本决策(⌘C 与右键「复制选中文本」共用)。
///
/// 跨多行的文本拖选给完整原始行(一行一条,含时间/级别,与行选区一致),
/// 避免按参与者拼接出的「时间碎片在前、一行散成多行」;行内拖选仍复制片段;
/// 其余(点击 / Shift 扩选)给行选区原文。返回 None = 交回默认处理(向上传播)。
pub(super) fn log_copy_text(
    dragged: &str,
    drag_rows: Option<(usize, usize)>,
    sel_text: Option<String>,
) -> Option<String> {
    let multi_row = drag_rows.is_some_and(|(a, b)| a != b);
    if !multi_row && !dragged.trim().is_empty() {
        return Some(dragged.to_string());
    }
    sel_text.filter(|s| !s.is_empty())
}

/// 行右键菜单里的「跳转到行…」项(日志与只读代码共用)
pub(super) fn goto_menu_item(this: Entity<AppView>) -> PopupMenuItem {
    PopupMenuItem::new(i18n::t("goto.menu")).on_click(move |_, window, cx| {
        this.update(cx, |v, cx| v.open_goto_dialog(window, cx));
    })
}

/// 把按原文计算的高亮区间平移并裁剪进显示坐标系(表格视图剥离时间戳前缀后)
pub(super) fn project_ranges(
    ranges: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    off: usize,
    len: usize,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    if off == 0 {
        return ranges;
    }
    ranges
        .into_iter()
        .filter_map(|(r, st)| {
            let end = r.end.min(len + off);
            if end <= off {
                return None;
            }
            Some(((r.start.saturating_sub(off))..(end - off), st))
        })
        .collect()
}
/// 链接区间同样平移;完全落在前缀里的链接(如时间戳内的路径)被丢弃
pub(super) fn project_links(links: &[links::Link], off: usize, len: usize) -> Vec<links::Link> {
    if off == 0 {
        return links.to_vec();
    }
    links
        .iter()
        .filter_map(|l| {
            let end = l.end.min(len + off);
            if end <= off {
                return None;
            }
            let mut l = l.clone();
            l.start = l.start.saturating_sub(off);
            l.end = end - off;
            Some(l)
        })
        .collect()
}
/// 按设置决定是否允许日期推算(缺年/缺日期时用锚点补齐)。
///
/// 关闭后 syslog 类(无年份)与只有时刻的日志不再编造日期,这些行时间为空。
pub(super) fn apply_infer_dates(st: Stamper, allow: bool) -> Stamper {
    if allow {
        st
    } else {
        st.without_date_inference()
    }
}
/// 时间列是否显示。经典视图里「显示时间戳」是可选的行首列(默认关,因为消息里
/// 本就带时间);表格视图里时间列是核心列——不显示就只能把时间挤在消息里,表格
/// 失去意义,所以默认开。用户仍可在设置里关掉(关掉时消息列也不再剥离,时间不丢)。
pub(super) fn shows_time_column(t: &Tab, setting_on: bool) -> bool {
    // 时间线必须显示时间,否则合并顺序看不懂
    if t.timeline.as_ref().is_some_and(|m| !m.is_empty()) {
        return true;
    }
    // 代码/JSON 文本标签与欢迎页/设置页没有「输出时间」的概念。
    // 注意代码标签是有 params 的(Local 文件),所以判 code 而不是 params。
    if t.is_code() || t.params.is_none() {
        return false;
    }
    shows_table(t) || setting_on
}
/// 标签是否按日志表格渲染:表格标志 + 有真实日志源 + 不是代码视图。
///
/// 三个条件缺一不可——`table` 会从 `blank()` 携带默认值进入代码/JSON 文本标签,
/// 只靠标志会让代码视图套上日志表头(且工具栏切换对它隐藏,用户无法自救)。
pub(super) fn shows_table(t: &Tab) -> bool {
    t.table && t.params.is_some() && t.is_log()
}
/// 某列 key 是否被本标签页手动隐藏。
///
/// 消息列(`"message"`)不可隐藏:它是每行的正文,隐藏后整表只剩时间与级别,
/// 表格失去意义。`key` 为 `None`(无 key 的列)按不隐藏处理。
pub(super) fn col_hidden(key: Option<&str>, hidden: &[String]) -> bool {
    match key {
        Some(k) if k != "message" => hidden.iter().any(|h| h == k),
        _ => false,
    }
}
/// 估算自动换行后的行高(按字符宽度比例折行)
///
/// `\n` 是硬换行(只出现在 CSV 引号字段里,日志行已按 `\n` 切分):
/// 它本身不占宽度,但必须另起一行,否则行高按 1 行算而实际要画 2 行,
/// 第二行内容会被裁掉(用户报的「行变高但第二行不显示」)。
/// 口径与 `gpui` 的 `shape_text` 一致:先按 `\n` 切段,每段各自折行。
pub(super) fn estimate_row_height(text: &str, wrap_w: f32, char_w: f32, row_h: f32) -> f32 {
    if wrap_w <= 1.0 || char_w <= 0.0 {
        return row_h;
    }
    let cols = (wrap_w / char_w).max(1.0) as usize;
    let mut lines = 1usize;
    let mut cur = 0usize;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
            cur = 0;
            continue;
        }
        let w = if (ch as u32) >= 0x2E80 { 2 } else { 1 };
        if cur + w > cols {
            lines += 1;
            cur = 0;
        }
        cur += w;
    }
    row_h * lines as f32
}
/// 测量单行高度(保留 window/font 形参以便后续精确测量)
pub(super) fn measure_row_height(
    _window: &mut Window,
    text: &str,
    _font: &gpui_kit::Font,
    font_size: f32,
    row_h: f32,
    wrap_w: f32,
) -> f32 {
    estimate_row_height(text, wrap_w, font_size * 0.6, row_h)
}
/// 合并检索高亮与链接样式:按边界切分,输出升序、互不重叠的区间
/// (SelectableText::highlights 要求区间有序且不重叠)
/// 代码视图一行的高亮:取整份文本预计算的行级着色(syntect 跨行状态),映射主题色
///
/// 区间为行内字节偏移,可能延伸到换行符位置,裁剪到行内容长度内。
pub(super) fn code_row_highlights(
    spans: &crate::code::DocSpans,
    row: usize,
    row_len: usize,
    pal: &'static Palette,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    use crate::code::Class;
    spans
        .row(row)
        .iter()
        .filter_map(|(s, e, class)| {
            let color = match class {
                Class::Comment => pal.code_comment,
                Class::Str => pal.code_str,
                Class::Number => pal.code_num,
                Class::Keyword => pal.code_kw,
                Class::Key => pal.code_key,
            };
            let s = *s as usize;
            let e = (*e as usize).min(row_len);
            (e > s).then(|| {
                (
                    s..e,
                    HighlightStyle {
                        color: Some(theme::hex(color)),
                        ..Default::default()
                    },
                )
            })
        })
        .collect()
}
/// 将行内 ANSI 样式解析成当前主题下的文本高亮区间。
pub(super) fn ansi_row_highlights(
    spans: &[AnsiSpan],
    pal: &'static Palette,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    spans
        .iter()
        .filter_map(|span| {
            let mut fg = span.style.fg().map(|c| ansi_color(c, pal));
            let mut bg = span.style.bg().map(|c| ansi_color(c, pal));
            if span.style.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            let mut style = HighlightStyle {
                color: fg,
                background_color: bg,
                ..Default::default()
            };
            if span.style.bold() {
                style.font_weight = Some(gpui_kit::FontWeight::BOLD);
            }
            if span.style.italic() {
                style.font_style = Some(gpui_kit::FontStyle::Italic);
            }
            if span.style.dim() {
                style.fade_out = Some(0.6);
            }
            if span.style.underline() {
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: fg,
                    wavy: false,
                });
            }
            if span.style.strikethrough() {
                style.strikethrough = Some(gpui_kit::StrikethroughStyle {
                    thickness: px(1.0),
                    color: fg,
                });
            }
            (style != HighlightStyle::default())
                .then_some((span.start as usize..span.end as usize, style))
        })
        .collect()
}
/// ANSI 索引色 → 当前主题色;16–231 为 6×6×6 色立方,232–255 为灰阶。
pub(super) fn ansi_color(color: AnsiColor, pal: &Palette) -> Hsla {
    match color {
        AnsiColor::Indexed(n) if n < 16 => theme::hex(pal.ansi[n as usize]),
        AnsiColor::Indexed(n) if n >= 232 => {
            let v = 8 + 10 * (n - 232);
            theme::rgb(v, v, v)
        }
        AnsiColor::Indexed(n) => {
            const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let n = n - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            theme::rgb(LEVELS[r as usize], LEVELS[g as usize], LEVELS[b as usize])
        }
        AnsiColor::Rgb(r, g, b) => theme::rgb(r, g, b),
    }
}
pub(super) fn merge_row_highlights(
    ansi: &[(std::ops::Range<usize>, HighlightStyle)],
    searched: &[(usize, usize)],
    links: &[links::Link],
    link_color: Hsla,
    hl_bg: Hsla,
    hl_fg: Hsla,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> =
        Vec::with_capacity(ansi.len() * 2 + searched.len() * 2 + links.len() * 2);
    for (range, _) in ansi {
        cuts.push(range.start);
        cuts.push(range.end);
    }
    for &(s, e) in searched {
        cuts.push(s);
        cuts.push(e);
    }
    for l in links {
        cuts.push(l.start);
        cuts.push(l.end);
    }
    if cuts.is_empty() {
        return Vec::new();
    }
    cuts.sort_unstable();
    cuts.dedup();

    let underline = UnderlineStyle {
        thickness: px(1.0),
        color: Some(link_color),
        wavy: false,
    };
    let mut out: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for w in cuts.windows(2) {
        let (s, e) = (w[0], w[1]);
        if s >= e {
            continue;
        }
        let in_link = links.iter().any(|l| l.start <= s && e <= l.end);
        let in_search = searched.iter().any(|&(a, b)| a <= s && e <= b);
        let ansi_style = ansi
            .iter()
            .find(|(range, _)| range.start <= s && e <= range.end)
            .map(|(_, style)| *style);
        if ansi_style.is_none() && !in_link && !in_search {
            continue;
        }
        let mut style = ansi_style.unwrap_or_default();
        if in_link {
            // 链接优先保留主题色;ANSI 背景/字重仍保留
            style.color = Some(link_color);
            style.underline = Some(underline);
        }
        if in_search {
            // 检索命中用高对比文字色 + 加粗,保证在多种底色上都能看清
            if !in_link {
                style.color = Some(hl_fg);
            }
            style.background_color = Some(hl_bg);
            style.font_weight = Some(gpui_kit::FontWeight::BOLD);
            style.fade_out = None;
        }
        // 与上一段样式相同且首尾相接时合并
        if let Some((range, prev)) = out.last_mut() {
            if *prev == style && range.end == s {
                range.end = e;
                continue;
            }
        }
        out.push((s..e, style));
    }
    out
}
/// 菜单里的链接标签过长时截断(按字符边界,避免撑宽菜单)
pub(super) fn short_link(text: &str) -> String {
    const MAX: usize = 48;
    if text.chars().count() <= MAX {
        return text.to_string();
    }
    let mut s: String = text.chars().take(MAX - 1).collect();
    s.push('…');
    s
}
/// 把窗口坐标映射为行内字节位置,返回鼠标下的链接(无命中返回 None)
pub(super) fn link_at_cursor(
    window: &Window,
    text: &str,
    links: &[links::Link],
    bounds: Bounds<Pixels>,
    wrap: bool,
    mono: &SharedString,
) -> Option<links::Link> {
    if links.is_empty() {
        return None;
    }
    let pointer = window.mouse_position();
    if !bounds.contains(&pointer) {
        return None;
    }
    // bounds 为文本容器边界,文字从容器左上角开始
    let local_x = pointer.x - bounds.left();
    if local_x < px(0.0) {
        return None;
    }
    let font_size = px(theme::log_scaled(13.0));
    let line_height = px(theme::row_h());
    let font = gpui_kit::font(mono.clone());
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui_kit::transparent_black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };

    let index = if wrap {
        // 换行模式:按文本区宽度重新排版,再用行内坐标定位(支持多视觉行)
        let text_w = bounds.size.width;
        if text_w <= px(1.0) {
            return None;
        }
        let lines = window
            .text_system()
            .shape_text(
                SharedString::from(text.to_string()),
                font_size,
                &[run],
                Some(text_w),
                None,
            )
            .ok()?;
        let line = lines.first()?;
        let local_y = pointer.y - bounds.top();
        line.index_for_position(point(local_x, local_y), line_height)
            .ok()?
    } else {
        let layout = window
            .text_system()
            .layout_line(text, font_size, &[run], None);
        layout.index_for_x(local_x)?
    };

    links
        .iter()
        .find(|l| index >= l.start && index < l.end)
        .cloned()
}
