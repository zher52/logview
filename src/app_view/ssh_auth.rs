// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 认证与跳板机编辑

use super::*;

impl AppView {
    pub(super) fn ssh_set_auth(&mut self, auth: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.auth = auth;
            // 键盘交互没有可保存的凭据
            if auth == 1 {
                f.remember = false;
            }
            f.err = None;
        }
    }
    pub(super) fn ssh_set_proxy(&mut self, proxy: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.proxy = proxy;
            f.err = None;
        }
    }
    pub(super) fn ssh_toggle_remember(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.remember = !f.remember;
        }
    }
    // ---- 跳板机列表编辑 ----

    pub(super) fn ssh_jump_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh_jump_open(None, window, cx);
    }
    pub(super) fn ssh_jump_edit(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_jump_open(Some(idx), window, cx);
    }
    pub(super) fn ssh_jump_open(
        &mut self,
        edit: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let servers: Vec<(String, u16, String)> = self
            .saved_ssh_servers()
            .into_iter()
            .map(|(_, host, port, user)| (host, port, user))
            .collect();
        let (default_user, existing) = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            (
                f.user.read(cx).value().trim().to_string(),
                edit.and_then(|i| f.jump_hosts.get(i).cloned()),
            )
        };
        let mut mk = |ph: &'static str, masked: bool, value: String| {
            let e = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked));
            if !value.is_empty() {
                e.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            e
        };
        let host = existing
            .as_ref()
            .map(|h| h.host.clone())
            .unwrap_or_default();
        let port = existing
            .as_ref()
            .map(|h| h.port.to_string())
            .unwrap_or_else(|| "22".to_string());
        let user = existing
            .as_ref()
            .map(|h| h.user.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or(default_user);
        let (auth, remember, password, key_path, passphrase) = existing
            .as_ref()
            .map(|h| {
                (
                    auth_index(&h.auth),
                    h.remember,
                    match &h.auth {
                        SshAuth::Password(p) => p.clone(),
                        _ => String::new(),
                    },
                    match &h.auth {
                        SshAuth::KeyFile { path, .. } => path.clone(),
                        _ => String::new(),
                    },
                    match &h.auth {
                        SshAuth::KeyFile { passphrase, .. } => {
                            passphrase.clone().unwrap_or_default()
                        }
                        _ => String::new(),
                    },
                )
            })
            .unwrap_or((4, false, String::new(), String::new(), String::new()));
        let form = JumpForm {
            edit,
            host: mk(i18n::t("ssh.proxy.jump_host_placeholder"), false, host),
            port: mk("22", false, port),
            user: mk(i18n::t("ssh.username"), false, user),
            password: mk(i18n::t("ssh.password"), true, password),
            key_path: mk(i18n::t("ssh.key.path_placeholder"), false, key_path),
            passphrase: mk(i18n::t("ssh.key.passphrase_placeholder"), true, passphrase),
            auth,
            remember,
            servers,
            err: None,
        };
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.jump_form = Some(form);
        }
    }
    pub(super) fn ssh_jump_set_auth(&mut self, auth: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(j) = f.jump_form.as_mut() {
                j.auth = auth;
                if auth == 1 {
                    j.remember = false;
                }
                j.err = None;
            }
        }
    }
    pub(super) fn ssh_jump_toggle_remember(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(j) = f.jump_form.as_mut() {
                j.remember = !j.remember;
            }
        }
    }
    pub(super) fn ssh_jump_pick(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(j) = f.jump_form.as_mut() else {
            return;
        };
        let Some((host, port, user)) = j.servers.get(idx).cloned() else {
            return;
        };
        j.host
            .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
        j.port
            .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
        j.user
            .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
        if let Ok(Some(sec)) = secrets::load(&secrets::ssh_key(&user, &host, port)) {
            if let Some(pw) = sec.password {
                j.password.update(cx, |s, cx| s.set_value(pw, window, cx));
                j.remember = true;
            }
        }
    }
    pub(super) fn ssh_jump_cancel(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.jump_form = None;
        }
    }
    pub(super) fn ssh_jump_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(j) = f.jump_form.take() else {
            return;
        };
        let get = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let host = get(&j.host);
        if host.is_empty() {
            let mut j = j;
            j.err = Some(i18n::t("validation.ssh_jump_host_required").to_string());
            f.jump_form = Some(j);
            return;
        }
        let port = get(&j.port).parse().unwrap_or(22);
        let user = get(&j.user);
        let auth = match j.auth {
            1 => SshAuth::KeyboardInteractive(String::new()),
            2 => SshAuth::KeyFile {
                path: get(&j.key_path),
                passphrase: non_empty(get(&j.passphrase)),
            },
            3 => SshAuth::Agent,
            4 => SshAuth::Auto,
            _ => SshAuth::Password(get(&j.password)),
        };
        let item = JumpHost {
            host,
            port,
            user,
            auth,
            remember: j.remember,
        };
        match j.edit {
            Some(i) if i < f.jump_hosts.len() => f.jump_hosts[i] = item,
            _ => f.jump_hosts.push(item),
        }
    }
    pub(super) fn ssh_jump_del(&mut self, idx: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if idx < f.jump_hosts.len() {
                f.jump_hosts.remove(idx);
            }
        }
    }
}
