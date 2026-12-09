// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 预设查找、列引用清理与执行计划展开

use super::*;

/// 选择器用的预设列表:按目标过滤、剔除禁用项;
/// 收藏置顶,其余按热度(运行次数)降序,同热度保持原有顺序(内置在前、自定义在后)。
pub fn picker_presets(presets: &[CommandPreset], local: bool) -> Vec<&CommandPreset> {
    let mut list: Vec<&CommandPreset> = presets
        .iter()
        .filter(|p| if local { p.local } else { p.ssh })
        .filter(|p| !p.disabled)
        .collect();
    list.sort_by(|a, b| {
        b.favorite
            .cmp(&a.favorite)
            .then_with(|| b.use_count.cmp(&a.use_count))
    });
    list
}
pub fn find<'a>(presets: &'a [CommandPreset], id: &str) -> Option<&'a CommandPreset> {
    presets.iter().find(|p| p.id == id)
}
/// 从所有预设的列引用里剔除某个扩展列 id(用于删除扩展列时清理悬空引用)。
///
/// 命中的预设会把 `columns_customized` 置位:即使用户只是删了列(而非手工调整引用),
/// 该预设的列集也已偏离内置默认,升级 backfill 不应再回灌。返回被改动的预设数。
pub fn strip_column_ref(presets: &mut [CommandPreset], col_id: &str) -> usize {
    let mut n = 0;
    for p in presets.iter_mut() {
        if let Some(pos) = p.column_config_ids.iter().position(|x| x == col_id) {
            p.column_config_ids.remove(pos);
            p.columns_customized = true;
            n += 1;
        }
    }
    n
}
/// 按 id 取可用于目标的预设(不做禁用检查:禁用只是不在选择器出现,
/// 最近打开/重试引用的预设仍可运行)
pub fn find_for<'a>(
    presets: &'a [CommandPreset],
    local: bool,
    id: &str,
) -> Option<&'a CommandPreset> {
    presets
        .iter()
        .find(|p| p.id == id && if local { p.local } else { p.ssh })
}
/// 展开模板:值为空的可选参数连同紧邻开关一起丢弃(如 ["-s", "${serial}"])
pub(super) fn expand_argv(template: &[String], values: &BTreeMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in template {
        let s = subst(item, values);
        if s.trim().is_empty() {
            if out.last().is_some_and(|p: &String| p.starts_with('-')) {
                out.pop();
            }
            continue;
        }
        out.push(s);
    }
    out
}
/// 展开字段并生成执行计划
pub fn plan(
    preset: &CommandPreset,
    values: &BTreeMap<String, String>,
) -> Result<CommandPlan, String> {
    for f in &preset.fields {
        let v = values.get(&f.key).map(|s| s.trim()).unwrap_or("");
        if v.is_empty() && !f.optional {
            return Err(i18n::tf(
                "validation.field_required",
                &[("label", i18n::td(&f.label))],
            ));
        }
    }
    let argv = expand_argv(&preset.argv, values);
    if argv.is_empty() {
        return Err(i18n::t("error.command.expanded_empty").into());
    }
    let resolve = preset
        .resolve
        .iter()
        .map(|r| ResolveSpec {
            key: r.key.clone(),
            argv: expand_argv(&r.argv, values),
        })
        .collect();
    let maps = preset
        .map_specs
        .iter()
        .map(|m| MapSpec {
            key: m.key.clone(),
            argv: expand_argv(&m.argv, values),
        })
        .collect();
    Ok(CommandPlan {
        argv,
        resolve,
        maps,
        raw: false,
    })
}
