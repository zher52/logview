// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! dlg_timeline 相关

use super::*;

impl AppView {
    /// 检索结果按来源分组弹窗
    pub(super) fn render_search_groups_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::SearchGroups(groups) = &self.dialog else {
            return div().into_any_element();
        };
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return div().into_any_element();
        };
        let total: usize = groups.iter().map(|g| g.rows.len() + g.more).sum();
        let mut rows_out: Vec<AnyElement> = Vec::new();
        for g in groups {
            rows_out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(tl_color(pal, g.src as usize)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(SharedString::from(g.label.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child((g.rows.len() + g.more).to_string()),
                    )
                    .into_any_element(),
            );
            for &li in &g.rows {
                let Some(line) = t.store.lines.get(li as usize) else {
                    continue;
                };
                rows_out.push(
                    div()
                        .id(SharedString::from(format!("sg-{li}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text1))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(SharedString::from(line.text.clone()))
                        .on_click(cx.listener(move |v, _e, _w, cx| v.jump_to_line(li, cx)))
                        .into_any_element(),
                );
            }
            if g.more > 0 {
                rows_out.push(
                    div()
                        .px(px(6.0))
                        .pb(px(4.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("search.group.more", &[("n", g.more.to_string())]))
                        .into_any_element(),
                );
            }
        }
        if rows_out.is_empty() {
            rows_out.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("search.group.empty"))
                    .into_any_element(),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::tf(
                        "search.group.desc",
                        &[("n", total.to_string()), ("g", groups.len().to_string())],
                    )),
            )
            .child(
                div()
                    .id("sg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .children(rows_out),
            );
        let header = dlg_header(
            i18n::t("search.group.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("sg-close", i18n::t("common.close"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        dlg_shell("dlg-search-groups", header, body, footer, pal, ui_font)
    }
    pub(super) fn render_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match &self.dialog {
            Dialog::None => None,
            Dialog::Ssh(_) => Some(self.render_ssh_dialog(window, cx)),
            Dialog::Url(_) => Some(self.render_url_dialog(cx)),
            Dialog::Cmd(_) => Some(self.render_cmd_dialog(cx)),
            Dialog::HostKey(_) => Some(self.render_host_key_dialog(cx)),
            Dialog::AddSrc => Some(self.render_add_dialog(cx)),
            Dialog::Time(_) => Some(self.render_time_dialog(cx)),
            Dialog::Aggregate(_) => Some(self.render_aggregate_dialog(cx)),
            Dialog::SearchGroups(_) => Some(self.render_search_groups_dialog(cx)),
        }
    }
    /// 聚合弹窗:勾选要合并的标签页(默认全选;至少两个才能聚合)
    pub(super) fn render_aggregate_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Aggregate(f) = &self.dialog else {
            return div().into_any_element();
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for t in self.tabs.iter().filter(|t| Self::can_aggregate(t)) {
            let id = t.id;
            let picked = f.picks.contains(&id);
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("agg-row-{id}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(pal.text1))
                            .child(t.display_title())
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .child(
                        switch_el(SharedString::from(format!("agg-sw-{id}")), picked, pal)
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("agg.empty"))
                    .into_any_element(),
            );
        }
        let err = f.err.clone().map(|e| i18n::td(&e));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("agg.desc")),
            )
            .child(
                div()
                    .id("agg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .children(err.map(|e| {
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
            }));
        let header = dlg_header(
            i18n::t("agg.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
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
                dlg_btn("agg-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("agg-ok", i18n::t("agg.apply"), true, pal)
                    .on_click(cx.listener(|v, _e, window, cx| v.agg_apply(window, cx))),
            );
        dlg_shell("dlg-agg", header, body, footer, pal, ui_font)
    }
    /// 弹出台阶队列中的下一个键盘交互询问(需要 window 创建输入框)
    pub(super) fn maybe_show_auth_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth_dialog.is_some() {
            return;
        }
        let Some(p) = self.auth_queue.first() else {
            return;
        };
        // 普通标签的连接询问等其它弹窗关闭后再出;浏览面板的询问可直接覆盖在上面
        if p.tab.is_some() && !matches!(self.dialog, Dialog::None) {
            return;
        }
        let p = self.auth_queue.remove(0);
        let mut fields = Vec::with_capacity(p.info.prompts.len());
        for f in &p.info.prompts {
            let label = if f.text.trim().is_empty() {
                i18n::t("ssh.auth.prompt_field").to_string()
            } else {
                f.text.clone()
            };
            let input = cx.new(|cx| InputState::new(window, cx).masked(!f.echo));
            set_input_placeholder(&input, label.clone(), window, cx);
            fields.push((label, f.echo, input));
        }
        self.auth_dialog = Some(AuthDialog {
            host: p.info.host,
            user: p.info.user,
            title: p.info.title,
            instructions: p.info.instructions,
            fields,
            responder: p.responder,
        });
    }
    /// 回传键盘交互答案(取消 = None),并准备下一个询问
    pub(super) fn auth_respond(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(f) = self.auth_dialog.take() else {
            return;
        };
        let answers = if accept {
            Some(
                f.fields
                    .iter()
                    .map(|(_, _, e)| e.read(cx).value().to_string())
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        let _ = f.responder.send(answers);
    }
    /// 回传主机密钥决定并关闭弹窗
    pub(super) fn host_key_respond(&mut self, accept: bool, remember: bool) {
        let Dialog::HostKey(f) = &self.dialog else {
            return;
        };
        let tab_id = f.tab;
        let host = f.info.host.clone();
        let port = f.info.port;
        if let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) {
            let _ = t.cmd_tx.send(Cmd::HostKeyDecision { accept, remember });
        } else if let Some(m) = self
            .tabs
            .iter()
            .filter_map(|t| t.timeline.as_ref())
            .flatten()
            .find(|m| m.id == tab_id)
        {
            let _ = m.cmd_tx.send(Cmd::HostKeyDecision { accept, remember });
        }
        self.cred_notice = Some(if accept {
            if remember {
                i18n::tf(
                    "ssh.trusted.saved",
                    &[("host", host.clone()), ("port", port.to_string())],
                )
            } else {
                i18n::tf(
                    "ssh.trusted.once",
                    &[("host", host.clone()), ("port", port.to_string())],
                )
            }
        } else {
            i18n::tf(
                "ssh.trust.cancelled",
                &[("host", host.clone()), ("port", port.to_string())],
            )
        });
        self.dialog = Dialog::None;
        self.show_next_host_key();
    }
    /// 弹出台阶队列中的下一个未知主机确认
    pub(super) fn show_next_host_key(&mut self) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        while let Some((tab, info)) = self.host_key_queue.first().cloned() {
            self.host_key_queue.remove(0);
            let alive = self.tabs.iter().any(|t| t.id == tab)
                || self
                    .tabs
                    .iter()
                    .filter_map(|t| t.timeline.as_ref())
                    .flatten()
                    .any(|m| m.id == tab);
            if alive {
                self.dialog = Dialog::HostKey(HostKeyForm { tab, info });
                return;
            }
        }
    }
}
