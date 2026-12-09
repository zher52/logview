// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 文件体积约束:src/ 下的每个 .rs 文件不得超过硬上限(理想 ≤300 行,硬上限 600 行)。

use std::path::{Path, PathBuf};

/// 单个源文件的硬上限;超过即视为不合规(理想值 300 仅作拆分目标,不在此断言)。
const HARD_LIMIT: usize = 600;

/// 递归收集 `dir` 下所有 `.rs` 文件。
fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries =
        std::fs::read_dir(dir).unwrap_or_else(|e| panic!("读取目录 {} 失败: {e}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|e| panic!("读取目录项失败: {e}"));
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn source_files_respect_line_limit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs(&root, &mut files);

    let mut offenders: Vec<(PathBuf, usize)> = Vec::new();
    for path in &files {
        let text = std::fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("读取 {} 失败: {e}", path.display()));
        let lines = text.lines().count();
        if lines > HARD_LIMIT {
            offenders.push((path.clone(), lines));
        }
    }
    offenders.sort_by_key(|(_, n)| std::cmp::Reverse(*n));

    assert!(
        offenders.is_empty(),
        "以下源文件超过 {HARD_LIMIT} 行硬上限(理想 ≤300 行),请拆分为子模块:\n{}",
        offenders
            .iter()
            .map(|(p, n)| format!(
                "  {n:>5} 行  {}",
                p.strip_prefix(env!("CARGO_MANIFEST_DIR"))
                    .unwrap_or(p)
                    .display()
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
