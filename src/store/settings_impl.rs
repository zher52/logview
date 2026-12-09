// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! Settings 的默认值与派生实现

use super::*;

impl Settings {
    /// 指定主题的级别颜色(hex,7 个,顺序 TRACE…FATAL/无级别)
    pub fn level_colors_hex(&self, light: bool) -> Vec<String> {
        let defaults: Vec<String> = if light {
            [
                "#8c8c8c", "#595959", "#52c41a", "#d48806", "#cf1322", "#cf1322", "#262626",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        } else {
            [
                "#75757e", "#8c8c8c", "#95de64", "#ffc53d", "#ff7875", "#ff7875", "#d9d9d9",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        };
        let src = if light {
            &self.colors_light
        } else {
            &self.colors
        };
        let mut out = defaults;
        for (i, item) in out.iter_mut().enumerate() {
            if let Some(s) = src.get(i) {
                if !s.is_empty() {
                    *item = s.clone();
                }
            }
        }
        out
    }
    /// 指定主题的搜索高亮底色(hex)
    pub fn highlight_hex(&self, light: bool) -> String {
        if light {
            self.highlight_light.clone()
        } else {
            self.highlight_dark.clone()
        }
    }
    /// 检索命中的文字色(与高亮底色配对,保证对比度)
    pub fn highlight_fg_hex(&self, light: bool) -> &'static str {
        if light {
            "#10233f"
        } else {
            "#ffffff"
        }
    }
    /// 动作当前生效的快捷键规格(用户未改过时取默认)
    pub fn shortcut(&self, action: &str) -> String {
        self.shortcuts
            .get(action)
            .cloned()
            .unwrap_or_else(|| default_shortcut(action).to_string())
    }
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_ms: 1000,
            max_lines: 200_000,
            max_mb: default_max_mb(),
            initial_mb: 4,
            tail_mb: 2,
            show_line_numbers: true,
            show_timestamps: false,
            ui_font_size: default_ui_font_size(),
            log_font_size: default_log_font_size(),
            ui_font_family: String::new(),
            log_font_family: String::new(),
            language: default_language(),
            table_view: true,
            infer_dates: true,
            schema_version: SCHEMA_VERSION,
            wrap: true,
            follow_prev_level: true,
            fold_multiline: true,
            fold_lines: default_fold_lines(),
            colors: [
                "#75757e", "#8c8c8c", "#95de64", "#ffc53d", "#ff7875", "#ff7875", "#d9d9d9",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            colors_light: [
                "#8c8c8c", "#595959", "#52c41a", "#d48806", "#cf1322", "#cf1322", "#262626",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            // 与级别色(灰/绿/玻珀/红)拉开色相:藕蓝底 + 白字加粗,暗色下对比充分
            highlight_dark: "#3b5bdb".to_string(),
            highlight_light: "#9db4ff".to_string(),
            primary_color: String::new(),
            configs: builtin_configs(),
            ts_configs: builtin_ts_configs(),
            recents: Vec::new(),
            ssh_hosts: Vec::new(),
            recents_limit: default_recents_limit(),
            recents_purge_creds: default_true(),
            command_presets: builtin_presets(),
            command_path_dirs: Vec::new(),
            shortcuts: Default::default(),
            table_col_widths: Default::default(),
            column_configs: crate::columns::builtin_configs(),
            csv: CsvSettings::default(),
            cred_notice: None,
        }
    }
}
