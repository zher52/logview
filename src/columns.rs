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
