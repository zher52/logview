// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 最近打开清理

use super::*;

impl AppView {
    /// 最近打开:先尝试钥匙串回填;凭据缺失则弹表单预填,避免直接认证失败
    pub(super) fn welcome_open_recent(
        &mut self,
        ti: usize,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 打开记录属于其他操作,顺手退出清除确认态
        self.recents_confirm = false;
        let Some(r) = self.settings.recents.get(idx).cloned() else {
            return;
        };
        let mut params = r.params;
        if let Some(msg) = self.fill_from_keyring(&mut params) {
            self.prompt_credentials(params, msg, window, cx);
            return;
        }
        if self
            .tabs
            .get(ti)
            .is_some_and(|t| t.welcome || t.timeline.is_some())
        {
            self.open_in_tab(ti, params, false);
        } else {
            self.open_source(params, false);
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
}
