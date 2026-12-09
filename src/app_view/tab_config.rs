// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! tab_config 相关

use super::*;

impl Tab {
    /// 新建标签页时的配置启用集合(快照设置里的全局默认值)
    pub(super) fn default_enabled(settings: &Settings) -> Vec<String> {
        settings
            .configs
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.id.clone())
            .collect()
    }
    pub(super) fn all_config_ids(settings: &Settings) -> Vec<String> {
        settings.configs.iter().map(|c| c.id.clone()).collect()
    }
    /// 空的扩展列引擎(代码/JSON 标签与测试用;提取恒为空)
    pub(super) fn no_cols() -> crate::columns::Engine {
        crate::columns::Engine::compile(&[], &[])
    }
    /// 新建标签页时的扩展列启用集合(快照设置里的全局默认值)
    pub(super) fn default_enabled_cols(settings: &Settings) -> Vec<String> {
        settings
            .column_configs
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.id.clone())
            .collect()
    }
    /// 命令源预设声明的列显示覆盖(宽度/省略方式)
    pub(super) fn command_column_overrides(
        settings: &Settings,
        params: &SourceParams,
    ) -> Vec<crate::command::ColumnOverride> {
        let SourceParams::Command { preset, .. } = params else {
            return Vec::new();
        };
        preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .map(|p| p.column_overrides.clone())
            .unwrap_or_default()
    }
    /// 命令源按预设声明需要启用的扩展列 id
    pub(super) fn command_column_configs(
        settings: &Settings,
        params: &SourceParams,
    ) -> Vec<String> {
        let SourceParams::Command { preset, .. } = params else {
            return Vec::new();
        };
        preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .map(|p| p.column_config_ids.clone())
            .unwrap_or_default()
    }
    /// 本标签所有来源声明的字典映射列 id
    pub(super) fn map_keys(&self, presets: &[CommandPreset]) -> Vec<String> {
        let mut keys = self
            .params
            .as_ref()
            .map(|p| command_map_keys(presets, p))
            .unwrap_or_default();
        if let Some(members) = &self.timeline {
            for m in members {
                keys.extend(command_map_keys(presets, &m.params));
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }
    /// 用最新设置重建扩展列引擎(设置里的列被删除时同步收敛启用集)
    pub(super) fn recompile_cols(&mut self, configs: &[crate::columns::ColumnConfig]) {
        self.enabled_cols
            .retain(|id| configs.iter().any(|c| &c.id == id));
        self.col_engine = crate::columns::Engine::compile(configs, &self.enabled_cols);
    }
    /// 命令源按条件需要启用的级别配置 id(预设声明 + argv 含 logcat 的启发式)
    pub(super) fn command_level_configs(settings: &Settings, params: &SourceParams) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let SourceParams::Command { argv, preset, .. } = params else {
            return out;
        };
        // 本机自定义命令已按引号拆成 argv;SSH 自定义命令是整条原文,再按空白拆一层
        let is_logcat = argv
            .iter()
            .any(|a| a == "logcat" || a.split_whitespace().any(|w| w == "logcat"))
            || preset
                .as_deref()
                .is_some_and(|id| id.starts_with("adb-logcat"));
        if is_logcat {
            out.push("builtin-android-logcat".to_string());
        }
        if let Some(id) = preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .and_then(|p| p.level_config_id.clone())
        {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }
    /// 标签条显示名:固定语义标题每次取词,文件/日志源标题原样显示
    pub(super) fn display_title(&self) -> String {
        self.title_id
            .map(|id| i18n::t(id).to_string())
            .unwrap_or_else(|| self.title.clone())
    }
}
