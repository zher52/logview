// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令与跳板机对话框渲染

use super::*;

impl AppView {
    /// 本机命令弹窗
    pub(super) fn render_cmd_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Cmd(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let mut fields_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(command_field_rows(
                cx,
                &self.settings.command_presets,
                true,
                &f.fields,
                pal,
                i18n::t("command.local_shell_hint"),
                |v| v.cmd_toggle_restart(),
            ));
        if let Some(e) = err {
            fields_col = fields_col.child(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }

        let header = dlg_header(
            i18n::t("command.run"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        // 左列预设选择器 + 右列字段表单
        let body = div()
            .flex()
            .child(preset_picker(
                cx,
                &self.settings.command_presets,
                true,
                &f.fields,
                pal,
                |v, id, w, cx| v.cmd_set_preset(id, w, cx),
            ))
            .child(fields_col);
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("cmd-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("cmd-ok", i18n::t("common.run"), true, pal)
                    .on_click(cx.listener(|v, _e, w, cx| v.cmd_submit(w, cx))),
            );
        dlg_shell_w("dlg-cmd", 720.0, header, body, footer, pal, ui_font)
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
}
