// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! ssh 相关

use super::*;

impl AppView {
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
