// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! settings_panel 相关

use super::*;

impl AppView {
    /// 设置面板(VS Code 式双栏):左侧分类 + 搜索,右侧分组设置项;改动即时生效
    pub(super) fn render_settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        // 正则着色装饰是颜色快照:主题切换后按新配色重算一次
        if self.settings_panel.as_ref().and_then(|d| d.deco_light) != Some(light) {
            let (regex_inputs, ts_inputs): (
                Vec<Entity<TextareaState>>,
                Vec<Entity<TextareaState>>,
            ) = self
                .settings_panel
                .as_ref()
                .map(|d| {
                    (
                        d.rule_inputs.iter().map(|(re, _)| re.clone()).collect(),
                        d.ts_inputs.clone(),
                    )
                })
                .unwrap_or_default();
            for e in regex_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            for e in ts_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::chrono_decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            if let Some(d) = self.settings_panel.as_mut() {
                d.deco_light = Some(light);
            }
        }
        // 瀑布流:扩展列编辑器不依赖设置面板状态,先单独渲染,避免与 d 的可变借用冲突
        let columns_editor = self.render_columns_editor(pal, cx);
        let (Some(d), settings) = (self.settings_panel.as_mut(), &self.settings) else {
            return div().flex_1().min_h(px(0.0)).into_any_element();
        };

        let _tab_sel = d.tab.min(SETTINGS_PAGE_COUNT - 1);
        let sel = d.sel_config;
        // 正则代码框字体:优先用户设置的日志字体(本就用于取等宽),否则平台等宽字体
        let code_mono: SharedString = if settings.log_font_family.trim().is_empty() {
            theme::mono_family().into()
        } else {
            settings.log_font_family.clone().into()
        };
        let query = d.search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let saved_recent = d
            .saved_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let search_e = d.search.clone();
        let poll_e = d.poll_ms.clone();
        let max_e = d.max_lines.clone();
        let maxmb_e = d.max_mb.clone();
        let init_e = d.initial_mb.clone();
        let tail_e = d.tail_mb.clone();
        let ui_size_e = d.ui_font_size.clone();
        let log_size_e = d.log_font_size.clone();
        let (ui_fam_e, log_fam_e) = (d.ui_font_family.clone(), d.log_font_family.clone());
        let color_dark = d.color_dark.clone();
        let color_light = d.color_light.clone();
        let (hl_dark_e, hl_light_e) = (d.hl_dark.clone(), d.hl_light.clone());
        let pick_dark = d.pick_dark.clone();
        let pick_light = d.pick_light.clone();
        let (pick_hl_dark, pick_hl_light) = (d.pick_hl_dark.clone(), d.pick_hl_light.clone());
        let rule_inputs = d.rule_inputs.clone();

