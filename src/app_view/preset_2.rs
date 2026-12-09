// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! preset 相关

use super::*;

impl AppView {
    pub(super) fn preset_edit_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = None;
            d.p_err = None;
        }
        cx.notify();
    }
    /// 保存当前编辑项:只改名称/argv/执行方式,字段与取值命令等高级项保持不变
    pub(super) fn preset_save(&mut self, cx: &mut Context<Self>) {
        let Some((name, argv, local, ssh, edit, fields, resolve, level_cfg, cols, maps)) =
            self.settings_panel.as_ref().map(|d| {
                let mut fields: Vec<crate::command::PresetField> = Vec::new();
                for f in &d.p_fields {
                    let key = f.key.read(cx).value().trim().to_string();
                    if key.is_empty() {
                        continue; // 整行没填 key 视为未使用
                    }
                    let label = f.label.read(cx).value().trim().to_string();
                    fields.push(crate::command::PresetField {
                        key: key.clone(),
                        label: if label.is_empty() { key } else { label },
                        default: f.default.read(cx).value().trim().to_string(),
                        placeholder: f.placeholder.read(cx).value().trim().to_string(),
                        optional: f.optional,
                        suggest: {
                            let argv =
                                crate::command::argv_from_text(&f.suggest_argv.read(cx).value());
                            if argv.is_empty() {
                                None
                            } else {
                                Some(crate::command::SuggestSpec {
                                    argv,
                                    strip_prefix: f
                                        .strip_prefix
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string(),
                                    multi: f.multi,
                                })
                            }
                        },
                    });
                }
                let mut resolve: Vec<crate::command::ResolveSpec> = Vec::new();
                for r in &d.p_resolve {
                    let key = r.key.read(cx).value().trim().to_string();
                    let argv = crate::command::argv_from_text(&r.argv.read(cx).value());
                    if key.is_empty() || argv.is_empty() {
                        continue;
                    }
                    resolve.push(crate::command::ResolveSpec { key, argv });
                }
                let maps: Vec<crate::command::MapSpec> = d
                    .p_maps
                    .iter()
                    .map(|m| crate::command::MapSpec {
                        key: m.key.clone(),
                        argv: crate::command::argv_from_text(&m.argv.read(cx).value()),
                    })
                    .filter(|m| !m.argv.is_empty() && !m.key.is_empty())
                    .collect();
                (
                    d.p_name.read(cx).value().trim().to_string(),
                    crate::command::argv_from_text(&d.p_argv.read(cx).value()),
                    d.p_local,
                    d.p_ssh,
                    d.preset_edit,
                    fields,
                    resolve,
                    d.p_level_cfg.clone(),
                    d.p_cols.clone(),
                    maps,
                )
            })
        else {
            return;
        };
        let existing = match edit {
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len() => {
                Some(self.settings.command_presets[i].clone())
            }
            _ => None,
        };
        let mut preset = existing.unwrap_or_else(|| crate::command::CommandPreset {
            id: crate::command::next_custom_id(&self.settings.command_presets),
            name: String::new(),
            local: true,
            ssh: false,
            argv: Vec::new(),
            fields: Vec::new(),
            resolve: Vec::new(),
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            level_config_id: None,
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        });
        preset.name = name;
        preset.argv = argv;
        preset.local = local;
        preset.ssh = ssh;
        preset.fields = fields;
        preset.resolve = resolve;
        preset.level_config_id = level_cfg;
        // 扩展列引用与字典映射:目标列必须真实存在,避免打开后无提取引擎
        let valid_cols: Vec<String> = self
            .settings
            .column_configs
            .iter()
            .map(|c| c.id.clone())
            .collect();
        preset.column_config_ids = cols
            .into_iter()
            .filter(|id| valid_cols.contains(id))
            .collect();
        preset.columns_customized = true;
        let valid_ids: Vec<String> = preset.column_config_ids.clone();
        preset.map_specs = maps
            .into_iter()
            .filter(|m| valid_ids.contains(&m.key))
            .collect();
        // 字段 key 必须唯一,否则展开 ${key} 会有歧义
        let mut seen = std::collections::HashSet::new();
        if preset.fields.iter().any(|f| !seen.insert(f.key.clone())) {
            if let Some(d) = self.settings_panel.as_mut() {
                d.p_err = Some(i18n::t("presets.err.dupkey").to_string());
            }
            return;
        }
        if let Err(e) = crate::command::validate(&preset) {
            let msg = match e {
                crate::command::PresetError::Name => i18n::t("presets.err.name"),
                crate::command::PresetError::Argv => i18n::t("presets.err.argv"),
                crate::command::PresetError::Scope => i18n::t("presets.err.scope"),
            };
            if let Some(d) = self.settings_panel.as_mut() {
                d.p_err = Some(msg.to_string());
            }
            return;
        }
        let is_new = !matches!(
            edit,
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len()
        );
        match edit {
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len() => {
                self.settings.command_presets[i] = preset;
            }
            _ => self.settings.command_presets.push(preset),
        }
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = None;
            d.p_err = None;
            d.p_notice = Some(i18n::t("presets.notice.saved").to_string());
            if is_new {
                d.pending_jump = Some(4);
            }
        }
        cx.notify();
    }
    pub(super) fn preset_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(p) = self.settings.command_presets.get(i) else {
            return;
        };
        if p.builtin {
            return;
        }
        self.settings.command_presets.remove(i);
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = match d.preset_edit {
                Some(PresetEdit::Existing(j)) if j == i => None,
                Some(PresetEdit::Existing(j)) if j > i => Some(PresetEdit::Existing(j - 1)),
                other => other,
            };
            d.p_notice = Some(i18n::t("presets.notice.deleted").to_string());
        }
        cx.notify();
    }
    /// 内置预设不能直接改:复制成自定义项(id 重新生成)
    ///
    /// 复制后直接展开新项的编辑卡,并把新项滚进列表可视区(新项追加在末尾)。
    pub(super) fn preset_duplicate(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(src) = self.settings.command_presets.get(i).cloned() else {
            return;
        };
        let mut copy = src;
        copy.id = crate::command::next_custom_id(&self.settings.command_presets);
        copy.name = format!("{}{}", i18n::td(&copy.name), i18n::t("presets.copy_suffix"));
        copy.builtin = false;
        self.settings.command_presets.push(copy);
        self.schedule_save(cx);
        let idx = self.settings.command_presets.len() - 1;
        self.preset_begin_edit(idx, window, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_notice = Some(i18n::t("presets.notice.copied").to_string());
            d.pending_jump = Some(4);
            d.pending_jump = Some(4);
            // 编辑卡随页面滚动,无需单独复位
        }
        cx.notify();
    }
}
