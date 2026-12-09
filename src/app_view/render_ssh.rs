// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 打开对话框渲染

use super::*;

impl AppView {
    /// SSH 连接配置弹窗
    pub(super) fn render_ssh_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Ssh(f) = &self.dialog else {
            return div().into_any_element();
        };
        // 浏览服务器文件是 SSH 弹窗的子面板:表单状态保留,关闭后原样回到表单
        if let Some(b) = &f.browse {
            return self.render_ssh_browse(b, pal, ui_font, cx);
        }
        let auth = f.auth;
        let proxy = f.proxy;
        let remember = f.remember;
        let mode = f.mode;
        let query = f.host.read(cx).value().trim().to_lowercase();
        // 服务器输入框获得焦点即展开已保存服务器列表,失焦(含选中后焦点移走)收起
        let host_focus = f.host.read(cx).presentation().focus_handle().clone();
        let show_servers = host_focus.is_focused(window);
        let err = f.err.clone().map(|e| i18n::td(&e));
        let (host_e, port_e, user_e, pass_e, path_e, key_e, phrase_e) = (
            f.host.clone(),
            f.port.clone(),
            f.user.clone(),
            f.password.clone(),
            f.path.clone(),
            f.key_path.clone(),
            f.passphrase.clone(),
        );
        let proxy_cmd = f.proxy_cmd.clone();
        let jump_hosts = f.jump_hosts.clone();
        let servers: Vec<(usize, String)> = if show_servers {
            self.saved_ssh_servers()
                .into_iter()
                .enumerate()
                .filter(|(_, (label, ..))| {
                    query.is_empty() || label.to_lowercase().contains(&query)
                })
                .map(|(i, (label, ..))| (i, label))
                .take(10)
                .collect()
        } else {
            Vec::new()
        };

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

