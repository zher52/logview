// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! settings_core 相关

use super::*;

impl AppView {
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
    /// 把选中的时间格式配置装进右侧编辑框(格式条数变了才重建输入实体)
    pub(super) fn load_ts_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let sel = d.ts_sel;
        let same_len = self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| d.ts_inputs.len() == c.formats.len());
        if !same_len {
            self.rebuild_ts_inputs(window, cx);
            return;
        }
        let name_e = d.ts_name.clone();
        let inputs = d.ts_inputs.clone();
        let (name, formats) = self
            .settings
            .ts_configs
            .get(sel)
            .map(|c| (c.name.clone(), c.formats.clone()))
            .unwrap_or_default();
        name_e.update(cx, |s, cx| {
            if s.value() != name {
                s.set_value(name.clone(), window, cx);
            }
        });
        let light = !cx.theme().mode.is_dark();
        for (e, f) in inputs.iter().zip(formats.iter()) {
            let f = f.clone();
            e.update(cx, |s, cx| {
                if s.value() != f {
                    s.set_value(f.clone(), window, cx);
                }
                s.set_decorations(crate::code_input::chrono_decorations(&f, light), cx);
            });
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_bad = formats
                .iter()
                .map(|f| !f.trim().is_empty() && crate::timestamps::validate_format(f).is_err())
                .collect();
            d.ts_err = None;
        }
    }
    /// 按选中配置的格式数重建输入框,并订阅「防抖写回 / 回车与失焦立即生效」
    pub(super) fn rebuild_ts_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some((name, formats)) = self
            .settings
            .ts_configs
            .get(sel)
            .map(|c| (c.name.clone(), c.formats.clone()))
        else {
            return;
        };
        let name_e = self.settings_panel.as_ref().map(|d| d.ts_name.clone());
        if let Some(e) = name_e {
            e.update(cx, |s, cx| s.set_value(name.clone(), window, cx));
        }
        let light = !cx.theme().mode.is_dark();
        let mut inputs: Vec<Entity<TextareaState>> = Vec::new();
        let mut bad_flags: Vec<bool> = Vec::new();
        for (idx, f) in formats.iter().enumerate() {
            let text = f.clone();
            let bad = !text.trim().is_empty() && crate::timestamps::validate_format(&text).is_err();
            bad_flags.push(bad);
            let e = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(1)
                    .soft_wrap(false) // 格式串不折行:超长时在框内横向滚动
                    .submit_on_enter(true) // Enter 提交而不插入换行
            });
            e.update(cx, |s, cx| {
                s.set_value(text.clone(), window, cx);
                s.set_decorations(crate::code_input::chrono_decorations(&text, light), cx);
            });
            // 每次改动重算着色 + 防抖写回;Enter/失焦立即提交
            cx.subscribe(&e, move |v, e, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let light = !cx.theme().mode.is_dark();
                    e.update(cx, |s, cx| {
                        let text = s.value().to_string();
                        s.set_decorations(crate::code_input::chrono_decorations(&text, light), cx);
                    });
                    // 行内红框:输入时就判断这条格式能否被解析
                    let bad = {
                        let text = e.read(cx).value().trim().to_string();
                        !text.is_empty() && crate::timestamps::validate_format(&text).is_err()
                    };
                    if let Some(d) = v.settings_panel.as_mut() {
                        if let Some(b) = d.ts_bad.get_mut(idx) {
                            *b = bad;
                        }
                    }
                    cx.notify();
                    v.schedule_set_field(SetField::TsFormat, cx);
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    v.commit_set_field(SetField::TsFormat, cx)
                }
                _ => {}
            })
            .detach();
            inputs.push(e);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_inputs = inputs;
            d.ts_bad = bad_flags;
            d.ts_err = None;
        }
    }
    /// 把输入框内容写回选中配置(逐行校验;有非法格式时保留原配置并提示)
    pub(super) fn sync_ts_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        let (sel, unlocked) = (d.ts_sel, d.ts_unlock);
        let editable = self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| !c.built_in || unlocked);
        if !editable {
            return false;
        }
        let name = d.ts_name.read(cx).value().trim().to_string();
        let rows: Vec<String> = d
            .ts_inputs
            .iter()
            .map(|e| e.read(cx).value().trim().to_string())
            .collect();
        let bad_flags: Vec<bool> = rows
            .iter()
            .map(|f| !f.is_empty() && crate::timestamps::validate_format(f).is_err())
            .collect();
        let mut formats: Vec<String> = Vec::new();
        let mut bad: Option<String> = None;
        for (f, bad_flag) in rows.iter().zip(bad_flags.iter()) {
            if f.is_empty() {
                continue;
            }
            if *bad_flag {
                bad = Some(f.clone());
                break;
            }
            formats.push(f.clone());
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_bad = bad_flags;
        }
        let err = if let Some(f) = bad {
            Some(i18n::tf("ts.formats.invalid", &[("fmt", f)]))
        } else if formats.is_empty() {
            Some(i18n::t("ts.formats.empty").to_string())
        } else {
            None
        };
        if let Some(e) = err {
            if let Some(d) = self.settings_panel.as_mut() {
                d.ts_err = Some(e);
            }
            return false;
        }
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return false;
        };
        let mut changed = false;
        if !name.is_empty() && cfg.name != name {
            cfg.name = name;
            changed = true;
        }
        if cfg.formats != formats {
            cfg.formats = formats;
            changed = true;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_err = None;
        }
        changed
    }
    pub(super) fn select_ts_config(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_ts_inputs(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = i;
            // 内置配置默认只读:每切换一次都重新上锁
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        cx.notify();
    }
    /// 内置时间格式配置:解锁编辑 / 重新上锁
    pub(super) fn toggle_ts_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = !d.ts_unlock;
            d.ts_err = None;
        }
        cx.notify();
    }
    /// 新增一套自定义时间格式配置(`%Y-%m-%d %H:%M:%S` 作起点)
    pub(super) fn add_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let id = format!(
            "custom-ts-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|t| t.as_millis())
                .unwrap_or(0)
        );
        self.settings.ts_configs.push(TimestampConfig {
            id,
            name: i18n::t("ts.new_short").into(),
            enabled: true,
            built_in: false,
            formats: vec!["%Y-%m-%d %H:%M:%S".into()],
        });
        let idx = self.settings.ts_configs.len() - 1;
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = idx;
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(3);
        }
        cx.notify();
    }
    pub(super) fn del_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        if !self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| !c.built_in)
        {
            return;
        }
        self.settings.ts_configs.remove(sel);
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = sel.min(self.settings.ts_configs.len().saturating_sub(1));
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }
    /// 内置时间格式恢复为出厂配置
    pub(super) fn reset_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(id) = self.settings.ts_configs.get(sel).map(|c| c.id.clone()) else {
            return;
        };
        let Some(def) = crate::timestamps::builtin_configs()
            .into_iter()
            .find(|c| c.id == id)
        else {
            return;
        };
        if let Some(c) = self.settings.ts_configs.get_mut(sel) {
            *c = def;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = false;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }
    /// 所有内置时间格式恢复出厂(自定义配置不动)
    pub(super) fn reset_all_ts_builtins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let defaults = crate::timestamps::builtin_configs();
        for c in &mut self.settings.ts_configs {
            if !c.built_in {
                continue;
            }
            if let Some(def) = defaults.iter().find(|b| b.id == c.id) {
                *c = def.clone();
            }
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = false;
            d.ts_notice = Some(i18n::t("ts.restored").into());
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }
    pub(super) fn toggle_ts_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.ts_configs.get_mut(i) {
            c.enabled = !c.enabled;
        }
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }
    /// 追加一条格式串(给一个常用模板,避免出现空行)
    pub(super) fn add_ts_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return;
        };
        cfg.formats.push("%Y-%m-%d %H:%M:%S".into());
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(3);
        }
        cx.notify();
    }
    pub(super) fn del_ts_format(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return;
        };
        // 至少保留一条格式,否则这套配置就没有意义
        if cfg.formats.len() <= 1 || i >= cfg.formats.len() {
            return;
        }
        cfg.formats.remove(i);
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }
    /// 时间格式配置变化后:所有已打开的标签重算行时间(过滤结果随之更新)
    pub(super) fn restamp_all(&mut self) {
        // 引擎只编译一次,所有标签共享同一实例
        let configs = self.settings.ts_configs.clone();
        let ts = Arc::new(TsEngine::compile(&configs));
        self.engines.ts = ts.clone();
        for t in self.tabs.iter_mut() {
            // 只重算真正有日志来源的标签:纯文本/代码/欢迎页没有时间语义
            if t.params.is_some() || t.timeline.is_some() {
                t.restamp(ts.clone());
            } else {
                t.ts = ts.clone();
            }
        }
        self.rows_cache.invalidate();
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
