// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:body

{
for (sec, cards) in section_cards.into_iter().enumerate() {
            if cards.is_empty() {
                // 搜索态下该分类无命中:占位下标,保证 section_ix 与分类号对齐
                d.section_ix.push(usize::MAX);
                continue;
            }
            any_section = true;
            d.section_ix.push(child_ix);
            child_ix += 1;
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // 分类锚点:滚动到视野顶部时对齐到本分类标题
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(theme::scaled(16.0)))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme::hex(pal.text1))
                                    .child(page_titles[sec]),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.text2))
                                    .child(page_descs[sec]),
                            ),
                    )
                    .children(cards),
            );
        }
        if !any_section {
            page = page.child(
                div()
                    .py(px(24.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("settings.search.no_match")),
            );
        }
        // 点击导航后的跳转:渲染帧消费,滚到目标分类顶部
        if let Some(jump) = d.pending_jump.take() {
            if let Some(&ix) = d.section_ix.get(jump) {
                if ix != usize::MAX {
                    d.page.scroll_to_top_of_item(ix);
                }
            }
            d.active_section = jump;
            // 跳转生效前的滚动事件会读到旧偏移,先屏蔽一次高亮判定
            d.jump_guard = true;
        }
        // 搜索态:高亮并滚到首个命中分类(由结果驱动,不跟随滚动)
        if searching {
            let sec = first_hit_section.unwrap_or(0);
            d.active_section = sec;
            if first_hit_section.is_some() {
                if let Some(&ix) = d.section_ix.get(sec) {
                    if ix != usize::MAX {
                        d.page.scroll_to_top_of_item(ix);
                    }
                }
                d.jump_guard = true;
            }
        }
        // 滚动 → 高亮:滚动位置落在哪个分类区间就高亮哪个(搜索态由结果固定,不跟随)
        let sec_count = d.section_ix.clone();
        let page_scroll = d.page.clone();
        page = page.on_scroll(cx.listener(move |v, _ev, _w, cx| {
            let Some(d) = v.settings_panel.as_ref() else {
                return;
            };
            if d.jump_guard {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.jump_guard = false;
                }
                return;
            }
            // 搜索时高亮固定在首个命中分类,滚动只翻看结果
            if !d.search.read(cx).value().trim().is_empty() {
                return;
            }
            let cur = settings_section_at(&page_scroll, &sec_count);
            if cur != d.active_section {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.active_section = cur;
                }
                cx.notify();
            }
        }));
        // 页面级滚动条:滚动条作滚动元素的兄弟节点,不随内容滚走。
        // body 必须有 overflow_hidden:否则它的自动最小高度=page 的内容高度,page 会被撑满而不滚动
        let body: AnyElement = div()
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .overflow_hidden()
            .child(page)
            .child(Scrollbar::vertical(&d.page))
            .into_any_element();

        // —— 页头 ——
        // 瀑布流里 8 个分类同页可见:页头固定为「设置」总标题,分类标题在滚动内容里
        let head_title = if searching {
            i18n::t("settings.search.results").to_string()
        } else {
            i18n::t("settings.title").to_string()
        };
        let head_desc = if searching {
            if matched == 0 {
                i18n::tf("settings.search.empty", &[("query", query.to_string())])
            } else {
                i18n::tnf(
                    matched as u64,
                    "settings.search.matches",
                    &[("n", matched.to_string()), ("query", query.to_string())],
                )
            }
        } else {
            i18n::t("settings.changes_live.desc").to_string()
        };
        let head_text = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(theme::scaled(18.0)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text1))
                    .child(head_title),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(head_desc),
            );
        // 分析配置页的 4 个动作收进页头右上角:图标 + 悬停提示,不复用旧版文字按钮
        let cfg_actions: Option<AnyElement> = if d.active_section == 2 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "cfg-add",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("configs.new.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_config(window, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-import",
                            "icons/config-import.svg",
                            SharedString::from(i18n::t("configs.import_json.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _window, cx| v.import_configs(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-export",
                            "icons/config-export.svg",
                            SharedString::from(i18n::t("configs.export_json.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.export_configs(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-reset",
                            "icons/config-restore.svg",
                            SharedString::from(i18n::t("configs.restore_builtin.tip")),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.reset_all_builtins(window, cx)),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        // 时间格式页的动作:新增配置 / 恢复所有内置默认(与分析配置一致)
        let ts_actions: Option<AnyElement> = if d.active_section == 3 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "ts-new",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("ts.new.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_ts_config(window, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "ts-reset-all",
                            "icons/config-restore.svg",
                            SharedString::from(i18n::t("ts.restore_builtin.tip")),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.reset_all_ts_builtins(window, cx)),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        // 关于页(第 7 页,与 page_titles 顺序一致):版本号与更新检查都收进页头右侧
        let about_actions: Option<AnyElement> = if d.active_section == 7 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .max_w(px(320.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(ver_control)
                    .child(update_control)
                    .into_any_element(),
            )
        } else {
            None
        };
        let page_head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .px(px(24.0))
            .pt(px(18.0))
            .pb(px(10.0))
            .child(head_text)
            .children(cfg_actions)
            .children(ts_actions)
            .children(about_actions);

        // —— 左侧分类导航 ——
        let mut nav = div()
            .w(px(224.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(10.0))
            .bg(theme::hex(pal.bg_bar))
            .border_r_1()
            .border_color(theme::hex(pal.split))
            .child(
                div()
                    .w_full()
                    .pb(px(6.0))
                    .child(Input::new(&search_e).small().w_full()),
            );
        for (i, label) in [
            i18n::t("settings.group.appearance"),
            i18n::t("settings.group.logging"),
            i18n::t("settings.group.analysis"),
            i18n::t("settings.group.timestamps"),
            i18n::t("settings.group.presets"),
            i18n::t("common.connect"),
            i18n::t("settings.group.shortcuts"),
            i18n::t("settings.group.about"),
        ]
        .iter()
        .enumerate()
        {
            // 高亮当前视野所在分类(由滚动位置驱动);搜索态高亮首个命中分类
            let on = i == d.active_section;
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("set-nav-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(if on {
                        theme::hex(pal.fill)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .text_size(px(theme::scaled(12.5)))
                    .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(*label)
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.set_settings_tab(i, window, cx)),
                    ),
            );
        }
        nav = nav.child(div().flex_1()).child(
            div()
                .px(px(10.0))
                .pb(px(2.0))
                .text_size(px(theme::scaled(10.5)))
                .text_color(theme::hex(pal.text3))
                .child(if saved_recent {
                    i18n::t("settings.saved_auto")
                } else {
                    i18n::t("settings.changes_live")
                }),
        );

        // —— 顶部标题栏 ——
        let header = div()
            .flex()
            .items_center()
            .h(px(44.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .bg(theme::hex(pal.bg_bar))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(14.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(i18n::t("settings.title")),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("settings.changes_live.desc")),
                    ),
            );
        (body, page_head, nav, header)

}