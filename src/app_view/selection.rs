// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 检索命中与选区导航

use super::*;

impl AppView {
    /// 检索结果跳转:在 matched 中循环,把命中行滚到视口中间,并解除跟随(egui 版同)
    pub(super) fn jump_match(&mut self, next: bool, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        if t.matched.is_empty() {
            return;
        }
        let len = t.matched.len();
        let idx = if next {
            (t.match_cursor + 1) % len
        } else {
            (t.match_cursor + len - 1) % len
        };
        let real = t.matched[idx];
        // 过滤模式下命中行可能不可见,退化为不改位置;被折叠时先展开所在组
        let Some(row) = t.row_index(real) else {
            return;
        };
        t.match_cursor = idx;
        t.follow = false;
        self.rows_cache.invalidate();
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
        self.list.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify();
    }
    /// 行选中:普通点击重置为单行,Shift/⌘ 点击扩选(egui 版同)
    pub(super) fn select_row(
        &mut self,
        li: usize,
        extend: bool,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if (extend || cmd) && t.sel_anchor.is_some() {
            t.sel_focus = Some(li);
        } else {
            t.sel_anchor = Some(li);
            t.sel_focus = Some(li);
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }
    /// 当前活动标签选中行的文本;无选区时返回 None
    pub(super) fn selected_text(&self) -> Option<String> {
        self.tabs.get(self.active).and_then(Tab::selected_text)
    }
    /// 右键命中的行若不在当前选区内,先把它设为单行选区;
    /// 已在选区内则保留现有多行选择,避免右键破坏用户的选区
    pub(super) fn select_row_for_context(
        &mut self,
        li: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if t.sel_range().is_some_and(|(a, b)| li >= a && li <= b) {
            return;
        }
        t.sel_anchor = Some(li);
        t.sel_focus = Some(li);
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }
    /// 复制选中行的文本(⌘C);未选中时不动作
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }
    /// Copy action 拦截(注册在根节点,先于 gpui-kit 基础根的原生选区复制)。
    ///
    /// 基础根按参与者(每行消息列一段、推断时间列碎片)排序拼接拖选文本,
    /// 多行拖选会得到「时间在前、一行散成多行」的碎片;这里按日志语义重排:
    /// 多行拖选给完整原始行,行内拖选仍给片段,其余传播(代码 / CSV 视图
    /// 与无选区时维持原行为)。
    pub(super) fn handle_copy_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            cx.propagate();
            return;
        };
        if !t.is_log() {
            cx.propagate();
            return;
        }
        let dragged = gpui_kit::base::TextSelection::selected_text(window, cx);
        let text = log_copy_text(&dragged, t.drag_rows, t.selected_text());
        match text {
            Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            None => cx.propagate(),
        }
    }
    /// 开始录制某动作的新快捷键(焦点交还根节点,否则收不到按键)
    pub(super) fn begin_shortcut_capture(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = Some(action.to_string());
            d.sc_notice = Some(i18n::t("shortcut.record_hint").into());
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }
    pub(super) fn cancel_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
        }
        cx.notify();
    }
    /// 写入新快捷键;与其他动作撞键时互换,保证一键一用
    pub(super) fn assign_shortcut(&mut self, action: &str, spec: String, cx: &mut Context<Self>) {
        let old = self.settings.shortcut(action);
        let conflict = store::SHORTCUT_ACTIONS
            .iter()
            .map(|(a, desc)| (*a, *desc))
            .find(|(a, _)| *a != action && self.settings.shortcut(a) == spec);
        if let Some((other, _)) = conflict {
            self.settings.shortcuts.insert(other.to_string(), old);
        }
        self.settings
            .shortcuts
            .insert(action.to_string(), spec.clone());
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
            d.sc_notice = Some(match conflict {
                Some((_, desc)) => i18n::tf("shortcut.swapped", &[("desc", i18n::td(desc))]),
                None => i18n::tf("shortcut.set", &[("shortcut", shortcut_label(&spec))]),
            });
        }
        cx.notify();
    }
    pub(super) fn reset_shortcut(&mut self, action: &str, cx: &mut Context<Self>) {
        self.settings.shortcuts.remove(action);
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
            d.sc_notice = Some(i18n::t("shortcut.restored").into());
        }
        cx.notify();
    }
}
