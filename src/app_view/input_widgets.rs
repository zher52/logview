// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 输入/数值/颜色等基础控件

use super::*;

/// 日志地址校验:不能为空,且必须是 http/https
pub(super) fn validate_url_addr(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return Some(i18n::t("validation.url_required").to_string());
    }
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Some(i18n::t("validation.url_scheme").to_string());
    }
    None
}
/// 设置页数字输入(右侧单位)
///
/// 用步进组件:两侧 −/+ 按钮、上下键都能按步长增减;数值居中,单位紧跟右侧。
pub(super) fn num_input(
    e: &Entity<InputState>,
    w: f32,
    unit: &'static str,
    pal: &'static Palette,
) -> AnyElement {
    num_input_ex(e, w, unit, pal, false)
}
/// 数字输入(可禁用):折叠行数在未开启「跟随上一条级别」时不可编辑
pub(super) fn num_input_ex(
    e: &Entity<InputState>,
    w: f32,
    unit: &'static str,
    pal: &'static Palette,
    disabled: bool,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(number_field(e, w, disabled));
    if !unit.is_empty() {
        row = row.child(
            div()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(unit),
        );
    }
    row.into_any_element()
}
/// 数字输入本体:宽度含两侧步进按钮,数值由组件居中显示
pub(super) fn number_field(e: &Entity<InputState>, w: f32, disabled: bool) -> AnyElement {
    NumberInput::new(e)
        .small()
        .w(px(w))
        .disabled(disabled)
        .into_any_element()
}
/// 颜色单元:色块(点击打开取色器)+ hex 输入框
pub(super) fn color_cell(
    pick: &Entity<ColorPickerState>,
    input: &Entity<InputState>,
    w: f32,
) -> AnyElement {
    div()
        .w(px(w))
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(ColorPicker::new(pick).small())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .child(Input::new(input).small().w_full()),
        )
        .into_any_element()
}
/// 设置页文本输入
/// 新建一个带初值的单行输入框(预设字段编辑用)
pub(super) fn new_input(
    v: &str,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<InputState> {
    let e = cx.new(|cx| InputState::new(window, cx));
    e.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
    e
}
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
