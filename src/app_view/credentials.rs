// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 凭据输入与主机指纹确认

use super::*;

impl AppView {
    /// 凭据缺失/钥匙串不可用:打开对应表单并预填非敏感字段
    pub(super) fn prompt_credentials(
        &mut self,
        params: SourceParams,
        msg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match params {
            SourceParams::Ssh {
                host,
                port,
                user,
                auth,
                proxy,
                path,
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                form.path.update(cx, |s, cx| s.set_value(path, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Http {
                url,
                auth,
                user,
                header_name,
                ..
            } => {
                let mut form = UrlForm::new(window, cx);
                form.url.update(cx, |s, cx| s.set_value(url, window, cx));
                form.auth = match auth {
                    crate::source::HttpAuthKind::None => 0,
                    crate::source::HttpAuthKind::Basic => 1,
                    crate::source::HttpAuthKind::Bearer => 2,
                    crate::source::HttpAuthKind::ApiKey => 3,
                    crate::source::HttpAuthKind::Header => 4,
                };
                if let Some(u) = user {
                    form.user.update(cx, |s, cx| s.set_value(u, window, cx));
                }
                if let Some(n) = header_name {
                    form.header_name
                        .update(cx, |s, cx| s.set_value(n, window, cx));
                }
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Url(form);
            }
            SourceParams::Command {
                target:
                    ExecTarget::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                    },
                argv,
                preset,
                values,
                raw,
                ..
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.mode = 1;
                fill_command_fields(
                    &self.settings.command_presets,
                    false,
                    &preset,
                    &values,
                    &argv,
                    raw,
                    &mut form.cmd,
                    window,
                    cx,
                );
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Command { .. } | SourceParams::Local { .. } => return,
        }
        self.cred_notice = None;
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
