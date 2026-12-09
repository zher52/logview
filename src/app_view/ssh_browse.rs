// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 远端文件浏览

use super::*;

impl AppView {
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
    /// 从服务器联想列表选中一项:回填主机/端口/用户名(远程路径保持用户当前输入)
    pub(super) fn ssh_pick_server(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, host, port, user)) = self.saved_ssh_servers().get(idx).cloned() else {
            return;
        };
        // 钥匙串中已有该服务器的密码时直接回填
        let saved = secrets::load(&secrets::ssh_key(&user, &host, port))
            .ok()
            .flatten();
        // 已保存主机上的代理与默认私钥(来自 ssh_config 导入或设置页)
        let saved_host = self
            .settings
            .ssh_hosts
            .iter()
            .find(|h| h.host == host && h.port == port && h.user == user)
            .cloned();
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(h) = saved_host {
                fill_form_proxy(f, &h.proxy, window, cx);
                if !h.identity_file.is_empty() {
                    f.auth = 2;
                    f.key_path
                        .update(cx, |s, cx| s.set_value(h.identity_file, window, cx));
                }
            }
            if let Some(sec) = saved {
                if let Some(pw) = sec.password {
                    f.remember = true;
                    if f.auth != 2 {
                        f.auth = 0;
                    }
                    f.password.update(cx, |s, cx| s.set_value(pw, window, cx));
                }
            }
            f.host.update(cx, |s, cx| s.set_value(host, window, cx));
            f.port
                .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
            f.user.update(cx, |s, cx| s.set_value(user, window, cx));
            // 远程路径不自动回填:焦点落到路径框,由用户自行填写(联想列表随主机框失焦收起)
            f.path.update(cx, |s, cx| s.focus(window, cx));
            f.err = None;
        }
    }
    /// 提交 SSH 表单:在当前空白页打开,否则新开标签页
    pub(super) fn ssh_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (host, port_txt, user, path, auth, proxy, remember, retry, mode, cmd_fields) = {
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
                f.remember,
                f.retry,
                f.mode,
                f.cmd.clone(),
            )
        };
        let err = if mode == 0 {
            validate_ssh(&host, &user, &path, &port_txt)
        } else {
            validate_ssh_conn(&host, &user, &port_txt)
        };
        let err = err.or_else(|| match &auth {
            SshAuth::KeyFile { path, .. } if path.is_empty() => {
                Some(i18n::t("validation.ssh_key_required").to_string())
            }
            _ => None,
        });
        if let Some(e) = err {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }
        let port = port_txt.trim().parse().unwrap_or(22);
        let items = if mode == 0 {
            vec![(
                SourceParams::Ssh {
                    host: host.trim().to_string(),
                    port,
                    user: user.trim().to_string(),
                    auth,
                    proxy,
                    path,
                },
                String::new(),
            )]
        } else {
            let target = ExecTarget::Ssh {
                host: host.trim().to_string(),
                port,
                user: user.trim().to_string(),
                auth,
                proxy,
            };
            match self.cmd_items(&cmd_fields, false, target, cx) {
                Ok(v) => v,
                Err(e) => {
                    if let Dialog::Ssh(f) = &mut self.dialog {
                        f.err = Some(e);
                    }
                    return;
                }
            }
        };
        // 认证失败重试:在原标签页重新打开,不再新开标签
        if let Some(id) = retry {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                if let Some((params, _)) = items.into_iter().next() {
                    self.open_in_tab(i, params, remember);
                    self.dialog = Dialog::None;
                }
                return;
            }
        }
        if mode == 1 {
            // 命令模式提交成功:预设热度 +1 驱动选择器排序
            self.preset_bump_heat(cx);
        }
        self.open_sources(items, remember, window, cx);
    }
}
