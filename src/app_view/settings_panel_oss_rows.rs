// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:oss_rows

{
let mut oss_rows: Vec<(String, AnyElement)> = OSS
            .iter()
            .map(|(name, lic)| {
                (
                    (*name).to_string(),
                    settings_row(pal, *name, Some((*lic).into()), div().into_any_element()),
                )
            })
            .collect();
        oss_rows.push(row(
            i18n::t("about.oss.full"),
            i18n::t("about.oss.full.desc"),
            host_btn(
                SharedString::from("about-oss"),
                i18n::t("common.open"),
                false,
                pal,
            )
            .on_click(cx.listener(|_v, _e, _w, _cx| {
                let _ = open::that(format!("{REPO_URL}/blob/main/THIRD_PARTY_LICENSES.md"));
            }))
            .into_any_element(),
        ));
        // —— 命令查找目录:本机命令解析的第一层(优先于进程 PATH 与登录 shell PATH) ——
        let mut path_rows: Vec<(String, AnyElement)> = Vec::new();
        if settings.command_path_dirs.is_empty() {
            path_rows.push((
                i18n::t("settings.command_paths.empty").to_string(),
                settings_row(
                    pal,
                    i18n::t("settings.command_paths.empty"),
                    Some(i18n::t("settings.command_paths.desc").into()),
                    host_btn(
                        SharedString::from("cmd-path-add"),
                        i18n::t("settings.command_paths.add"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.command_path_add(cx)))
                    .into_any_element(),
                ),
            ));
        } else {
            for (i, dir) in settings.command_path_dirs.iter().enumerate() {
                let control = panel_icon_btn(
                    SharedString::from(format!("cmd-path-del-{i}")),
                    "icons/delete.svg",
                    SharedString::from(i18n::t("settings.command_paths.remove")),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, cx| v.command_path_remove(i, cx)))
                .into_any_element();
                path_rows.push((dir.clone(), settings_row(pal, dir.as_str(), None, control)));
            }
            path_rows.push((
                i18n::t("settings.command_paths.add").to_string(),
                settings_row(
                    pal,
                    i18n::t("settings.command_paths.add"),
                    Some(i18n::t("settings.command_paths.desc").into()),
                    host_btn(
                        SharedString::from("cmd-path-add"),
                        i18n::t("settings.command_paths.add"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.command_path_add(cx)))
                    .into_any_element(),
                ),
            ));
        }

        // —— CSV/TSV 显示参数:只作新文档默认值,不影响已打开文档与日志视图 ——
        let mut csv_cfg: Vec<(String, AnyElement)> = Vec::new();
        {
            // 分隔符:auto 表示按内容探测
            let cur_delim = csv::Delimiter::parse(&settings.csv.delimiter);
            let mut delim_row = div().flex().items_center().gap(px(6.0));
            let mut opts: Vec<(&'static str, &'static str, bool)> = vec![(
                "csv-delim-auto",
                i18n::t("csv.delimiter.auto"),
                cur_delim.is_none(),
            )];
            for d in csv::Delimiter::ALL {
                opts.push((
                    match d {
                        csv::Delimiter::Comma => "csv-delim-comma",
                        csv::Delimiter::Tab => "csv-delim-tab",
                        csv::Delimiter::Semicolon => "csv-delim-semicolon",
                        csv::Delimiter::Pipe => "csv-delim-pipe",
                    },
                    d.label(),
                    cur_delim == Some(d),
                ));
            }
            for (id, label, active) in opts {
                let key = if id == "csv-delim-auto" {
                    "auto".to_string()
                } else {
                    label.to_string()
                };
                delim_row = delim_row.child(
                    host_btn(SharedString::from(id), label, active, pal).on_click(cx.listener(
                        move |v, _e, _w, cx| {
                            v.set_csv_delimiter(&key, cx);
                        },
                    )),
                );
            }
            csv_cfg.push((
                "默认分隔符 逗号 制表符 分号 竖线 csv delimiter".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.delimiter"),
                    Some(i18n::t("settings.csv.delimiter.desc").into()),
                    delim_row.into_any_element(),
                ),
            ));
            // 表头策略
            let cur_hdr = csv::HeaderMode::parse(&settings.csv.header);
            let mut hdr_row = div().flex().items_center().gap(px(6.0));
            for (id, label, mode) in [
                (
                    "csv-hdr-auto",
                    i18n::t("csv.header.auto"),
                    csv::HeaderMode::Auto,
                ),
                (
                    "csv-hdr-always",
                    i18n::t("csv.header.always"),
                    csv::HeaderMode::Always,
                ),
                (
                    "csv-hdr-never",
                    i18n::t("csv.header.never"),
                    csv::HeaderMode::Never,
                ),
            ] {
                let key = mode.key().to_string();
                hdr_row = hdr_row.child(
                    host_btn(SharedString::from(id), label, cur_hdr == mode, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| {
                            v.set_csv_header(&key, cx);
                        }),
                    ),
                );
            }
            csv_cfg.push((
                "默认表头 首行 总是 从不 csv header".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.header"),
                    Some(i18n::t("settings.csv.header.desc").into()),
                    hdr_row.into_any_element(),
                ),
            ));
            csv_cfg.push((
                "表格字号 字体 csv font".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.font"),
                    Some(i18n::t("settings.csv.font.desc").into()),
                    num_input(&csv_font_e, 100.0, "pt", pal),
                ),
            ));
            csv_cfg.push((
                "单元格自动换行 换行 csv wrap".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.wrap"),
                    Some(i18n::t("settings.csv.wrap.desc").into()),
                    switch_el("csv-set-wrap", settings.csv.wrap, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_csv_wrap(cx)))
                        .into_any_element(),
                ),
            ));
            csv_cfg.push((
                "显示行号列 行号 csv row numbers".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.row_numbers"),
                    Some(i18n::t("settings.csv.row_numbers.desc").into()),
                    switch_el("csv-set-rownum", settings.csv.show_row_numbers, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_csv_row_numbers(cx)))
                        .into_any_element(),
                ),
            ));
            csv_cfg.push((
                "行数上限 max rows csv 截断".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.max_rows"),
                    Some(i18n::t("settings.csv.max_rows.desc").into()),
                    num_input(&csv_rows_e, 154.0, i18n::t("unit.lines"), pal),
                ),
            ));
            csv_cfg.push((
                "字节上限 max mb csv 截断".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.max_mb"),
                    Some(i18n::t("settings.csv.max_mb.desc").into()),
                    num_input(&csv_mb_e, 134.0, "MB", pal),
                ),
            ));
            csv_cfg.push((
                "恢复默认 csv 重置".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.reset"),
                    Some(i18n::t("settings.csv.reset.desc").into()),
                    host_btn(
                        SharedString::from("csv-set-reset"),
                        i18n::t("settings.csv.reset"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.reset_csv_settings(w, cx)))
                    .into_any_element(),
                ),
            ));
        }
        (oss_rows, path_rows, csv_cfg)

}