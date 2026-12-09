// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:typography

{
appearance.push((
            "无级别跟随上一条已知级别 多行 异常 堆栈 inherit level".into(),
            settings_row(
                pal,
                i18n::t("settings.follow_prev_level"),
                Some(i18n::t("settings.follow_prev_level.desc").into()),
                switch_el("set-follow-level", follow_level, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_follow_prev_level(cx)))
                    .into_any_element(),
            ),
        ));
        // 折叠两项依赖「跟随上一条已知级别」;关闭时置灰并禁用输入
        let fold_ctl = if follow_level {
            switch_el("set-fold-multiline", fold_multi, pal)
                .on_click(cx.listener(|v, _e, _w, cx| v.toggle_fold_multiline(cx)))
                .into_any_element()
        } else {
            div()
                .opacity(0.45)
                .child(switch_el("set-fold-multiline", fold_multi, pal))
                .into_any_element()
        };
        appearance.push((
            "多行记录折叠 默认折叠 多行 collapse".into(),
            settings_row(
                pal,
                i18n::t("settings.fold_multiline"),
                Some(i18n::t("settings.fold_multiline.desc").into()),
                fold_ctl,
            ),
        ));
        appearance.push((
            "多行记录折叠行数 折叠行数 保留行数 lines".into(),
            settings_row(
                pal,
                i18n::t("settings.fold_lines"),
                Some(i18n::t("settings.fold_lines.desc").into()),
                div()
                    .opacity(if follow_level { 1.0 } else { 0.45 })
                    .child(num_input_ex(
                        &fold_n_e,
                        120.0,
                        i18n::t("unit.lines"),
                        pal,
                        !follow_level,
                    ))
                    .into_any_element(),
            ),
        ));
        // 界面语言:三态选择,切换后立即重绘(仅影响已迁移文案与组件库 locale)
        let mut lang_picker = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(6.0))
            .bg(theme::hex(pal.fill_hover));
        for lang in i18n::Lang::ALL {
            let on = i18n::lang() == lang;
            lang_picker = lang_picker.child(
                div()
                    .id(SharedString::from(format!("set-lang-{}", lang.code())))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                    .bg(if on {
                        theme::hex(pal.bg_elevated)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .child(lang.label())
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.set_language(lang, window, cx)),
                    ),
            );
        }
        appearance.push((
            "界面语言 language language 文".into(),
            settings_row(
                pal,
                i18n::t("settings.language"),
                Some(i18n::t("settings.language.desc").into()),
                lang_picker.into_any_element(),
            ),
        ));
        let typography: Vec<(String, AnyElement)> = vec![
            (
                "界面字号 字号 font size".into(),
                settings_row(
                    pal,
                    i18n::t("settings.ui_font_size"),
                    Some(i18n::t("settings.ui_font_size.desc").into()),
                    num_input(&ui_size_e, 120.0, "pt", pal),
                ),
            ),
            (
                "日志字号 字号 font size".into(),
                settings_row(
                    pal,
                    i18n::t("settings.log_font_size"),
                    Some(i18n::t("settings.log_font_size.desc").into()),
                    num_input(&log_size_e, 120.0, "pt", pal),
                ),
            ),
            (
                "界面字体 字体 family".into(),
                settings_row(
                    pal,
                    i18n::t("settings.ui_font"),
                    Some(i18n::t("settings.ui_font.desc").into()),
                    text_input(&ui_fam_e, 220.0),
                ),
            ),
            (
                "日志字体 等宽 字体 family".into(),
                settings_row(
                    pal,
                    i18n::t("settings.log_font"),
                    Some(i18n::t("settings.log_font.desc").into()),
                    text_input(&log_fam_e, 220.0),
                ),
            ),
        ];

        // —— 颜色管理:两行表头(主题 / 日志级别 / 搜索高亮),每个主题一行 ——
        let cell_w = 108.0;
        let theme_w = 40.0;
        let col_gap = 5.0;
        let levels_w = cell_w * LEVEL_COUNT as f32 + col_gap * (LEVEL_COUNT as f32 - 1.0);
        let head1 = div()
            .flex()
            .items_center()
            .gap(px(col_gap))
            .child(
                div()
                    .w(px(theme_w))
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("settings.theme")),
            )
            .child(
                div()
                    .w(px(levels_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.5)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("settings.level_colors")),
            )
            .child(
                div()
                    .w(px(cell_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.5)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("settings.search_highlight")),
            );
        let mut head2 = div()
            .flex()
            .items_center()
            .gap(px(col_gap))
            .child(div().w(px(theme_w)));
        for i in 0..LEVEL_COUNT {
            head2 = head2.child(
                div()
                    .w(px(cell_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.0)))
                    .text_color(theme::hex(&lvl_colors[i]))
                    .child(names[i].clone()),
            );
        }
        head2 = head2.child(
            div()
                .w(px(cell_w))
                .flex()
                .justify_center()
                .text_size(px(theme::scaled(10.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("settings.background")),
        );
        let mut body = div().flex().flex_col().gap(px(4.0));
        for light_row in [false, true] {
            let (picks, inputs) = if light_row {
                (&pick_light, &color_light)
            } else {
                (&pick_dark, &color_dark)
            };
            let (hp, he) = if light_row {
                (&pick_hl_light, &hl_light_e)
            } else {
                (&pick_hl_dark, &hl_dark_e)
            };
            let mut row = div().flex().items_center().gap(px(col_gap)).child(
                div()
                    .w(px(theme_w))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text1))
                    .child(if light_row {
                        i18n::t("theme.light")
                    } else {
                        i18n::t("theme.dark")
                    }),
            );
            for i in 0..LEVEL_COUNT {
                row = row.child(color_cell(&picks[i], &inputs[i], cell_w));
            }
            row = row.child(color_cell(hp, he, cell_w));
            body = body.child(row);
        }
        let color_rows: Vec<(String, AnyElement)> = vec![(
            "颜色管理 颜色 日志级别 搜索高亮 高亮 暗色 亮色 hex".into(),
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(16.0))
                        .py(px(10.0))
                        .child(head1)
                        .child(head2)
                        .child(div().h(px(1.0)).my(px(2.0)).bg(theme::hex(pal.split)))
                        .child(body),
                )
                .child(
                    div()
                        .px(px(16.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(theme::hex(pal.split))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("settings.level_colors.desc")),
                )
                .into_any_element(),
        )];

        // —— 日志与性能 ——
        let load: Vec<(String, AnyElement)> = vec![
            (
                "轮询间隔 poll ms".into(),
                settings_row(
                    pal,
                    i18n::t("settings.poll_interval"),
                    Some(i18n::t("settings.poll_interval.desc").into()),
                    num_input(&poll_e, 134.0, "ms", pal),
                ),
            ),
            (
                "初始加载 initial mb".into(),
                settings_row(
                    pal,
                    i18n::t("settings.initial_load"),
                    Some(i18n::t("settings.initial_load.desc").into()),
                    num_input(&init_e, 134.0, "MB", pal),
                ),
            ),
            (
                "尾部加载上限 tail mb".into(),
                settings_row(
                    pal,
                    i18n::t("settings.tail_limit"),
                    Some(i18n::t("settings.tail_limit.desc").into()),
                    num_input(&tail_e, 134.0, "MB", pal),
                ),
            ),
        ];
        let memory: Vec<(String, AnyElement)> = vec![
            (
                "行数上限 max lines 内存".into(),
                settings_row(
                    pal,
                    i18n::t("settings.max_lines"),
                    Some(i18n::t("settings.max_lines.desc").into()),
                    num_input(&max_e, 154.0, i18n::t("unit.lines"), pal),
                ),
            ),
            (
                "字节预算 max mb 内存".into(),
                settings_row(
                    pal,
                    i18n::t("settings.max_mb"),
                    Some(i18n::t("settings.max_mb.desc").into()),
                    num_input(&maxmb_e, 134.0, "MB", pal),
                ),
            ),
        ];

        // —— 分析配置(搜索时的条目)——
        let mut cfg_entries: Vec<(String, AnyElement)> = Vec::new();
        for (i, (name, built_in, enabled, rules_n)) in configs.iter().enumerate() {
            let open = div()
                .id(SharedString::from(format!("cfg-open-{i}")))
                .cursor(CursorStyle::PointingHand)
                .px(px(12.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(theme::hex(pal.border))
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text1))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("common.edit"))
                .on_click(cx.listener(move |v, _e, window, cx| v.open_config_page(i, window, cx)))
                .into_any_element();
            let meta = i18n::tnf(
                *rules_n as u64,
                "configs.summary",
                &[
                    (
                        "status",
                        if *enabled {
                            i18n::t("common.enabled").to_string()
                        } else {
                            i18n::t("common.disabled").to_string()
                        },
                    ),
                    ("n", rules_n.to_string()),
                    (
                        "suffix",
                        if *built_in {
                            i18n::t("configs.builtin_marker_alt").to_string()
                        } else {
                            String::new()
                        },
                    ),
                ],
            );
            cfg_entries.push((
                format!("{name} 配置 分析规则 正则"),
                settings_row(pal, name.clone(), Some(meta.into()), open),
            ));
        }

        // 配置导入 / 导出(导入为整体替换;导出同格式的 JSON)
        let cfg_notice = d.cfg_notice.clone();
        let mut cfg_act = div().flex().items_center().gap(px(8.0));
        cfg_act = cfg_act
            .child(
                host_btn(
                    "cfg-import".into(),
                    i18n::t("configs.import_json"),
                    false,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.import_configs(cx))),
            )
            .child(
                host_btn(
                    "cfg-export".into(),
                    i18n::t("configs.export_json"),
                    false,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.export_configs(cx))),
            );
        if let Some(n) = cfg_notice {
            cfg_act = cfg_act.child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(n),
            );
        }
        cfg_entries.push((
            "配置 导入 导出 json 备份 恢复".into(),
            settings_row(
                pal,
                i18n::t("settings.config_io"),
                Some(i18n::t("settings.config_io.desc").into()),
                cfg_act.into_any_element(),
            ),
        ));
        (typography, color_rows, load, memory, cfg_entries)

}