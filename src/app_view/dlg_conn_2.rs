// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! dlg_conn 相关

use super::*;

impl AppView {
    /// 远程路径浏览面板:SSH 弹窗的子页(表单状态保留)
    ///
    /// 列表只展示一层目录,点击目录进入(面包屑可回退),点击文件回填远程路径;未知主机在面板内核对指纹。
    pub(super) fn render_ssh_browse(
        &self,
        b: &SshBrowse,
        pal: &'static Palette,
        ui_font: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Dialog::Ssh(f) = &self.dialog else {
            return div().into_any_element();
        };
        let cur_path = f.path.read(cx).value().to_string();
        let loading = b.loading();
        let err = b.err.clone().map(|e| i18n::td(&e));
        let header = dlg_header(
            i18n::t("ssh.browse.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.ssh_browse_close()),
        );

        // 首次连接:在面板内核对主机密钥,不挡住已填好的表单
        if let Some((info, _)) = &b.prompt {
            let addr = format!("{}:{}", info.host, info.port);
            let algo = info.algo.clone();
            let fp = info.fingerprint.clone();
            let body = div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(14.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.browse.unknown_host")),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(12.5)))
                        .text_color(theme::hex(pal.text1))
                        .child(addr),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(algo),
                )
                .child(
                    div()
                        .font_family(theme::mono_family())
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text1))
                        .child(fp),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ssh.host_key.warning")),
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
                    dlg_btn("ssh-browse-reject", i18n::t("common.cancel"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(false, false))),
                )
                .child(
                    dlg_btn("ssh-browse-once", i18n::t("ssh.trust.once"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(true, false))),
                )
                .child(
                    dlg_btn(
                        "ssh-browse-remember",
                        i18n::t("ssh.trust.remember"),
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(true, true))),
                );
            return dlg_shell_w(
                "dlg-ssh-browse-key",
                600.0,
                header,
                body,
                footer,
                pal,
                ui_font,
            );
        }

        let conn = format!("{}@{}:{}", b.user, b.host, b.port);
        // 面包屑:每一段都是可点击的绝对路径
        let mut segs: Vec<(String, String)> = Vec::new();
        let mut acc = String::new();
        for part in b.dir.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            segs.push((part.to_string(), acc.clone()));
        }
        let mut crumbs = div()
            .id("ssh-browse-crumbs")
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(2.0))
            .child(
                div()
                    .id("ssh-browse-root")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .font_family(theme::mono_family())
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("/")
                    .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_jump("/".to_string(), cx))),
            );
        let n_segs = segs.len();
        for (i, (name, full)) in segs.into_iter().enumerate() {
            let last = i + 1 == n_segs;
            let target = full.clone();
            crumbs = crumbs.child(
                div()
                    .id(SharedString::from(format!("ssh-browse-crumb-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .font_family(theme::mono_family())
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(if last { pal.text1 } else { pal.text2 }))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(name)
                    .on_click(
                        cx.listener(move |v, _e, _w, cx| v.ssh_browse_jump(target.clone(), cx)),
                    ),
            );
            if !last {
                crumbs = crumbs.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child("/"),
                );
            }
        }

        // 目录条目:第 0 项恒为「..」,便于逐层回退
        let mut items: Vec<AnyElement> = Vec::new();
        if remote_parent(&b.dir).is_some() {
            items.push(
                div()
                    .id("ssh-browse-up")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path("icons/folder.svg")
                            .w(px(13.0))
                            .h(px(13.0))
                            .text_color(theme::hex(pal.text3)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("ssh.browse.parent")),
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.ssh_browse_click(0, w, cx)))
                    .into_any_element(),
            );
        }
        for (i, e) in b.entries.iter().enumerate() {
            let full = remote_join(&b.dir, &e.name);
            let selected = !e.is_dir && full == cur_path;
            let is_dir = e.is_dir;
            let size = if is_dir {
                String::new()
            } else {
                fmt_size(e.size)
            };
            let when = if is_dir {
                String::new()
            } else {
                fmt_mtime(e.mtime)
            };
            let mut row = div()
                .id(SharedString::from(format!("ssh-browse-e{i}")))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(4.0));
            if selected {
                row = row.bg(theme::hex(pal.bg_selected));
            }
            items.push(
                row.hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path(if is_dir {
                                "icons/folder.svg"
                            } else {
                                "icons/file-doc.svg"
                            })
                            .w(px(13.0))
                            .h(px(13.0))
                            .text_color(theme::hex(if is_dir { pal.primary } else { pal.text3 })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .child(e.name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(84.0))
                            .text_right()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(when),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(64.0))
                            .text_right()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(size),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.ssh_browse_click(i + 1, w, cx)))
                    .into_any_element(),
            );
        }
        if items.is_empty() && !loading {
            items.push(
                div()
                    .px(px(8.0))
                    .py(px(8.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.browse.empty"))
                    .into_any_element(),
            );
        }
        let list = div()
            .id("ssh-browse-list")
            .h(px(300.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .p(px(4.0))
            .children(items);

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .font_family(theme::mono_family())
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(conn),
                    )
                    .child(
                        host_btn(
                            SharedString::from("ssh-browse-refresh"),
                            i18n::t("ssh.browse.refresh"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_refresh(cx))),
                    ),
            )
            .child(crumbs)
            .child(list);
        if loading {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.browse.loading")),
            );
        }
        if let Some(e) = err {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }
        body = body.child(
            div()
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("ssh.browse.hint")),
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
                dlg_btn("ssh-browse-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_close())),
            );
        dlg_shell_w("dlg-ssh-browse", 720.0, header, body, footer, pal, ui_font)
    }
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
}
