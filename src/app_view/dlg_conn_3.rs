// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! dlg_conn 相关

use super::*;

impl AppView {
    /// 键盘交互询问弹层:每一项按服务器要求实时输入(非回显项掩码)
    pub(super) fn render_auth_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.auth_dialog.as_ref()?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0));
        body = body.child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(format!("{}@{}", f.user, f.host)),
        );
        if !f.title.trim().is_empty() {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(13.0)))
                    .child(f.title.clone()),
            );
        }
        if !f.instructions.trim().is_empty() {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(f.instructions.clone()),
            );
        }
        for (label, _echo, input) in &f.fields {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(label.clone()),
                    )
                    .child(div().flex_1().child(Input::new(input).small())),
            );
        }
        body = body.child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("ssh.auth.prompt_hint")),
        );
        let header = dlg_header(
            i18n::t("ssh.auth.prompt_title"),
            pal,
            cx.listener(|v, _e, _w, cx| v.auth_respond(false, cx)),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("auth-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.auth_respond(false, cx))),
            )
            .child(
                dlg_btn("auth-ok", i18n::t("ssh.auth.prompt_submit"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.auth_respond(true, cx))),
            );
        Some(dlg_shell_w(
            "dlg-auth", 520.0, header, body, footer, pal, ui_font,
        ))
    }
    /// 跳板机编辑弹层(叠加在 SSH 表单之上)
    pub(super) fn render_jump_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Dialog::Ssh(f) = &self.dialog else {
            return None;
        };
        let j = f.jump_form.as_ref()?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let auth = j.auth;
        let remember = j.remember;
        let err = j.err.clone();
        let servers = j.servers.clone();
        let (host_e, port_e, user_e, pass_e, key_e, phrase_e) = (
            j.host.clone(),
            j.port.clone(),
            j.user.clone(),
            j.password.clone(),
            j.key_path.clone(),
            j.passphrase.clone(),
        );
        let label = |text: &'static str| {
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0));
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.server")))
                .child(div().flex_1().child(Input::new(&host_e).small()))
                .child(
                    div()
                        .w(px(40.0))
                        .text_right()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.port")),
                )
                .child(div().w(px(90.0)).child(Input::new(&port_e).small())),
        );
        if !servers.is_empty() {
            let mut picks = div().flex().flex_wrap().gap(px(4.0)).pl(px(96.0));
            for (i, (h, p, u)) in servers.iter().take(6).enumerate() {
                picks = picks.child(
                    div()
                        .id(SharedString::from(format!("jump-srv-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .text_size(px(theme::scaled(11.0)))
                        .child(format!("{u}@{h}:{p}"))
                        .on_click(cx.listener(move |v, _e, w, cx| v.ssh_jump_pick(i, w, cx))),
                );
            }
            body = body.child(picks);
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.username")))
                .child(div().flex_1().child(Input::new(&user_e).small())),
        );
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth")))
                .child(segmented(
                    cx,
                    "jump-auth",
                    &[
                        i18n::t("ssh.auth.password"),
                        i18n::t("ssh.auth.keyboard"),
                        i18n::t("ssh.auth.key"),
                        "Agent",
                        i18n::t("ssh.auth.auto"),
                    ],
                    auth,
                    pal,
                    |v, i| v.ssh_jump_set_auth(i),
                )),
        );
        if auth == 0 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.password")))
                    .child(
                        div().flex_1().child(
                            Input::new(&pass_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    ),
            );
        }
        if auth == 2 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.path")))
                    .child(div().flex_1().child(Input::new(&key_e).small())),
            );
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.passphrase")))
                    .child(
                        div().flex_1().child(
                            Input::new(&phrase_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    ),
            );
        }
        if auth == 1 || auth == 3 || auth == 4 {
            let hint = if auth == 1 {
                i18n::t("ssh.auth.keyboard_hint")
            } else if auth == 4 {
                i18n::t("ssh.auth.auto_hint")
            } else {
                i18n::t("ssh.auth.agent_hint")
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(hint),
                    ),
            );
        }
        if auth != 1 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        switch_el("jump-remember", remember, pal)
                            .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_jump_toggle_remember())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("ssh.remember.keychain")),
                    ),
            );
        }
        if let Some(e) = err {
            body = body.child(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }
        let header = dlg_header(
            i18n::t("ssh.proxy.jump_title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.ssh_jump_cancel()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("jump-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_jump_cancel())),
            )
            .child(
                dlg_btn("jump-save", i18n::t("common.save"), true, pal)
                    .on_click(cx.listener(|v, _e, w, cx| v.ssh_jump_save(w, cx))),
            );
        Some(dlg_shell_w(
            "dlg-jump", 580.0, header, body, footer, pal, ui_font,
        ))
    }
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
