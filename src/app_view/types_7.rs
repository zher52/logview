// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

use super::*;

/// 新建一个带初值的 argv 文本域(一行一个参数)
pub(super) fn new_argv(
    v: &[String],
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<TextareaState> {
    let e = cx.new(|cx| TextareaState::new(window, cx).rows(3).soft_wrap(false));
    e.update(cx, |s, cx| {
        s.set_value(crate::command::argv_to_text(v), window, cx)
    });
    e
}
pub(super) fn text_input(e: &Entity<InputState>, w: f32) -> AnyElement {
    div()
        .w(px(w))
        .child(Input::new(e).small())
        .into_any_element()
}
// ---- 弹层通用小部件 ----

/// antd 风格分段选择(高亮/过滤、源类型等)
pub(super) fn segmented<F>(
    cx: &Context<AppView>,
    id: &'static str,
    options: &[&str],
    sel: usize,
    pal: &'static Palette,
    on_change: F,
) -> AnyElement
where
    F: Fn(&mut AppView, usize) + Clone + 'static,
{
    let mut row = div()
        .id(SharedString::from(format!("{id}-seg")))
        .flex()
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .overflow_hidden();
    for (i, label) in options.iter().enumerate() {
        let f = on_change.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("{id}-seg-{i}")))
                .cursor(CursorStyle::PointingHand)
                .px(px(12.0))
                .py(px(3.0))
                .text_size(px(theme::scaled(12.0)))
                .bg(if i == sel {
                    theme::hex(pal.bg_selected)
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if i == sel {
                    theme::hex(pal.text1)
                } else {
                    theme::hex(pal.text2)
                })
                .child(SharedString::from((*label).to_string()))
                .on_click(cx.listener(move |v, _e, _w, _cx| f(v, i))),
        );
    }
    row.into_any_element()
}
/// antd 开关(视觉 + 点击在调用处接)
pub(super) fn switch_el(
    id: impl Into<ElementId>,
    on: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .relative()
        .w(px(34.0))
        .h(px(18.0))
        .rounded_full()
        .bg(if on {
            theme::hex(pal.primary)
        } else {
            theme::hex(pal.fill_hover)
        })
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(if on { px(17.0) } else { px(2.0) })
                .size(px(14.0))
                .rounded_full()
                .bg(theme::hex(if on { pal.on_primary } else { pal.text3 })),
        )
}
/// 时间线「添加来源」的四个入口(空引导页与添加弹窗共用)
pub(super) fn timeline_source_links(
    pal: &'static Palette,
    cx: &mut Context<AppView>,
    ti: usize,
) -> AnyElement {
    fn entry(
        id: &'static str,
        label: &str,
        pal: &'static Palette,
        f: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
        cx: &Context<AppView>,
    ) -> AnyElement {
        div()
            .id(id)
            .cursor(CursorStyle::PointingHand)
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .text_size(px(theme::scaled(12.5)))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(label.to_string())
            .on_click(cx.listener(f))
            .into_any_element()
    }
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .child(entry(
            "tl-src-file",
            i18n::t("timeline.src.file"),
            pal,
            move |v, _e, _w, cx| v.timeline_browse(ti, cx),
            cx,
        ))
        .child(entry(
            "tl-src-ssh",
            "SSH",
            pal,
            move |v, _e, window, cx| v.open_ssh_dialog(window, cx),
            cx,
        ))
        .child(entry(
            "tl-src-url",
            "URL",
            pal,
            move |v, _e, window, cx| v.open_url_dialog(window, cx),
            cx,
        ))
        .child(entry(
            "tl-src-cmd",
            i18n::t("source.command"),
            pal,
            move |v, _e, window, cx| v.open_cmd_dialog(window, cx),
            cx,
        ))
        .into_any_element()
}
/// 时间线来源短标记:取标签前两个字符(行首色标)
pub(super) fn tl_badge(label: &str) -> String {
    label.chars().take(2).collect()
}
/// 时间线来源颜色:借用 ANSI 调色板按序号循环,同一标签页内可区分
pub(super) fn tl_color(pal: &'static Palette, idx: usize) -> Hsla {
    theme::hex(pal.ansi[idx % pal.ansi.len()])
}
/// 对话框按钮(primary=主题色实底)
pub(super) fn dlg_btn(
    id: &'static str,
    label: &'static str,
    primary: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(14.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .text_size(px(theme::scaled(12.5)))
        .child(label);
    if primary {
        base.bg(theme::hex(pal.primary))
            .text_color(theme::hex(pal.on_primary))
            .hover(|s| s.opacity(0.88))
    } else {
        base.border_1()
            .border_color(theme::hex(pal.border))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
    }
}
/// 设置页动态按钮(文案固定、id 可变)
pub(super) fn host_btn(
    id: SharedString,
    label: &'static str,
    primary: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(12.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .text_size(px(theme::scaled(12.0)))
        .child(label);
    if primary {
        base.bg(theme::hex(pal.primary))
            .text_color(theme::hex(pal.on_primary))
            .hover(|s| s.opacity(0.88))
    } else {
        base.border_1()
            .border_color(theme::hex(pal.border))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
    }
}
/// 对话框标题行(右侧 × 关闭)
pub(super) fn dlg_header(
    title: &'static str,
    pal: &'static Palette,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .child(
            div()
                .text_size(px(theme::scaled(14.0)))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme::hex(pal.text1))
                .child(title),
        )
        .child(
            div()
                .id("dlg-close")
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(14.0)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(
                    svg()
                        .path("icons/close.svg")
                        .w(px(14.0))
                        .h(px(14.0))
                        .text_color(theme::hex(pal.text3)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("common.close"))
                    })
                    .build(window, cx)
                })
                .on_click(on_close),
        )
        .into_any_element()
}
/// 遮罩 + 居中面板
pub(super) fn dlg_shell(
    id: &'static str,
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
    pal: &'static Palette,
    font: SharedString,
) -> AnyElement {
    dlg_shell_w(id, 640.0, header, body, footer, pal, font)
}
/// 同 [`dlg_shell`],可指定面板宽度(内容较宽的列表/浏览面板用)
pub(super) fn dlg_shell_w(
    id: &'static str,
    width: f32,
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
    pal: &'static Palette,
    font: SharedString,
) -> AnyElement {
    div()
        .id(format!("{id}-overlay"))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::hexa("#000000", 0.45))
        // 阻断遮罩后的命中测试,避免关闭弹窗的那次点击穿透到下方的最近打开列表
        .occlude()
        .font_family(font)
        .child(
            div()
                .id(id)
                .w(px(width))
                .flex()
                .flex_col()
                .bg(theme::hex(pal.bg_elevated))
                .border_1()
                .border_color(theme::hex(pal.border))
                .rounded(px(10.0))
                .shadow_lg()
                .overflow_hidden()
                .child(header)
                .child(body)
                .child(footer),
        )
        .into_any_element()
}
/// 状态栏位置文案的中间省略:保留开头目录与文件名,中间折叠为 …
///
/// 预算按像素计(`measure` 返回文本宽度):先尝试「头 h 段/…/尾 t 段」的各种组合,
/// 取放得下且信息量最大(同样多时头尾更均衡)的一个;若连最小分段形式都放不下,
/// 退化为字符级中间省略,仍优先保留末尾文件名。
pub(super) fn elide_path(
    s: &str,
    avail: Pixels,
    measure: &mut dyn FnMut(&str) -> Pixels,
) -> String {
    if s.is_empty() {
        return String::new();
    }
    if avail <= px(0.0) {
        return "…".to_string();
    }
    if measure(s) <= avail {
        return s.to_string();
    }
    let abs = s.starts_with('/');
    let segs: Vec<&str> = s.split('/').filter(|p| !p.is_empty()).collect();
    if segs.len() >= 2 {
        // (保留字符数, 头尾段数差, 文案)
        let mut cands: Vec<(usize, usize, String)> = Vec::new();
        for h in 1..segs.len() {
            for t in 1..=(segs.len() - h) {
                let kept: usize = segs[..h].iter().map(|p| p.chars().count()).sum::<usize>()
                    + segs[segs.len() - t..]
                        .iter()
                        .map(|p| p.chars().count())
                        .sum::<usize>();
                let head = segs[..h].join("/");
                let tail = segs[segs.len() - t..].join("/");
                let prefix = if abs { "/" } else { "" };
                cands.push((kept, h.abs_diff(t), format!("{prefix}{head}/…/{tail}")));
            }
        }
        cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, _, text) in cands {
            if measure(&text) <= avail {
                return text;
            }
        }
    }
    // 字符级兜底:头部约 1/3、末尾(文件名)约 2/3,二分求放得下的最长形式
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut best = "…".to_string();
    let (mut lo, mut hi) = (1usize, n);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let head = mid / 3;
        let tail = mid.saturating_sub(head + 1);
        let h: String = chars[..head].iter().collect();
        let t: String = chars[n - tail..].iter().collect();
        let text = format!("{h}…{t}");
        if measure(&text) <= avail {
            best = text;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best
}
/// 视图离底部还有多远(屏幕像素)
///
/// gpui 的滚动 offset 始终 ≤ 0(向下累加为负),但 `max_offset()` 在不同版本里
/// 可能是正值也可能是负值;先把 max 归一到「底部对应的 offset」再取差值,两种约定都成立
pub(super) fn bottom_distance(off: Pixels, max: Pixels) -> Pixels {
    let bottom = if max <= px(0.0) { max } else { -max };
    (off - bottom).abs()
}
/// 改写一个输入框的占位符(language 切换后调用)
pub(super) fn set_input_placeholder(
    input: &Entity<InputState>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    input.update(cx, {
        let placeholder: SharedString = placeholder.into();
        move |state, cx| state.set_placeholder(placeholder, window, cx)
    });
}
/// 命令表单的占位符来自预设数据(中文源文案),切语言后按 `i18n::td` 重新翻译
pub(super) fn refresh_cmd_placeholders(
    fields: &CmdFields,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    set_input_placeholder(&fields.text, i18n::t("command.example"), window, cx);
    set_input_placeholder(&fields.filter, i18n::t("presets.filter"), window, cx);
    for (field, input) in &fields.inputs {
        if !field.placeholder.is_empty() {
            set_input_placeholder(input, i18n::td(&field.placeholder), window, cx);
        }
    }
}
/// 级别显示文案:级别缩写直接用原文,「无级别」等标签走语言包
pub(super) fn level_labels() -> Vec<String> {
    level_names()
        .iter()
        .map(|id| i18n::t(id).to_string())
        .collect()
}
/// 按可用宽度挑选级别芯片的显示密度:先试完整名称,再退到首字母+计数,最后只留首字母
pub(super) fn pick_chip_style(avail: f32, others: f32, full_w: f32, short_w: f32) -> ChipStyle {
    if avail >= others + full_w {
        ChipStyle::Full
    } else if avail >= others + short_w {
        ChipStyle::Short
    } else {
        ChipStyle::Letter
    }
}
/// 级别芯片的显示密度:窗口变窄时逐档退让,避免工具栏溢出
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum ChipStyle {
    /// `INFO · 153`
    Full,
    /// `I · 153`
    Short,
    /// `I`
    Letter,
}
/// 标题栏内的可点控件在按下时阻止「拖动窗口」的默认行为
///
/// gpui-component 的 TitleBar 把整条标签栏标成 `WindowControlArea::Drag`。Windows 上
/// 这会让 `WM_NCHITTEST` 对整条区域返回 `HTCAPTION`,左键按下被系统当成标题栏拖动并
/// 进入移动循环,按钮收不到完整的 down/up;`prevent_default()` 只影响 GPUI 内部的拖动
/// 判定,改不了原生命中测试。因此控件还要调用 `occlude()`(BlockMouse),让命中测试在控件
/// 处终止、不再把父级 Drag hitbox 计入,系统才会返回 `HTCLIENT`。
/// `prevent_default()` 保留,用于非 Windows 平台阻止 GPUI 自身的标题栏拖动逻辑。
/// 空白处未遮挡,仍可拖动窗口。
pub(super) fn keep_titlebar_click(window: &mut Window) {
    window.prevent_default();
}
/// 面板图标按钮(28×28,悬停底色,tooltip 说明)
///
/// 设置页等无文字标签的位置用图标按钮;图标本身不表意时,悬停提示就是唯一的说明。
pub(super) fn panel_icon_btn(
    id: impl Into<ElementId>,
    icon: &'static str,
    tip: SharedString,
    pal: &'static Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(6.0))
        .bg(gpui_kit::transparent_black())
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            svg()
                .path(icon)
                .w(px(16.0))
                .h(px(16.0))
                .text_color(theme::hex(pal.text2)),
        )
        .tooltip(move |window, cx| {
            let tip = tip.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
            })
            .build(window, cx)
        })
}
/// 工具栏图标按钮(26×26,悬停底色,tooltip 说明)
///
/// 工具栏按钮统一用图标而不是文字:窄窗口下文字按钮会把工具栏挤爆并裁掉右侧动作,
/// 图标恒定 26px,含义由 tooltip 说明。`active` 为真时用主题色描线 + 淡色底表示「已开启」。
pub(super) fn toolbar_icon_btn(
    id: &'static str,
    icon: &'static str,
    tip: SharedString,
    active: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(4.0))
        .bg(if active {
            theme::hexa(pal.primary, 0.12)
        } else {
            gpui_kit::transparent_black()
        })
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            svg()
                .path(icon)
                .w(px(15.0))
                .h(px(15.0))
                .text_color(if active {
                    theme::hex(pal.primary)
                } else {
                    theme::hex(pal.text2)
                }),
        )
        .tooltip(move |window, cx| {
            let tip = tip.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
            })
            .build(window, cx)
        })
}
/// CSV 浮层里的一行菜单项:左侧勾选位 + 文案(与编码菜单同款)
pub(super) fn csv_menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.primary))
                .child(if checked { "✓" } else { "" }),
        )
        .child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(if checked {
                    theme::hex(pal.text1)
                } else {
                    theme::hex(pal.text2)
                })
                .child(label),
        )
}
