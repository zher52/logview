// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:config_page

{
let config_page: AnyElement = {
            let mut list = div()
                .id("cfg-list")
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
            for (i, (name, built_in, enabled, rules_n)) in configs.iter().enumerate() {
                let on = i == sel;
                let item = div()
                    .id(SharedString::from(format!("cfg-item-{i}")))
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
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(theme::hex(if *enabled { pal.success } else { pal.text3 })),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(10.5)))
                                    .text_color(theme::hex(pal.text3))
                                    .child(i18n::tnf(
                                        *rules_n as u64,
                                        "configs.rules_count",
                                        &[
                                            ("n", rules_n.to_string()),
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
                    .on_click(cx.listener(move |v, _e, window, cx| v.select_config(i, window, cx)));
                list = list.child(item);
            }
            if let Some(n) = d.cfg_notice.clone() {
                list = list.child(
                    div()
                        .pt(px(4.0))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(n),
                );
            }

            let mut detail = div()
                .id("cfg-detail")
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(22.0))
                .py(px(18.0));
            if let Some((name, built_in, enabled, _)) = configs.get(sel) {
                // 内置配置默认只读:规则输入框不可编辑,解锁后才允许改动
                let readonly = *built_in && !d.cfg_unlock;
                let mut head = div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(16.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if *built_in {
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
                    .child(switch_el("cfg-enable", *enabled, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| v.toggle_config_enabled(sel, cx)),
                    ));
                if !*built_in {
                    head = head.child(
                        dlg_btn("cfg-del", i18n::t("configs.delete"), false, pal)
                            .on_click(cx.listener(|v, _e, window, cx| v.del_config(window, cx))),
                    );
                } else if !readonly {
                    head = head.child(
                        dlg_btn(
                            "cfg-reset-one",
                            i18n::t("configs.restore_default"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, window, cx| {
                            v.reset_builtin_config(sel, window, cx)
                        })),
                    );
                }
                detail = detail.child(head);

                let mut rule_rows: Vec<AnyElement> = Vec::new();
                rule_rows.push(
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
                        .child(div().flex_1().child(i18n::t("configs.regex_auto")))
                        .child(div().w(px(56.0)).child(i18n::t("configs.flags")))
                        .child(div().w(px(44.0)).child(i18n::t("configs.auto")))
                        .child(div().w(px(72.0)).child(i18n::t("configs.level")))
                        .child(div().w(px(18.0)).child(""))
                        .into_any_element(),
                );
                for (i, (auto, level)) in rules.iter().enumerate() {
                    let Some((re, fl)) = rule_inputs.get(i) else {
                        break;
                    };
                    let mut r = div()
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
                        .child(
                            div().flex_1().min_w(px(0.0)).child(
                                Textarea::new(re)
                                    .small()
                                    .w_full()
                                    .readonly(readonly)
                                    .font_family(code_mono.clone())
                                    .text_size(px(theme::scaled(12.0)))
                                    .text_color(theme::hex(pal.text1)),
                            ),
                        )
                        .child(
                            div()
                                .w(px(56.0))
                                .child(Input::new(fl).small().w_full().readonly(readonly)),
                        )
                        .child({
                            // 只读时开关淡出且不挂点击,避免误以为可以改
                            let sw =
                                switch_el(SharedString::from(format!("rule-auto-{i}")), *auto, pal);
                            let sw = if readonly {
                                sw.opacity(0.5)
                            } else {
                                sw.on_click(
                                    cx.listener(move |v, _e, _w, cx| v.toggle_rule_auto(i, cx)),
                                )
                            };
                            div().w(px(44.0)).child(sw)
                        });
                    let chip = if *auto {
                        div()
                            .w(px(72.0))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("configs.capture_group"))
                            .into_any_element()
                    } else {
                        let lname = names
                            .get(*level as usize)
                            .cloned()
                            .unwrap_or_else(|| "—".to_string());
                        let lc = lvl_colors
                            .get(*level as usize)
                            .map(|s| theme::hex(s))
                            .unwrap_or_else(|| theme::hex(pal.text2));
                        let chip = div()
                            .id(SharedString::from(format!("rule-lvl-{i}")))
                            .w(px(72.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(lc)
                            .child(format!("{lname} ▸"));
                        if readonly {
                            chip.opacity(0.6).into_any_element()
                        } else {
                            chip.cursor(CursorStyle::PointingHand)
                                .on_click(
                                    cx.listener(move |v, _e, _w, cx| v.cycle_rule_level(i, cx)),
                                )
                                .into_any_element()
                        }
                    };
                    r = r.child(chip);
                    if rules.len() > 1 && !readonly {
                        r = r.child(
                            div()
                                .id(SharedString::from(format!("rule-del-{i}")))
                                .cursor(CursorStyle::PointingHand)
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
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
                                            .child(i18n::t("configs.delete_rule.tip"))
                                    })
                                    .build(window, cx)
                                })
                                .on_click(
                                    cx.listener(move |v, _e, window, cx| v.del_rule(i, window, cx)),
                                ),
                        );
                    }
                    rule_rows.push(r.into_any_element());
                }
                // 规则块的右上角:新增规则(只读时隐藏)+ 内置配置的只读/编辑切换
                let mut rules_action = div().flex().items_center().gap(px(2.0));
                if readonly {
                    // 内置配置默认只读:给出状态标记,避免误以为输入框坏了
                    rules_action = rules_action.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("configs.readonly")),
                    );
                }
                if !readonly {
                    rules_action = rules_action.child(
                        panel_icon_btn(
                            "rule-add",
                            "icons/rule-add.svg",
                            SharedString::from(i18n::t("configs.add_rule.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_rule(window, cx))),
                    );
                }
                if *built_in {
                    rules_action = rules_action.child(
                        panel_icon_btn(
                            "cfg-edit-toggle",
                            if readonly {
                                "icons/edit-outline.svg"
                            } else {
                                "icons/lock.svg"
                            },
                            SharedString::from(if readonly {
                                i18n::t("configs.edit.tip")
                            } else {
                                i18n::t("configs.readonly.tip")
                            }),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.toggle_config_edit(window, cx)),
                        ),
                    );
                }
                detail = detail.child(settings_group(
                    "cfg-rules",
                    i18n::t("configs.rules"),
                    Some(rules_action.into_any_element()),
                    rule_rows,
                    pal,
                ));
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("configs.auto.desc")),
                );
            } else {
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("configs.empty")),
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

        // —— 键盘快捷键(可重绑定;Enter/Esc 为固定绑定) ——
        let mut shortcut_entries: Vec<(String, AnyElement)> = Vec::new();
        for (action, desc) in store::SHORTCUT_ACTIONS {
            let desc = i18n::td(desc);
            let spec = settings.shortcut(action);
            let capturing = d.capture.as_deref() == Some(action);
            let mut ctl = div().flex().items_center().gap(px(6.0));
            if capturing {
                ctl = ctl.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.primary))
                        .child(i18n::t("shortcut.press")),
                );
            } else {
                ctl = ctl.child(shortcut_caps(&spec, pal));
            }
            ctl = ctl.child(
                panel_icon_btn(
                    SharedString::from(format!("sc-edit-{action}")),
                    if capturing {
                        "icons/close.svg"
                    } else {
                        "icons/edit-outline.svg"
                    },
                    SharedString::from(if capturing {
                        i18n::t("shortcut.cancel.tip")
                    } else {
                        i18n::t("shortcut.change.tip")
                    }),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, w, cx| {
                    if capturing {
                        v.cancel_shortcut_capture(cx);
                    } else {
                        v.begin_shortcut_capture(action, w, cx);
                    }
                })),
            );
            ctl = ctl.child(
                panel_icon_btn(
                    SharedString::from(format!("sc-reset-{action}")),
                    "icons/reset.svg",
                    SharedString::from(i18n::t("shortcut.reset.tip")),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, cx| v.reset_shortcut(action, cx))),
            );
            shortcut_entries.push((
                format!("{desc} {spec}"),
                settings_row(pal, &desc, None, ctl.into_any_element()),
            ));
        }
        for (keys, desc) in [
            ("⏎", i18n::t("shortcut.hint.next_match")),
            ("Esc", i18n::t("shortcut.hint.close_popups")),
        ] {
            let caps: AnyElement = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .children(keys.split(' ').map(|k| keycap(k, pal)))
                .into_any_element();
            shortcut_entries.push((
                format!("{desc} {keys}"),
                settings_row(pal, desc, Some(i18n::t("shortcut.fixed").into()), caps),
            ));
        }
        if let Some(n) = d.sc_notice.clone() {
            shortcut_entries.push((
                i18n::t("shortcut.hints").to_string(),
                div()
                    .px(px(16.0))
                    .py(px(8.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::td(&n))
                    .into_any_element(),
            ));
        }

        // —— 关于:版本与构建、许可证、项目链接、检查更新 ——
        let version = env!("CARGO_PKG_VERSION");
        let build = env!("GIT_HASH");
        let about_mono = theme::mono_family();
        (config_page, shortcut_entries, version, build, about_mono)

}