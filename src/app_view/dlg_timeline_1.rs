// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! dlg_timeline 相关

use super::*;

impl AppView {
    // ---- 弹层渲染 ----

    /// 时间线来源条:来源色标、状态、移除;右侧是「添加来源」与时间范围
    pub(super) fn render_timeline_bar(
        &self,
        ti: usize,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(t) = self.tabs.get(ti) else {
            return div().into_any_element();
        };
        let Some(members) = t.timeline.as_ref() else {
            return div().into_any_element();
        };
        let off = crate::timestamps::local_offset_secs();
        let mut chips: Vec<AnyElement> = Vec::new();
        for (k, m) in members.iter().enumerate() {
            let color = tl_color(pal, k);
            let on = m.enabled;
            let (status, status_color) = if let Some(e) = &m.err {
                (i18n::td(e), theme::hex(pal.error))
            } else if let Some((loaded, total)) = m.loading {
                let pct = loaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .map(|v| format!("{v}%"))
                    .unwrap_or_default();
                (pct, theme::hex(pal.primary))
            } else if let Some((note, bad)) = &m.note {
                (
                    i18n::td(note),
                    theme::hex(if *bad { pal.warning } else { pal.text3 }),
                )
            } else if m.no_follow || m.done {
                (
                    i18n::t("timeline.src.done").to_string(),
                    theme::hex(pal.text3),
                )
            } else {
                (String::new(), theme::hex(pal.text3))
            };
            let tip = m.params.location();
            let label = m.label.clone();
            let mut chip = div()
                .id(SharedString::from(format!("tl-chip-{k}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme::hex(pal.fill))
                .text_size(px(theme::scaled(11.5)))
                .child({
                    // 来源开关:关闭后该来源暂不参与合并视图(仍继续接收)
                    let tip: SharedString = if on {
                        i18n::t("timeline.src.on").into()
                    } else {
                        i18n::t("timeline.src.off").into()
                    };
                    div()
                        .id(SharedString::from(format!("tl-on-{k}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(12.0))
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(theme::hex(if on { pal.primary } else { pal.text3 }))
                        .bg(if on {
                            theme::hex(pal.primary)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_size(px(theme::scaled(9.0)))
                        .text_color(theme::hex(pal.bg_layout))
                        .child(if on { "✓" } else { "" })
                        .tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                            })
                            .build(window, cx)
                        })
                        .on_click(
                            cx.listener(move |v, _e, _w, cx| v.toggle_timeline_member(ti, k, cx)),
                        )
                })
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(color),
                )
                .child(
                    div()
                        .max_w(px(150.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(theme::hex(if on { pal.text1 } else { pal.text3 }))
                        .child(SharedString::from(label)),
                )
                .child({
                    // 该源编码:点击弹出编码菜单,切换后重建该源 worker 重新并入
                    let enc_label: SharedString = m
                        .encoding
                        .clone()
                        .unwrap_or_else(|| i18n::t("encoding.auto").to_string())
                        .into();
                    let current_choice = m.encoding_choice.clone();
                    let mut menu_items: Vec<(Option<String>, String)> =
                        vec![(None, i18n::t("encoding.auto").to_string())];
                    menu_items.push((Some("utf-8".into()), "UTF-8".into()));
                    for e in crate::encoding::Encoding::ALL {
                        menu_items.push((Some(e.name().to_string()), e.name().to_string()));
                    }
                    let entity = cx.entity();
                    Button::new(SharedString::from(format!("tl-enc-{k}")))
                        .compact()
                        .label(enc_label)
                        .text_size(px(theme::scaled(10.0)))
                        .dropdown_menu(move |menu, _w, _cx| {
                            let mut m = menu;
                            for (choice, name) in menu_items.clone() {
                                let checked = current_choice == choice;
                                let entity = entity.clone();
                                m = m.item(
                                    PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                        move |_, _, cx| {
                                            entity.update(cx, |v, cx| {
                                                v.switch_member_encoding(ti, k, choice.clone(), cx);
                                            });
                                        },
                                    ),
                                );
                            }
                            m
                        })
                });
            if !status.is_empty() {
                chip = chip.child(
                    div()
                        .max_w(px(120.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(status_color)
                        .child(SharedString::from(status)),
                );
            }
            chip = chip.child(
                div()
                    .id(SharedString::from(format!("tl-del-{k}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(3.0))
                    .rounded(px(3.0))
                    .text_color(theme::hex(pal.text3))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("×")
                    .on_click(
                        cx.listener(move |v, _e, _w, cx| v.remove_timeline_member(ti, k, cx)),
                    ),
            );
            chips.push(
                chip.tooltip(move |window, cx| {
                    let tip = tip.clone();
                    gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                        div()
                            .max_w(px(520.0))
                            .text_size(px(theme::scaled(11.0)))
                            .child(tip.clone())
                    })
                    .build(window, cx)
                })
                .into_any_element(),
            );
        }
        let add = div()
            .id("tl-add")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(11.5)))
            .text_color(theme::hex(pal.primary))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(format!("+ {}", i18n::t("timeline.add")))
            .on_click(cx.listener(|v, _e, _w, _cx| v.dialog = Dialog::AddSrc));

        let time_on = t.time_from.is_some() || t.time_to.is_some();
        let range = if time_on {
            let f = t
                .time_from
                .map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_else(|| "…".to_string());
            let e = t
                .time_to
                .map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_else(|| "…".to_string());
            format!("{f} – {e}")
        } else {
            i18n::t("timeline.time").to_string()
        };
        let time_tip = if time_on {
            i18n::t("timeline.time.on")
        } else {
            i18n::t("timeline.time.off")
        };
        let time_chip = div()
            .id("tl-time")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(if time_on {
                theme::hexa(pal.primary, 0.12)
            } else {
                theme::hex(pal.fill)
            })
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(if time_on { pal.primary } else { pal.text2 }))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                svg()
                    .path("icons/clock.svg")
                    .w(px(13.0))
                    .h(px(13.0))
                    .text_color(theme::hex(if time_on { pal.primary } else { pal.text2 })),
            )
            .child(SharedString::from(range))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div().text_size(px(theme::scaled(11.0))).child(time_tip)
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, _e, window, cx| v.open_time_dialog(window, cx)));
        let mut right: Vec<AnyElement> = vec![time_chip.into_any_element()];
        if time_on {
            right.push(
                div()
                    .id("tl-time-off")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(22.0))
                    .h(px(22.0))
                    .rounded(px(4.0))
                    .text_color(theme::hex(pal.text3))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("×")
                    .on_click(cx.listener(|v, _e, _w, cx| v.time_clear(cx)))
                    .into_any_element(),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .overflow_hidden()
            .children(chips)
            .child(add)
            .child(div().flex_1())
            .children(right)
            .into_any_element()
    }
    /// 空时间线的引导页:说明 + 四个来源入口
    pub(super) fn render_timeline_empty(&self, ti: usize, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family(ui_font)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .max_w(px(560.0))
                    .child(
                        svg()
                            .path("icons/git-merge.svg")
                            .w(px(30.0))
                            .h(px(30.0))
                            .text_color(theme::hex(pal.primary)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(17.0)))
                            .text_color(theme::hex(pal.text1))
                            .child(i18n::t("timeline.title")),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(pal.text3))
                            .text_center()
                            .child(i18n::t("timeline.desc")),
                    )
                    .child(timeline_source_links(pal, cx, ti))
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .text_center()
                            .child(i18n::t("timeline.hint")),
                    ),
            )
            .into_any_element()
    }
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
}