        let mut server_rows: Vec<AnyElement> = Vec::new();
        for (orig, name) in servers {
            server_rows.push(
                div()
                    .id(SharedString::from(format!("ssh-srv-{orig}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .py(px(5.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name),
                    )
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.ssh_pick_server(orig, window, cx)),
                    )
                    .into_any_element(),
            );
        }
        if show_servers && server_rows.is_empty() {
            server_rows.push(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.no_match"))
                    .into_any_element(),
            );
        }
        let server_list = div()
            .id("ssh-servers")
            .ml(px(96.0))
            .max_h(px(170.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .bg(theme::hex(pal.bg_elevated))
            .children(server_rows);

        let mut rows: Vec<AnyElement> = Vec::new();
        // 第一行:服务器 + 端口(端口是服务器的属性,同一行更紧凑)
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.server"), pal))
                .child(div().flex_1().child(Input::new(&host_e).small()))
                .child(
                    div()
                        .w(px(40.0))
                        .text_right()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.port")),
                )
                .child(div().w(px(90.0)).child(Input::new(&port_e).small()))
                .into_any_element(),
        );
        if show_servers {
            rows.push(server_list.into_any_element());
        }
        // 用户名
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.username"), pal))
                .child(div().flex_1().child(Input::new(&user_e).small()))
                .into_any_element(),
        );
        // 认证方式补齐:密码 / 键盘交互 / 私钥文件 / Agent / 自动
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth"), pal))
                .child(segmented(
                    cx,
                    "ssh-auth",
                    &[
                        i18n::t("ssh.auth.password"),
                        i18n::t("ssh.auth.keyboard"),
                        i18n::t("ssh.auth.key"),
                        "Agent",
                        i18n::t("ssh.auth.auto"),
                    ],
                    auth,
                    pal,
                    |v, i| v.ssh_set_auth(i),
                ))
                .into_any_element(),
        );
        // 密码
        if auth == 0 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.password"), pal))
                    .child(
                        div().flex_1().child(
                            Input::new(&pass_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    )
                    .into_any_element(),
            );
        }
        // 私钥文件 + 口令
        if auth == 2 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.path"), pal))
                    .child(div().flex_1().child(Input::new(&key_e).small()))
                    .into_any_element(),
            );
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.passphrase"), pal))
                    .child(
                        div().flex_1().child(
                            Input::new(&phrase_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    )
                    .into_any_element(),
            );
        }
        // 键盘交互 / Agent / 自动:无需输入,说明与控件同列对齐
        if auth == 1 || auth == 3 || auth == 4 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if auth == 1 {
                                i18n::t("ssh.auth.keyboard_hint")
                            } else if auth == 4 {
                                i18n::t("ssh.auth.auto_hint")
                            } else {
                                i18n::t("ssh.auth.agent_hint")
                            }),
                    )
                    .into_any_element(),
            );
        }
        // 连接代理:直连 / 跳板机 / 代理命令
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.proxy"), pal))
                .child(segmented(
                    cx,
                    "ssh-proxy",
                    &[
                        i18n::t("ssh.proxy.none"),
                        i18n::t("ssh.proxy.jump"),
                        i18n::t("ssh.proxy.command"),
                    ],
                    proxy,
                    pal,
                    |v, i| v.ssh_set_proxy(i),
                ))
                .into_any_element(),
        );
        if proxy == 1 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(96.0))
                    .child(
                        host_btn(
                            SharedString::from("jump-add"),
                            i18n::t("ssh.proxy.add"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.ssh_jump_add(w, cx))),
                    )
                    .into_any_element(),
            );
            if jump_hosts.is_empty() {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ssh.proxy.jump_empty"))
                        .into_any_element(),
                );
            }
            for (i, h) in jump_hosts.iter().enumerate() {
                let addr = h.addr();
                let auth = auth_label(&h.auth);
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .pl(px(96.0))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(theme::scaled(12.0)))
                                .child(format!("{addr}  ·  {auth}")),
                        )
                        .child(
                            host_btn(
                                SharedString::from(format!("jump-edit-{i}")),
                                i18n::t("common.edit"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, w, cx| v.ssh_jump_edit(i, w, cx))),
                        )
                        .child(
                            host_btn(
                                SharedString::from(format!("jump-del-{i}")),
                                i18n::t("common.delete"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, _w, _cx| v.ssh_jump_del(i))),
                        )
                        .into_any_element(),
                );
            }
        }
        if proxy == 2 {
            rows.push(
                div()
                    .pl(px(96.0))
                    .pr(px(4.0))
                    .child(Textarea::new(&proxy_cmd).small().w_full())
                    .into_any_element(),
            );
            rows.push(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.proxy.command_hint"))
                    .into_any_element(),
            );
        }
        // 记住连接(键盘交互的应答不落盘,没有可记住的内容)
        if auth != 1 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        switch_el("ssh-remember", remember, pal)
                            .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_toggle_remember())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if secrets::available() {
                                theme::hex(pal.text2)
                            } else {
                                theme::hex(pal.warning)
                            })
                            .child(if secrets::available() {
                                i18n::t("ssh.remember.keychain")
                            } else {
                                i18n::t("ssh.remember.memory")
                            }),
                    )
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.method"), pal))
                .child(segmented(
                    cx,
                    "ssh-mode",
                    &[i18n::t("source.file"), i18n::t("source.command")],
                    mode,
                    pal,
                    |v, i| v.ssh_set_mode(i),
                ))
                .into_any_element(),
        );
        if mode == 0 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.remote_path"), pal))
                    .child(div().flex_1().child(Input::new(&path_e).small()))
                    .child(
                        host_btn(
                            SharedString::from("ssh-browse"),
                            i18n::t("ssh.browse"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_open(cx))),
                    )
                    .into_any_element(),
            );
        } else {
            // 命令模式:左列预设选择器 + 右列字段表单(与本机命令弹窗同一布局)
            let fields_col = div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(command_field_rows(
                    cx,
                    &self.settings.command_presets,
                    false,
                    &f.cmd,
                    pal,
                    i18n::t("ssh.command.shell_hint"),
                    |v| v.ssh_cmd_toggle_restart(),
                ));
            rows.push(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(preset_picker(
                        cx,
                        &self.settings.command_presets,
                        false,
                        &f.cmd,
                        pal,
                        |v, id, w, cx| v.ssh_cmd_set_preset(id, w, cx),
                    ))
                    .child(fields_col)
                    .into_any_element(),
            );
        }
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
            i18n::t("ssh.connection"),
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
                dlg_btn("ssh-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn(
                    "ssh-ok",
                    if mode == 0 {
                        i18n::t("common.connect")
                    } else {
                        i18n::t("common.run")
                    },
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, w, cx| v.ssh_submit(w, cx))),
            );
        // 命令模式含左列预设选择器,面板加宽以容纳字段表单
        dlg_shell_w("dlg-ssh", 780.0, header, body, footer, pal, ui_font)
    }
}
