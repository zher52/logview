// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! settings_core 相关

use super::*;

impl AppView {
    /// 把规则输入框内容写回设置(切换配置/增删规则/文本改动时调用)
    /// 把规则输入框内容写回设置（切换配置/增删规则/文本改动时调用）；返回是否有实际改动
    pub(super) fn sync_rule_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        let Some(cfg) = self.settings.configs.get_mut(d.sel_config) else {
            return false;
        };
        let mut changed = false;
        for (i, (re, fl)) in d.rule_inputs.iter().enumerate() {
            let Some(rule) = cfg.rules.get_mut(i) else {
                break;
            };
            let regex = re.read(cx).value().to_string();
            let flags = fl.read(cx).value().to_string();
            if rule.regex != regex || rule.flags != flags {
                rule.regex = regex;
                rule.flags = flags;
                changed = true;
            }
        }
        changed
    }
    pub(super) fn rebuild_rule_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        let rules = self
            .settings
            .configs
            .get(d.sel_config)
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        dlg_rebuild_rules(d, &rules, window, cx);
    }
    /// 设置改动统一落地:参数夹取 → 主题字号 → 落盘 → 各标签重新对齐 → 自动保存提示
    pub(super) fn settings_apply(&mut self, configs_changed: bool, cx: &mut Context<Self>) {
        self.settings.poll_ms = self.settings.poll_ms.max(200);
        self.settings.max_lines = self.settings.max_lines.max(1000);
        self.settings.max_mb = self.settings.max_mb.clamp(16, 4096);
        self.settings.initial_mb = self.settings.initial_mb.clamp(1, 512);
        self.settings.tail_mb = self.settings.tail_mb.clamp(1, 512);
        self.settings.recents_limit = self.settings.recents_limit.clamp(1, 500);
        self.settings.fold_lines = self.settings.fold_lines.clamp(1, 99);
        self.settings.csv.font_size = self
            .settings
            .csv
            .font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        self.settings.csv.max_rows = self.settings.csv.max_rows.max(1000);
        self.settings.csv.max_mb = self.settings.csv.max_mb.clamp(1, 4096);
        self.settings.ui_font_size = self
            .settings
            .ui_font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        self.settings.log_font_size = self
            .settings
            .log_font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        // 命令查找目录变更后,后续命令解析立即使用新列表
        crate::program::set_extra_dirs(&self.settings.command_path_dirs);
        self.settings_rev += 1;
        // 字号变化影响所有行高(含换行测量),必须清空各标签的行高缓存
        let size_changed =
            theme::set_font_sizes(self.settings.ui_font_size, self.settings.log_font_size);
        if size_changed {
            for tab in &mut self.tabs {
                tab.heights.clear();
                tab.heights_w = 0.0;
            }
        }
        self.schedule_save(cx);
        let (follow, fold_default, fold_lines) = (
            self.settings.follow_prev_level,
            self.settings.fold_multiline,
            self.settings.fold_lines,
        );
        for tab in &mut self.tabs {
            tab.store.max_lines = self.settings.max_lines;
            tab.store.max_bytes = self.settings.max_mb << 20;
            tab.apply_display_settings(follow, fold_default, fold_lines);
            if configs_changed {
                tab.reconcile_configs(&self.settings.configs, self.settings_rev, &mut self.engines);
                tab.reconcile_cols(&self.settings.column_configs);
            }
        }
        self.rows_cache.invalidate();
        if let Some(d) = self.settings_panel.as_mut() {
            d.saved_at = Some(Instant::now());
        }
        cx.notify();
    }
    /// 文本输入防抖：停止输入 450ms 后落到设置（避免打字过程中的中间值生效）
    /// 同一设置项的后一次输入会作废前一次的定时器，避免连打时反复提交
    pub(super) fn schedule_set_field(&mut self, field: SetField, cx: &mut Context<Self>) {
        self.debounce_gen = self.debounce_gen.wrapping_add(1);
        let generation = self.debounce_gen;
        self.pending_commits.retain(|(f, _)| *f != field);
        self.pending_commits.push((field, generation));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            this.update(cx, |v, cx| {
                let Some(pos) = v
                    .pending_commits
                    .iter()
                    .position(|(f, g)| *f == field && *g == generation)
                else {
                    return; // 已有更新的输入，本次作废
                };
                v.pending_commits.remove(pos);
                v.commit_set_field(field, cx);
            })
            .ok();
        })
        .detach();
    }
    /// 设置落盘：500ms 内多次改动合并为一次，并在后台线程写文件（不阻塞 UI）
    pub(super) fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_scheduled {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let snapshot = this
                .update(cx, |v, _| {
                    v.save_scheduled = false;
                    v.settings.clone()
                })
                .ok();
            if let Some(snapshot) = snapshot {
                cx.background_executor()
                    .spawn(async move { store::save(&snapshot) })
                    .detach();
            }
        })
        .detach();
    }
    /// 提交单个设置项：非法输入保留原值，字体族留空 = 跟随系统
    pub(super) fn commit_set_field(&mut self, field: SetField, cx: &mut Context<Self>) {
        if field == SetField::TsFormat {
            // 时间格式:合法才写回并重算所有标签的行时间(非法则保留原配置并提示)
            if self.sync_ts_inputs(cx) {
                self.restamp_all();
                self.schedule_save(cx);
            }
            cx.notify();
            return;
        }
        if field == SetField::RuleText {
            // 仅内容真的变了才重分析：切换配置/点到其他控件引起的失焦不再触发全量重判
            if self.sync_rule_inputs(cx) {
                self.settings_apply(true, cx);
            }
            return;
        }
        let vals = {
            let Some(d) = self.settings_panel.as_ref() else {
                return;
            };
            let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
            (
                read(&d.poll_ms),
                read(&d.max_lines),
                read(&d.max_mb),
                read(&d.initial_mb),
                read(&d.tail_mb),
                read(&d.ui_font_size),
                read(&d.log_font_size),
                read(&d.ui_font_family),
                read(&d.log_font_family),
                read(&d.recents_limit),
                read(&d.fold_lines),
                read(&d.csv_font_size),
                read(&d.csv_max_rows),
                read(&d.csv_max_mb),
            )
        };
        let (
            poll,
            max,
            maxmb,
            initial,
            tail,
            ui_size,
            log_size,
            ui_fam,
            log_fam,
            recents_n,
            fold_n,
            csv_size,
            csv_rows,
            csv_mb,
        ) = vals;
        match field {
            SetField::TsFormat => {}
            SetField::PollMs => {
                if let Ok(v) = poll.parse::<u64>() {
                    self.settings.poll_ms = v.max(200);
                }
            }
            SetField::MaxLines => {
                if let Ok(v) = max.parse::<usize>() {
                    self.settings.max_lines = v.max(1000);
                }
            }
            SetField::MaxMb => {
                if let Ok(v) = maxmb.parse::<u64>() {
                    self.settings.max_mb = v.clamp(16, 4096);
                }
            }
            SetField::InitialMb => {
                if let Ok(v) = initial.parse::<u64>() {
                    self.settings.initial_mb = v.clamp(1, 512);
                }
            }
            SetField::TailMb => {
                if let Ok(v) = tail.parse::<u64>() {
                    self.settings.tail_mb = v.clamp(1, 512);
                }
            }
            SetField::UiFontSize => {
                if let Ok(v) = ui_size.parse::<f32>() {
                    self.settings.ui_font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::LogFontSize => {
                if let Ok(v) = log_size.parse::<f32>() {
                    self.settings.log_font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::CsvFontSize => {
                if let Ok(v) = csv_size.parse::<f32>() {
                    self.settings.csv.font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::CsvMaxRows => {
                if let Ok(v) = csv_rows.parse::<usize>() {
                    self.settings.csv.max_rows = v.max(1000);
                }
            }
            SetField::CsvMaxMb => {
                if let Ok(v) = csv_mb.parse::<u64>() {
                    self.settings.csv.max_mb = v.clamp(1, 4096);
                }
            }
            SetField::FontFamily => {
                let changed = ui_fam != self.settings.ui_font_family
                    || log_fam != self.settings.log_font_family;
                self.settings.ui_font_family = ui_fam;
                self.settings.log_font_family = log_fam;
                if changed {
                    for tab in &mut self.tabs {
                        tab.heights.clear();
                        tab.heights_w = 0.0;
                        tab.view_gen = tab.view_gen.wrapping_add(1);
                    }
                }
            }
            SetField::RuleText => {}
            SetField::RecentsLimit => {
                if let Ok(v) = recents_n.parse::<usize>() {
                    self.settings.recents_limit = v.clamp(1, 500);
                    // 调小时立即生效:丢掉超出条数的旧记录(不清凭据)
                    let limit = self.settings.recents_limit;
                    self.settings.recents.truncate(limit);
                }
            }
            SetField::FoldLines => {
                if let Ok(v) = fold_n.parse::<usize>() {
                    self.settings.fold_lines = v.clamp(1, 99);
                }
            }
        }
        self.settings_apply(false, cx);
    }
    /// 级别配色:合法 hex 立即写入(非法/清空保留原值),并同步色块
    pub(super) fn commit_level_colors(
        &mut self,
        light_theme: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let inputs = if light_theme {
            &d.color_light
        } else {
            &d.color_dark
        };
        let vals: Vec<String> = inputs
            .iter()
            .map(|e| e.read(cx).value().to_string())
            .collect();
        {
            let target = if light_theme {
                &mut self.settings.colors_light
            } else {
                &mut self.settings.colors
            };
            for (i, v) in vals.iter().enumerate() {
                if is_hex_color(v) {
                    while target.len() <= i {
                        target.push(String::new());
                    }
                    target[i] = v.clone();
                }
            }
        }
        // 输入框 → 色块
        let picks = if light_theme {
            &d.pick_light
        } else {
            &d.pick_dark
        };
        for (i, v) in vals.iter().enumerate() {
            if is_hex_color(v) {
                if let Some(p) = picks.get(i) {
                    let c = theme::hex(v);
                    p.update(cx, |s, cx| s.set_value(c, window, cx));
                }
            }
        }
        self.settings_apply(false, cx);
    }
    /// 检索高亮底色:合法 hex 立即写入,并同步色块
    pub(super) fn commit_highlight_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let hd = d.hl_dark.read(cx).value().to_string();
        let hl = d.hl_light.read(cx).value().to_string();
        if is_hex_color(&hd) {
            self.settings.highlight_dark = hd.clone();
            let c = theme::hex(&hd);
            d.pick_hl_dark
                .update(cx, |s, cx| s.set_value(c, window, cx));
        }
        if is_hex_color(&hl) {
            self.settings.highlight_light = hl.clone();
            let c = theme::hex(&hl);
            d.pick_hl_light
                .update(cx, |s, cx| s.set_value(c, window, cx));
        }
        self.settings_apply(false, cx);
    }
    /// 订阅取色器:选色后写回设置并同步 hex 输入框
    pub(super) fn watch_picker(
        &self,
        p: &Entity<ColorPickerState>,
        target: PickTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            p,
            window,
            move |v, _p, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    v.apply_picked_color(target, color_hex6(*color), window, cx);
                }
            },
        )
        .detach();
    }
    /// 取色器选色 → 设置 + hex 输入框
    pub(super) fn apply_picked_color(
        &mut self,
        target: PickTarget,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let put = |v: &mut Vec<String>, i: usize, hex: &str| {
            while v.len() <= i {
                v.push(String::new());
            }
            v[i] = hex.to_string();
        };
        let input = match target {
            PickTarget::LevelDark(i) => {
                put(&mut self.settings.colors, i, &hex);
                d.color_dark.get(i).cloned()
            }
            PickTarget::LevelLight(i) => {
                put(&mut self.settings.colors_light, i, &hex);
                d.color_light.get(i).cloned()
            }
            PickTarget::HighlightDark => {
                self.settings.highlight_dark = hex.clone();
                Some(d.hl_dark.clone())
            }
            PickTarget::HighlightLight => {
                self.settings.highlight_light = hex.clone();
                Some(d.hl_light.clone())
            }
        };
        if let Some(e) = input {
            let v = hex.clone();
            e.update(cx, |s, cx| s.set_value(v, window, cx));
        }
        self.settings_apply(false, cx);
    }
    /// 订阅数值/字体输入:Change 防抖、失焦或回车立即提交
    pub(super) fn watch_set_field(
        &self,
        e: &Entity<InputState>,
        field: SetField,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(e, move |v, _e, ev: &InputEvent, cx| match ev {
            InputEvent::Change => v.schedule_set_field(field, cx),
            InputEvent::Blur | InputEvent::PressEnter { .. } => v.commit_set_field(field, cx),
            _ => {}
        })
        .detach();
    }
    /// 订阅颜色输入:合法值随输入即时生效
    pub(super) fn watch_color(
        &self,
        e: &Entity<InputState>,
        light_theme: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(e, window, move |v, _e, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::Blur) {
                v.commit_level_colors(light_theme, window, cx);
            }
        })
        .detach();
    }
    pub(super) fn watch_highlight(
        &self,
        e: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(e, window, |v, _e, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::Blur) {
                v.commit_highlight_colors(window, cx);
            }
        })
        .detach();
    }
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
}