        let names = level_labels();
        let lvl_colors = settings.level_colors_hex(light);
        let show_ln = settings.show_line_numbers;
        let show_ts = settings.show_timestamps;
        let wrap_default = settings.wrap;
        let follow_level = settings.follow_prev_level;
        let fold_multi = settings.fold_multiline;
        let fold_n_e = d.fold_lines.clone();
        let csv_font_e = d.csv_font_size.clone();
        let csv_rows_e = d.csv_max_rows.clone();
        let csv_mb_e = d.csv_max_mb.clone();
        let configs: Vec<(String, bool, bool, usize)> = settings
            .configs
            .iter()
            .map(|c| (i18n::td(&c.name), c.built_in, c.enabled, c.rules.len()))
            .collect();
        let rules: Vec<(bool, u8)> = settings
            .configs
            .get(sel)
            .map(|c| c.rules.iter().map(|r| (r.auto, r.level)).collect())
            .unwrap_or_default();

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
        let ver_control = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font_family(about_mono)
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child(format!("{version} · {build}")),
            )
            .child(
                host_btn(
                    SharedString::from("about-copy"),
                    i18n::t("about.copy"),
                    false,
                    pal,
                )
                .on_click(cx.listener(move |v, e: &ClickEvent, _w, cx| {
                    // 报障时直接粘这一行:版本 + 构建 + 平台
                    let text = format!(
                        "{} {} ({build}), {}",
                        i18n::t("app.name"),
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::OS
                    );
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    v.show_toast(i18n::t("about.copied"), e.position(), cx);
                })),
            )
            .into_any_element();

        let license_control = host_btn(
            SharedString::from("about-license"),
            i18n::t("about.license.open"),
            false,
            pal,
        )
        .on_click(cx.listener(|_v, _e, _w, _cx| {
            let _ = open::that(format!("{REPO_URL}/blob/main/LICENSE"));
        }))
        .into_any_element();

        // 外链统一走系统默认程序(与日志内 URL 链接一致)
        let link_btn = |id: &'static str, url: String| -> AnyElement {
            host_btn(SharedString::from(id), i18n::t("common.open"), false, pal)
                .on_click(cx.listener(move |_v, _e, _w, _cx| {
                    let _ = open::that(&url);
                }))
                .into_any_element()
        };

        let update_control: AnyElement = match self.update_state.clone() {
            UpdateState::Idle => host_btn(
                SharedString::from("about-check"),
                i18n::t("about.update.action"),
                true,
                pal,
            )
            .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx)))
            .into_any_element(),
            UpdateState::Checking => div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("about.update.checking"))
                .into_any_element(),
            UpdateState::Latest(tag) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.success))
                        .child(i18n::tf("about.update.latest", &[("v", tag)])),
                )
                .child(
                    host_btn(
                        SharedString::from("about-recheck"),
                        i18n::t("about.update.retry"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx))),
                )
                .into_any_element(),
            UpdateState::Available(rel) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.success))
                        .child(i18n::tf(
                            "about.update.available",
                            &[("v", rel.tag.clone())],
                        )),
                )
                .child(
                    host_btn(
                        SharedString::from("about-download"),
                        i18n::t("about.update.open"),
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |_v, _e, _w, _cx| {
                        let _ = open::that(&rel.url);
                    })),
                )
                .into_any_element(),
            UpdateState::Failed(err) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .max_w(px(360.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(i18n::tf("about.update.failed", &[("e", err)])),
                )
                .child(
                    host_btn(
                        SharedString::from("about-retry"),
                        i18n::t("about.update.retry"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx))),
                )
                .into_any_element(),
        };

        // 行标题同时作为设置搜索的命中文本
        let row = |title: &'static str, desc: &'static str, control: AnyElement| {
            (
                title.to_string(),
                settings_row(pal, title, Some(desc.into()), control),
            )
        };
        let about_rows: Vec<(String, AnyElement)> = vec![
            row(
                i18n::t("about.memory"),
                i18n::t("about.memory.desc"),
                div()
                    .font_family(about_mono)
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child({
                        let data = self
                            .tabs
                            .iter()
                            .map(|t| t.store.heap_bytes())
                            .sum::<usize>() as u64;
                        match rss_bytes() {
                            // 平台读不出 RSS(Windows):只显示日志数据
                            0 => {
                                format!("{} {}", i18n::t("about.memory.data"), format_memory(data))
                            }
                            rss => format!(
                                "{} · {} {}",
                                format_memory(rss),
                                i18n::t("about.memory.data"),
                                format_memory(data)
                            ),
                        }
                    })
                    .into_any_element(),
            ),
            row(
                i18n::t("about.license"),
                i18n::t("about.license.desc"),
                license_control,
            ),
        ];
        let link_rows: Vec<(String, AnyElement)> = vec![
            row(
                i18n::t("about.repo"),
                i18n::t("about.repo.desc"),
                link_btn("about-link-repo", REPO_URL.to_string()),
            ),
            row(
                i18n::t("about.issues"),
                i18n::t("about.issues.desc"),
                link_btn("about-link-issues", format!("{REPO_URL}/issues")),
            ),
            row(
                i18n::t("about.changelog"),
                i18n::t("about.changelog.desc"),
                link_btn(
                    "about-link-changelog",
                    format!("{REPO_URL}/blob/main/CHANGELOG.md"),
                ),
            ),
        ];

        // GitHub 图标入口:项目链接分组右上角(ionicons logo-github 单色化)
        let github_action = Some(
            panel_icon_btn(
                "about-github",
                "icons/github.svg",
                SharedString::from(i18n::t("about.repo.tip")),
                pal,
            )
            .on_click(cx.listener(|_v, _e, _w, _cx| {
                let _ = open::that(REPO_URL);
            }))
            .into_any_element(),
        );

        // 开源组件:只列直接依赖,版本号与传递依赖见 THIRD_PARTY_LICENSES.md
        const OSS: &[(&str, &str)] = &[
            ("gpui-kit / GPUI", "Apache-2.0"),
            ("ssh2 / libssh2", "MIT OR Apache-2.0 · BSD-3-Clause"),
            ("reqwest / rustls", "MIT OR Apache-2.0 · Apache-2.0 OR ISC"),
            ("keyring", "MIT OR Apache-2.0"),
            ("ropey", "MIT OR Apache-2.0"),
            ("regex", "MIT OR Apache-2.0"),
            ("serde / serde_json", "MIT OR Apache-2.0"),
            ("chrono", "MIT OR Apache-2.0"),
            ("sha2 / base64", "MIT OR Apache-2.0"),
            ("crossbeam-channel", "MIT OR Apache-2.0"),
            ("dirs / open / anyhow", "MIT OR Apache-2.0 · MIT"),
            ("toml", "MIT OR Apache-2.0"),
            ("Ionicons 5.0.0", "MIT"),
        ];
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

        // —— 分组数据:按分类/分组组织,搜索时跨分类过滤 ——
        type SettingsGroup = (
            usize,
            &'static str,
            Vec<(String, AnyElement)>,
            Option<AnyElement>,
        );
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
        let mut field_rows: Vec<AnyElement> = Vec::new();
        let mut resolve_rows: Vec<AnyElement> = Vec::new();
        let mut cfg_chips: Vec<AnyElement> = Vec::new();
        let p_cols: Vec<String> = d.p_cols.clone();
        let p_maps: Vec<PresetMapEdit> = d.p_maps.clone();
        if preset_edit_sel.is_some() {
            // 外层 d 即 settings_panel,不再重复借用
            {
                for (fi, f) in d.p_fields.iter().enumerate() {
                    field_rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(text_input(&f.key, 72.0))
                                    .child(text_input(&f.label, 100.0))
                                    .child(text_input(&f.default, 100.0))
                                    .child(text_input(&f.placeholder, 100.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-opt-{fi}")),
                                            f.optional,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_optional(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        panel_icon_btn(
                                            SharedString::from(format!("pf-del-{fi}")),
                                            "icons/delete.svg",
                                            SharedString::from(i18n::t("common.delete")),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_remove(fi, cx)
                                            }),
                                        ),
                                    ),
                            )
                            // 候选命令:打开字段时执行它列出可选值(一行一个参数);前缀用来剥掉工具自带的行首标记
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .w(px(52.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.suggest")),
                                    )
                                    .child(
                                        div()
                                            .w(px(220.0))
                                            .child(Textarea::new(&f.suggest_argv).small().w_full()),
                                    )
                                    .child(
                                        div()
                                            .w(px(28.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.prefix")),
                                    )
                                    .child(text_input(&f.strip_prefix, 56.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-multi-{fi}")),
                                            f.multi,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_multi(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.multi")),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                for (ri, r) in d.p_resolve.iter().enumerate() {
                    resolve_rows.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(text_input(&r.key, 72.0))
                            .child(
                                div()
                                    .w(px(300.0))
                                    .child(Textarea::new(&r.argv).small().w_full())
                                    .into_any_element(),
                            )
                            .child(
                                panel_icon_btn(
                                    SharedString::from(format!("prm-del-{ri}")),
                                    "icons/delete.svg",
                                    SharedString::from(i18n::t("common.delete")),
                                    pal,
                                )
                                .on_click(
                                    cx.listener(move |v, _e, _w, cx| {
                                        v.preset_resolve_remove(ri, cx)
                                    }),
                                ),
                            )
                            .into_any_element(),
                    );
                }
            }
            let sel = d.p_level_cfg.clone();
            let mut items: Vec<(Option<String>, String)> =
                vec![(None, i18n::t("presets.level_cfg.none").to_string())];
            for c in &self.settings.configs {
                items.push((Some(c.id.clone()), c.name.clone()));
            }
            for (ci, (id, name)) in items.into_iter().enumerate() {
                let on = sel == id;
                let pick = id.clone();
                cfg_chips.push(
                    div()
                        .id(SharedString::from(format!("pcfg-{ci}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(if on {
                            theme::hexa(pal.primary, 0.12)
                        } else {
                            theme::hex(pal.fill)
                        })
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(if on { pal.primary } else { pal.text2 }))
                        .child(SharedString::from(name))
                        .on_click(cx.listener(move |v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_level_cfg = pick.clone();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        // 编辑卡与列表块分开渲染:两块各自限高、各自滚动
        let mut preset_editor: Option<AnyElement> = None;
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
        let mut page = div()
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
        let mut child_ix = 0usize;
        let mut any_section = false;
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

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            // overflow_hidden 是让 flex item 收缩到容器高度的前提:否则自动最小尺寸=内容尺寸,
            // 滚动的 page 会被撑到内容高度,max_offset 恒为 0,滚轮无效
            .overflow_hidden()
            .bg(theme::hex(pal.bg_layout))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .overflow_hidden()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(page_head)
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
