// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 内置命令预设定义

use super::*;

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
