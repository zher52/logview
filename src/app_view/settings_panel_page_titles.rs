// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:page_titles

{
let groups_all: Vec<SettingsGroup> = vec![
            (0, i18n::t("settings.group.interface"), appearance, None),
            (0, i18n::t("settings.group.typography"), typography, None),
            (0, i18n::t("settings.group.colors"), color_rows, None),
            // CSV/TSV 作为「外观与显示」的最后一个子项(独立卡片),不再单独占一页
            (0, i18n::t("settings.group.csv"), csv_cfg, None),
            (1, i18n::t("settings.group.loading"), load, None),
            (1, i18n::t("settings.group.memory"), memory, None),
            (2, i18n::t("settings.group.analysis"), cfg_entries, None),
            (4, i18n::t("settings.group.command_paths"), path_rows, None),
            (
                5,
                i18n::t("settings.group.ssh_hosts"),
                host_entries,
                host_actions,
            ),
            (
                5,
                i18n::t("settings.group.url_creds"),
                url_cred_entries,
                None,
            ),
            (5, i18n::t("menu.recent"), recents_cfg, None),
            (
                6,
                i18n::t("settings.group.keyboard"),
                shortcut_entries,
                None,
            ),
            (7, i18n::t("about.group.app"), about_rows, None),
            (7, i18n::t("about.group.links"), link_rows, github_action),
            (7, i18n::t("about.group.oss"), oss_rows, None),
        ];
        let page_titles = [
            i18n::t("settings.group.appearance"),
            i18n::t("settings.group.logging"),
            i18n::t("settings.group.analysis"),
            i18n::t("settings.group.timestamps"),
            i18n::t("settings.group.presets"),
            i18n::t("common.connect"),
            i18n::t("settings.group.shortcuts"),
            i18n::t("settings.group.about"),
        ];
        let page_descs = [
            i18n::t("settings.section.appearance.desc"),
            i18n::t("settings.section.logging.desc"),
            i18n::t("settings.section.analysis.desc"),
            i18n::t("settings.section.timestamps.desc"),
            i18n::t("settings.section.presets.desc"),
            i18n::t("settings.section.connections.desc"),
            i18n::t("settings.section.shortcuts.desc"),
            i18n::t("settings.section.about.desc"),
        ];

        // —— 按分类聚合卡片:瀑布流里 9 个分类顺序堆叠,每个分类是一组连续卡片 ——
        // 非搜索态保留全部分类;搜索态同样全部分类参与(命中的卡片才保留),导航高亮首个命中分类
        let mut matched = 0usize;
        // 每个分类的卡片(含大标题在外层拼装),按 SETTINGS_PAGE_COUNT 对齐
        let mut section_cards: Vec<Vec<AnyElement>> =
            (0..SETTINGS_PAGE_COUNT).map(|_| Vec::new()).collect();
        let mut first_hit_section: Option<usize> = None;
        for (gi, (page, group_title, entries, action)) in groups_all.into_iter().enumerate() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for (text, el) in entries {
                if setting_hit(&query, &[&text]) {
                    matched += 1;
                    rows.push(el);
                }
            }
            if rows.is_empty() {
                continue;
            }
            if first_hit_section.is_none() {
                first_hit_section = Some(page);
            }
            let title = if searching {
                format!("{} · {}", page_titles[page], group_title)
            } else {
                group_title.to_string()
            };
            section_cards[page].push(settings_group(
                SharedString::from(format!("set-group-{gi}")),
                title,
                action,
                rows,
                pal,
            ));
        }

        // —— 命令预设:图形化编辑(名称 / argv / 执行方式;字段与取值命令等高级项仍在 settings.json) ——
        let presets = settings.command_presets.clone();
        let preset_edit_sel = d.preset_edit;
        let (p_err, p_notice) = (d.p_err.clone(), d.p_notice.clone());
        let (pn_e, pa_e) = (d.p_name.clone(), d.p_argv.clone());
        let (p_local, p_ssh) = (d.p_local, d.p_ssh);
        let mut preset_rows: Vec<AnyElement> = Vec::new();
        if presets.is_empty() {
            preset_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("presets.empty"))
                    .into_any_element(),
            );
        }
        for (i, p) in presets.iter().enumerate() {
            let scope = match (p.local, p.ssh) {
                (true, true) => i18n::t("presets.scope.both"),
                (true, false) => i18n::t("presets.scope.local"),
                (false, true) => i18n::t("presets.scope.ssh"),
                (false, false) => i18n::t("presets.scope.none"),
            };
            let scope = if p.disabled {
                format!("{scope} · {}", i18n::t("presets.disabled_tag"))
            } else {
                scope.to_string()
            };
            let title = if p.builtin {
                format!("{}  ·  {}", i18n::td(&p.name), i18n::t("presets.builtin"))
            } else {
                i18n::td(&p.name).to_string()
            };
            // 收藏项在选择器置顶,这里同样用 ★ 标记
            let title = if p.favorite {
                format!("★ {title}")
            } else {
                title
            };
            let mut row = div()
                .flex()
                // 顶部对齐:内置预设的标签区可能有两排,居中对齐会让左侧信息浮到中间
                .items_start()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(9.0))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .child(
                    div()
                        // 表格第一列(预设命令):固定宽度,各行左对齐成列
                        .w(px(PRESET_COL1_W))
                        .flex_shrink(0.0)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(theme::scaled(12.5)))
                                .text_color(if p.disabled {
                                    theme::hex(pal.text3)
                                } else {
                                    theme::hex(pal.text1)
                                })
                                .child(title),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(format!("{} · {}", scope, crate::command::display(&p.argv))),
                        ),
                );
            // 内置预设的「默认显示列」:属用户偏好(argv/字段仍只读),放在收藏/禁用之前。
            // 以胶囊标签呈现——选中=主色实心底 + 白字,未选=浅灰底 + 次要字色(不用勾,
            // 靠底色深浅区分);文字水平居中,宽度按内容自适应。
            if p.builtin {
                let preset_id = p.id.clone();
                let mut col_tags = div().flex().flex_wrap().gap(px(6.0));
                for c in self.settings.column_configs.iter() {
                    let cid = c.id.clone();
                    let name = i18n::td(&c.name);
                    let on = p.column_config_ids.iter().any(|x| x == &cid);
                    col_tags = col_tags.child(
                        div()
                            .id(SharedString::from(format!("pbcol-{i}-{cid}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            // 单个 tag 就是一行文字:高度由内容 + 竖向内边距决定,不额外加高
                            .py(px(4.0))
                            .px(px(12.0))
                            .rounded_full()
                            .bg(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.fill)
                            })
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(if on { pal.on_primary } else { pal.text2 }))
                            .child(name)
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .max_w(px(300.0))
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("presets.builtin.cols.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_click(cx.listener({
                                let preset_id = preset_id.clone();
                                let cid = cid.clone();
                                move |v, _e, _w, cx| {
                                    v.preset_builtin_toggle_column(&preset_id, &cid, cx)
                                }
                            }))
                            .into_any_element(),
                    );
                }
                row = row.child(
                    div()
                        // 表格第二列(默认显示列):占满剩余宽度,标签整除排布;
                        // 列多时按可用宽度换行,最多两排,超出则区内滚动。
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("pbcols-{i}")))
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .max_h(px(theme::scaled(56.0)))
                                .overflow_y_scroll()
                                .child(col_tags),
                        ),
                );
            }
            // 自定义预设没有标签区:补一个弹性空档,与内置预设的第二列对齐
            if !p.builtin {
                row = row.child(div().flex_1().min_w(px(0.0)));
            }
            // 表格第三列(操作):固定宽度,按钮右对齐成列
            let mut actions = div()
                .w(px(PRESET_ACT_W))
                .flex_shrink(0.0)
                .flex()
                .items_center()
                .justify_end()
                .gap(px(2.0));
            // 收藏/禁用开关(选择器排序与可见性由此驱动),含义由 tooltip 说明
            actions = actions
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-fav-{i}")),
                        "icons/star.svg",
                        SharedString::from(if p.favorite {
                            i18n::t("presets.unfavorite")
                        } else {
                            i18n::t("presets.favorite")
                        }),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        let Some(id) = v.settings.command_presets.get(i).map(|p| p.id.clone())
                        else {
                            return;
                        };
                        v.preset_toggle_favorite(&id, cx);
                    })),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-disable-{i}")),
                        "icons/eye-off.svg",
                        SharedString::from(if p.disabled {
                            i18n::t("presets.enable")
                        } else {
                            i18n::t("presets.disable")
                        }),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        let Some(id) = v.settings.command_presets.get(i).map(|p| p.id.clone())
                        else {
                            return;
                        };
                        v.preset_toggle_disabled(&id, cx);
                    })),
                );
            // 行内动作统一用 Ionicons 图标按钮(与其它设置页一致),含义由 tooltip 说明
            if p.builtin {
                actions = actions.child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-copy-{i}")),
                        "icons/copy.svg",
                        SharedString::from(i18n::t("presets.duplicate")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.preset_duplicate(i, w, cx))),
                );
            } else {
                actions = actions
                    .child(
                        panel_icon_btn(
                            SharedString::from(format!("preset-edit-{i}")),
                            "icons/edit.svg",
                            SharedString::from(i18n::t("presets.edit")),
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, w, cx| v.preset_begin_edit(i, w, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            SharedString::from(format!("preset-del-{i}")),
                            "icons/delete.svg",
                            SharedString::from(i18n::t("presets.delete")),
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, _w, cx| v.preset_delete(i, cx))),
                    );
            }
            row = row.child(actions);
            preset_rows.push(row.into_any_element());
        }
        // —— 字段定义 / 取值命令 / 级别配置的编辑行 ——
        let field_rows: Vec<AnyElement> = Vec::new();
        let resolve_rows: Vec<AnyElement> = Vec::new();
        let cfg_chips: Vec<AnyElement> = Vec::new();
        let p_cols: Vec<String> = d.p_cols.clone();
        let p_maps: Vec<PresetMapEdit> = d.p_maps.clone();
        (page_titles, page_descs, matched, section_cards, first_hit_section, preset_edit_sel, p_err, p_notice, pn_e, pa_e, p_local, p_ssh, preset_rows, field_rows, resolve_rows, cfg_chips, p_cols, p_maps)

}