// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! url 相关

use super::*;

impl AppView {
    pub(super) fn url_set_auth(&mut self, i: usize) {
        if let Dialog::Url(f) = &mut self.dialog {
            f.auth = i;
            f.err = None;
        }
    }
    pub(super) fn url_set_remember(&mut self, on: bool) {
        if let Dialog::Url(f) = &mut self.dialog {
            f.remember = on;
            f.err = None;
        }
    }
    /// 删除一条已保存的 URL 凭据:先删钥匙串条目,再把对应最近打开标记为未保存
    pub(super) fn url_cred_delete(&mut self, key: String, cx: &mut Context<Self>) {
        let notice = match secrets::delete(&key) {
            Ok(()) => i18n::t("http.creds.deleted").to_string(),
            Err(e) => i18n::tf("error.delete_failed", &[("e", e.to_string())]),
        };
        let mut changed = false;
        for r in &mut self.settings.recents {
            if r.remembered && secrets::key_of(&r.params).as_deref() == Some(key.as_str()) {
                r.remembered = false;
                changed = true;
            }
        }
        if changed {
            self.schedule_save(cx);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.url_cred_notice = Some(notice);
        }
        cx.notify();
    }
    /// 提交 URL 表单:网址 + 认证(无 / Basic / Bearer / API Key / 自定义头)
    pub(super) fn url_submit(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Url(f)) = Some(&self.dialog) else {
            return;
        };
        let get = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let url = get(&f.url);
        let auth = f.auth;
        let remember = f.remember;
        let retry = f.retry;
        let user = get(&f.user).trim().to_string();
        let password = get(&f.password);
        let token = get(&f.token).trim().to_string();
        let header_name = get(&f.header_name).trim().to_string();
        let header_value = get(&f.header_value);

