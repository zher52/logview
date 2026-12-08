// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令源:预设模板、占位符展开、本机 argv 拆分、远端命令引用
//!
//! 预设是「数据」:一条 argv 模板 + 若干字段。展开后交给 `source::open_command`
//! 执行;需要先取值的占位符(如 adb 的 PID)用 `resolve` 描述,每次打开/重连都重新求值,
//! 因此「最近打开」里存的是预设 id + 字段值,而不是当时解析出的 PID。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::i18n;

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

/// 内置预设:本机 adb / tail,SSH journalctl / docker / kubectl / tail
pub fn builtin_presets() -> Vec<CommandPreset> {
    let mut out = Vec::with_capacity(8);

    // —— Android logcat ——
    out.push(CommandPreset {
        id: "adb-logcat-all".into(),
        name: "logcat 全部".into(),
        local: true,
        ssh: false,
        argv: vec![
            "adb".into(),
            "-s".into(),
            "${serial}".into(),
            "logcat".into(),
            "-v".into(),
            "threadtime".into(),
        ],
        fields: vec![PresetField {
            key: "serial".into(),
            label: "设备".into(),
            default: String::new(),
            placeholder: "留空 = 默认设备(多设备时需填写)".into(),
            optional: true,
            suggest: None,
        }],
        // 「全部应用」是最需要包名列的场景(单包预设已按 --pid 过滤,无需再映射)。
        // 打开时用一次 `ps -A -o PID,NAME` 建 pid→进程名查表,
        // 表格视图的「包名」列即按 PID 查表显示;求值失败只影响该列,不影响日志流。
        column_config_ids: vec![
            "builtin-logcat-pid".into(),
            "builtin-logcat-pkg".into(),
            "builtin-logcat-tag".into(),
        ],
        columns_customized: false,
        // 包名(如 com.google.android.gms.persistent)明显比默认列宽长,给宽一点;
        // PID/TID 是固定几位数字,窄一些省空间。
        column_overrides: vec![
            ColumnOverride {
                key: "builtin-logcat-pkg".into(),
                width: 220.0,
                ellipsis: None,
            },
            ColumnOverride {
                key: "builtin-logcat-pid".into(),
                width: 64.0,
                ellipsis: None,
            },
            ColumnOverride {
                key: "builtin-logcat-tag".into(),
                width: 140.0,
                ellipsis: None,
            },
        ],
        map_specs: vec![MapSpec {
            key: "builtin-logcat-pkg".into(),
            argv: vec![
                "adb".into(),
                "-s".into(),
                "${serial}".into(),
                "shell".into(),
                "ps".into(),
                "-A".into(),
                "-o".into(),
                "PID,NAME".into(),
            ],
        }],
        resolve: Vec::new(),
        level_config_id: Some("builtin-android-logcat".into()),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });
    out.push(CommandPreset {
        id: "adb-logcat-package".into(),
        name: "logcat 包名".into(),
        local: true,
        ssh: false,
        argv: vec![
            "adb".into(),
            "-s".into(),
            "${serial}".into(),
            "logcat".into(),
            "-v".into(),
            "threadtime".into(),
            "--pid".into(),
            "${pid}".into(),
        ],
        fields: vec![
            PresetField {
                key: "package".into(),
                label: "包名".into(),
                default: String::new(),
                placeholder: "例如 com.example.app,可用 * 通配".into(),
                optional: false,
                // 候选来自设备上的已安装包:多选后每个包各自成为独立来源
                suggest: Some(SuggestSpec {
                    argv: vec![
                        "adb".into(),
                        "-s".into(),
                        "${serial}".into(),
                        "shell".into(),
                        "pm".into(),
                        "list".into(),
                        "packages".into(),
                    ],
                    strip_prefix: "package:".into(),
                    multi: true,
                }),
            },
            PresetField {
                key: "serial".into(),
                label: "设备".into(),
                default: String::new(),
                placeholder: "留空 = 默认设备".into(),
                optional: true,
                suggest: None,
            },
        ],
        resolve: vec![ResolveSpec {
            key: "pid".into(),
            argv: vec![
                "adb".into(),
                "-s".into(),
                "${serial}".into(),
                "shell".into(),
                "pidof".into(),
                "-s".into(),
                "${package}".into(),
            ],
        }],
        level_config_id: Some("builtin-android-logcat".into()),
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });
    out.push(CommandPreset {
        id: "adb-logcat-tag".into(),
        name: "logcat TAG".into(),
        local: true,
        ssh: false,
        argv: vec![
            "adb".into(),
            "-s".into(),
            "${serial}".into(),
            "logcat".into(),
            "-v".into(),
            "threadtime".into(),
            "-s".into(),
            "${tag}".into(),
        ],
        fields: vec![
            PresetField {
                key: "tag".into(),
                label: "TAG".into(),
                default: String::new(),
                placeholder: "例如 ActivityManager".into(),
                optional: false,
                suggest: None,
            },
            PresetField {
                key: "serial".into(),
                label: "设备".into(),
                default: String::new(),
                placeholder: "留空 = 默认设备".into(),
                optional: true,
                suggest: None,
            },
        ],
        resolve: Vec::new(),
        level_config_id: Some("builtin-android-logcat".into()),
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });

    // —— 通用:跟随文件(本机与远端都可用,比重连读取更贴近 tail 语义)——
    out.push(CommandPreset {
        id: "cmd-tail-f".into(),
        name: "tail -F".into(),
        local: true,
        ssh: true,
        argv: vec!["tail".into(), "-F".into(), "${path}".into()],
        fields: vec![PresetField {
            key: "path".into(),
            label: "路径".into(),
            default: String::new(),
            placeholder: "/var/log/app.log".into(),
            optional: false,
            suggest: None,
        }],
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });

    // —— 服务端常见来源 ——
    out.push(CommandPreset {
        id: "cmd-journalctl".into(),
        name: "journalctl -f".into(),
        local: false,
        ssh: true,
        argv: vec![
            "journalctl".into(),
            "-u".into(),
            "${unit}".into(),
            "-f".into(),
            "--no-pager".into(),
            "--output=short-iso".into(),
        ],
        fields: vec![PresetField {
            key: "unit".into(),
            label: "服务".into(),
            default: String::new(),
            placeholder: "例如 nginx.service".into(),
            optional: false,
            suggest: None,
        }],
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });
    out.push(CommandPreset {
        id: "cmd-docker-logs".into(),
        name: "docker logs".into(),
        local: false,
        ssh: true,
        argv: vec![
            "docker".into(),
            "logs".into(),
            "-f".into(),
            "--tail".into(),
            "200".into(),
            "${container}".into(),
        ],
        fields: vec![PresetField {
            key: "container".into(),
            label: "容器".into(),
            default: String::new(),
            placeholder: "容器名或 ID".into(),
            optional: false,
            suggest: None,
        }],
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });
    out.push(CommandPreset {
        id: "cmd-kubectl-logs".into(),
        name: "kubectl logs".into(),
        local: false,
        ssh: true,
        argv: vec![
            "kubectl".into(),
            "logs".into(),
            "-f".into(),
            "--tail".into(),
            "200".into(),
            "${pod}".into(),
        ],
        fields: vec![PresetField {
            key: "pod".into(),
            label: "Pod".into(),
            default: String::new(),
            placeholder: "pod 名称,可带 -c 容器".into(),
            optional: false,
            suggest: None,
        }],
        resolve: Vec::new(),
        level_config_id: None,
        column_config_ids: Vec::new(),
        columns_customized: false,
        column_overrides: Vec::new(),
        map_specs: Vec::new(),
        builtin: true,
        favorite: false,
        disabled: false,
        use_count: 0,
    });

    out
}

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
fn expand_argv(template: &[String], values: &BTreeMap<String, String>) -> Vec<String> {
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

/// 展开候选值命令:与预设 argv 同样的字段替换与空值丢弃规则
pub fn suggest_argv(
    spec: &SuggestSpec,
    values: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let argv = expand_argv(&spec.argv, values);
    if argv.is_empty() {
        return Err(i18n::t("error.command.expanded_empty").into());
    }
    if let Some(a) = argv.iter().find(|a| a.contains("${")) {
        return Err(i18n::tf(
            "error.command.unresolved_placeholder",
            &[("a", a.to_string())],
        ));
    }
    Ok(argv)
}

/// 候选命令输出 → 候选列表:剥掉每行开头的固定前缀,去空白、去重、排序
pub fn parse_candidates(out: &str, strip_prefix: &str) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for line in out.lines() {
        let mut s = line.trim();
        if !strip_prefix.is_empty() {
            if let Some(rest) = s.strip_prefix(strip_prefix) {
                s = rest.trim();
            }
        }
        if !s.is_empty() {
            list.push(s.to_string());
        }
    }
    list.sort();
    list.dedup();
    list
}

