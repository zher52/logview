// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:ver_control

{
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
        (ver_control, update_control, row, about_rows, link_rows, github_action)

}