        let u = url.trim();
        let err = match validate_url_addr(u) {
            Some(e) => Some(e),
            None => match auth {
                1 if user.is_empty() => {
                    Some(i18n::t("validation.basic_needs_username").to_string())
                }
                2 if token.is_empty() => Some(i18n::t("validation.bearer_needs_token").to_string()),
                3 | 4 => {
                    let name = if header_name.is_empty() && auth == 3 {
                        "X-API-Key"
                    } else {
                        header_name.as_str()
                    };
                    if name.is_empty() {
                        Some(i18n::t("validation.header_name_required").to_string())
                    } else if header_value.is_empty() {
                        Some(i18n::t("validation.header_value_required").to_string())
                    } else if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "host" | "content-length" | "transfer-encoding" | "connection"
                    ) {
                        Some(i18n::tf(
                            "error.header_not_allowed",
                            &[("name", name.to_string())],
                        ))
                    } else if !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                    {
                        Some(i18n::t("validation.header_name_charset").to_string())
                    } else {
                        None
                    }
                }
                _ => None,
            },
        };
        if let Some(e) = err {
            if let Dialog::Url(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }

        let (kind, user, password, token, header_name, header_value) = match auth {
            1 => (
                crate::source::HttpAuthKind::Basic,
                Some(user).filter(|s| !s.is_empty()),
                Some(password).filter(|s| !s.is_empty()),
                None,
                None,
                None,
            ),
            2 => (
                crate::source::HttpAuthKind::Bearer,
                None,
                None,
                Some(token),
                None,
                None,
            ),
            3 => (
                crate::source::HttpAuthKind::ApiKey,
                None,
                None,
                None,
                Some(if header_name.is_empty() {
                    "X-API-Key".to_string()
                } else {
                    header_name
                }),
                Some(header_value),
            ),
            4 => (
                crate::source::HttpAuthKind::Header,
                None,
                None,
                None,
                Some(header_name),
                Some(header_value),
            ),
            _ => (
                crate::source::HttpAuthKind::None,
                None,
                None,
                None,
                None,
                None,
            ),
        };
        let params = SourceParams::Http {
            url: u.to_string(),
            auth: kind,
            user,
            password,
            token,
            header_name,
            header_value,
        };
        // 认证失败重试:在原标签页重新打开,不再新开标签
        if let Some(id) = retry {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.open_in_tab(i, params, remember);
                self.dialog = Dialog::None;
                return;
            }
        }
        let target = self.active;
        if self.tabs.get(target).is_some_and(|t| t.welcome) {
            self.open_in_tab(target, params, remember);
            self.dialog = Dialog::None;
        } else {
            self.open_source(params, remember);
        }
    }
    /// 从最近打开里移除一条;URL 记录按设置同时清除钥匙串凭据
    pub(super) fn welcome_remove_recent(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.settings.recents.len() {
            return;
        }
        let r = self.settings.recents.remove(idx);
        self.purge_recent_cred(&r);
        self.recents_confirm = false;
        self.schedule_save(cx);
        cx.notify();
    }
    /// 退出「清除最近打开」的二次确认
    pub(super) fn welcome_cancel_clear(&mut self, cx: &mut Context<Self>) {
        self.recents_confirm = false;
        cx.notify();
    }
    /// 清空最近打开:首次点击进入待确认,再次点击执行
    pub(super) fn welcome_clear_recents(&mut self, cx: &mut Context<Self>) {
        if !self.recents_confirm {
            self.recents_confirm = true;
            cx.notify();
            return;
        }
        let all: Vec<Recent> = std::mem::take(&mut self.settings.recents);
        for r in &all {
            self.purge_recent_cred(r);
        }
        self.recents_confirm = false;
        self.schedule_save(cx);
        cx.notify();
    }
    /// 删除某条 URL 最近打开时,按设置清理其钥匙串凭据(SSH 凭据不在此列)
    pub(super) fn purge_recent_cred(&mut self, r: &Recent) {
        if !self.settings.recents_purge_creds || !r.remembered {
            return;
        }
        if !matches!(r.params, SourceParams::Http { .. }) {
            return;
        }
        if let Some(k) = secrets::key_of(&r.params) {
            if let Err(e) = secrets::delete(&k) {
                self.cred_notice = Some(i18n::tf(
                    "error.creds_delete_failed",
                    &[("e", e.to_string())],
                ));
            }
        }
    }
    /// 「删除 URL 记录时清除凭据」开关
    pub(super) fn toggle_recents_purge(&mut self, cx: &mut Context<Self>) {
        self.settings.recents_purge_creds = !self.settings.recents_purge_creds;
        self.settings_apply(false, cx);
    }
    /// 导出分析配置为 JSON(与导入同一格式:配置数组)
    pub(super) fn export_configs(&mut self, cx: &mut Context<Self>) {
        let json = serde_json::to_string_pretty(&self.settings.configs).unwrap_or_default();
        let dir = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some("logview-configs.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let msg = match std::fs::write(&path, &json) {
                Ok(()) => i18n::tf("configs.exported", &[("path", path.display().to_string())]),
                Err(e) => i18n::tf("configs.export_failed", &[("e", e.to_string())]),
            };
            this.update(cx, |v, cx| {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// 导入分析配置 JSON:整体替换配置列表,并立即重分析全部标签
    pub(super) fn import_configs(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(p) = paths.first() else { return };
            let (cfg, msg) = match std::fs::read_to_string(p) {
                Ok(txt) => match serde_json::from_str::<Vec<LevelConfig>>(&txt) {
                    Ok(list) if !list.is_empty() => {
                        let n = list.len();
                        (
                            Some(list),
                            i18n::tf("configs.imported", &[("n", n.to_string())]),
                        )
                    }
                    _ => (None, i18n::t("configs.import_invalid").to_string()),
                },
                Err(e) => (
                    None,
                    i18n::tf("configs.import_failed", &[("e", e.to_string())]),
                ),
            };
            this.update(cx, |v, cx| {
                if let Some(cfgs) = cfg {
                    v.settings.configs = cfgs;
                    v.settings_apply(true, cx);
                }
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// 显示行号:立即生效
    pub(super) fn toggle_show_line_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.show_line_numbers = !self.settings.show_line_numbers;
        self.settings_apply(false, cx);
    }
    /// 显示时间戳:立即生效(列宽变化会重算自动换行宽度,settings_apply 已清行缓存)
    pub(super) fn toggle_show_timestamps(&mut self, cx: &mut Context<Self>) {
        self.settings.show_timestamps = !self.settings.show_timestamps;
        self.settings_apply(false, cx);
    }
    /// 切换界面语言:同步 gpui-kit 组件文案、窗口标题与已存在输入框的占位符
    pub(super) fn set_language(
        &mut self,
        lang: i18n::Lang,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if i18n::lang() == lang {
            return;
        }
        self.settings.language = lang.code().to_string();
        i18n::set(lang);
        gpui_kit::component::set_locale(lang.locale());
        window.set_window_title(i18n::t("app.name"));
        self.refresh_placeholders(window, cx);
        self.settings_apply(false, cx);
        cx.notify();
    }
    /// 刷新仍存活的输入框占位符:这些文本在创建 InputState 时写入,之后不会自动跟随语言
    pub(super) fn refresh_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        set_input_placeholder(
            &self.search_input,
            i18n::t("search.placeholder"),
            window,
            cx,
        );
        if let Some(d) = self.settings_panel.as_ref() {
            set_input_placeholder(
                &d.search,
                i18n::t("settings.search.placeholder"),
                window,
                cx,
            );
        }
        match &self.dialog {
            Dialog::Ssh(f) => {
                set_input_placeholder(&f.host, i18n::t("ssh.host.placeholder"), window, cx);
                set_input_placeholder(&f.user, i18n::t("ssh.username"), window, cx);
                set_input_placeholder(
                    &f.password,
                    i18n::t("ssh.password.agent_placeholder"),
                    window,
                    cx,
                );
                refresh_cmd_placeholders(&f.cmd, window, cx);
            }
            Dialog::Cmd(f) => refresh_cmd_placeholders(&f.fields, window, cx),
            Dialog::AddSrc => {}
            Dialog::Time(f) => {
                set_input_placeholder(&f.from, i18n::t("timeline.time.placeholder"), window, cx);
                set_input_placeholder(&f.to, i18n::t("timeline.time.placeholder"), window, cx);
            }
            Dialog::Url(f) => {
                set_input_placeholder(&f.user, i18n::t("ssh.username"), window, cx);
                set_input_placeholder(&f.password, i18n::t("ssh.password"), window, cx);
                set_input_placeholder(&f.header_value, i18n::t("http.header.value"), window, cx);
            }
            Dialog::None | Dialog::HostKey(_) | Dialog::Aggregate(_) | Dialog::SearchGroups(_) => {}
        }
    }
}
