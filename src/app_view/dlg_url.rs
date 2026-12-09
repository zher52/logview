// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! URL 对话框渲染

use super::*;

impl AppView {
    /// URL(HTTP)输入弹窗
    pub(super) fn render_url_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Url(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let auth = f.auth;
        let remember = f.remember;
        let (url_e, user_e, pass_e, token_e, hname_e, hvalue_e) = (
            f.url.clone(),
            f.user.clone(),
            f.password.clone(),
            f.token.clone(),
            f.header_name.clone(),
            f.header_value.clone(),
        );

        fn label(text: &'static str, pal: &'static Palette) -> AnyElement {
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
                .into_any_element()
        }
        fn secret(e: &Entity<InputState>) -> AnyElement {
            div()
                .flex_1()
                .child(
                    Input::new(e)
                        .small()
                        .content_type(InputContentType::Password)
                        .mask_toggle(),
                )
                .into_any_element()
        }

        let mut rows: Vec<AnyElement> = vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label("URL", pal))
                .child(div().flex_1().child(Input::new(&url_e).small()))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth"), pal))
                .child(segmented(
                    cx,
                    "url-auth",
                    &[
                        i18n::t("common.none"),
                        "Basic",
                        "Bearer",
                        "API Key",
                        i18n::t("http.header.custom_short"),
                    ],
                    auth,
                    pal,
                    |v, i| v.url_set_auth(i),
                ))
                .into_any_element(),
        ];

        match auth {
            1 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("ssh.username"), pal))
                        .child(div().flex_1().child(Input::new(&user_e).small()))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("ssh.password"), pal))
                        .child(secret(&pass_e))
                        .into_any_element(),
                );
            }
            2 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label("Token", pal))
                        .child(secret(&token_e))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("http.auth.bearer_hint"))
                        .into_any_element(),
                );
            }
            3 | 4 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("http.header.name"), pal))
                        .child(div().flex_1().child(Input::new(&hname_e).small()))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("http.header.value_short"), pal))
                        .child(secret(&hvalue_e))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(if auth == 3 {
                            i18n::t("http.auth.api_key_hint")
                        } else {
                            i18n::t("http.header.hint")
                        })
                        .into_any_element(),
                );
            }
            _ => {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("http.auth.none_hint"))
                        .into_any_element(),
                );
            }
        }
        rows.push(
            div()
                .pl(px(96.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("http.auth.security_note"))
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.credentials"), pal))
                .child(segmented(
                    cx,
                    "url-remember",
                    &[
                        i18n::t("http.save_credentials"),
                        i18n::t("http.history_only"),
                    ],
                    if remember { 0 } else { 1 },
                    pal,
                    |v, i| v.url_set_remember(i == 0),
                ))
                .into_any_element(),
        );
        rows.push(
            div()
                .pl(px(96.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(if !remember {
                    i18n::t("http.history_only.desc")
                } else if secrets::available() {
                    i18n::t("http.save_credentials.desc")
                } else {
                    i18n::t("http.keychain_unavailable")
                })
                .into_any_element(),
        );
        if let Some(e) = err {
            rows.push(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
                    .into_any_element(),
            );
        }

        let header = dlg_header(
            i18n::t("dialog.open_url"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(rows);
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("url-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("url-ok", i18n::t("common.open"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.url_submit(cx))),
            );
        dlg_shell("dlg-url", header, body, footer, pal, ui_font)
    }
}
