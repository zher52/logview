// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令补全面板控件

use super::*;

/// 候选值面板:过滤框 + 通配匹配/应用 + 候选列表(多选时逐项勾选)
pub(super) fn suggest_panel(
    cx: &Context<AppView>,
    panel: &SuggestPanel,
    pal: &'static Palette,
) -> AnyElement {
    let q = panel.query.read(cx).value().to_string();
    let hits = command::filter_candidates(&panel.options, &q);
    let picked_n = panel.picked.len();

    let head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().flex_1().child(Input::new(&panel.query).small()))
        .child(
            div()
                .id("suggest-match")
                .cursor(CursorStyle::PointingHand)
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text2))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("suggest.match"))
                .on_click(cx.listener(|v, _e, _w, cx| v.suggest_match(cx))),
        )
        .child(
            div()
                .id("suggest-apply")
                .cursor(CursorStyle::PointingHand)
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme::hex(pal.primary))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.primary))
                .child(i18n::t("suggest.apply"))
                .on_click(cx.listener(|v, _e, w, cx| v.suggest_apply(w, cx))),
        )
        .child(
            div()
                .id("suggest-close")
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child("×")
                .on_click(cx.listener(|v, _e, _w, _cx| v.suggest_close())),
        );

    let status = if panel.loading {
        Some((i18n::t("suggest.loading").to_string(), pal.text3))
    } else if let Some(e) = &panel.err {
        Some((i18n::td(e), pal.error))
    } else if picked_n > 0 {
        Some((
            i18n::tf("suggest.picked", &[("n", picked_n.to_string())]),
            pal.text2,
        ))
    } else {
        None
    };

    let mut items: Vec<AnyElement> = Vec::new();
    if !panel.loading {
        for name in hits.iter().take(200) {
            let picked = panel.picked.iter().any(|s| s == name.as_str());
            let n = (*name).clone();
            items.push(
                div()
                    .id(SharedString::from(format!("suggest-{name}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .child(if picked { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .child((**name).clone()),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.suggest_pick(n.clone(), w, cx)))
                    .into_any_element(),
            );
        }
        if items.is_empty() {
            items.push(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("suggest.empty"))
                    .into_any_element(),
            );
        }
    }

    let mut box_ = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pl(px(96.0))
        .child(head);
    if let Some((text, color)) = status {
        box_ = box_.child(
            div()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(color))
                .child(text),
        );
    }
    box_.child(
        div()
            .id("suggest-list")
            .max_h(px(180.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .p(px(4.0))
            .children(items),
    )
    .into_any_element()
}
