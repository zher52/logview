// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 级别规则配置页

use super::*;

impl AppView {
    /// 选中配置当前是否只读(内置配置未解锁时只读)
    pub(super) fn config_readonly(&self) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        !d.cfg_unlock
            && self
                .settings
                .configs
                .get(d.sel_config)
                .is_some_and(|c| c.built_in)
    }
    /// 内置配置的只读 / 编辑切换:回到只读前先把输入框内容落回设置,避免丢改动
    pub(super) fn toggle_config_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(unlocked) = self.settings_panel.as_ref().map(|d| d.cfg_unlock) else {
            return;
        };
        if unlocked {
            // 走正常提交路径:写回规则并触发重分析,然后按落盘内容刷新输入框
            self.commit_set_field(SetField::RuleText, cx);
            self.load_rule_inputs(window, cx);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.cfg_unlock = !unlocked;
        }
        cx.notify();
    }
    pub(super) fn select_config(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        if i < self.settings.configs.len() {
            if let Some(d) = self.settings_panel.as_mut() {
                d.sel_config = i;
                // 内置配置默认只读:每切换一次都重新上锁
                d.cfg_unlock = false;
            }
        }
        self.load_rule_inputs(window, cx);
    }
    /// 把选中配置的规则装进输入框：条数相同则原地换内容（不重建实体、不触发失焦提交），
    /// 条数变了才重建。反复切换配置页签因此只剩一次赋值 + 着色重算。
    pub(super) fn load_rule_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.sel_config) else {
            return;
        };
        let rules = self
            .settings
            .configs
            .get(sel)
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        let same_len = self
            .settings_panel
            .as_ref()
            .is_some_and(|d| d.rule_inputs.len() == rules.len());
        if !same_len {
            self.rebuild_rule_inputs(window, cx);
            return;
        }
        let light = !cx.theme().mode.is_dark();
        let inputs = self
            .settings_panel
            .as_ref()
            .map(|d| d.rule_inputs.clone())
            .unwrap_or_default();
        for (i, (re, fl)) in inputs.into_iter().enumerate() {
            let Some(rule) = rules.get(i) else { break };
            let regex = rule.regex.clone();
            let flags = rule.flags.clone();
            re.update(cx, |s, cx| {
                if s.value() != regex {
                    s.set_value(regex.clone(), window, cx);
                }
                s.set_decorations(crate::code_input::decorations(&regex, light), cx);
            });
            fl.update(cx, |s, cx| {
                if s.value() != flags {
                    s.set_value(flags.clone(), window, cx);
                }
            });
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.deco_light = Some(light);
        }
    }
    /// 从搜索结果跳转到「分析配置」页并选中该配置
    pub(super) fn open_config_page(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.settings_panel.as_ref().map(|d| d.search.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = 2;
            if i < self.settings.configs.len() {
                d.sel_config = i;
                d.cfg_unlock = false;
            }
        }
        if let Some(s) = search {
            s.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.rebuild_rule_inputs(window, cx);
    }
    pub(super) fn add_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        self.settings.configs.push(crate::level::LevelConfig {
            id: format!(
                "custom-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|t| t.as_millis())
                    .unwrap_or(0)
            ),
            name: i18n::t("configs.new_short").into(),
            enabled: true,
            built_in: false,
            rules: vec![crate::level::Rule {
                auto: true,
                level: crate::level::INFO,
                regex: String::new(),
                flags: "i".into(),
            }],
        });
        let idx = self.settings.configs.len() - 1;
        if let Some(d) = self.settings_panel.as_mut() {
            d.sel_config = idx;
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(2);
        }
    }
    pub(super) fn del_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        let idx = self.settings_panel.as_ref().map(|d| d.sel_config);
        let Some(idx) = idx else { return };
        let del_ok = self.settings.configs.get(idx).is_some_and(|c| !c.built_in);
        if del_ok {
            self.settings.configs.remove(idx);
            if let Some(d) = self.settings_panel.as_mut() {
                if d.sel_config >= self.settings.configs.len() {
                    d.sel_config = self.settings.configs.len().saturating_sub(1);
                }
            }
        }
        self.rebuild_rule_inputs(window, cx);
        if del_ok {
            self.settings_apply(true, cx);
        }
    }
    pub(super) fn toggle_config_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.configs.get_mut(i) {
            c.enabled = !c.enabled;
        }
        self.settings_apply(true, cx);
    }
    /// 把某个内置配置恢复为出厂规则(规则被改坏时的一键修复)
    pub(super) fn reset_builtin_config(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_rule_inputs(cx);
        let Some(id) = self.settings.configs.get(i).map(|c| c.id.clone()) else {
            return;
        };
        let Some(def) = crate::level::builtin_configs()
            .into_iter()
            .find(|c| c.id == id)
        else {
            return;
        };
        if let Some(c) = self.settings.configs.get_mut(i) {
            *c = def;
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            // 恢复出厂规则后重新上锁,回到只读浏览
            d.cfg_unlock = false;
            d.cfg_notice = Some(i18n::t("configs.restored_one").into());
        }
        cx.notify();
    }
    /// 把所有内置配置恢复为出厂规则(自定义配置不动)
    pub(super) fn reset_all_builtins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        let defaults = crate::level::builtin_configs();
        for c in self.settings.configs.iter_mut() {
            if let Some(def) = defaults.iter().find(|d| d.id == c.id) {
                *c = def.clone();
            }
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.cfg_notice = Some(i18n::t("configs.builtin_restored_all").into());
        }
        cx.notify();
    }
    pub(super) fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(c) = self.settings.configs.get_mut(idx) {
            c.rules.push(crate::level::Rule {
                auto: true,
                level: crate::level::INFO,
                regex: String::new(),
                flags: "i".into(),
            });
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(2);
        }
    }
    pub(super) fn del_rule(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(c) = self.settings.configs.get_mut(idx) {
            if c.rules.len() > 1 {
                c.rules.remove(i);
            }
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
    }
    pub(super) fn toggle_rule_auto(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(r) = self
            .settings
            .configs
            .get_mut(idx)
            .and_then(|c| c.rules.get_mut(i))
        {
            r.auto = !r.auto;
        }
        self.settings_apply(true, cx);
    }
    pub(super) fn cycle_rule_level(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(r) = self
            .settings
            .configs
            .get_mut(idx)
            .and_then(|c| c.rules.get_mut(i))
        {
            r.auto = false;
            r.level = (r.level + 1) % LEVEL_COUNT as u8;
        }
        self.settings_apply(true, cx);
    }
}
