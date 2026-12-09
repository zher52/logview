// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 标签页切换与关闭

use super::*;

impl AppView {
    pub(super) fn switch_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.active = i;
        // 普通点击切换标签时收起多选,避免残留选择造成误解
        self.tab_pick.clear();
        self.rows_cache.invalidate(); // 强制重建行尺寸
        let q = self.tabs[i].query.clone();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
    }
    pub(super) fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        // CSV 文档有未保存修改时先征求「保存 / 放弃 / 取消」,避免直接丢改动
        if let Some(id) = self.tabs.get(i).map(|t| t.id) {
            let dirty = self
                .tabs
                .get(i)
                .is_some_and(|t| t.is_csv() && t.csv_doc().is_some_and(|d| d.dirty));
            if dirty && self.csv_close_ask != Some(id) {
                self.active = i;
                self.csv_close_ask = Some(id);
                cx.notify();
                return;
            }
        }
        self.csv_close_ask = None;
        let was_settings = self.tabs.get(i).is_some_and(|t| t.settings);
        let closed_id = self.tabs.get(i).map(|t| t.id);
        if let Some(t) = self.tabs.get(i) {
            let _ = t.cmd_tx.send(Cmd::Stop);
        }
        self.tabs.remove(i);
        if let Some(id) = closed_id {
            // 关闭标签页时丢弃它的待确认主机,并关闭对应弹窗
            self.host_key_queue.retain(|(t, _)| *t != id);
            // CSV 渲染态按标签 id 挂在 AppView 上,标签关闭后一并释放
            self.csv_ui.remove(&id);
            self.tab_pick.retain(|t| *t != id);
            if let Dialog::HostKey(f) = &self.dialog {
                if f.tab == id {
                    self.dialog = Dialog::None;
                    self.show_next_host_key();
                }
            }
        }
        if was_settings {
            // 关闭设置页:面板状态释放(改动已实时写入设置)
            self.settings_panel = None;
        }
        // 关闭最后一个标签页后自动补一个空白标签页,不再显示空状态页
        if self.tabs.is_empty() {
            self.active = 0;
            self.add_blank_tab(window, cx);
            return;
        }
        if i < self.active {
            self.active -= 1;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        let q = self
            .tabs
            .get(self.active)
            .map(|t| t.query.clone())
            .unwrap_or_default();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
    }
    /// 关闭其他标签页(保留第 keep 个)
    pub(super) fn close_other_tabs(
        &mut self,
        keep: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(keep_id) = self.tabs.get(keep).map(|t| t.id) else {
            return;
        };
        let mut i = self.tabs.len();
        while i > 0 {
            i -= 1;
            if self.tabs.get(i).map(|t| t.id) != Some(keep_id) {
                self.close_tab(i, window, cx);
            }
        }
    }
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub(super) fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }
    /// 界面字体族:设置为空时跟随主题内置 UI 字体
    pub(super) fn ui_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.ui_font_family.trim();
        if f.is_empty() {
            cx.theme().font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }
    /// 日志字体族:设置为空时跟随主题内置等宽字体
    pub(super) fn log_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.log_font_family.trim();
        if f.is_empty() {
            cx.theme().mono_font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }
    // ---- 打开文件 ----

    /// 空白标签页的「浏览…」:选一个本地文件后直接在该标签页打开
    pub(super) fn welcome_browse(&mut self, ti: usize, cx: &mut Context<Self>) {
        let id = self.tabs.get(ti).map(|t| t.id);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let path = paths
                    .into_iter()
                    .find(|p| p.is_file())
                    .and_then(|p| p.to_str().map(str::to_string));
                if let Some(path) = path {
                    this.update(cx, |v, _cx| {
                        // 标签页可能已被关闭:按 id 找回,找不到就新开一个
                        let target =
                            id.and_then(|id| v.tabs.iter().position(|t| t.id == id && t.welcome));
                        let params = SourceParams::Local { path };
                        if let Some(ti) = target {
                            v.open_in_tab(ti, params, false);
                        } else {
                            v.open_source(params, false);
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();
    }
    // ---- 对话框管理 ----

    pub(super) fn close_dialog(&mut self) {
        self.dialog = Dialog::None;
    }
}
