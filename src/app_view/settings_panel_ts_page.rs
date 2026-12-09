// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:ts_page

{
// —— 分析配置页:左侧列表 + 右侧规则编辑 ——
        // —— 时间格式配置页:与「分析配置」同构(左列表 + 右侧详情 + 逐条格式行) ——
        let ts_page: AnyElement = {
            let ts_list: Vec<(String, bool, bool, usize)> = settings
                .ts_configs
                .iter()
                .map(|c| (i18n::td(&c.name), c.built_in, c.enabled, c.formats.len()))
                .collect();
            let ts_sel = d.ts_sel.min(ts_list.len().saturating_sub(1));
            let ts_unlock = d.ts_unlock;
            let ts_err = d.ts_err.clone();
            let ts_notice = d.ts_notice.clone();
            let ts_name_e = d.ts_name.clone();
            let ts_inputs = d.ts_inputs.clone();
            let ts_bad = d.ts_bad.clone();

            let mut list = div()
                .id("ts-list")
                .w(px(216.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(8.0))
                .py(px(8.0))
                .border_r_1()
                .border_color(theme::hex(pal.split))
                .bg(theme::hex(pal.bg_bar));
            for (i, (name, built_in, enabled, n)) in ts_list.iter().enumerate() {
                let on = i == ts_sel;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("ts-item-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if on {
                            theme::hex(pal.fill)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(12.5)))
                                .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    div().size(px(6.0)).rounded_full().bg(theme::hex(
                                        if *enabled { pal.success } else { pal.text3 },
                                    )),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::scaled(10.5)))
                                        .text_color(theme::hex(pal.text3))
                                        .child(i18n::tnf(
                                            *n as u64,
                                            "ts.formats_count",
                                            &[
                                                ("n", n.to_string()),
                                                (
                                                    "suffix",
                                                    if *built_in {
                                                        i18n::t("configs.builtin_marker_alt")
                                                            .to_string()
                                                    } else {
                                                        String::new()
                                                    },
                                                ),
                                            ],
                                        )),
                                ),
                        )
                        .on_click(cx.listener(move |v, _e, w, cx| v.select_ts_config(i, w, cx))),
                );
            }

            let mut detail = div()
                .id("ts-detail")
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(22.0))
                .py(px(18.0));
            if let Some((name, built_in, enabled, _)) = ts_list.get(ts_sel).cloned() {
                // 内置配置默认只读:解锁后才允许改名称/格式
                let readonly = built_in && !ts_unlock;
                let mut head = div().flex().items_center().gap(px(10.0));
                if readonly {
                    head = head.child(
                        div()
                            .text_size(px(theme::scaled(16.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(name.clone()),
                    );
                } else {
                    head = head.child(div().w(px(220.0)).child(Input::new(&ts_name_e).small()));
                }
                head = head
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if built_in {
                                i18n::t("configs.builtin")
                            } else {
                                i18n::t("configs.custom")
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("configs.enabled_default")),
                    )
                    .child(switch_el("ts-enable", enabled, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| v.toggle_ts_enabled(ts_sel, cx)),
                    ))
                    .child(
                        panel_icon_btn(
                            "ts-edit",
                            if readonly {
                                "icons/lock.svg"
                            } else {
                                "icons/edit-outline.svg"
                            },
                            SharedString::from(if readonly {
                                i18n::t("configs.edit.tip")
                            } else {
                                i18n::t("configs.readonly.tip")
                            }),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_ts_edit(cx))),
                    );
                if !built_in {
                    head = head.child(
                        dlg_btn("ts-del", i18n::t("configs.delete"), false, pal)
                            .on_click(cx.listener(move |v, _e, w, cx| v.del_ts_config(w, cx))),
                    );
                } else if !readonly {
                    head = head.child(
                        dlg_btn("ts-reset", i18n::t("configs.restore_default"), false, pal)
                            .on_click(cx.listener(move |v, _e, w, cx| v.reset_ts_config(w, cx))),
                    );
                }
                detail = detail.child(head);

                // 逐条格式行:与规则行同样的「序号 + 输入 + 删除」布局
                let mut fmt_rows: Vec<AnyElement> = Vec::new();
                fmt_rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(div().w(px(24.0)).child("#"))
                        .child(div().flex_1().child(i18n::t("ts.formats")))
                        .child(div().w(px(28.0)).child(""))
                        .into_any_element(),
                );
                for (i, e) in ts_inputs.iter().enumerate() {
                    let mut row = div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .child(
                            div()
                                .w(px(24.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(format!("{}", i + 1)),
                        )
                        .child({
                            // 非法格式:输入框加红框提示(内容仍在,便于就地改)
                            let bad = ts_bad.get(i).copied().unwrap_or(false);
                            let box_el = div().flex_1().min_w(px(0.0)).rounded(px(6.0)).child(
                                Textarea::new(e)
                                    .small()
                                    .w_full()
                                    .readonly(readonly)
                                    .font_family(code_mono.clone())
                                    .text_size(px(theme::scaled(12.0)))
                                    .text_color(theme::hex(pal.text1)),
                            );
                            if bad {
                                box_el
                                    .border_1()
                                    .border_color(theme::hex(pal.error))
                                    .into_any_element()
                            } else {
                                box_el.into_any_element()
                            }
                        });
                    if !readonly {
                        row = row.child(
                            panel_icon_btn(
                                SharedString::from(format!("ts-fmt-del-{i}")),
                                "icons/delete.svg",
                                SharedString::from(i18n::t("ts.format_del.tip")),
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, w, cx| v.del_ts_format(i, w, cx))),
                        );
                    }
                    fmt_rows.push(row.into_any_element());
                }
                let fmt_action: Option<AnyElement> = if readonly {
                    None
                } else {
                    Some(
                        panel_icon_btn(
                            "ts-fmt-add",
                            "icons/rule-add.svg",
                            SharedString::from(i18n::t("ts.format_add.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.add_ts_format(w, cx)))
                        .into_any_element(),
                    )
                };
                detail = detail.child(settings_group(
                    "ts-formats",
                    i18n::t("ts.formats"),
                    fmt_action,
                    fmt_rows,
                    pal,
                ));
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ts.formats.hint")),
                );
                if let Some(e) = ts_err {
                    detail = detail.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.error))
                            .child(e),
                    );
                }
                if let Some(n) = ts_notice {
                    detail = detail.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.success))
                            .child(n),
                    );
                }
            } else {
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ts.empty")),
                );
            }

            // 左右两栏随页面瀑布流滚动,块内不再滚动
            div()
                .flex()
                .min_h(px(0.0))
                .child(list)
                .child(detail)
                .into_any_element()
        };
        ts_page

}