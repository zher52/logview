// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:host_actions

{
// —— 连接:已保存的 SSH 主机(增删改;只存连接目标,不含凭据) ——
        let hosts: Vec<(String, String, u16, String)> = settings
            .ssh_hosts
            .iter()
            .map(|h| (h.name.clone(), h.host.clone(), h.port, h.user.clone()))
            .collect();
        let host_edit = d.host_edit;
        let host_err = d.host_err.clone();
        let host_notice = d.host_notice.clone();
        let (hn_e, hh_e, hp_e, hu_e, hk_e, hx_e) = (
            d.h_name.clone(),
            d.h_host.clone(),
            d.h_port.clone(),
            d.h_user.clone(),
            d.h_key.clone(),
            d.h_proxy.clone(),
        );
        let mut host_rows: Vec<AnyElement> = Vec::new();
        if hosts.is_empty() {
            host_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.empty"))
                    .into_any_element(),
            );
        }
        for (i, (name, host, port, user)) in hosts.iter().enumerate() {
            let addr = format!("{user}@{host}:{port}");
            let title = if name.trim().is_empty() {
                addr
            } else {
                format!("{} · {addr}", name.trim())
            };
            let mut row = div()
                .id(SharedString::from(format!("set-host-{i}")))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(8.0));
            if host_edit == Some(HostEdit::Existing(i)) {
                row = row.bg(theme::hex(pal.fill));
            }
            host_rows.push(
                row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(theme::scaled(13.0)))
                                .text_color(theme::hex(pal.text1))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::tf(
                                    "ssh.host.user",
                                    &[
                                        ("host", host.to_string()),
                                        ("port", port.to_string()),
                                        ("user", user.to_string()),
                                    ],
                                )),
                        ),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("set-host-edit-{i}")),
                        "icons/edit-outline.svg",
                        SharedString::from(i18n::t("ssh.hosts.edit.tip")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| {
                        v.host_begin_edit(i, w, cx);
                        cx.notify();
                    })),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("set-host-del-{i}")),
                        "icons/delete.svg",
                        SharedString::from(i18n::t("ssh.hosts.delete.tip")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.host_delete(i, cx))),
                )
                .into_any_element(),
            );
        }
        if !hosts.is_empty() {
            host_rows.push(
                div()
                    .px(px(16.0))
                    .pb(px(4.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.delete_note"))
                    .into_any_element(),
            );
        }
        // 三个主机动作放在区块标题栏右上角:图标 + 悬停提示;编辑中暂时收起,避免与表单操作冲突
        let host_actions: Option<AnyElement> = if host_edit.is_none() {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "set-host-add",
                            "icons/host-add.svg",
                            SharedString::from(i18n::t("ssh.hosts.add.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| {
                            v.host_begin_new(w, cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        panel_icon_btn(
                            "set-host-import",
                            "icons/host-import-recent.svg",
                            SharedString::from(i18n::t("ssh.hosts.import_recent.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.host_import_recents(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "set-host-import-ssh",
                            "icons/host-import-ssh.svg",
                            SharedString::from(i18n::t("ssh.hosts.import_ssh_config.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.host_import_ssh_config(cx))),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        match host_edit {
            None => {}
            Some(ed) => {
                let mut ed_box = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .bg(theme::hex(pal.fill))
                    .border_t_1()
                    .border_color(theme::hex(pal.split))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text2))
                            .child(if ed == HostEdit::New {
                                i18n::t("ssh.hosts.add_short")
                            } else {
                                i18n::t("ssh.hosts.edit")
                            }),
                    )
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.hosts.note"),
                        Some(i18n::t("ssh.hosts.note_placeholder").into()),
                        text_input(&hn_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.host"),
                        None,
                        text_input(&hh_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.port"),
                        None,
                        number_field(&hp_e, 96.0, false),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.username"),
                        None,
                        text_input(&hu_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.key.path"),
                        Some(i18n::t("ssh.key.path_placeholder").into()),
                        text_input(&hk_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.proxy"),
                        Some(i18n::t("ssh.proxy.settings_placeholder").into()),
                        text_input(&hx_e, 220.0),
                    ));
                if let Some(e) = host_err {
                    ed_box = ed_box.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.error))
                            .child(e),
                    );
                }
                host_rows.push(
                    ed_box
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(
                                    host_btn(
                                        "set-host-save".into(),
                                        i18n::t("common.save"),
                                        true,
                                        pal,
                                    )
                                    .on_click(cx.listener(|v, _e, _w, cx| v.host_save(cx))),
                                )
                                .child(
                                    host_btn(
                                        "set-host-cancel".into(),
                                        i18n::t("common.cancel"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(|v, _e, _w, cx| v.host_edit_cancel(cx))),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        let host_entries: Vec<(String, AnyElement)> = vec![(
            "已保存的 ssh 主机 服务器 连接 账号 删除 新增 导入 config".into(),
            div()
                .flex()
                .flex_col()
                .children(host_rows)
                .children(host_notice.map(|n| {
                    div()
                        .px(px(16.0))
                        .pb(px(10.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text2))
                        .child(n)
                        .into_any_element()
                }))
                .into_any_element(),
        )];

        // —— 连接:已保存 URL 凭据(系统钥匙串里 remembered 的 HTTP 条目) ——
        let url_cred_notice = d.url_cred_notice.clone();
        let url_creds: Vec<(String, String, String, String)> = {
            let mut out: Vec<(String, String, String, String)> = Vec::new();
            for r in &settings.recents {
                if !r.remembered {
                    continue;
                }
                let SourceParams::Http {
                    url,
                    auth,
                    user,
                    header_name,
                    ..
                } = &r.params
                else {
                    continue;
                };
                let Some(key) = secrets::key_of(&r.params) else {
                    continue;
                };
                if out.iter().any(|(k, ..)| k == &key) {
                    continue;
                }
                let principal = match auth {
                    crate::source::HttpAuthKind::Basic => user.clone().unwrap_or_default(),
                    crate::source::HttpAuthKind::ApiKey | crate::source::HttpAuthKind::Header => {
                        header_name.clone().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                out.push((
                    key,
                    url.clone(),
                    http_auth_label(*auth).to_string(),
                    principal,
                ));
            }
            out
        };
        let mut url_cred_rows: Vec<AnyElement> = Vec::new();
        if url_creds.is_empty() {
            url_cred_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("http.creds.empty"))
                    .into_any_element(),
            );
        }
        for (i, (key, url, kind, principal)) in url_creds.iter().enumerate() {
            let sub = if principal.is_empty() {
                kind.clone()
            } else {
                format!("{kind} · {principal}")
            };
            let del_key = key.clone();
            url_cred_rows.push(
                div()
                    .id(SharedString::from(format!("set-urlcred-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(theme::scaled(13.0)))
                                    .text_color(theme::hex(pal.text1))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(url.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .text_color(theme::hex(pal.text3))
                                    .child(sub),
                            ),
                    )
                    .child(
                        host_btn(
                            SharedString::from(format!("set-urlcred-del-{i}")),
                            i18n::t("common.delete"),
                            false,
                            pal,
                        )
                        .on_click(
                            cx.listener(move |v, _e, _w, cx| {
                                v.url_cred_delete(del_key.clone(), cx)
                            }),
                        ),
                    )
                    .into_any_element(),
            );
        }
        if let Some(n) = url_cred_notice {
            url_cred_rows.push(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::td(&n))
                    .into_any_element(),
            );
        }
        let url_cred_entries: Vec<(String, AnyElement)> = vec![(
            "url 凭据 http basic bearer token api key 钥匙串 密码 删除".into(),
            div()
                .flex()
                .flex_col()
                .children(url_cred_rows)
                .into_any_element(),
        )];

        // —— 连接:最近打开的行为 ——
        let rl_e = d.recents_limit.clone();
        let purge_creds = settings.recents_purge_creds;
        let recents_cfg: Vec<(String, AnyElement)> = vec![
            (
                "最近打开记录保存条数 条数 上限 history limit".into(),
                settings_row(
                    pal,
                    i18n::t("settings.recents_limit"),
                    Some(i18n::t("settings.recents_limit.desc").into()),
                    num_input(&rl_e, 120.0, i18n::t("unit.items"), pal),
                ),
            ),
            (
                "删除 url 最近打开记录时清除凭据 钥匙串 keychain 密码 token".into(),
                settings_row(
                    pal,
                    i18n::t("settings.recents_purge"),
                    Some(i18n::t("settings.recents_purge.desc").into()),
                    switch_el("set-recents-purge", purge_creds, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_recents_purge(cx)))
                        .into_any_element(),
                ),
            ),
        ];

        // —— 外观与显示 ——
        let mut appearance: Vec<(String, AnyElement)> = vec![(
            "显示行号 行号 line numbers".into(),
            settings_row(
                pal,
                i18n::t("settings.line_numbers"),
                Some(i18n::t("settings.line_numbers.desc").into()),
                switch_el("set-ln", show_ln, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_show_line_numbers(cx)))
                    .into_any_element(),
            ),
        )];
        appearance.push((
            "显示时间戳 时间戳 timestamp time 输出时间".into(),
            settings_row(
                pal,
                i18n::t("settings.timestamps"),
                Some(i18n::t("settings.timestamps.desc").into()),
                switch_el("set-ts", show_ts, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_show_timestamps(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "默认表格视图 表格 table 列 lines".into(),
            settings_row(
                pal,
                i18n::t("settings.table_view"),
                Some(i18n::t("settings.table_view.desc").into()),
                switch_el("set-table", settings.table_view, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_table_default(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "日期推算 推算 补齐 缺日期 缺年 syslog".into(),
            settings_row(
                pal,
                i18n::t("settings.infer_dates"),
                Some(i18n::t("settings.infer_dates.desc").into()),
                switch_el("set-infer-dates", settings.infer_dates, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_infer_dates(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "默认自动换行 换行 wrap".into(),
            settings_row(
                pal,
                i18n::t("settings.wrap_default"),
                Some(i18n::t("settings.wrap_default.desc").into()),
                switch_el("set-wrap", wrap_default, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_wrap_default(cx)))
                    .into_any_element(),
            ),
        ));
        (host_actions, host_entries, url_cred_entries, recents_cfg, appearance)

}