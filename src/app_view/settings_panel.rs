// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! settings_panel 相关

use super::*;

impl AppView {
    /// 设置面板(VS Code 式双栏):左侧分类 + 搜索,右侧分组设置项;改动即时生效
    pub(super) fn render_settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        // 正则着色装饰是颜色快照:主题切换后按新配色重算一次
        if self.settings_panel.as_ref().and_then(|d| d.deco_light) != Some(light) {
            let (regex_inputs, ts_inputs): (
                Vec<Entity<TextareaState>>,
                Vec<Entity<TextareaState>>,
            ) = self
                .settings_panel
                .as_ref()
                .map(|d| {
                    (
                        d.rule_inputs.iter().map(|(re, _)| re.clone()).collect(),
                        d.ts_inputs.clone(),
                    )
                })
                .unwrap_or_default();
            for e in regex_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            for e in ts_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::chrono_decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            if let Some(d) = self.settings_panel.as_mut() {
                d.deco_light = Some(light);
            }
        }
        // 瀑布流:扩展列编辑器不依赖设置面板状态,先单独渲染,避免与 d 的可变借用冲突
        let columns_editor = self.render_columns_editor(pal, cx);
        let (Some(d), settings) = (self.settings_panel.as_mut(), &self.settings) else {
            return div().flex_1().min_h(px(0.0)).into_any_element();
        };

        let _tab_sel = d.tab.min(SETTINGS_PAGE_COUNT - 1);
        let sel = d.sel_config;
        // 正则代码框字体:优先用户设置的日志字体(本就用于取等宽),否则平台等宽字体
        let code_mono: SharedString = if settings.log_font_family.trim().is_empty() {
            theme::mono_family().into()
        } else {
            settings.log_font_family.clone().into()
        };
        let query = d.search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let saved_recent = d
            .saved_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let search_e = d.search.clone();
        let poll_e = d.poll_ms.clone();
        let max_e = d.max_lines.clone();
        let maxmb_e = d.max_mb.clone();
        let init_e = d.initial_mb.clone();
        let tail_e = d.tail_mb.clone();
        let ui_size_e = d.ui_font_size.clone();
        let log_size_e = d.log_font_size.clone();
        let (ui_fam_e, log_fam_e) = (d.ui_font_family.clone(), d.log_font_family.clone());
        let color_dark = d.color_dark.clone();
        let color_light = d.color_light.clone();
        let (hl_dark_e, hl_light_e) = (d.hl_dark.clone(), d.hl_light.clone());
        let pick_dark = d.pick_dark.clone();
        let pick_light = d.pick_light.clone();
        let (pick_hl_dark, pick_hl_light) = (d.pick_hl_dark.clone(), d.pick_hl_light.clone());
        let rule_inputs = d.rule_inputs.clone();

        let names = level_labels();
        let lvl_colors = settings.level_colors_hex(light);
        let show_ln = settings.show_line_numbers;
        let show_ts = settings.show_timestamps;
        let wrap_default = settings.wrap;
        let follow_level = settings.follow_prev_level;
        let fold_multi = settings.fold_multiline;
        let fold_n_e = d.fold_lines.clone();
        let csv_font_e = d.csv_font_size.clone();
        let csv_rows_e = d.csv_max_rows.clone();
        let csv_mb_e = d.csv_max_mb.clone();
        let configs: Vec<(String, bool, bool, usize)> = settings
            .configs
            .iter()
            .map(|c| (i18n::td(&c.name), c.built_in, c.enabled, c.rules.len()))
            .collect();
        let rules: Vec<(bool, u8)> = settings
            .configs
            .get(sel)
            .map(|c| c.rules.iter().map(|r| (r.auto, r.level)).collect())
            .unwrap_or_default();

        let (host_actions, host_entries, url_cred_entries, recents_cfg, mut appearance) =
            include!("settings_panel_host_actions.rs");
        let (typography, color_rows, load, memory, cfg_entries) =
            include!("settings_panel_typography.rs");

        let ts_page = include!("settings_panel_ts_page.rs");

        let (config_page, shortcut_entries, version, build, about_mono) =
            include!("settings_panel_config_page.rs");
        let (ver_control, update_control, row, about_rows, link_rows, github_action) =
            include!("settings_panel_ver_control.rs");

        // 开源组件:只列直接依赖,版本号与传递依赖见 THIRD_PARTY_LICENSES.md
        const OSS: &[(&str, &str)] = &[
            ("gpui-kit / GPUI", "Apache-2.0"),
            ("ssh2 / libssh2", "MIT OR Apache-2.0 · BSD-3-Clause"),
            ("reqwest / rustls", "MIT OR Apache-2.0 · Apache-2.0 OR ISC"),
            ("keyring", "MIT OR Apache-2.0"),
            ("ropey", "MIT OR Apache-2.0"),
            ("regex", "MIT OR Apache-2.0"),
            ("serde / serde_json", "MIT OR Apache-2.0"),
            ("chrono", "MIT OR Apache-2.0"),
            ("sha2 / base64", "MIT OR Apache-2.0"),
            ("crossbeam-channel", "MIT OR Apache-2.0"),
            ("dirs / open / anyhow", "MIT OR Apache-2.0 · MIT"),
            ("toml", "MIT OR Apache-2.0"),
            ("Ionicons 5.0.0", "MIT"),
        ];
        let (oss_rows, path_rows, csv_cfg) = include!("settings_panel_oss_rows.rs");

        // —— 分组数据:按分类/分组组织,搜索时跨分类过滤 ——
        type SettingsGroup = (
            usize,
            &'static str,
            Vec<(String, AnyElement)>,
            Option<AnyElement>,
        );
        let (
            page_titles,
            page_descs,
            matched,
            mut section_cards,
            first_hit_section,
            preset_edit_sel,
            p_err,
            p_notice,
            pn_e,
            pa_e,
            p_local,
            p_ssh,
            preset_rows,
            mut field_rows,
            mut resolve_rows,
            mut cfg_chips,
            p_cols,
            p_maps,
        ) = include!("settings_panel_page_titles.rs");
        let mut preset_editor = include!("settings_panel_preset_editor.rs");
        let (mut page, mut child_ix, mut any_section) = include!("settings_panel_page.rs");
        let (body, page_head, nav, header) = include!("settings_panel_body.rs");

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            // overflow_hidden 是让 flex item 收缩到容器高度的前提:否则自动最小尺寸=内容尺寸,
            // 滚动的 page 会被撑到内容高度,max_offset 恒为 0,滚轮无效
            .overflow_hidden()
            .bg(theme::hex(pal.bg_layout))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .overflow_hidden()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(page_head)
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
