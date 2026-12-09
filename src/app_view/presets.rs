// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令预设编辑器

use super::*;

impl AppView {
    // ---- 设置页:命令预设管理 ----

    pub(super) fn preset_begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::New);
            d.p_err = None;
            d.p_notice = None;
            d.p_name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_argv
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_local = true;
            d.p_ssh = false;
            d.p_fields.clear();
            d.p_resolve.clear();
            d.p_level_cfg = None;
            d.p_cols.clear();
            d.p_maps.clear();
            // 编辑卡在列表下方:滚到页底让新卡进入可视区,内容从顶部开始
            d.pending_jump = Some(4);
            // 编辑卡随页面滚动,无需单独复位
        }
        cx.notify();
    }
    pub(super) fn preset_begin_edit(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.settings.command_presets.get(i).cloned() else {
            return;
        };
        // 内置预设只读,先「复制为自定义」再编辑
        if p.builtin {
            return;
        }
        let fields: Vec<PresetFieldEdit> = p
            .fields
            .iter()
            .map(|f| {
                let sug = f.suggest.as_ref();
                PresetFieldEdit {
                    key: new_input(&f.key, window, cx),
                    label: new_input(&f.label, window, cx),
                    default: new_input(&f.default, window, cx),
                    placeholder: new_input(&f.placeholder, window, cx),
                    optional: f.optional,
                    suggest_argv: new_argv(
                        sug.map(|s| s.argv.as_slice()).unwrap_or(&[]),
                        window,
                        cx,
                    ),
                    strip_prefix: new_input(
                        sug.map(|s| s.strip_prefix.as_str()).unwrap_or(""),
                        window,
                        cx,
                    ),
                    multi: sug.is_some_and(|s| s.multi),
                }
            })
            .collect();
        let resolve: Vec<PresetResolveEdit> = p
            .resolve
            .iter()
            .map(|r| PresetResolveEdit {
                key: new_input(&r.key, window, cx),
                argv: new_argv(&r.argv, window, cx),
            })
            .collect();
        let maps: Vec<PresetMapEdit> = p
            .map_specs
            .iter()
            .map(|m| PresetMapEdit {
                key: m.key.clone(),
                argv: new_argv(&m.argv, window, cx),
            })
            .collect();
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::Existing(i));
            d.p_err = None;
            d.p_notice = None;
            d.p_name.update(cx, |s, cx| s.set_value(p.name, window, cx));
            d.p_argv.update(cx, |s, cx| {
                s.set_value(crate::command::argv_to_text(&p.argv), window, cx)
            });
            d.p_local = p.local;
            d.p_ssh = p.ssh;
            d.p_fields = fields;
            d.p_resolve = resolve;
            d.p_level_cfg = p.level_config_id.clone();
            d.p_cols = p.column_config_ids.clone();
            d.p_maps = maps;
        }
        cx.notify();
    }
    /// 新增一个空白字段行
    pub(super) fn preset_field_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetFieldEdit {
            key: new_input("", window, cx),
            label: new_input("", window, cx),
            default: new_input("", window, cx),
            placeholder: new_input("", window, cx),
            optional: false,
            suggest_argv: new_argv(&[], window, cx),
            strip_prefix: new_input("", window, cx),
            multi: false,
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_fields.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_field_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_fields.len() {
                d.p_fields.remove(i);
            }
        }
        cx.notify();
    }
    pub(super) fn preset_field_toggle_optional(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.optional = !f.optional;
            }
        }
        cx.notify();
    }
    pub(super) fn preset_field_toggle_multi(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.multi = !f.multi;
            }
        }
        cx.notify();
    }
    /// 新增一条取值命令行
    pub(super) fn preset_resolve_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetResolveEdit {
            key: new_input("", window, cx),
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_resolve.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_resolve_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_resolve.len() {
                d.p_resolve.remove(i);
            }
        }
        cx.notify();
    }
    /// 预设编辑:新增一条字典映射命令(默认目标列取第一个扩展列)
    pub(super) fn preset_map_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .settings
            .column_configs
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let row = PresetMapEdit {
            key,
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_maps.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }
    pub(super) fn preset_map_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_maps.len() {
                d.p_maps.remove(i);
            }
        }
        cx.notify();
    }
    /// 切换预设对扩展列的引用勾选
    pub(super) fn preset_toggle_column(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(pos) = d.p_cols.iter().position(|x| x == id) {
                d.p_cols.remove(pos);
            } else {
                d.p_cols.push(id.to_string());
            }
        }
        cx.notify();
    }
    /// 内置预设行内直接勾选/取消某个扩展列(即时写回并标记已自定义)
    ///
    /// 不同于编辑卡里的 `p_cols` 暂存态:这里改的是已落盘的实际预设,因此顺手把
    /// `columns_customized` 置位,避免下次启动 backfill 又把默认列灌回来。
    pub(super) fn preset_builtin_toggle_column(
        &mut self,
        preset_id: &str,
        col_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == preset_id)
        else {
            return;
        };
        if let Some(pos) = p.column_config_ids.iter().position(|x| x == col_id) {
            p.column_config_ids.remove(pos);
        } else {
            p.column_config_ids.push(col_id.to_string());
        }
        p.columns_customized = true;
        self.schedule_save(cx);
        cx.notify();
    }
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
