// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 折叠相关的渲染:行首箭头、行尾徽标、折叠占位行与展开组尾部「收起」行

use super::*;

/// 折叠占位行/尾部行的文字缩进:与日志消息列对齐
pub(super) fn fold_gutter(
    show_fold: bool,
    show_ts: bool,
    w_time: f32,
    show_ln: bool,
    w_line: f32,
    table_on: bool,
    w_level: f32,
) -> f32 {
    (if show_fold { FOLD_W } else { 0.0 })
        + (if show_ts { w_time } else { 0.0 })
        + (if show_ln { w_line } else { 0.0 })
        + (if table_on { w_level + 6.0 } else { 0.0 })
}

/// 折叠操作行:收起态占位行(图标朝右,点击展开)、展开态顶部的「收起」行(图标朝下)
/// 与展开组末尾的「收起」行(图标朝上);整行可点,图标统一用主题色
#[allow(clippy::too_many_arguments)] // 渲染所需的逐项标量/主题令牌,拆结构体反而更绕
pub(super) fn fold_extra_row(
    tab_id: u64,
    row: Row,
    anchor_ln: u64,
    height: Pixels,
    gutter: f32,
    pal: &'static theme::Palette,
    mono: &SharedString,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let Some(mark) = row.fold else {
        return div().into_any_element();
    };
    let (start, hidden) = (mark.start, mark.hidden);
    let gap = row.kind == RowKind::FoldGap;
    let head = row.kind == RowKind::FoldHead;
    let from = anchor_ln + 1;
    let to = anchor_ln + hidden as u64;
    let range = [
        ("n", hidden.to_string()),
        ("from", from.to_string()),
        ("to", to.to_string()),
    ];
    let (icon, label, hint, tip) = if gap {
        (
            "icons/chevron-right.svg",
            i18n::tf("fold.gap", &range),
            i18n::t("fold.gap_hint").to_string(),
            i18n::tf("fold.gap_tip", &range),
        )
    } else if head {
        (
            "icons/chevron-down.svg",
            i18n::tf("fold.head", &range),
            i18n::t("fold.collapse_hint").to_string(),
            i18n::tf("fold.collapse_tip", &range),
        )
    } else {
        (
            "icons/chevron-up.svg",
            i18n::tf("fold.collapse", &[("n", hidden.to_string())]),
            String::new(),
            i18n::tf("fold.collapse", &[("n", hidden.to_string())]),
        )
    };
    let accent = theme::hex(pal.primary);
    let bg = theme::hexa(pal.primary, if gap { 0.10 } else { 0.04 });
    let bg_hover = theme::hexa(pal.primary, if gap { 0.20 } else { 0.14 });
    let border = theme::hexa(pal.primary, if gap { 0.45 } else { 0.28 });
    let spacer = (gutter - FOLD_W).max(0.0);
    let id = match row.kind {
        RowKind::FoldGap => "foldgap",
        RowKind::FoldHead => "foldhead",
        _ => "foldtail",
    };
    let mut el = div()
        .id(SharedString::from(format!("{}-{}-{}", id, tab_id, start)))
        .h(height)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .px(px(12.0))
        .bg(bg)
        .border_dashed()
        .border_color(border)
        .cursor(CursorStyle::PointingHand)
        .hover(move |s| s.bg(bg_hover))
        .text_size(px(theme::log_scaled(11.0)))
        .font_family(mono.clone())
        .tooltip(move |window, cx| {
            let tip = tip.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .child(SharedString::from(tip.clone()))
            })
            .build(window, cx)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_v, _e, _w, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |v, _e, _w, cx| {
            cx.stop_propagation();
            v.toggle_fold(start, cx);
        }))
        .child(
            div()
                .w(px(FOLD_W))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(svg().path(icon).w(px(13.0)).h(px(13.0)).text_color(accent)),
        );
    if spacer > 0.0 {
        el = el.child(div().w(px(spacer)).flex_shrink_0());
    }
    el = el.border_t_1().border_b_1().child(
        div()
            .text_color(if gap { accent } else { theme::hex(pal.text2) })
            .font_weight(if gap {
                gpui_kit::FontWeight::MEDIUM
            } else {
                gpui_kit::FontWeight::NORMAL
            })
            .child(label),
    );
    if !hint.is_empty() {
        el = el.child(
            div()
                .ml(px(10.0))
                .text_size(px(theme::log_scaled(10.5)))
                .text_color(theme::hex(pal.text3))
                .child(hint),
        );
    }
    el.into_any_element()
}

/// 右键菜单里的折叠项:全部展开/全部折叠
pub(super) fn fold_menu_items(
    mut menu: PopupMenu,
    groups: usize,
    all_expanded: bool,
    this: Entity<AppView>,
) -> PopupMenu {
    if groups == 0 {
        return menu;
    }
    menu = menu.separator();
    let label = if all_expanded {
        i18n::t("fold.collapse_all")
    } else {
        i18n::t("fold.expand_all")
    };
    let target = !all_expanded;
    menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
        this.update(cx, |v, cx| v.set_all_folds(target, cx));
    }))
}
