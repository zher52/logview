// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 检索结果分组

use super::*;

impl AppView {
    /// 时间线检索结果按来源分组:用现有命中集生成,不重新匹配
    pub(super) fn open_search_groups(&mut self, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return;
        };
        if t.timeline.is_none() || t.matched.is_empty() {
            return;
        }
        let mut groups: Vec<SearchGroup> = Vec::new();
        for &li in &t.matched {
            let Some(line) = t.store.lines.get(li as usize) else {
                continue;
            };
            let src = line.src;
            let pos = match groups.iter().position(|g| g.src == src) {
                Some(p) => p,
                None => {
                    let label = t
                        .timeline
                        .as_ref()
                        .and_then(|m| m.get(src as usize))
                        .map(|m| m.label.clone())
                        .unwrap_or_else(|| i18n::t("search.group.unknown").to_string());
                    groups.push(SearchGroup {
                        src,
                        label,
                        rows: Vec::new(),
                        more: 0,
                    });
                    groups.len() - 1
                }
            };
            if groups[pos].rows.len() < 200 {
                groups[pos].rows.push(li);
            } else {
                groups[pos].more += 1;
            }
        }
        groups.sort_by_key(|g| g.src);
        self.dialog = Dialog::SearchGroups(groups);
        cx.notify();
    }
    /// 滚到指定行并关闭弹窗(行被级别隐藏时不做跳转)
    pub(super) fn jump_to_line(&mut self, li: u32, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let Some(row) = t.row_index(li) else {
            return;
        };
        self.rows_cache.invalidate();
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
        self.list.scroll_to_item(row, ScrollStrategy::Center);
        self.dialog = Dialog::None;
        cx.notify();
    }
    /// 检索结果按来源分组弹窗
    pub(super) fn render_search_groups_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::SearchGroups(groups) = &self.dialog else {
            return div().into_any_element();
        };
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return div().into_any_element();
        };
        let total: usize = groups.iter().map(|g| g.rows.len() + g.more).sum();
        let mut rows_out: Vec<AnyElement> = Vec::new();
        for g in groups {
            rows_out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(tl_color(pal, g.src as usize)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(SharedString::from(g.label.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child((g.rows.len() + g.more).to_string()),
                    )
                    .into_any_element(),
            );
            for &li in &g.rows {
                let Some(line) = t.store.lines.get(li as usize) else {
                    continue;
                };
                rows_out.push(
                    div()
                        .id(SharedString::from(format!("sg-{li}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text1))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(SharedString::from(line.text.clone()))
                        .on_click(cx.listener(move |v, _e, _w, cx| v.jump_to_line(li, cx)))
                        .into_any_element(),
                );
            }
            if g.more > 0 {
                rows_out.push(
                    div()
                        .px(px(6.0))
                        .pb(px(4.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("search.group.more", &[("n", g.more.to_string())]))
                        .into_any_element(),
                );
            }
        }
        if rows_out.is_empty() {
            rows_out.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("search.group.empty"))
                    .into_any_element(),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::tf(
                        "search.group.desc",
                        &[("n", total.to_string()), ("g", groups.len().to_string())],
                    )),
            )
            .child(
                div()
                    .id("sg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .children(rows_out),
            );
        let header = dlg_header(
            i18n::t("search.group.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("sg-close", i18n::t("common.close"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        dlg_shell("dlg-search-groups", header, body, footer, pal, ui_font)
    }
}
