// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! lifecycle 相关

use super::*;

impl AppView {
    /// 构建设置面板:输入框直接绑定 live 设置,改动即时(或防抖)生效
    pub(super) fn make_settings_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SettingsDialog {
        let mk = |v: String, window: &mut Window, cx: &mut Context<Self>| {
            let e = cx.new(|cx| InputState::new(window, cx));
            e.update(cx, |s, cx| s.set_value(v, window, cx));
            e
        };
        // 数字输入:步进/上下键按 step 增减,失焦时按 min/max 收敛(与提交逻辑一致)
        let mkn = |v: String,
                   step: f64,
                   min: Option<f64>,
                   max: Option<f64>,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            let e = cx.new(|cx| {
                let s = InputState::new(window, cx).step(step);
                let s = match min {
                    Some(min) => s.min(min),
                    None => s,
                };
                match max {
                    Some(max) => s.max(max),
                    None => s,
                }
            });
            e.update(cx, |s, cx| s.set_value(v, window, cx));
            e
        };
        let s = &self.settings;
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t("settings.search.placeholder"))
        });
        let color_dark: Vec<Entity<InputState>> = s
            .level_colors_hex(false)
            .into_iter()
            .map(|c| mk(c, window, cx))
            .collect();
        let color_light: Vec<Entity<InputState>> = s
            .level_colors_hex(true)
            .into_iter()
            .map(|c| mk(c, window, cx))
            .collect();
        let pick_dark: Vec<Entity<ColorPickerState>> = s
            .level_colors_hex(false)
            .iter()
            .map(|c| new_color_picker(c, window, cx))
            .collect();
        let pick_light: Vec<Entity<ColorPickerState>> = s
            .level_colors_hex(true)
            .iter()
            .map(|c| new_color_picker(c, window, cx))
            .collect();
        let mut dlg = SettingsDialog {
            tab: 0,
            search: search.clone(),
            sel_config: 0,
            rule_inputs: Vec::new(),
            ts_sel: 0,
            ts_name: mk(
                s.ts_configs
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                window,
                cx,
            ),
            ts_inputs: Vec::new(),
            ts_bad: Vec::new(),
            ts_unlock: false,
            ts_err: None,
            col_sel: 0,
            col_editing: false,
            col_name: mk(String::new(), window, cx),
            col_regex: cx.new(|cx| {
                let mut st = TextareaState::new(window, cx)
                    .rows(1)
                    .soft_wrap(false)
                    .submit_on_enter(true);
                st.set_value(String::new(), window, cx);
                st
            }),
            col_width: mk(String::new(), window, cx),
            col_ellipsis: crate::columns::Ellipsis::default(),
            col_err: None,
            col_del_confirm: None,
            col_notice: None,
            ts_notice: None,
            deco_light: None,
            poll_ms: mkn(s.poll_ms.to_string(), 100.0, Some(200.0), None, window, cx),
            max_lines: mkn(
                s.max_lines.to_string(),
                1000.0,
                Some(1000.0),
                None,
                window,
                cx,
            ),
            max_mb: mkn(
                s.max_mb.to_string(),
                16.0,
                Some(16.0),
                Some(4096.0),
                window,
                cx,
            ),
            initial_mb: mkn(
                s.initial_mb.to_string(),
                1.0,
                Some(1.0),
                Some(512.0),
                window,
                cx,
            ),
            tail_mb: mkn(
                s.tail_mb.to_string(),
                1.0,
                Some(1.0),
                Some(512.0),
                window,
                cx,
            ),
            recents_limit: mkn(
                s.recents_limit.to_string(),
                1.0,
                Some(1.0),
                Some(500.0),
                window,
                cx,
            ),
            fold_lines: mkn(
                s.fold_lines.to_string(),
                1.0,
                Some(1.0),
                Some(99.0),
                window,
                cx,
            ),
            csv_font_size: mkn(
                format_size(s.csv.font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            csv_max_rows: mkn(
                s.csv.max_rows.to_string(),
                1000.0,
                Some(1000.0),
                None,
                window,
                cx,
            ),
            csv_max_mb: mkn(
                s.csv.max_mb.to_string(),
                1.0,
                Some(1.0),
                Some(4096.0),
                window,
                cx,
            ),
            ui_font_size: mkn(
                format_size(s.ui_font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            log_font_size: mkn(
                format_size(s.log_font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            ui_font_family: mk(s.ui_font_family.clone(), window, cx),
            log_font_family: mk(s.log_font_family.clone(), window, cx),
            color_dark,
            color_light,
            hl_dark: mk(s.highlight_dark.clone(), window, cx),
            hl_light: mk(s.highlight_light.clone(), window, cx),
            pick_dark,
            pick_light,
            pick_hl_dark: new_color_picker(&s.highlight_dark, window, cx),
            pick_hl_light: new_color_picker(&s.highlight_light, window, cx),
            saved_at: None,
            host_edit: None,
            h_name: mk(String::new(), window, cx),
            h_host: mk(String::new(), window, cx),
            h_port: mkn("22".to_string(), 1.0, Some(1.0), Some(65535.0), window, cx),
            h_user: mk(String::new(), window, cx),
            h_key: mk(String::new(), window, cx),
            h_proxy: mk(String::new(), window, cx),
            host_err: None,
            host_notice: None,
            url_cred_notice: None,
            cfg_notice: None,
            cfg_unlock: false,
            capture: None,
            sc_notice: None,
            preset_edit: None,
            p_name: mk(String::new(), window, cx),
            p_argv: cx.new(|cx| TextareaState::new(window, cx).rows(6).soft_wrap(false)),
            p_local: true,
            p_ssh: true,
            p_fields: Vec::new(),
            p_resolve: Vec::new(),
            p_level_cfg: None,
            p_cols: Vec::new(),
            p_maps: Vec::new(),
            p_err: None,
            p_notice: None,
            page: ScrollHandle::new(),
            section_ix: Vec::new(),
            active_section: 0,
            pending_jump: None,
            jump_guard: false,
        };
        for (i, p) in dlg.pick_dark.clone().iter().enumerate() {
            self.watch_picker(p, PickTarget::LevelDark(i), window, cx);
        }
        for (i, p) in dlg.pick_light.clone().iter().enumerate() {
            self.watch_picker(p, PickTarget::LevelLight(i), window, cx);
        }
        self.watch_picker(
            &dlg.pick_hl_dark.clone(),
            PickTarget::HighlightDark,
            window,
            cx,
        );
        self.watch_picker(
            &dlg.pick_hl_light.clone(),
            PickTarget::HighlightLight,
            window,
            cx,
        );
        // 文本类输入:防抖 450ms 生效;颜色输入:合法值随输入即时生效
        self.watch_set_field(&dlg.poll_ms, SetField::PollMs, cx);
        self.watch_set_field(&dlg.max_lines, SetField::MaxLines, cx);
        self.watch_set_field(&dlg.max_mb, SetField::MaxMb, cx);
        self.watch_set_field(&dlg.initial_mb, SetField::InitialMb, cx);
        self.watch_set_field(&dlg.tail_mb, SetField::TailMb, cx);
        self.watch_set_field(&dlg.recents_limit, SetField::RecentsLimit, cx);
        self.watch_set_field(&dlg.fold_lines, SetField::FoldLines, cx);
        self.watch_set_field(&dlg.csv_font_size, SetField::CsvFontSize, cx);
        self.watch_set_field(&dlg.csv_max_rows, SetField::CsvMaxRows, cx);
        self.watch_set_field(&dlg.csv_max_mb, SetField::CsvMaxMb, cx);
        self.watch_set_field(&dlg.ui_font_size, SetField::UiFontSize, cx);
        self.watch_set_field(&dlg.log_font_size, SetField::LogFontSize, cx);
        self.watch_set_field(&dlg.ui_font_family, SetField::FontFamily, cx);
        self.watch_set_field(&dlg.log_font_family, SetField::FontFamily, cx);
        for e in &dlg.color_dark {
            self.watch_color(e, false, window, cx);
        }
        for e in &dlg.color_light {
            self.watch_color(e, true, window, cx);
        }
        self.watch_highlight(&dlg.hl_dark, window, cx);
        self.watch_highlight(&dlg.hl_light, window, cx);
        // 搜索框:输入即重绘(过滤在渲染时完成)
        cx.subscribe(&search, |_v, _e, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let rules = s
            .configs
            .first()
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        dlg_rebuild_rules(&mut dlg, &rules, window, cx);
        dlg
    }
    /// 打开设置标签页:convert = Some(ti) 把该空白页替换为设置页;None 新建
    pub(super) fn open_settings_tab(
        &mut self,
        convert: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 只保留一个设置标签页,再次打开时直接切换过去
        if let Some(pos) = self.tabs.iter().position(|t| t.settings) {
            self.active = pos;
            self.rows_cache.invalidate();
            let q = self.tabs[pos].query.clone();
            self.search_input
                .update(cx, |s, cx| s.set_value(q, window, cx));
            return;
        }
        self.settings_panel = Some(self.make_settings_dialog(window, cx));
        self.load_ts_inputs(window, cx);
        self.dialog = Dialog::None;
        match convert.filter(|ti| *ti < self.tabs.len()) {
            Some(ti) => {
                let id = self.tabs[ti].id;
                let mut t = Tab::settings(&self.settings, self.settings_rev, &mut self.engines);
                t.id = id;
                self.tabs[ti] = t;
                self.active = ti;
            }
            None => {
                let mut t = Tab::settings(&self.settings, self.settings_rev, &mut self.engines);
                t.id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
            }
        }
        self.rows_cache.invalidate();
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }
    /// 切换设置分类(清空搜索,回到分类浏览)
    /// 点击左侧导航:清空搜索并跳转到目标分类(瀑布流滚过去,不再切页)
    pub(super) fn set_settings_tab(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.settings_panel.as_ref().map(|d| d.search.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = i;
            d.pending_jump = Some(i);
            d.active_section = i;
        }
        if let Some(s) = search {
            s.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        cx.notify();
    }
}
