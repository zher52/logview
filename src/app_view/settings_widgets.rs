// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 设置页行/分组控件

use super::*;

pub(super) fn settings_row(
    pal: &'static Palette,
    title: impl Into<SharedString>,
    desc: Option<SharedString>,
    control: AnyElement,
) -> AnyElement {
    let title: SharedString = title.into();
    let mut left = div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .flex_1()
        .min_w(px(0.0))
        .child(
            div()
                .text_size(px(theme::scaled(13.0)))
                .text_color(theme::hex(pal.text1))
                .child(title),
        );
    if let Some(desc) = desc {
        left = left.child(
            div()
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text2))
                .child(desc),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(px(24.0))
        .px(px(16.0))
        .py(px(11.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .child(left)
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}
// 分组内容区在瀑布流里随内容自然撑开(不再限高/块内滚动)

/// 设置页分组卡片:标题栏(可带右上角动作)+ 若干设置行
///
/// 卡片高度随内容自然撑开,由页面级瀑布流统一滚动,块内不再限高/滚动。
pub(super) fn settings_group(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    pal: &'static Palette,
) -> AnyElement {
    let title: SharedString = title.into();
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .bg(theme::hex(pal.fill))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(theme::scaled(11.5)))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme::hex(pal.text2))
                .child(title),
        );
    if let Some(action) = action {
        head = head.child(div().flex_shrink_0().child(action));
    }
    div()
        .id(id)
        .flex()
        .flex_col()
        // 滚动容器是 flex 列,卡片必须禁止收缩,否则内容会被裁切
        .flex_shrink_0()
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .bg(theme::hex(pal.bg_bar))
        .overflow_hidden()
        .child(head)
        .child(div().flex().flex_col().children(rows))
        .into_any_element()
}
/// 设置项搜索匹配(标题/说明/关键词任一包含即命中,忽略大小写)
pub(super) fn setting_hit(q: &str, parts: &[&str]) -> bool {
    q.is_empty() || parts.iter().any(|p| p.to_lowercase().contains(q))
}
/// 由页面滚动位置算出当前视野所在的分类下标。
///
/// `section_ix[sec]` 是该分类在页面滚动容器里的顶层子项下标(usize::MAX = 搜索态下无命中);
/// 取 top 已越过视野顶线(留 64px 阈值,避开固定页头)的最后一个分类。
pub(super) fn settings_section_at(page: &ScrollHandle, section_ix: &[usize]) -> usize {
    // child_bounds 记录的是未施加滚动的容器内布局坐标(首个子项从内容原点起算),
    // 当前视野顶线 = 已滚过的距离(-offset.y) + 阈值(避开固定页头)
    const HEAD_THRESHOLD: f32 = 64.0;
    let probe = f32::from(-page.offset().y) + HEAD_THRESHOLD;
    let mut cur = 0usize;
    for (sec, &ix) in section_ix.iter().enumerate() {
        if ix == usize::MAX {
            continue;
        }
        let Some(bounds) = page.bounds_for_item(ix) else {
            continue;
        };
        if f32::from(bounds.top()) <= probe {
            cur = sec;
        }
    }
    cur
}
