// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! welcome_render 相关

use super::*;

impl AppView {
    /// 空白标签页:VS Code 式欢迎页(内嵌「打开日志源」表单 + 最近打开)
    pub(super) fn render_welcome(&self, ti: usize, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let recents: Vec<(usize, String, String)> = self
            .settings
            .recents
            .iter()
            .enumerate()
            .map(|(i, r)| (i, r.label.clone(), r.params.summary()))
            .collect();
        let recents_confirm = self.recents_confirm;

        // 竖排链接入口
        fn link(
            id: &'static str,
            label: &str,
            pal: &'static Palette,
            on_click: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
            cx: &Context<AppView>,
        ) -> AnyElement {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .text_size(px(theme::scaled(14.0)))
                .text_color(theme::hex(pal.primary))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(label.to_string())
                .on_click(cx.listener(on_click))
                .into_any_element()
        }

        let links = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.0))
            .child(link(
                "welcome-open",
                i18n::t("common.open"),
                pal,
                move |v, _e, _w, cx| v.welcome_browse(ti, cx),
                cx,
            ))
            .child(link(
                "welcome-ssh",
                "SSH",
                pal,
                move |v, _e, window, cx| v.open_ssh_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-url",
                "URL",
                pal,
                move |v, _e, window, cx| v.open_url_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-cmd",
                i18n::t("source.command"),
                pal,
                move |v, _e, window, cx| v.open_cmd_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-settings",
                i18n::t("settings.title"),
                pal,
                move |v, _e, window, cx| v.open_settings_tab(Some(ti), window, cx),
                cx,
            ));
        let links = links.child(
            div()
                .mt(px(6.0))
                .pl(px(10.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("welcome.drag_hint")),
        );

        let mut recent_rows: Vec<AnyElement> = Vec::new();
        for (i, label, summary) in recents {
            recent_rows.push(
                div()
                    .id(SharedString::from(format!("welcome-recent-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill)))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(summary),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| {
                        v.welcome_open_recent(ti, i, w, cx);
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("welcome-recent-del-{i}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_shrink_0()
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text3))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .w(px(12.0))
                                    .h(px(12.0))
                                    .text_color(theme::hex(pal.text3)),
                            )
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("welcome.recent_remove.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_click(cx.listener(move |v, _e, _w, cx| {
                                // 阻止冒泡到整行,避免删记录的同时又把源重新打开
                                cx.stop_propagation();
                                v.welcome_remove_recent(i, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        let has_recents = !recent_rows.is_empty();
        let link_block = div().w_full().flex().flex_col().gap(px(4.0)).child(links);

        // 小号文字按钮:确认态下同时给出「取消」与「确认清除」,可随时退出确认
        let text_btn = |id: &'static str, label: &'static str, color: &'static str| {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(color))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(label)
        };
        let clear_ctl = if recents_confirm {
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    text_btn(
                        "welcome-recents-cancel",
                        i18n::t("common.cancel"),
                        pal.text3,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.welcome_cancel_clear(cx))),
                )
                .child(
                    text_btn(
                        "welcome-recents-clear",
                        i18n::t("dialog.clear.title"),
                        pal.error,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.welcome_clear_recents(cx))),
                )
        } else {
            div().child(
                text_btn(
                    "welcome-recents-clear",
                    i18n::t("dialog.clear.action"),
                    pal.text3,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.welcome_clear_recents(cx))),
            )
        };

        let recent_head = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("menu.recent")),
            )
            .child(div().flex_1())
            .child(clear_ctl);

        // 超出可视高度后滚动,避免遮挡下方内容
        let recent_list = div()
            .id("welcome-recents")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .children(recent_rows);

        let recent_block = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(recent_head)
            .child(recent_list);

        fn column() -> Div {
            div().w(px(720.0)).px(px(24.0))
        }

        let content = if has_recents {
            // 链接入口贴着页面中线向上收束,最近打开从中线向下展开
            div()
                .w_full()
                .min_h_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .flex()
                        .items_end()
                        .justify_center()
                        .pb(px(20.0))
                        .child(column().child(link_block)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .flex()
                        .items_start()
                        .justify_center()
                        .pt(px(20.0))
                        .child(column().child(recent_block)),
                )
        } else {
            // 无最近打开:入口在页面中垂直居中
            div()
                .w_full()
                .min_h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(column().child(link_block))
        };

        div()
            .id("welcome-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .child(content)
            .into_any_element()
    }
}
