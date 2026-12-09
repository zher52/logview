// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 重试对话框与主机编辑

use super::*;

impl AppView {
    /// 认证失败:弹出对应的连接表单,预填目标与错误提示(凭据留空待重填),
    /// 重新提交后在原标签页打开(不再新开标签)
    pub(super) fn open_retry_dialog(
        &mut self,
        tab_id: u64,
        params: &SourceParams,
        msg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let err = i18n::tf("error.reenter_retry", &[("msg", msg)]);
        match params {
            SourceParams::Ssh {
                host,
                port,
                user,
                auth,
                proxy,
                path,
            } => {
                let mut f = SshForm::new(window, cx);
                f.retry = Some(tab_id);
                f.host
                    .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
                f.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                f.user
                    .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
                f.path
                    .update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                fill_form_auth(&mut f, auth, window, cx);
                fill_form_proxy(&mut f, proxy, window, cx);
                f.err = Some(err);
                self.dialog = Dialog::Ssh(f);
            }
            SourceParams::Http {
                url,
                auth,
                user,
                header_name,
                ..
            } => {
                let mut f = UrlForm::new(window, cx);
                f.retry = Some(tab_id);
                f.url
                    .update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                f.auth = match auth {
                    crate::source::HttpAuthKind::None => 0,
                    crate::source::HttpAuthKind::Basic => 1,
                    crate::source::HttpAuthKind::Bearer => 2,
                    crate::source::HttpAuthKind::ApiKey => 3,
                    crate::source::HttpAuthKind::Header => 4,
                };
                if let Some(u) = user.as_deref().filter(|u| !u.is_empty()) {
                    f.user
                        .update(cx, |s, cx| s.set_value(u.to_string(), window, cx));
                }
                if let Some(h) = header_name.as_deref().filter(|h| !h.is_empty()) {
                    f.header_name
                        .update(cx, |s, cx| s.set_value(h.to_string(), window, cx));
                }
                f.err = Some(err);
                self.dialog = Dialog::Url(f);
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
                let mut f = SshForm::new(window, cx);
                f.retry = Some(tab_id);
                f.host
                    .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
                f.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                f.user
                    .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
                fill_form_auth(&mut f, auth, window, cx);
                fill_form_proxy(&mut f, proxy, window, cx);
                f.mode = 1;
                fill_command_fields(
                    &self.settings.command_presets,
                    false,
                    preset,
                    values,
                    argv,
                    *raw,
                    &mut f.cmd,
                    window,
                    cx,
                );
                f.err = Some(err);
                self.dialog = Dialog::Ssh(f);
            }
            SourceParams::Command { .. } | SourceParams::Local { .. } => {}
        }
    }
    /// 处理子线程上报的认证失败:无人正在填表单时自动弹出连接界面
    pub(super) fn maybe_open_auth_retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth_dialog.is_some() {
            return;
        }
        let Some((tab_id, params, msg)) = self.auth_retry.take() else {
            return;
        };
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        self.open_retry_dialog(tab_id, &params, msg, window, cx);
        cx.notify();
    }
    /// 已保存的 SSH 服务器(来自最近打开,按 用户@主机:端口 去重;只关心服务器本身,不带路径)
    /// 可选的 SSH 服务器:设置页保存的主机在前,最近打开里未保存的补在后面
    /// (按 主机+端口+用户名 去重;不包含远程路径)
    pub(super) fn saved_ssh_servers(&self) -> Vec<(String, String, u16, String)> {
        let mut out: Vec<(String, String, u16, String)> = Vec::new();
        for h in &self.settings.ssh_hosts {
            if out
                .iter()
                .any(|(_, host, port, user)| host == &h.host && *port == h.port && user == &h.user)
            {
                continue;
            }
            let addr = format!("{}@{}:{}", h.user, h.host, h.port);
            let name = h.name.trim();
            let label = if name.is_empty() {
                addr
            } else {
                format!("{name} · {addr}")
            };
            out.push((label, h.host.clone(), h.port, h.user.clone()));
        }
        for r in &self.settings.recents {
            if let SourceParams::Ssh {
                host, port, user, ..
            } = &r.params
            {
                if out
                    .iter()
                    .any(|(_, h, p, u)| h == host && p == port && u == user)
                {
                    continue;
                }
                out.push((
                    format!("{user}@{host}:{port}"),
                    host.clone(),
                    *port,
                    user.clone(),
                ));
                if out.len() >= 12 {
                    break;
                }
            }
        }
        out
    }
    // ---- 设置页:已保存 SSH 主机管理 ----

    pub(super) fn host_begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = Some(HostEdit::New);
            d.host_err = None;
            d.host_notice = None;
            d.h_name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_host
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_port.update(cx, |s, cx| s.set_value("22", window, cx));
            d.h_user
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_key
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_proxy
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }
    pub(super) fn host_begin_edit(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(h) = self.settings.ssh_hosts.get(i).cloned() else {
            return;
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = Some(HostEdit::Existing(i));
            d.host_err = None;
            d.host_notice = None;
            d.h_name.update(cx, |s, cx| s.set_value(h.name, window, cx));
            d.h_host.update(cx, |s, cx| s.set_value(h.host, window, cx));
            d.h_port
                .update(cx, |s, cx| s.set_value(h.port.to_string(), window, cx));
            d.h_user.update(cx, |s, cx| s.set_value(h.user, window, cx));
            d.h_key
                .update(cx, |s, cx| s.set_value(h.identity_file, window, cx));
            let ptext = h.proxy.as_text();
            d.h_proxy.update(cx, |s, cx| s.set_value(ptext, window, cx));
        }
    }
    pub(super) fn host_edit_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = None;
            d.host_err = None;
        }
        cx.notify();
    }
    /// 保存当前编辑项:新增则追加,编辑则覆盖原位置;只保存连接目标,不含凭据
    pub(super) fn host_save(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let name = d.h_name.read(cx).value().trim().to_string();
        let host = d.h_host.read(cx).value().trim().to_string();
        let user = d.h_user.read(cx).value().trim().to_string();
        let port_txt = d.h_port.read(cx).value().trim().to_string();
        let identity_file = d.h_key.read(cx).value().trim().to_string();
        let proxy_text = d.h_proxy.read(cx).value().trim().to_string();
        let edit = d.host_edit;
        let port = port_txt.parse::<u16>().ok().filter(|p| *p > 0);
        let err = if host.is_empty() {
            Some(i18n::t("validation.host_required").to_string())
        } else if user.is_empty() {
            Some(i18n::t("validation.username_required").to_string())
        } else if port.is_none() {
            Some(i18n::t("validation.port_range").to_string())
        } else {
            None
        };
        if let Some(e) = err {
            if let Some(d) = self.settings_panel.as_mut() {
                d.host_err = Some(e);
            }
            return;
        }
        let entry = crate::store::SavedHost {
            name,
            host,
            port: port.unwrap_or(22),
            user,
            proxy: SshProxy::parse_text(&proxy_text),
            identity_file,
        };
        let mut added = false;
        match edit {
            Some(HostEdit::Existing(i)) if i < self.settings.ssh_hosts.len() => {
                self.settings.ssh_hosts[i] = entry;
            }
            _ => {
                self.settings.ssh_hosts.push(entry);
                added = true;
            }
        }
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = None;
            d.host_err = None;
            if added {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }
    pub(super) fn host_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.settings.ssh_hosts.len() {
            return;
        }
        let gone = self.settings.ssh_hosts.remove(i);
        // 同时清理最近打开里的同一主机,否则下拉列表会因「最近打开」再次出现该服务器
        self.settings.recents.retain(|r| match &r.params {
            SourceParams::Ssh {
                host, port, user, ..
            } => !(host == &gone.host && *port == gone.port && user == &gone.user),
            _ => true,
        });
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = match d.host_edit {
                Some(HostEdit::Existing(j)) if j == i => None,
                Some(HostEdit::Existing(j)) if j > i => Some(HostEdit::Existing(j - 1)),
                other => other,
            };
        }
        cx.notify();
    }
}
