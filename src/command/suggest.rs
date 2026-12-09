// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 候选值命令展开、通配匹配与过滤

use super::*;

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
pub(super) fn subst(template: &str, values: &BTreeMap<String, String>) -> String {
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
