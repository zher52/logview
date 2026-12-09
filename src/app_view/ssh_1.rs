// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! ssh 相关

use super::*;

impl AppView {
    /// 从 `~/.ssh/config` 导入具体主机(通配/Match 块跳过;与现有条目去重)
    pub(super) fn host_import_ssh_config(&mut self, cx: &mut Context<Self>) {
        let mut imported = 0usize;
        let notice = match crate::ssh_config::load() {
            Ok(list) => {
                let mut added = 0usize;
                let mut dup = 0usize;
                for h in list {
                    let exists = self.settings.ssh_hosts.iter().any(|e| {
                        e.host.eq_ignore_ascii_case(&h.host) && e.port == h.port && e.user == h.user
                    });
                    if exists {
                        dup += 1;
                        continue;
                    }
                    self.settings.ssh_hosts.push(h);
                    added += 1;
                }
                if added > 0 {
                    self.schedule_save(cx);
                }
                imported = added;
                match (added, dup) {
                    (0, 0) => i18n::t("ssh.import.empty").to_string(),
                    (0, n) => i18n::tf("ssh.import.duplicates", &[("n", n.to_string())]),
                    (n, 0) => i18n::tf("ssh.import.done", &[("n", n.to_string())]),
                    (n, d) => i18n::tf(
                        "ssh.import.done_with_dups",
                        &[("n", n.to_string()), ("d", d.to_string())],
                    ),
                }
            }
            Err(e) => e,
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_notice = Some(notice);
            d.host_err = None;
            if imported > 0 {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }
    /// 把最近打开里的 SSH 服务器批量加入已保存列表(已存在的主机跳过)
    pub(super) fn host_import_recents(&mut self, cx: &mut Context<Self>) {
        let mut added = 0usize;
        for r in self.settings.recents.clone() {
            if let SourceParams::Ssh {
                host, port, user, ..
            } = &r.params
            {
                if self
                    .settings
                    .ssh_hosts
                    .iter()
                    .any(|h| &h.host == host && h.port == *port && &h.user == user)
                {
                    continue;
                }
                self.settings.ssh_hosts.push(crate::store::SavedHost {
                    name: String::new(),
                    host: host.clone(),
                    port: *port,
                    user: user.clone(),
                    proxy: SshProxy::None,
                    identity_file: String::new(),
                });
                added += 1;
            }
        }
        if added > 0 {
            self.schedule_save(cx);
            if let Some(d) = self.settings_panel.as_mut() {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }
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
    // ---- 远程路径浏览 ----

    /// 「浏览」:用表单当前的主机、端口与凭据打开服务器目录面板
    pub(super) fn ssh_browse_open(&mut self, cx: &mut Context<Self>) {
        let (host, port_txt, user, path, auth, proxy) = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            let get = |e: &Entity<InputState>| e.read(cx).value().to_string();
            (
                get(&f.host),
                get(&f.port),
                get(&f.user),
                get(&f.path),
                form_auth(f, cx),
                form_proxy(f, cx),
            )
        };
        let host = host.trim().to_string();
        let user = user.trim().to_string();
        if let Some(e) = validate_ssh_conn(&host, &user, &port_txt) {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }
        if matches!(&auth, SshAuth::KeyFile { path, .. } if path.is_empty()) {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(i18n::t("validation.ssh_key_required").to_string());
            }
            return;
        }
        let port = port_txt.trim().parse().unwrap_or(22);
        let dir = browse_start_dir(&path);
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        f.err = None;
        f.browse = Some(SshBrowse {
            host,
            port,
            user,
            auth,
            proxy,
            dir,
            entries: Vec::new(),
            rx: None,
            prompt: None,
            err: None,
        });
        self.ssh_browse_load(cx);
    }
    /// 在后台线程列举当前目录:认证与主机密钥确认都在面板内部完成
    pub(super) fn ssh_browse_load(&mut self, _cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if b.rx.is_some() || b.prompt.is_some() {
            return;
        }
        b.err = None;
        let (tx, rx) = crossbeam_channel::bounded(4);
        b.rx = Some(rx);
        let target =
            crate::session::SshTarget::new(b.host.clone(), b.port, b.user.clone(), b.auth.clone())
                .with_proxy(b.proxy.clone());
        let dir = b.dir.clone();
        let spawned = std::thread::Builder::new()
            .name("ssh-browse".into())
            .spawn(move || {
                let mut ask = |info: &crate::session::HostKeyInfo| {
                    let (dtx, drx) = crossbeam_channel::bounded(1);
                    if tx.send(BrowseMsg::Prompt(info.clone(), dtx)).is_err() {
                        return crate::session::HostKeyDecision::Reject;
                    }
                    // 面板已关闭或用户久不确认:放弃这次连接,避免线程永久阻塞
                    match drx.recv_timeout(Duration::from_secs(300)) {
                        Ok(d) => d,
                        Err(_) => crate::session::HostKeyDecision::Reject,
                    }
                };
                let mut auth_ask = |info: &AuthPromptInfo| {
                    let (atx, arx) = crossbeam_channel::bounded(1);
                    if tx.send(BrowseMsg::Auth(info.clone(), atx)).is_err() {
                        return None;
                    }
                    arx.recv_timeout(Duration::from_secs(300)).ok().flatten()
                };
                let res = (|| {
                    let sess = crate::session::acquire(
                        &target,
                        crate::session::ConnAsk {
                            host: &mut ask,
                            auth: &mut auth_ask,
                        },
                    )?;
                    // 空目录名表示从家目录开始
                    let dir = if dir.is_empty() {
                        sess.home_dir()?
                    } else {
                        dir
                    };
                    let entries = sess.list_dir(&dir)?;
                    Ok::<_, String>((dir, entries))
                })();
                let msg = match res {
                    Ok((dir, entries)) => BrowseMsg::Listed(dir, entries),
                    Err(e) => BrowseMsg::Failed(e),
                };
                let _ = tx.send(msg);
            });
        if spawned.is_err() {
            if let Dialog::Ssh(f) = &mut self.dialog {
                if let Some(b) = f.browse.as_mut() {
                    b.rx = None;
                    b.err = Some(i18n::t("error.thread_spawn").to_string());
                }
            }
        }
    }
    /// 切换到指定目录(面包屑点击)
    pub(super) fn ssh_browse_jump(&mut self, path: String, cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if b.rx.is_some() || b.prompt.is_some() {
            return;
        }
        b.dir = path;
        self.ssh_browse_load(cx);
    }
    /// 浏览列表点击:目录进入,文件回填远程路径并关闭面板
    pub(super) fn ssh_browse_click(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        enum Next {
            Enter(String),
            Pick(String),
            None,
        }
        let next = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            let Some(b) = f.browse.as_ref() else {
                return;
            };
            if b.rx.is_some() || b.prompt.is_some() {
                return;
            }
            if idx == 0 {
                remote_parent(&b.dir).map_or(Next::None, Next::Enter)
            } else if let Some(e) = b.entries.get(idx - 1) {
                let full = remote_join(&b.dir, &e.name);
                if e.is_dir {
                    Next::Enter(full)
                } else {
                    Next::Pick(full)
                }
            } else {
                Next::None
            }
        };
        match next {
            Next::Enter(dir) => {
                if let Dialog::Ssh(f) = &mut self.dialog {
                    if let Some(b) = f.browse.as_mut() {
                        b.dir = dir;
                    }
                }
                self.ssh_browse_load(cx);
            }
            Next::Pick(full) => {
                if let Dialog::Ssh(f) = &mut self.dialog {
                    f.path.update(cx, |s, cx| s.set_value(full, window, cx));
                    f.browse = None;
                    f.err = None;
                }
            }
            Next::None => {}
        }
    }
    pub(super) fn ssh_browse_refresh(&mut self, cx: &mut Context<Self>) {
        self.ssh_browse_load(cx);
    }
    pub(super) fn ssh_browse_close(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.browse = None;
        }
    }
    /// 面板内确认未知主机密钥
    pub(super) fn ssh_browse_respond(&mut self, accept: bool, remember: bool) {
        let decision = if accept {
            crate::session::HostKeyDecision::Accept { remember }
        } else {
            crate::session::HostKeyDecision::Reject
        };
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if let Some((_, tx)) = b.prompt.take() {
            let _ = tx.send(decision);
        }
    }
    /// 取回浏览线程结果(每帧调用,不阻塞 UI)
    pub(super) fn drain_ssh_browse(&mut self) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        let Some(rx) = b.rx.take() else {
            return;
        };
        let mut done = false;
        let mut pending: Vec<PendingAuth> = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(BrowseMsg::Prompt(info, dtx)) => b.prompt = Some((info, dtx)),
                Ok(BrowseMsg::Auth(info, responder)) => pending.push(PendingAuth {
                    tab: None,
                    info,
                    responder,
                }),
                Ok(BrowseMsg::Listed(dir, entries)) => {
                    b.dir = dir;
                    b.entries = entries;
                    b.err = None;
                    done = true;
                }
                Ok(BrowseMsg::Failed(e)) => {
                    b.err = Some(e);
                    done = true;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if !done {
            b.rx = Some(rx);
        }
        if !pending.is_empty() {
            self.auth_queue.extend(pending);
        }
    }
}
