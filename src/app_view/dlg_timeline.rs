// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 时间线相关对话框

use super::*;

impl AppView {
    /// 给已有时间线追加来源的弹窗
    pub(super) fn render_add_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let header = dlg_header(
            i18n::t("timeline.add"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(timeline_source_links(pal, cx, ti))
            .child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("timeline.hint")),
            );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("tl-add-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        dlg_shell("dlg-tl-add", header, body, footer, pal, ui_font)
    }
    /// 时间过滤弹窗
    pub(super) fn render_time_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Time(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let has_range = self
            .tabs
            .iter()
            .find(|t| t.id == f.tab)
            .is_some_and(|t| t.time_from.is_some() || t.time_to.is_some());
        fn label(text: &'static str, pal: &'static Palette) -> AnyElement {
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
                .into_any_element()
        }
        let rows = vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("timeline.time.from"), pal))
                .child(div().flex_1().child(Input::new(&f.from).small()))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("timeline.time.to"), pal))
                .child(div().flex_1().child(Input::new(&f.to).small()))
                .into_any_element(),
            div()
                .pl(px(80.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("timeline.time.help"))
                .into_any_element(),
            err.map(|e| {
                div()
                    .pl(px(80.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element()),
        ];
        let header = dlg_header(
            i18n::t("timeline.time"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(rows);
        let mut footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("tl-time-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        if has_range {
            footer = footer.child(
                dlg_btn("tl-time-clear", i18n::t("timeline.time.clear"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.time_clear(cx))),
            );
        }
        let footer = footer.child(
            dlg_btn("tl-time-ok", i18n::t("common.apply"), true, pal)
                .on_click(cx.listener(|v, _e, _w, cx| v.time_apply(cx))),
        );
        dlg_shell("dlg-tl-time", header, body, footer, pal, ui_font)
    }
    pub(super) fn render_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match &self.dialog {
            Dialog::None => None,
            Dialog::Ssh(_) => Some(self.render_ssh_dialog(window, cx)),
            Dialog::Url(_) => Some(self.render_url_dialog(cx)),
            Dialog::Cmd(_) => Some(self.render_cmd_dialog(cx)),
            Dialog::HostKey(_) => Some(self.render_host_key_dialog(cx)),
            Dialog::AddSrc => Some(self.render_add_dialog(cx)),
            Dialog::Time(_) => Some(self.render_time_dialog(cx)),
            Dialog::Goto(_) => Some(self.render_goto_dialog(cx)),
            Dialog::Aggregate(_) => Some(self.render_aggregate_dialog(cx)),
            Dialog::SearchGroups(_) => Some(self.render_search_groups_dialog(cx)),
        }
    }
    /// 聚合弹窗:勾选要合并的标签页(默认全选;至少两个才能聚合)
    pub(super) fn render_aggregate_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Aggregate(f) = &self.dialog else {
            return div().into_any_element();
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for t in self.tabs.iter().filter(|t| Self::can_aggregate(t)) {
            let id = t.id;
            let picked = f.picks.contains(&id);
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("agg-row-{id}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(pal.text1))
                            .child(t.display_title())
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .child(
                        switch_el(SharedString::from(format!("agg-sw-{id}")), picked, pal)
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("agg.empty"))
                    .into_any_element(),
            );
        }
        let err = f.err.clone().map(|e| i18n::td(&e));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("agg.desc")),
            )
            .child(
                div()
                    .id("agg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .children(err.map(|e| {
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
            }));
        let header = dlg_header(
            i18n::t("agg.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("agg-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("agg-ok", i18n::t("agg.apply"), true, pal)
                    .on_click(cx.listener(|v, _e, window, cx| v.agg_apply(window, cx))),
            );
        dlg_shell("dlg-agg", header, body, footer, pal, ui_font)
    }
}
