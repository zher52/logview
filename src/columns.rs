// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 扩展列:从行文本提取字段作为表格列(配置持久化 + 逐行提取引擎)
//!
//! 配置是「数据」:一条提取正则(命名分组 `v` 或首个捕获组)对应一列,
//! 设置页可增删改;`Engine` 在设置或启用集变更时编译,
//! `lines::annotate` 追加行时逐列提取,结果存 `LineStore.field_spans`
//! (与行平行的 `(列序号, start, end)` 表,列序号是标签启用列表的下标)。

use serde::{Deserialize, Serialize};

/// 一个扩展列配置(设置页可增删改;id 被命令预设与标签页引用)
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct ColumnConfig {
    pub id: String,
    /// 列名(用户数据,界面原样显示,不进 i18n)
    pub name: String,
    /// 提取正则:命名分组 `(?<v>…)` 优先,否则首个捕获组;无捕获组时整体捕获
    pub regex: String,
    /// 新标签页默认启用(标签页内可单独增删,与级别配置同语义)
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// 内置扩展列(升级时按 id 补进设置,同内置级别配置的处理方式)
///
/// 这些是「开箱即用」的列:命令预设直接按 id 引用,用户无需手工配置。
/// 正则都锚定行首结构(`^`),避免误命中正文里的数字/堆栈行号。
pub fn builtin_configs() -> Vec<ColumnConfig> {
    vec![
        // `adb logcat -v threadtime` 头部:
        //   MM-DD HH:MM:SS.mmm  PID  TID L Tag: message
        // 时间戳之后紧跟两个数字列,分别是 PID 与 TID(线程 id)。
        ColumnConfig {
            id: "builtin-logcat-pid".into(),
            name: "PID".into(),
            regex: r"^\d{2}-\d{2}\s+\d{2}:\d{2}:\d{2}\.\d{3}\s+(?<v>\d+)\s+\d+\s+[A-Z]\s".into(),
            enabled: false,
        },
        ColumnConfig {
            id: "builtin-logcat-tid".into(),
            name: "TID".into(),
            regex: r"^\d{2}-\d{2}\s+\d{2}:\d{2}:\d{2}\.\d{3}\s+\d+\s+(?<v>\d+)\s+[A-Z]\s".into(),
            enabled: false,
        },
        // threadtime 的 Tag 段(`E constellation:` → `constellation`),便于按模块筛。
        ColumnConfig {
            id: "builtin-logcat-tag".into(),
            name: "Tag".into(),
            regex: r"^\d{2}-\d{2}\s+\d{2}:\d{2}:\d{2}\.\d{3}\s+\d+\s+\d+\s+[A-Z]\s+(?<v>[^:\s]+):"
                .into(),
            enabled: false,
        },
        // 包名列:提取值与 PID 列相同(同为 threadtime 的行首 PID),
        // 区别在于它由命令预设配一条字典映射(pid→进程/包名),渲染时查表展示。
        // 单列两用(原始 PID + 映射后包名)是刻意的:过滤可按包名,排查可按 PID。
        ColumnConfig {
            id: "builtin-logcat-pkg".into(),
            name: "包名".into(),
            regex: r"^\d{2}-\d{2}\s+\d{2}:\d{2}:\d{2}\.\d{3}\s+(?<v>\d+)\s+\d+\s+[A-Z]\s".into(),
            enabled: false,
        },
    ]
}

/// 编译后的扩展列集(按标签启用列表顺序)
pub struct Engine {
    /// (列序号 = 启用列表下标, 编译后的正则)
    cols: Vec<(u8, regex::Regex)>,
}

impl Engine {
    pub fn compile(configs: &[ColumnConfig], enabled: &[String]) -> Engine {
        let mut cols = Vec::new();
        for (i, id) in enabled.iter().enumerate() {
            if i > u8::MAX as usize {
                break;
            }
            if let Some(c) = configs.iter().find(|c| &c.id == id) {
                if let Ok(re) = build_regex(&c.regex) {
                    cols.push((i as u8, re));
                }
            }
        }
        Engine { cols }
    }

    pub fn is_empty(&self) -> bool {
        self.cols.is_empty()
    }

    /// 列序号是否在本引擎中(设置里已删除的列取不到,渲染与过滤按缺失处理)
    pub fn has_col(&self, idx: u8) -> bool {
        self.cols.iter().any(|(i, _)| *i == idx)
    }

    /// 逐列提取;命中项按列序号升序写入 `out`(启用列表顺序保证)
    pub fn extract(&self, text: &str, out: &mut Vec<(u8, u32, u32)>) {
        out.clear();
        for (idx, re) in &self.cols {
            if let Some(m) = re.captures(text) {
                let g = m.name("v").or_else(|| m.get(1));
                if let Some(g) = g {
                    if g.start() < g.end() {
                        out.push((*idx, g.start() as u32, g.end() as u32));
                    }
                }
            }
        }
    }
}

/// 编译提取正则:已含捕获组(命名或匿名)按原样使用,
/// 否则整体包一层捕获(用户写 `pid \d+` 也能提取);非法格式返回错误文本
pub fn validate_regex(pattern: &str) -> Result<(), String> {
    build_regex(pattern).map(|_| ())
}

fn build_regex(pattern: &str) -> Result<regex::Regex, String> {
    let t = pattern.trim();
    if t.is_empty() {
        return Err("empty".into());
    }
    let try_build = |src: &str| {
        regex::RegexBuilder::new(src)
            .size_limit(8 << 20)
            .build()
            .map_err(|e| e.to_string())
    };
    if let Ok(re) = try_build(t) {
        if re.captures_len() > 1 {
            return Ok(re);
        }
    }
    try_build(&format!("({t})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(patterns: &[&str]) -> Engine {
        let configs: Vec<ColumnConfig> = patterns
            .iter()
            .enumerate()
            .map(|(i, p)| ColumnConfig {
                id: format!("c{i}"),
                name: format!("列{i}"),
                regex: p.to_string(),
                enabled: true,
            })
            .collect();
        let enabled: Vec<String> = (0..patterns.len()).map(|i| format!("c{i}")).collect();
        Engine::compile(&configs, &enabled)
    }

    #[test]
    fn extracts_named_group() {
        let e = engine(&[r"pid=(?<v>\d+)"]);
        let mut out = Vec::new();
        e.extract("12-01 14:32 pid=1234 crashed", &mut out);
        assert_eq!(out, vec![(0, 16, 20)]);
    }

    #[test]
    fn extracts_first_capture_and_wraps_plain_pattern() {
        let mut out = Vec::new();
        engine(&[r"pid (\d+)"]).extract("pid 77 debug", &mut out);
        assert_eq!(out, vec![(0, 4, 6)]);
        // 无捕获组:整体捕获
        engine(&[r"com\.example\.\w+"]).extract("app com.example.a run", &mut out);
        assert_eq!(out, vec![(0, 4, 17)]);
    }

    #[test]
    fn missing_and_empty_captures_are_skipped() {
        let e = engine(&[r"pid=(?<v>\d+)", r"x(?<v>\d+)"]);
        let mut out = Vec::new();
        e.extract("no fields here", &mut out);
        assert!(out.is_empty());
        // 空捕获不算提取成功
        engine(&[r"pid=(?<v>\d*)"]).extract("pid=", &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn multiple_columns_keep_enabled_order() {
        let e = engine(&[r"pid=(?<v>\d+)", r"tag=(?<v>\w+)"]);
        let mut out = Vec::new();
        e.extract("tag=Main pid=42", &mut out);
        assert_eq!(
            out,
            vec![(0, 13, 15), (1, 4, 8)], // pid 列序号 0,tag 列序号 1
        );
    }

    #[test]
    fn invalid_pattern_is_skipped_and_validate_reports() {
        let e = engine(&[r"pid=(?<v>\d+)", r"("]);
        assert!(e.has_col(0));
        assert!(!e.has_col(1));
        assert!(validate_regex("pid=(?<v>\\d+)").is_ok());
        assert!(validate_regex("(").is_err());
        assert!(validate_regex("  ").is_err());
    }
}

#[cfg(test)]
mod builtin_tests {
    use super::*;

    fn engine_of(ids: &[&str]) -> Engine {
        let configs = builtin_configs();
        let enabled: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        Engine::compile(&configs, &enabled)
    }

    #[test]
    fn logcat_threadtime_columns_match_real_lines() {
        // 取自真实 `adb logcat -v threadtime` 输出(截图里同一格式):
        //   MM-DD HH:MM:SS.mmm  PID  TID L Tag: message
        let pid = engine_of(&["builtin-logcat-pid"]);
        let mut out = Vec::new();
        pid.extract(
            "08-17 13:29:31.123  24682 24826 E constellation: boom",
            &mut out,
        );
        assert_eq!(out, vec![(0, 20, 25)], "应提取行首 PID 24682");

        let tid = engine_of(&["builtin-logcat-tid"]);
        tid.extract(
            "08-17 13:29:31.123  24682 24826 E constellation: boom",
            &mut out,
        );
        assert_eq!(out, vec![(0, 26, 31)], "应提取 TID 24826");

        let tag = engine_of(&["builtin-logcat-tag"]);
        tag.extract(
            "08-17 13:29:31.123  24682 24826 E constellation: boom",
            &mut out,
        );
        assert_eq!(out, vec![(0, 34, 47)], "应提取 Tag constellation");

        // 包名列与 PID 列取同一段文本(靠字典映射转成包名)
        let pkg = engine_of(&["builtin-logcat-pkg"]);
        pkg.extract(
            "08-17 13:29:31.123  24682 24826 E constellation: boom",
            &mut out,
        );
        assert_eq!(out, vec![(0, 20, 25)]);
    }

    #[test]
    fn anchored_patterns_ignore_body_digits_and_stack_lines() {
        // 锚定行首的意义:正文明里的数字、堆栈行号都不该被当成字段
        let e = engine_of(&["builtin-logcat-pid", "builtin-logcat-pkg"]);
        let mut out = Vec::new();
        // 续行(堆栈):没有 threadtime 头部,不应提取
        e.extract("    at java.lang.Thread.run(Thread.java:1042)", &mut out);
        assert!(out.is_empty(), "堆栈行不应提取出 PID");

        // 正文含 PID 样式数字,但行首结构不符
        e.extract(
            "08-17 13:29:31.123  24682 24826 E constellation: pid=99999",
            &mut out,
        );
        assert_eq!(out.len(), 2, "只应提取行首那一处,忽略正文里的 99999");
        assert_eq!(&out[0], &(0u8, 20u32, 25u32));

        // 日志正文里的其它时间戳样式(非行首)也不误伤
        e.extract(
            "W System : ClassLoader referenced unknown path: /system/framework",
            &mut out,
        );
        assert!(out.is_empty(), "无 threadtime 头部的行不应提取");
    }

    #[test]
    fn builtin_columns_are_disabled_by_default() {
        // 内置列默认不启用:由命令预设引用时才随标签启用,避免普通文件凭空多列
        assert!(builtin_configs().iter().all(|c| !c.enabled));
        assert!(builtin_configs()
            .iter()
            .any(|c| c.id == "builtin-logcat-pkg"));
    }
}
