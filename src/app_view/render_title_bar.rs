// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 顶部标题/标签条:标签、多选聚合、更新入口与设置/时间线按钮

use super::*;

impl AppView {
    /// 构建顶部标签条:标签按钮、多选聚合、新建时间线、检查更新与设置/时间线图标
    pub(super) fn render_title_bar(
        &self,
        tabs_meta: &[(u64, String, bool)],
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ent_tab = cx.entity();
        let picked_ids = self.tab_pick.clone();
        let mut bar: Vec<AnyElement> = Vec::new();
        for (idx, (id, title, sel)) in tabs_meta.iter().enumerate() {
            let picked = picked_ids.contains(id);
            // listener 要求 'static,先取出标签 id(闭包直接捕获引用会借用 tabs_meta)
            let tab_id = *id;
            bar.push(
                div()
                    .id(SharedString::from(format!("tab-{id}")))
                    .cursor(CursorStyle::PointingHand)
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .rounded_t(px(6.0))
                    .bg(if *sel {
                        theme::hex(pal.bg_layout)
                    } else if picked {
                        theme::hex(pal.fill)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::hex(pal.fill)))
                    .on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
                        // ⌘/Ctrl+点击:加入或移出待聚合集合;普通点击照常切换
                        if e.modifiers().secondary(cx) {
                            v.toggle_tab_pick(tab_id, cx);
                        } else {
                            v.switch_tab(idx, window, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                    .occlude()
                    // 右键:关闭 / 关闭其他(egui 版同)
                    .context_menu({
                        let ent = ent_tab.clone();
                        let can_agg = self.tabs.get(idx).is_some_and(Self::can_aggregate);
                        let can_ungroup = self.tabs.get(idx).is_some_and(|t| !t.agg_src.is_empty());
                        move |menu, _window, _cx| {
                            let mut menu = menu
                                .item(PopupMenuItem::new(i18n::t("common.close")).on_click({
                                    let ent = ent.clone();
                                    move |_, w, cx| {
                                        ent.update(cx, |v, cx| v.close_tab(idx, w, cx));
                                    }
                                }))
                                .item(PopupMenuItem::new(i18n::t("tab.close_others")).on_click({
                                    let ent = ent.clone();
                                    move |_, w, cx| {
                                        ent.update(cx, |v, cx| v.close_other_tabs(idx, w, cx));
                                    }
                                }));
                            if can_agg {
                                menu = menu.item(
                                    PopupMenuItem::new(i18n::t("tab.aggregate")).on_click({
                                        let ent = ent.clone();
                                        move |_, _w, cx| {
                                            ent.update(cx, |v, cx| {
                                                v.open_aggregate_dialog(Some(tab_id), cx)
                                            });
                                        }
                                    }),
                                );
                            }
                            if can_ungroup {
                                menu = menu.item(
                                    PopupMenuItem::new(i18n::t("tab.ungroup")).on_click({
                                        let ent = ent.clone();
                                        move |_, w, cx| {
                                            ent.update(cx, |v, cx| v.ungroup_timeline(idx, w, cx));
                                        }
                                    }),
                                );
                            }
                            menu
                        }
                    })
                    .child(
                        div()
                            .max_w(px(160.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(if *sel {
                                theme::hex(pal.text1)
                            } else if picked {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.text2)
                            })
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tabx-{id}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .w(px(11.0))
                                    .h(px(11.0))
                                    .text_color(theme::hex(pal.text3)),
                            )
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("tab.close.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                            .occlude()
                            .on_click(cx.listener(move |v, _e, window, cx| {
                                cx.stop_propagation();
                                v.close_tab(idx, window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        // —— 多选聚合:⌘/Ctrl+点击标签后可一键合并 ——
        let pick_n = self.tab_pick.len();
        if pick_n >= 2 {
            bar.push(
                div()
                    .id("btn-aggregate")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .h(px(26.0))
                    .mr(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.fill))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path("icons/git-merge.svg")
                            .w(px(14.0))
                            .h(px(14.0))
                            .text_color(theme::hex(pal.primary)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.primary))
                            .child(i18n::tf(
                                "tab.aggregate.picked",
                                &[("n", pick_n.to_string())],
                            )),
                    )
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .child(i18n::t("tab.aggregate.hint"))
                        })
                        .build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                    .occlude()
                    .on_click(cx.listener(|v, _e, window, cx| {
                        let picks = v.tab_pick.clone();
                        v.aggregate_tabs(&picks, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let ent_new = cx.entity();
        bar.push(
            div()
                .id("btn-new")
                .cursor(CursorStyle::PointingHand)
                .px(px(10.0))
                .h_full()
                .flex()
                .items_center()
                .text_size(px(theme::scaled(15.0)))
                .text_color(theme::hex(pal.text2))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child("+")
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("shortcut.new_tab"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.add_blank_tab(window, cx)))
                // 右键:两种新建入口(当前行为仍是新建标签页)
                .context_menu({
                    let ent = ent_new.clone();
                    move |menu, _window, _cx| {
                        menu.item(PopupMenuItem::new(i18n::t("shortcut.new_tab")).on_click({
                            let ent = ent.clone();
                            move |_, w, cx| {
                                ent.update(cx, |v, cx| v.add_blank_tab(w, cx));
                            }
                        }))
                        .item(
                            PopupMenuItem::new(i18n::t("tab.new_timeline")).on_click({
                                let ent = ent.clone();
                                move |_, w, cx| {
                                    ent.update(cx, |v, cx| v.add_timeline_tab(w, cx));
                                }
                            }),
                        )
                    }
                })
                .into_any_element(),
        );
        bar.push(div().flex_1().into_any_element());
        // —— 检查更新:入口在时间线图标左侧,结果提示贴在入口左侧 ——
        // 只有从标题栏发起的检查才显示提示;「已是最新」3 秒后由 poll 清除,
        // 有更新/失败则保持显示,直到再次点击入口
        if self.bar_update.is_some() {
            let state = self.update_state.clone();
            let (text, color) = match &state {
                UpdateState::Idle | UpdateState::Checking => (
                    i18n::t("title.update.checking").to_string(),
                    theme::hex(pal.text3),
                ),
                UpdateState::Latest(tag) => (
                    i18n::tf("title.update.latest", &[("v", tag.clone())]),
                    theme::hex(pal.success),
                ),
                UpdateState::Available(rel) => (
                    i18n::tf("title.update.available", &[("v", rel.tag.clone())]),
                    theme::hex(pal.success),
                ),
                UpdateState::Failed(_) => (
                    i18n::t("title.update.failed").to_string(),
                    theme::hex(pal.error),
                ),
            };
            let mut hint = div()
                .id("bar-update-hint")
                .max_w(px(260.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(theme::scaled(11.5)))
                .text_color(color)
                .mr(px(6.0))
                .child(SharedString::from(text));
            match state {
                // 有更新:点击直接打开下载页
                UpdateState::Available(rel) => {
                    let url = rel.url.clone();
                    hint = hint
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                        .occlude()
                        .hover(|s| s.underline())
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(i18n::t("about.update.open"))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |_v, _e, _w, _cx| {
                            let _ = open::that(&url);
                        }));
                }
                // 失败:悬停看完整原因(提示行限宽不收长错误)
                UpdateState::Failed(err) => {
                    let reason = i18n::tf("about.update.failed", &[("e", err.clone())]);
                    hint = hint.tooltip(move |window, cx| {
                        let reason = reason.clone();
                        gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                            div()
                                .max_w(px(360.0))
                                .text_size(px(theme::scaled(11.0)))
                                .child(reason.clone())
                        })
                        .build(window, cx)
                    });
                }
                _ => {}
            }
            bar.push(hint.into_any_element());
        }
        bar.push(
            div()
                .id("btn-update")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(2.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child(
                    svg()
                        .path("icons/cloud-download.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(if matches!(self.update_state, UpdateState::Available(_)) {
                            theme::hex(pal.success)
                        } else {
                            theme::hex(pal.text2)
                        }),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("title.update.tip"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, _w, cx| v.check_update_from_bar(cx)))
                .into_any_element(),
        );
        bar.push(
            div()
                .id("btn-timeline")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(2.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child(
                    svg()
                        .path("icons/git-merge.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(theme::hex(pal.text2)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("timeline.new.hint"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.add_timeline_tab(window, cx)))
                .into_any_element(),
        );
        bar.push(
            div()
                .id("btn-settings")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(8.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(
                    svg()
                        .path("icons/settings.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(theme::hex(pal.text2)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("shortcut.open_settings"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.open_settings_tab(None, window, cx)))
                .into_any_element(),
        );

        bar
    }
}
