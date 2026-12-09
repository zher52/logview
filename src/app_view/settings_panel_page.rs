// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:page

{
if let Some(ed) = preset_edit_sel {
            let mut ed_box = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .py(px(6.0))
                .child(settings_row(
                    pal,
                    i18n::t("presets.name"),
                    None,
                    text_input(&pn_e, 220.0),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.argv"),
                    Some(i18n::t("presets.argv.desc").into()),
                    div()
                        .w(px(360.0))
                        .child(Textarea::new(&pa_e).small().w_full())
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.local"),
                    None,
                    switch_el("preset-local", p_local, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_local = !d.p_local;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.ssh"),
                    None,
                    switch_el("preset-ssh", p_ssh, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_ssh = !d.p_ssh;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.fields"),
                    Some(i18n::t("presets.fields.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(field_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-field-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.fields.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_field_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.resolve"),
                    Some(i18n::t("presets.resolve.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(resolve_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-resolve-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.resolve.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_resolve_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.level_cfg"),
                    Some(i18n::t("presets.level_cfg.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(cfg_chips)
                        .into_any_element(),
                ));

            // —— 扩展列引用 + 字典映射命令 ——
            let mut col_rows: Vec<AnyElement> = Vec::new();
            for (i, c) in self.settings.column_configs.iter().enumerate() {
                let id = c.id.clone();
                let col_name = i18n::td(&c.name);
                let on = p_cols.iter().any(|x| x == &id);
                col_rows.push(
                    div()
                        .id(SharedString::from(format!("pcol-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(if on {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.border)
                        })
                        .bg(if on {
                            theme::hexa(pal.primary, 0.10)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(if on {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.text2)
                        })
                        .child(if on { "✓ " } else { "" })
                        .child(col_name.clone())
                        .tooltip(move |window, cx| {
                            let name = col_name.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(300.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(i18n::tf(
                                        "presets.columns.tip",
                                        &[("name", name.clone())],
                                    ))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |v, _e, _w, cx| v.preset_toggle_column(&id, cx)
                        }))
                        .into_any_element(),
                );
            }
            let mut map_rows: Vec<AnyElement> = Vec::new();
            let col_options: Vec<String> = self
                .settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect();
            for (mi, m) in p_maps.iter().enumerate() {
                let mut chips = div().flex().flex_wrap().gap(px(4.0));
                for cid in &col_options {
                    let name = self
                        .settings
                        .column_configs
                        .iter()
                        .find(|c| c.id == *cid)
                        .map(|c| i18n::td(&c.name))
                        .unwrap_or_else(|| cid.clone());
                    let on = &m.key == cid;
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("pmap-key-{mi}-{cid}")))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(if on {
                                theme::hexa(pal.primary, 0.12)
                            } else {
                                theme::hex(pal.fill)
                            })
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(name)
                            .on_click(cx.listener({
                                let cid = cid.clone();
                                move |v, _e, _w, _cx| {
                                    if let Some(d) = v.settings_panel.as_mut() {
                                        if let Some(m) = d.p_maps.get_mut(mi) {
                                            m.key = cid.clone();
                                        }
                                    }
                                    _cx.notify();
                                }
                            })),
                    );
                }
                map_rows.push(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .w(px(150.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(theme::scaled(10.5)))
                                        .text_color(theme::hex(pal.text3))
                                        .child(i18n::t("presets.map.target")),
                                )
                                .child(chips),
                        )
                        .child(Textarea::new(&m.argv).small().w(px(280.0)))
                        .child(
                            panel_icon_btn(
                                SharedString::from(format!("pmap-del-{mi}")),
                                "icons/delete.svg",
                                SharedString::from(i18n::t("presets.map.del")),
                                pal,
                            )
                            .on_click(
                                cx.listener(move |v, _e, _w, cx| v.preset_map_remove(mi, cx)),
                            ),
                        )
                        .into_any_element(),
                );
            }
            ed_box = ed_box
                .child(settings_row(
                    pal,
                    i18n::t("presets.columns"),
                    Some(i18n::t("presets.columns.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(col_rows)
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.map"),
                    Some(i18n::t("presets.map.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(map_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-map-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.map.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_map_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ));
            if let Some(e) = p_err {
                ed_box = ed_box.child(
                    div()
                        .px(px(16.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(e),
                );
            }
            // 编辑卡:标题栏右侧收「保存 / 取消」图标,内容区限高后内部滚动
            preset_editor = Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_bar))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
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
                                    .child(if ed == PresetEdit::New {
                                        i18n::t("presets.editing_new")
                                    } else {
                                        i18n::t("presets.editing")
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(
                                        panel_icon_btn(
                                            "preset-save",
                                            "icons/save.svg",
                                            SharedString::from(i18n::t("common.save")),
                                            pal,
                                        )
                                        .on_click(cx.listener(|v, _e, _w, cx| v.preset_save(cx))),
                                    )
                                    .child(
                                        panel_icon_btn(
                                            "preset-cancel",
                                            "icons/close.svg",
                                            SharedString::from(i18n::t("common.cancel")),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(|v, _e, _w, cx| v.preset_edit_cancel(cx)),
                                        ),
                                    ),
                            ),
                    )
                    // 编辑卡:内容随页面瀑布流滚动,不再块内限高
                    .child(ed_box)
                    .into_any_element(),
            );
        }
        let mut preset_page = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("presets.hint")),
                    )
                    .child(
                        panel_icon_btn(
                            "preset-add",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("presets.add")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.preset_begin_new(w, cx))),
                    ),
            )
            // 列表块:随内容自然撑开,由页面瀑布流统一滚动
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_bar))
                    .overflow_hidden()
                    .child(
                        // 表头:三列各出现一次(预设命令 | 默认显示列 | 操作),不再逐行重复
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(16.0))
                            .py(px(7.0))
                            .border_b_1()
                            .border_color(theme::hex(pal.split))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(
                                div()
                                    .w(px(PRESET_COL1_W))
                                    .flex_shrink(0.0)
                                    .child(i18n::t("presets.table.cmd")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(i18n::t("presets.table.cols")),
                            )
                            .child(
                                div()
                                    .w(px(PRESET_ACT_W))
                                    .flex_shrink(0.0)
                                    .text_right()
                                    .child(i18n::t("presets.table.actions")),
                            ),
                    )
                    .child(div().flex().flex_col().children(preset_rows)),
            );
        if let Some(editor) = preset_editor {
            preset_page = preset_page.child(editor);
        }
        if let Some(n) = p_notice {
            preset_page = preset_page.child(
                div()
                    .px(px(2.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(n),
            );
        }
        // 预设页内容并入分类 4;其余分类卡片已在 section_cards 里备好
        section_cards[4].splice(0..0, [preset_page.into_any_element()]);
        // 分类 2(分析配置)额外带上扩展列编辑器;分类 3 放时间格式页
        section_cards[2].push(columns_editor);
        section_cards[3].splice(0..0, [ts_page]);
        // 分类 2 的主体(左列表 + 右规则编辑)已由 config_page 产出,插到最前
        section_cards[2].insert(0, config_page);

        // —— 单页瀑布流:8 个分类顺序堆叠,唯一滚动区;记录每个分类的顶层子项下标 ——
        // absolute + inset_0 让滚动容器直接取父容器(body)的已确定尺寸。
        // 不能用 flex_1:flex item 的 flex-basis 为 auto 时按内容高度计算,会把滚动容器
        // 撑成内容高度(max_offset=0),滚轮被 clamp 回 0(祖先加 overflow_hidden 也救不回)。
        let page = div()
            .id("settings-scroll")
            .track_scroll(&d.page)
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(24.0))
            .py(px(16.0))
            .overflow_y_scroll();
        d.section_ix.clear();
        let child_ix = 0usize;
        let any_section = false;
        (page, child_ix, any_section)

}