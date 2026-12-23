// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 全局按键处理

use super::*;

impl AppView {
    /// 根节点快捷键(egui 版同):⌘T 打开源、⌘W 关标签、⌘F 聚焦检索、⌘K 清屏、
    /// ⌘, 设置、⌘C 复制选中行、⌘G 跳转到行、Esc 关弹层
    pub(super) fn handle_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &e.keystroke;
        // CSV/TSV 文档视图有自己的按键语义(单元格导航 / 撤销 / 保存 / 复制粘贴)
        if matches!(self.dialog, Dialog::None)
            && self
                .settings_panel
                .as_ref()
                .and_then(|d| d.capture.clone())
                .is_none()
            && self.csv_handle_key(e, window, cx)
        {
            return;
        }
        if ks.key == "escape" {
            // 录制中优先取消录制
            if let Some(d) = self.settings_panel.as_mut() {
                if d.capture.take().is_some() {
                    d.sc_notice = Some(i18n::t("common.discard").into());
                    cx.notify();
                    return;
                }
            }
            if !matches!(self.dialog, Dialog::None) {
                let restore_focus = matches!(self.dialog, Dialog::Goto(_));
                self.close_dialog();
                if restore_focus {
                    let h = self.focus_handle.clone();
                    window.focus(&h, cx);
                }
                cx.notify();
            } else if self.config_menu.is_some() {
                self.close_config_menu();
            } else if self.encoding_menu.is_some() {
                self.close_encoding_menu();
            } else if self.recents_confirm {
                self.welcome_cancel_clear(cx);
            }
            return;
        }
        // 快捷键录制:下一次带修饰键的组合写入设置
        if let Some(action) = self.settings_panel.as_ref().and_then(|d| d.capture.clone()) {
            let secondary = ks.modifiers.secondary(cx);
            match keystroke_spec(ks, secondary) {
                Some(spec) => self.assign_shortcut(&action, spec, cx),
                None => {
                    if let Some(d) = self.settings_panel.as_mut() {
                        d.sc_notice = Some(i18n::t("shortcut.modifier_required").into());
                    }
                    cx.notify();
                }
            }
            return;
        }
        // 普通分发:按设置里的绑定匹配(未改过时即默认 ⌘T/⌘W/…)
        let secondary = ks.modifiers.secondary(cx);
        let Some(spec) = keystroke_spec(ks, secondary) else {
            return;
        };
        let hit = store::SHORTCUT_ACTIONS
            .iter()
            .map(|(a, _)| *a)
            .find(|a| self.settings.shortcut(a) == spec);
        match hit {
            Some("new_tab") => self.add_blank_tab(window, cx),
            Some("close_tab") => self.close_tab(self.active, window, cx),
            Some("find") => {
                let h = self.search_input.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                cx.notify();
            }
            Some("clear") => self.clear_screen(cx),
            Some("settings") => self.open_settings_tab(None, window, cx),
            Some("copy_row") => self.copy_selection(cx),
            Some("save_code") => self.save_code(window, cx),
            Some("goto_line") => self.open_goto_dialog(window, cx),
            _ => {}
        }
    }
}
