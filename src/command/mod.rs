// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令源:预设模板、占位符展开、本机 argv 拆分、远端命令引用
//!
//! 预设是「数据」:一条 argv 模板 + 若干字段。展开后交给 `source::open_command`
//! 执行;需要先取值的占位符(如 adb 的 PID)用 `resolve` 描述,每次打开/重连都重新求值,
//! 因此「最近打开」里存的是预设 id + 字段值,而不是当时解析出的 PID。

use crate::i18n;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
/// 预设里的一个字段(渲染成一行输入框)
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct PresetField {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub placeholder: String,
    /// 可留空(如 adb 的设备序列号:留空 = 默认设备)
    #[serde(default)]
    pub optional: bool,
    /// 候选值命令:非空时该字段旁出现「选择」按钮(仅本机命令)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggest: Option<SuggestSpec>,
}
/// 候选值:填写字段时由一条命令列出可选项(如 `adb shell pm list packages`)
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct SuggestSpec {
    /// 取候选的命令模板:与 argv 一样支持 `${key}` 字段替换
    pub argv: Vec<String>,
    /// 每行开头要剥掉的字面量(如 `package:`;空则不剥)
    #[serde(default)]
    pub strip_prefix: String,
    /// 允许多选并按通配(`*` / `?`)展开:多个值各自成为独立来源
    #[serde(default)]
    pub multi: bool,
}
/// 多选结果回填到字段时的分隔符(提交时据此判断字段是否被手工改过)
pub const MULTI_SEP: &str = ", ";
/// 取值命令:执行 `argv`,取 stdout 第一个词替换 `${key}`
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ResolveSpec {
    pub key: String,
    pub argv: Vec<String>,
}
/// 命令预设对某个扩展列的显示覆盖(宽度与省略方式)
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ColumnOverride {
    /// 目标扩展列配置 id
    pub key: String,
    /// 列宽(px);0 = 不覆盖,沿用列配置里的值
    #[serde(default)]
    pub width: f32,
    /// 省略方式;None = 不覆盖
    #[serde(default)]
    pub ellipsis: Option<crate::columns::Ellipsis>,
}
/// 字典映射命令:执行 `argv`,stdout 每行「键 值」(空白分隔)构建查表;
/// `key` 是扩展列配置 id,该列提取值经字典映射后展示(如 pid→包名)。
/// 与 resolve 一样每次打开/重连都重新求值。
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct MapSpec {
    pub key: String,
    pub argv: Vec<String>,
}
/// 解析映射命令输出:每行取前两个 token 作 (键, 值);格式不足的行跳过
pub fn parse_map_output(out: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in out.lines() {
        let mut toks = line.split_whitespace();
        if let (Some(k), Some(v)) = (toks.next(), toks.next()) {
            if !k.is_empty() && !v.is_empty() {
                pairs.push((k.to_string(), v.to_string()));
            }
        }
    }
    pairs
}
/// 一条命令预设
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct CommandPreset {
    pub id: String,
    pub name: String,
    /// 是否可用于本机命令
    #[serde(default = "yes")]
    pub local: bool,
    /// 是否可用于 SSH 命令
    #[serde(default = "yes")]
    pub ssh: bool,
    /// argv 模板:本机按项传参;SSH 时每项按 shell 规则引用后拼接成一条命令
    pub argv: Vec<String>,
    #[serde(default)]
    pub fields: Vec<PresetField>,
    /// 打开前需要先执行的取值命令(仅本机)
    #[serde(default)]
    pub resolve: Vec<ResolveSpec>,
    /// 打开后自动启用的扩展列配置 id
    #[serde(default)]
    pub column_config_ids: Vec<String>,
    /// 用户是否手工调整过 `column_config_ids`
    ///
    /// 内置预设升级时靠 `backfill_builtin_preset_fields` 补默认列引用,判据曾是
    /// 「列表为空」。但用户主动取消勾选全部列后列表同样为空,升级补默认会把用户
    /// 的选择灌回来。此标记在用户改动过列引用时置位,backfill 见到它即不再干预。
    #[serde(default)]
    pub columns_customized: bool,
    /// 按列覆盖显示参数(宽度/省略方式);未列出的列用全局列配置里的值
    #[serde(default)]
    pub column_overrides: Vec<ColumnOverride>,
    /// 字典映射命令:列 id → argv,输出「键 值」行(仅本机)
    #[serde(default)]
    pub map_specs: Vec<MapSpec>,
    /// 打开后自动启用的级别配置 id(如 Android logcat 格式)
    #[serde(default)]
    pub level_config_id: Option<String>,
    #[serde(default)]
    pub builtin: bool,
    /// 用户收藏:选择器置顶并显示 ★
    #[serde(default)]
    pub favorite: bool,
    /// 已禁用:选择器不再列出(设置页可见、可恢复;最近打开引用不受影响)
    #[serde(default)]
    pub disabled: bool,
    /// 运行次数(热度):每次成功提交 +1,选择器按它降序
    #[serde(default)]
    pub use_count: u32,
}
fn yes() -> bool {
    true
}
/// 一次打开所需的执行计划:已展开的 argv + 待求值的占位符
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CommandPlan {
    pub argv: Vec<String>,
    pub resolve: Vec<ResolveSpec>,
    /// 字典映射命令(已按字段展开;每次打开/重连由 worker 执行并上报)
    pub maps: Vec<MapSpec>,
    /// 自定义命令的原文(SSH 时不加引号,允许管道/重定向)
    pub raw: bool,
}

mod argtext;
mod builtin;
mod presets;
mod suggest;
#[cfg(test)]
mod tests;
pub(crate) use argtext::*;
pub(crate) use builtin::*;
pub(crate) use presets::*;
pub(crate) use suggest::*;