/// 是否含通配符(候选面板据此决定是普通过滤还是整批选中)
pub fn has_glob(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

/// 通配匹配:`*` 任意串、`?` 单个字符,全串匹配,不区分大小写(包名惯例小写)
pub fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            mark = ni;
        } else if let Some(sp) = star {
            // 回溯到上一个 `*`,让它多喫一个字符
            pi = sp + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 过滤候选:含 `*` / `?` 时按通配,否则按子串;都不区分大小写
pub fn filter_candidates<'a>(items: &'a [String], query: &str) -> Vec<&'a String> {
    let q = query.trim();
    if q.is_empty() {
        return items.iter().collect();
    }
    if has_glob(q) {
        items.iter().filter(|s| glob_match(q, s)).collect()
    } else {
        let q = q.to_lowercase();
        items
            .iter()
            .filter(|s| s.to_lowercase().contains(&q))
            .collect()
    }
}

/// 把模板里的 `${key}` 替换为字段值(未知占位符原样保留,交给 resolve)
fn subst(template: &str, values: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 2..];
        match tail.find('}') {
            Some(end) => {
                let key = &tail[..end];
                match values.get(key) {
                    Some(v) => out.push_str(v.trim()),
                    None => {
                        out.push_str("${");
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &tail[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 拆分本机命令行:支持单/双引号与反斜杠转义,不展开变量与通配符
pub fn split_argv(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    // 双引号内允许 \" 与 \\,其余反斜杠按字面保留
                    match chars.peek() {
                        Some('"') | Some('\\') => {
                            cur.push(chars.next().unwrap());
                        }
                        _ => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
                has = true;
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    has = true;
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                        has = true;
                    }
                }
                c if c.is_whitespace() => {
                    if has {
                        out.push(std::mem::take(&mut cur));
                        has = false;
                    }
                }
                c => {
                    cur.push(c);
                    has = true;
                }
            },
        }
    }
    if let Some(q) = quote {
        return Err(i18n::tf(
            "error.command.unclosed_quote",
            &[("q", q.to_string())],
        ));
    }
    if has {
        out.push(cur);
    }
    Ok(out)
}

/// 单引号引用(远端命令用):内部单引号按 POSIX 规则拼接
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,^~".contains(c))
    {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 展示用命令行:未求值的占位符显示为 …
pub fn display(argv: &[String]) -> String {
    let parts: Vec<String> = argv
        .iter()
        .map(|a| {
            if a.contains("${") {
                let mut s = a.clone();
                while let Some(b) = s.find("${") {
                    let Some(e) = s[b..].find('}') else { break };
                    s.replace_range(b..b + e + 1, "…");
                }
                s
            } else {
                a.clone()
            }
        })
        .collect();
    parts.join(" ")
}

/// 图形化编辑:参数列表 → 文本(一行一个参数)
pub fn argv_to_text(argv: &[String]) -> String {
    argv.join("\n")
}

/// 图形化编辑:文本 → 参数列表(逐行 trim,忽略空行)
pub fn argv_from_text(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .map(|l| l.to_string())
        .collect()
}

/// 预设校验错误:由 UI 映射为三语文案
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetError {
    Name,
    Argv,
    Scope,
}

/// 校验图形化编辑后的预设:名称、首个参数、至少一种执行方式
pub fn validate(preset: &CommandPreset) -> Result<(), PresetError> {
    if preset.name.trim().is_empty() {
        return Err(PresetError::Name);
    }
    if preset.argv.first().is_none_or(|a| a.trim().is_empty()) {
        return Err(PresetError::Argv);
    }
    if !preset.local && !preset.ssh {
        return Err(PresetError::Scope);
    }
    Ok(())
}

/// 生成不与现有预设冲突的自定义 id
pub fn next_custom_id(existing: &[CommandPreset]) -> String {
    let mut n = 1usize;
    loop {
        let id = format!("custom-{n}");
        if !existing.iter().any(|p| p.id == id) {
            return id;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn strip_column_ref_removes_refs_and_marks_customized() {
        // 删除扩展列时应从各预设剔除引用:命中项置 columns_customized(防升级回灌),
        // 未引用该项的预设保持不动(连标记也不置位)。
        let mut presets = builtin_presets();
        // 让「logcat 全部」引用一个待删列,并清掉自定义标记
        let some = presets
            .iter_mut()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        some.column_config_ids = vec!["builtin-logcat-pid".into(), "col-x".into()];
        some.columns_customized = false;

        let n = strip_column_ref(&mut presets, "col-x");
        assert_eq!(n, 1, "只有一个预设引用了 col-x");

        let all = find(&presets, "adb-logcat-all").unwrap();
        assert_eq!(
            all.column_config_ids,
            vec!["builtin-logcat-pid".to_string()]
        );
        assert!(all.columns_customized, "引用被改动后应置位");
        // 其它预设未被触碰
        let pkg = find(&presets, "adb-logcat-package").unwrap();
        assert!(pkg.column_config_ids.is_empty());
        assert!(!pkg.columns_customized, "无关预设不该被置位");
    }

    #[test]
    fn strip_column_ref_noop_when_unreferenced() {
        let mut presets = builtin_presets();
        assert_eq!(strip_column_ref(&mut presets, "no-such-col"), 0);
    }

    #[test]
    fn adb_all_omits_device_flag_when_empty() {
        let presets = builtin_presets();
        let p = find(&presets, "adb-logcat-all").unwrap();
        let pl = plan(p, &values(&[("serial", "")])).unwrap();
        assert_eq!(
            pl.argv,
            vec!["adb", "logcat", "-v", "threadtime"],
            "{:?}",
            pl.argv
        );
        let pl = plan(p, &values(&[("serial", "emulator-5554")])).unwrap();
        assert_eq!(
            pl.argv,
            vec!["adb", "-s", "emulator-5554", "logcat", "-v", "threadtime"]
        );
    }

    #[test]
    fn adb_package_keeps_pid_placeholder_and_resolve() {
        let presets = builtin_presets();
        let p = find(&presets, "adb-logcat-package").unwrap();
        let vals = values(&[("package", "com.example.app"), ("serial", "")]);
        let pl = plan(p, &vals).unwrap();
        assert!(pl.argv.contains(&"${pid}".to_string()));
        assert_eq!(pl.resolve.len(), 1);
        assert_eq!(pl.resolve[0].key, "pid");
        assert_eq!(
            pl.resolve[0].argv,
            vec!["adb", "shell", "pidof", "-s", "com.example.app"]
        );
    }

    #[test]
    fn required_field_is_reported() {
        let presets = builtin_presets();
        let p = find(&presets, "adb-logcat-package").unwrap();
        let err = plan(p, &values(&[("package", "  ")])).unwrap_err();
        assert!(err.contains("包名"), "{err}");
    }

    #[test]
    fn split_argv_handles_quotes_and_escapes() {
        assert_eq!(
            split_argv("adb logcat -s 'My Tag'").unwrap(),
            vec!["adb", "logcat", "-s", "My Tag"]
        );
        assert_eq!(
            split_argv(r#"tail -F "/var/log/my app.log""#).unwrap(),
            vec!["tail", "-F", "/var/log/my app.log"]
        );
        assert_eq!(split_argv("a\\ b c").unwrap(), vec!["a b", "c"]);
        assert!(split_argv("echo 'unclosed").is_err());
        assert!(split_argv("   ").unwrap().is_empty());
    }

    #[test]
    fn remote_tokens_are_quoted() {
        assert_eq!(shell_quote("nginx.service"), "nginx.service");
        assert_eq!(shell_quote("a b"), "'a b'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }

    #[test]
    fn argv_text_roundtrip_ignores_blank_lines() {
        let argv = vec![
            "tail".to_string(),
            "-F".to_string(),
            "my log.log".to_string(),
        ];
        assert_eq!(argv_to_text(&argv), "tail\n-F\nmy log.log");
        assert_eq!(argv_from_text("tail\n\n  -F \nmy log.log\n"), argv);
        assert!(argv_from_text("   \n\t\n").is_empty());
    }

    #[test]
    fn custom_preset_validation() {
        let mut p = CommandPreset {
            id: "custom-1".into(),
            name: "mine".into(),
            local: true,
            ssh: false,
            argv: vec!["echo".into(), "hi".into()],
            fields: Vec::new(),
            resolve: Vec::new(),
            level_config_id: None,
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        };
        assert_eq!(validate(&p), Ok(()));
        p.name = "  ".into();
        assert_eq!(validate(&p), Err(PresetError::Name));
        p.name = "mine".into();
        p.argv.clear();
        assert_eq!(validate(&p), Err(PresetError::Argv));
        p.argv = vec!["echo".into()];
        p.local = false;
        assert_eq!(validate(&p), Err(PresetError::Scope));
    }

    #[test]
    fn custom_ids_skip_existing() {
        let existing = vec![
            CommandPreset {
                id: "custom-1".into(),
                name: "a".into(),
                local: true,
                ssh: false,
                argv: vec!["a".into()],
                fields: Vec::new(),
                resolve: Vec::new(),
                level_config_id: None,
                column_config_ids: Vec::new(),
                columns_customized: false,
                column_overrides: Vec::new(),
                map_specs: Vec::new(),
                builtin: false,
                favorite: false,
                disabled: false,
                use_count: 0,
            },
            CommandPreset {
                id: "custom-2".into(),
                name: "b".into(),
                local: true,
                ssh: false,
                argv: vec!["b".into()],
                fields: Vec::new(),
                resolve: Vec::new(),
                level_config_id: None,
                column_config_ids: Vec::new(),
                columns_customized: false,
                column_overrides: Vec::new(),
                map_specs: Vec::new(),
                builtin: false,
                favorite: false,
                disabled: false,
                use_count: 0,
            },
        ];
        assert_eq!(next_custom_id(&existing), "custom-3");
    }

    #[test]
    fn preset_field_suggest_is_optional_in_json() {
        // 旧配置没有 suggest:反序列化不能报错,回写也不能凭空多出字段
        let old: PresetField = serde_json::from_str(
            r#"{"key":"package","label":"包名","default":"","placeholder":"","optional":false}"#,
        )
        .unwrap();
        assert!(old.suggest.is_none());
        let json = serde_json::to_string(&old).unwrap();
        assert!(!json.contains("suggest"), "{json}");

        // 只写 argv 时,前缀与多选取默认值
        let minimal: SuggestSpec = serde_json::from_str(r#"{"argv":["echo"]}"#).unwrap();
        assert!(minimal.strip_prefix.is_empty() && !minimal.multi);

        let full: PresetField = serde_json::from_str(
            r#"{"key":"package","label":"包名","suggest":{"argv":["adb","shell","pm","list","packages"],"strip_prefix":"package:","multi":true}}"#,
        )
        .unwrap();
        let s = full.suggest.expect("应能读回候选命令");
        assert_eq!(s.strip_prefix, "package:");
        assert!(s.multi);
        assert_eq!(s.argv.len(), 5);
    }

    #[test]
    fn display_hides_unresolved_placeholders() {
        let argv = vec![
            "adb".to_string(),
            "logcat".to_string(),
            "--pid".to_string(),
            "${pid}".to_string(),
        ];
        assert_eq!(display(&argv), "adb logcat --pid …");
    }

    #[test]
    fn suggest_expands_without_device_flag_when_empty() {
        let presets = builtin_presets();
        let p = find(&presets, "adb-logcat-package").unwrap();
        let spec = p
            .fields
            .iter()
            .find(|f| f.key == "package")
            .and_then(|f| f.suggest.as_ref())
            .expect("包名字段应带候选命令");
        assert!(spec.multi);
        assert_eq!(spec.strip_prefix, "package:");
        assert_eq!(
            suggest_argv(spec, &values(&[("serial", "")])).unwrap(),
            vec!["adb", "shell", "pm", "list", "packages"]
        );
        assert_eq!(
            suggest_argv(spec, &values(&[("serial", "emulator-5554")])).unwrap(),
            vec![
                "adb",
                "-s",
                "emulator-5554",
                "shell",
                "pm",
                "list",
                "packages"
            ]
        );
    }

    #[test]
    fn suggest_rejects_unresolved_placeholder() {
        let spec = SuggestSpec {
            argv: vec!["echo".into(), "${nope}".into()],
            strip_prefix: String::new(),
            multi: false,
        };
        let err = suggest_argv(&spec, &BTreeMap::new()).unwrap_err();
        assert!(err.contains("${nope}"), "{err}");
    }

    #[test]
    fn candidates_strip_prefix_and_dedup() {
        let out = "package:com.b\npackage:com.a\npackage:com.a\n\n  package:com.c  \n";
        assert_eq!(
            parse_candidates(out, "package:"),
            vec!["com.a", "com.b", "com.c"]
        );
        // 前缀不匹配时保持原样
        assert_eq!(
            parse_candidates("x\napackage:y\n", "package:"),
            vec!["apackage:y", "x"]
        );
        // 不配前缀时只做去空白
        assert_eq!(parse_candidates(" b \n a\n", ""), vec!["a", "b"]);
    }

    #[test]
    fn glob_matching() {
        assert!(glob_match("com.example.*", "com.example.app"));
        assert!(!glob_match("com.example.*", "org.example.app"));
        assert!(glob_match("com.?.app", "com.a.app"));
        assert!(!glob_match("com.?.app", "com.ab.app"));
        assert!(glob_match("*", "anything"));
        assert!(glob_match("com.*.app", "com.example.foo.app"));
        assert!(glob_match("COM.Example.*", "com.example.app"));
        // 全串匹配,不是前缀匹配
        assert!(!glob_match("com.example.app", "com.example.app.extra"));
        assert!(glob_match("com.example.app", "com.example.app"));
        assert!(has_glob("a*") && has_glob("a?") && !has_glob("abc"));
    }

    #[test]
    fn candidate_filter_uses_glob_when_present() {
        let items: Vec<String> = ["com.a", "com.b", "org.c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let names = |q: &str| -> Vec<String> {
            filter_candidates(&items, q).into_iter().cloned().collect()
        };
        assert_eq!(names(""), vec!["com.a", "com.b", "org.c"]);
        assert_eq!(names("COM."), vec!["com.a", "com.b"]);
        assert_eq!(names("com.*"), vec!["com.a", "com.b"]);
        assert_eq!(names("org."), vec!["org.c"]);
    }

    /// 构造测试预设(默认可用于两种目标)
    fn preset(id: &str, local: bool, ssh: bool) -> CommandPreset {
        CommandPreset {
            id: id.into(),
            name: id.into(),
            local,
            ssh,
            argv: vec!["tail".into(), "-F".into(), "${path}".into()],
            fields: Vec::new(),
            resolve: Vec::new(),
            level_config_id: None,
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        }
    }

    #[test]
    fn picker_presets_sorts_favorite_then_heat() {
        let mut a = preset("a", true, false);
        let mut b = preset("b", true, false);
        let mut c = preset("c", true, false);
        let d = preset("d", true, false);
        b.favorite = true;
        c.use_count = 5;
        a.use_count = 9;
        // 同热度保持原顺序:e/f 都没热度,e 在前
        let mut e = preset("e", true, false);
        e.use_count = 5;
        let all = [a, b, c, d, e];
        let list = picker_presets(&all, true);
        let ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
        // b(收藏) > a、c、e(热度 9>5>5,c/e 同热度保持原序) > d(0 次)
        assert_eq!(ids, vec!["b", "a", "c", "e", "d"]);
    }

    #[test]
    fn picker_presets_filters_target_and_disabled() {
        let presets = vec![
            preset("local-only", true, false),
            preset("ssh-only", false, true),
            {
                let mut p = preset("off", true, true);
                p.disabled = true;
                p
            },
            preset("ok", true, true),
        ];
        let local: Vec<&str> = picker_presets(&presets, true)
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(local, vec!["local-only", "ok"]);
        let ssh: Vec<&str> = picker_presets(&presets, false)
            .iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(ssh, vec!["ssh-only", "ok"]);
    }

    #[test]
    fn find_for_ignores_disabled_but_respects_target() {
        let presets = vec![{
            let mut p = preset("off", true, false);
            p.disabled = true;
            p
        }];
        // 禁用不影响按 id 查找(最近打开/重试仍可运行)
        assert!(find_for(&presets, true, "off").is_some());
        // 目标不匹配仍然拒绝
        assert!(find_for(&presets, false, "off").is_none());
        assert!(find_for(&presets, true, "missing").is_none());
    }

    #[test]
    fn preset_new_fields_survive_roundtrip() {
        let mut p = preset("x", true, true);
        p.favorite = true;
        p.use_count = 3;
        // 序列化包含新字段
        let txt = serde_json::to_string(&p).unwrap();
        assert!(txt.contains("\"use_count\":3"));
        // 旧版设置文件没有这些字段:serde 默认值兜底
        let legacy = serde_json::json!({
            "id": "old", "name": "old", "argv": ["tail", "-F", "${path}"]
        });
        let old: CommandPreset = serde_json::from_value(legacy).unwrap();
        assert!(!old.favorite && !old.disabled && old.use_count == 0);
    }
}
