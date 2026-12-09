// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 从 ssh 配置/最近导入主机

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
}
