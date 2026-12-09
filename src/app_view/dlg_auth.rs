// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 认证与主机指纹对话框渲染

use super::*;

impl AppView {
    /// 首次连接未知主机:展示指纹,用户可选择仅本次信任或写入 known_hosts
    pub(super) fn render_host_key_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::HostKey(f) = &self.dialog else {
            return div().into_any_element();
        };
        let host = format!("{}:{}", f.info.host, f.info.port);
        let algo = f.info.algo.clone();
        let fp = f.info.fingerprint.clone();
        let field = |k: &'static str, v: String, mono: bool| {
            let mut val = div()
                .text_size(px(theme::scaled(12.5)))
                .text_color(theme::hex(pal.text1));
            if mono {
                val = val.font_family(theme::mono_family());
            }
            div()
                .flex()
                .gap(px(10.0))
                .items_start()
                .child(
                    div()
                        .w(px(52.0))
                        .flex_none()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(k),
                )
                .child(val.child(v))
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0))
            .child(field(i18n::t("ssh.host"), host, false))
            .child(field(i18n::t("ssh.host_key.algorithm"), algo, false))
            .child(field(i18n::t("ssh.host_key.fingerprint"), fp, true))
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.host_key.warning")),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.host_key.mismatch_hint")),
            );
        let header = dlg_header(
            i18n::t("ssh.host_key.confirm"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.host_key_respond(false, false)),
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
                dlg_btn("hk-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(false, false))),
            )
            .child(
                dlg_btn("hk-once", i18n::t("ssh.trust.once"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(true, false))),
            )
            .child(
                dlg_btn("hk-remember", i18n::t("ssh.trust.remember"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(true, true))),
            );
        dlg_shell("dlg-hostkey", header, body, footer, pal, ui_font)
    }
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
}
