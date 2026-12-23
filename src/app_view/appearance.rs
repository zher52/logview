// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 界面显示开关与语言

use super::*;

impl AppView {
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
            Dialog::Goto(f) => {
                set_input_placeholder(&f.input, i18n::t("goto.placeholder"), window, cx);
            }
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
