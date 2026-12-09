// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 打开来源(本地文件/拖入/链接/最近)

use super::*;

impl AppView {
    // ---- 标签管理 ----

    pub(super) fn open_local(&mut self, path: String) {
        self.open_source(SourceParams::Local { path }, false);
    }
    /// 新建空白标签页:内嵌「打开日志源」表单,不启动 worker
    ///
    /// 每次点击都新建:旧实现遇到已存在的空白页会静默切过去,而当前就在空白页时
    /// `switch_tab` 因 `i == active` 直接返回,表现为「点 + 没有反应」
    /// (Windows 上从开始菜单启动即空白页,最容易碰到)。
    pub(super) fn add_blank_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 欢迎页只保留一个:已有欢迎页时切过去,不再重复创建
        if let Some(i) = self.tabs.iter().position(|t| t.welcome) {
            self.dialog = Dialog::None;
            if i == self.active {
                // 已在欢迎页:切换没有视觉变化,给一次轻提示,避免被当成点击失效
                self.show_toast(i18n::t("tab.blank.exists"), window.mouse_position(), cx);
            } else {
                self.switch_tab(i, window, cx);
            }
            return;
        }
        let mut t = Tab::blank(&self.settings, self.settings_rev, &mut self.engines);
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.dialog = Dialog::None;
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }
    /// 把空白标签页 ti 替换为已加载的日志标签页(保留 tab id)
    pub(super) fn open_in_tab(&mut self, ti: usize, params: SourceParams, remember: bool) {
        if ti >= self.tabs.len() {
            return;
        }
        // 时间线标签:打开动作变成「追加一个来源」;代码/CSV 文件不适合按时间合并,退回新标签页
        if self.tabs[ti].timeline.is_some() {
            let is_code = matches!(&params, SourceParams::Local { path }
                if kind_for_path(path) != DocKind::Log);
            if is_code {
                self.open_source(params, remember);
            } else {
                let mut params = params;
                if let Some(msg) = self.fill_from_keyring(&mut params) {
                    self.cred_notice = Some(msg);
                }
                self.add_timeline_member(ti, params.clone(), None);
                self.record_recent_opt(params, remember);
                self.dialog = Dialog::None;
            }
            return;
        }
        let id = self.tabs[ti].id;
        // CSV/TSV 与代码/配置文件:直接用对应的文档视图替换空白标签
        if let SourceParams::Local { path } = &params {
            if let Some(mut t) =
                document_tab_for_path(&self.settings, path, self.settings_rev, &mut self.engines)
            {
                t.id = id;
                self.tabs[ti] = t;
                self.active = ti;
                // 复用同一标签承载新文档:旧文档的 CSV 渲染态(选区/滚动/列宽缓存)作废
                self.csv_ui.remove(&id);
                self.rows_cache.invalidate();
                self.dialog = Dialog::None;
                self.record_recent_opt(params, remember);
                return;
            }
        }
        let mut t = Tab::open(
            &self.settings,
            params.clone(),
            self.settings_rev,
            &mut self.engines,
        );
        t.id = id;
        self.tabs[ti] = t;
        self.active = ti;
        self.rows_cache.invalidate();
        self.record_recent_opt(params, remember);
    }
    /// 把设置面板切到指定页(0 外观 / 6 快捷键 / 7 关于)
    pub(super) fn settings_goto(&mut self, page: usize) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = page.min(SETTINGS_PAGE_COUNT.saturating_sub(1));
        }
    }
    /// 从系统拖入本地文件:每个文件单独在新标签页打开(目录与非法路径忽略)
    pub(super) fn handle_file_drop(&mut self, paths: &ExternalPaths) {
        self.open_system_paths(paths.paths().to_vec());
    }
    /// 打开一批本地文件(拖入与系统「打开方式」共用):时间线标签里的
    /// 非代码文件追加为来源,其余每份日志新开一页
    pub(super) fn open_system_paths(&mut self, paths: Vec<std::path::PathBuf>) {
        // 拖到时间线标签里 = 追加来源;拖到普通标签照旧每份日志新开一页
        let tl = self
            .tabs
            .get(self.active)
            .filter(|t| t.timeline.is_some())
            .map(|t| t.id);
        for p in paths {
            if p.is_dir() {
                continue;
            }
            let Some(s) = p.to_str().map(str::to_string) else {
                continue;
            };
            match tl.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
                Some(ti) if kind_for_path(&s) == DocKind::Log => {
                    self.add_timeline_member(ti, SourceParams::Local { path: s }, None);
                }
                _ => self.open_local(s),
            }
        }
    }
    /// 日志内链接:URL 以 HTTP 日志源在新标签页打开;路径按当前源解析后在新标签页打开
    pub(super) fn open_from_link(&mut self, kind: LinkKind, text: String) {
        match kind {
            LinkKind::Url => {
                // 非 http/https 无法作为日志源,交给系统默认程序处理
                if !text.starts_with("http://") && !text.starts_with("https://") {
                    let _ = open::that(&text);
                    return;
                }
                self.open_source(
                    SourceParams::Http {
                        url: text,
                        auth: crate::source::HttpAuthKind::None,
                        user: None,
                        password: None,
                        token: None,
                        header_name: None,
                        header_value: None,
                    },
                    false,
                );
            }
            LinkKind::Path => {
                let params = match self.tabs.get(self.active).and_then(|t| t.params.clone()) {
                    Some(SourceParams::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                        path,
                    }) => {
                        // 相对路径按当前远端日志所在目录解析
                        let is_abs = text.starts_with('/')
                            || (text.len() >= 2 && text.as_bytes()[1] == b':');
                        let p = if is_abs {
                            text.clone()
                        } else {
                            let dir = std::path::Path::new(&path)
                                .parent()
                                .map(|d| d.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            format!("{dir}/{text}")
                        };
                        SourceParams::Ssh {
                            host,
                            port,
                            user,
                            auth,
                            proxy,
                            path: p,
                        }
                    }
                    _ => SourceParams::Local { path: text },
                };
                self.open_source(params, false);
            }
        }
    }
    /// 打开任意源:新标签 + 记录最近打开。
    /// 参数缺凭据时先尝试从系统钥匙串回填;取不到则继续打开,由 worker 报错(欢迎页路径会弹表单补录)。
    pub(super) fn open_source(&mut self, mut params: SourceParams, remember: bool) {
        if let Some(msg) = self.fill_from_keyring(&mut params) {
            self.cred_notice = Some(msg);
        }
        // 本地 CSV/TSV 与代码/配置文件:用对应的文档视图打开,不启动 tail worker
        if let SourceParams::Local { path } = &params {
            if let Some(mut t) =
                document_tab_for_path(&self.settings, path, self.settings_rev, &mut self.engines)
            {
                t.id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
                self.dialog = Dialog::None;
                self.rows_cache.invalidate();
                self.record_recent_opt(params, remember);
                return;
            }
        }
        let mut t = Tab::open(
            &self.settings,
            params.clone(),
            self.settings_rev,
            &mut self.engines,
        );
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.dialog = Dialog::None;
        self.record_recent_opt(params, remember);
    }
    /// 用钥匙串补齐参数中缺失的凭据;返回 None 表示无需凭据或已补齐
    pub(super) fn fill_from_keyring(&mut self, params: &mut SourceParams) -> Option<String> {
        if !params.needs_secret() {
            return None;
        }
        let key = key_of_params(params)?;
        match secrets::load(&key) {
            Ok(Some(sec)) if sec.apply(params) => None,
            Ok(_) => Some(i18n::t("ssh.creds.missing").into()),
            Err(e) => Some(i18n::tf("ssh.creds.reenter", &[("e", e)])),
        }
    }
    /// 跳板机勾选「记住」时,凭据同样只进钥匙串(以跳自己的 user@host:port 为键)
    pub(super) fn remember_jump_secrets(params: &SourceParams) {
        let (proxy, default_user) = match params {
            SourceParams::Ssh { proxy, user, .. } => (proxy, user.as_str()),
            SourceParams::Command {
                target: ExecTarget::Ssh { proxy, user, .. },
                ..
            } => (proxy, user.as_str()),
            _ => return,
        };
        let SshProxy::Jump { hosts, .. } = proxy else {
            return;
        };
        for h in hosts {
            if !h.remember {
                continue;
            }
            let sec = Secret::from_auth(&h.auth);
            if sec.is_empty() {
                continue;
            }
            let user = if h.user.trim().is_empty() {
                default_user
            } else {
                h.user.as_str()
            };
            let _ = secrets::save(&secrets::ssh_key(user, &h.host, h.port), &sec);
        }
    }
    /// 记录最近打开:设置文件里永远只存脱敏参数;勾选「记住连接」时把凭据写入系统钥匙串
    pub(super) fn record_recent_opt(&mut self, params: SourceParams, remember: bool) {
        if remember {
            Self::remember_jump_secrets(&params);
        }
        let secret = Secret::from_params(&params);
        let key = key_of_params(&params);
        let mut remembered = false;
        if remember {
            if let Some(k) = key.as_deref() {
                if !secret.is_empty() {
                    match secrets::save(k, &secret) {
                        Ok(()) => {
                            remembered = true;
                            self.cred_notice = None;
                        }
                        Err(e) => {
                            self.cred_notice =
                                Some(i18n::tf("ssh.creds.session_only", &[("e", e)]));
                        }
                    }
                }
            }
        }
        // 未新写入时,以钥匙串中是否已有条目为准(决定欢迎页是否提供「清除凭据」)
        if !remembered && !params.has_secret() {
            if let Some(k) = key.as_deref() {
                remembered = matches!(secrets::load(k), Ok(Some(_)));
            }
        }
        let stored = params.sanitized();
        let label = stored.label();
        let recents = &mut self.settings.recents;
        recents.retain(|r| r.label != label);
        recents.insert(
            0,
            Recent {
                label,
                params: stored,
                remembered,
            },
        );
        recents.truncate(self.settings.recents_limit.max(1));
        store::save(&self.settings);
    }
}
