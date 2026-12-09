// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! preset 相关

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
    // ---- 设置页:本机命令查找目录 ----

    /// 选择若干目录加入命令查找列表(优先于进程 PATH 与登录 shell PATH)
    pub(super) fn command_path_add(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            this.update(cx, |v, cx| {
                let mut changed = false;
                for p in paths {
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(s) = p.to_str() else { continue };
                    let s = s.trim();
                    if s.is_empty() || v.settings.command_path_dirs.iter().any(|d| d == s) {
                        continue;
                    }
                    v.settings.command_path_dirs.push(s.to_string());
                    changed = true;
                }
                if changed {
                    crate::program::set_extra_dirs(&v.settings.command_path_dirs);
                    v.schedule_save(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(super) fn command_path_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.settings.command_path_dirs.len() {
            return;
        }
        self.settings.command_path_dirs.remove(i);
        crate::program::set_extra_dirs(&self.settings.command_path_dirs);
        self.schedule_save(cx);
        cx.notify();
    }
    // ---- 设置页:命令预设管理 ----

    pub(super) fn preset_begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::New);
            d.p_err = None;
            d.p_notice = None;
            d.p_name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_argv
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_local = true;
            d.p_ssh = false;
            d.p_fields.clear();
            d.p_resolve.clear();
            d.p_level_cfg = None;
            d.p_cols.clear();
            d.p_maps.clear();
            // 编辑卡在列表下方:滚到页底让新卡进入可视区,内容从顶部开始
            d.pending_jump = Some(4);
            // 编辑卡随页面滚动,无需单独复位
        }
        cx.notify();
    }
    pub(super) fn preset_begin_edit(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.settings.command_presets.get(i).cloned() else {
            return;
        };
        // 内置预设只读,先「复制为自定义」再编辑
        if p.builtin {
            return;
        }
        let fields: Vec<PresetFieldEdit> = p
            .fields
            .iter()
            .map(|f| {
                let sug = f.suggest.as_ref();
                PresetFieldEdit {
                    key: new_input(&f.key, window, cx),
                    label: new_input(&f.label, window, cx),
                    default: new_input(&f.default, window, cx),
                    placeholder: new_input(&f.placeholder, window, cx),
                    optional: f.optional,
                    suggest_argv: new_argv(
                        sug.map(|s| s.argv.as_slice()).unwrap_or(&[]),
                        window,
                        cx,
                    ),
                    strip_prefix: new_input(
                        sug.map(|s| s.strip_prefix.as_str()).unwrap_or(""),
                        window,
                        cx,
                    ),
                    multi: sug.is_some_and(|s| s.multi),
                }
            })
            .collect();
        let resolve: Vec<PresetResolveEdit> = p
            .resolve
            .iter()
            .map(|r| PresetResolveEdit {
                key: new_input(&r.key, window, cx),
                argv: new_argv(&r.argv, window, cx),
            })
            .collect();
        let maps: Vec<PresetMapEdit> = p
            .map_specs
            .iter()
            .map(|m| PresetMapEdit {
                key: m.key.clone(),
                argv: new_argv(&m.argv, window, cx),
            })
            .collect();
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::Existing(i));
            d.p_err = None;
            d.p_notice = None;
            d.p_name.update(cx, |s, cx| s.set_value(p.name, window, cx));
            d.p_argv.update(cx, |s, cx| {
                s.set_value(crate::command::argv_to_text(&p.argv), window, cx)
            });
            d.p_local = p.local;
            d.p_ssh = p.ssh;
            d.p_fields = fields;
            d.p_resolve = resolve;
            d.p_level_cfg = p.level_config_id.clone();
            d.p_cols = p.column_config_ids.clone();
            d.p_maps = maps;
        }
        cx.notify();
    }
    /// 新增一个空白字段行
    pub(super) fn preset_field_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetFieldEdit {
            key: new_input("", window, cx),
            label: new_input("", window, cx),
            default: new_input("", window, cx),
            placeholder: new_input("", window, cx),
            optional: false,
            suggest_argv: new_argv(&[], window, cx),
            strip_prefix: new_input("", window, cx),
            multi: false,
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_fields.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_field_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_fields.len() {
                d.p_fields.remove(i);
            }
        }
        cx.notify();
    }
    pub(super) fn preset_field_toggle_optional(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.optional = !f.optional;
            }
        }
        cx.notify();
    }
    pub(super) fn preset_field_toggle_multi(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.multi = !f.multi;
            }
        }
        cx.notify();
    }
    /// 新增一条取值命令行
    pub(super) fn preset_resolve_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetResolveEdit {
            key: new_input("", window, cx),
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_resolve.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_resolve_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_resolve.len() {
                d.p_resolve.remove(i);
            }
        }
        cx.notify();
    }
    /// 预设编辑:新增一条字典映射命令(默认目标列取第一个扩展列)
    pub(super) fn preset_map_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .settings
            .column_configs
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let row = PresetMapEdit {
            key,
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_maps.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_map_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_maps.len() {
                d.p_maps.remove(i);
            }
        }
        cx.notify();
    }
    /// 切换预设对扩展列的引用勾选
    pub(super) fn preset_toggle_column(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(pos) = d.p_cols.iter().position(|x| x == id) {
                d.p_cols.remove(pos);
            } else {
                d.p_cols.push(id.to_string());
            }
        }
        cx.notify();
    }
    /// 内置预设行内直接勾选/取消某个扩展列(即时写回并标记已自定义)
    ///
    /// 不同于编辑卡里的 `p_cols` 暂存态:这里改的是已落盘的实际预设,因此顺手把
    /// `columns_customized` 置位,避免下次启动 backfill 又把默认列灌回来。
    pub(super) fn preset_builtin_toggle_column(
        &mut self,
        preset_id: &str,
        col_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == preset_id)
        else {
            return;
        };
        if let Some(pos) = p.column_config_ids.iter().position(|x| x == col_id) {
            p.column_config_ids.remove(pos);
        } else {
            p.column_config_ids.push(col_id.to_string());
        }
        p.columns_customized = true;
        self.schedule_save(cx);
        cx.notify();
    }
}
