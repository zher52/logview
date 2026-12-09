// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! URL 来源表单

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
}
