// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 工具栏下方的加载/跳尾提示条(只加载头部或已跳到末尾)

use super::*;

/// 构建加载/跳尾 banner:告知当前只加载了头部,或已跳到末尾
pub(super) fn render_toolbar_banner(
    pal: &'static Palette,
    loading: Option<(u64, u64)>,
    tail_banner: Option<(u64, u64)>,
    cx: &mut Context<AppView>,
) -> Option<AnyElement> {
    // 加载/跳尾 banner(egui 版同):告知当前只加载了头部,或已跳到末尾
    let banner_btn = |id: &'static str, label: &'static str| {
        div()
            .id(id)
            .cursor(CursorStyle::PointingHand)
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(pal.primary))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(label)
    };
    let banner: Option<AnyElement> = if let Some((loaded, total)) = loading {
        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(4.0))
                .bg(theme::hex(pal.bg_bar))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::tf(
                    "status.head_loaded",
                    &[("loaded", fmt_mb(loaded)), ("total", fmt_mb(total))],
                ))
                .child(
                    banner_btn("ban-all", i18n::t("toolbar.load_all"))
                        .on_click(cx.listener(|v, _e, _w, _cx| v.load_all())),
                )
                .child(
                    banner_btn("ban-end", i18n::t("toolbar.jump_to_end"))
                        .on_click(cx.listener(|v, _e, _w, _cx| v.jump_to_end())),
                )
                .into_any_element(),
        )
    } else if let Some((off, total)) = tail_banner {
        Some(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(4.0))
                .bg(theme::hex(pal.bg_bar))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::tf(
                    "status.jumped_end",
                    &[("off", off.to_string()), ("total", total.to_string())],
                ))
                .child(
                    banner_btn("ban-head", i18n::t("toolbar.load_from_start"))
                        .on_click(cx.listener(|v, _e, _w, _cx| v.load_all())),
                )
                .child(
                    banner_btn("ban-x", "✕")
                        .on_click(cx.listener(|v, _e, _w, cx| v.dismiss_tail_banner(cx))),
                )
                .into_any_element(),
        )
    } else {
        None
    };

    banner
}
