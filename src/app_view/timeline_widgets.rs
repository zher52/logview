// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 时间线控件与占位刷新

use super::*;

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
