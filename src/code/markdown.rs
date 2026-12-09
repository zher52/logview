// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! Markdown 辅助:URL 转义解码与缺失图片提示

use super::*;

/// `%20` 这类 URL 转义解码;非法转义原样保留
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// 图片语法:alt + 目标(可带标题)
pub(super) fn image_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"!\[([^\]]*)\]\(\s*([^)\s]+)(?:\s+"[^"]*")?\s*\)"#).expect("图片正则")
    })
}
/// 把指向「不存在的本地文件」的图片改写为一行提示(含源码路径)
///
/// 组件不提供图片错误态渲染,这样至少能让人看到缺的是哪张图;
/// 围栏代码块内的内容保持原样,http(s)/data 图片不动。
pub fn stub_missing_images(md: &str, base_dir: &std::path::Path) -> String {
    let re = image_re();
    let mut out = String::with_capacity(md.len());
    let mut in_fence = false;
    for line in md.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(line);
            continue;
        }
        if in_fence || !line.contains("![") {
            out.push_str(line);
            continue;
        }
        let replaced = re.replace_all(line, |caps: &regex::Captures| {
            let whole = caps.get(0).map(|m| m.as_str()).unwrap_or("");
            let alt = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let raw = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if raw.starts_with("http://")
                || raw.starts_with("https://")
                || raw.starts_with("data:")
                || raw.is_empty()
            {
                return whole.to_string();
            }
            let p = raw.strip_prefix("file://").unwrap_or(raw);
            let p = p.split(['#', '?']).next().unwrap_or(p);
            let decoded = percent_decode(p);
            let path = std::path::Path::new(&decoded);
            let full = if path.is_absolute() {
                path.to_path_buf()
            } else {
                base_dir.join(path)
            };
            if full.is_file() {
                whole.to_string()
            } else if alt.is_empty() {
                i18n::tf("error.markdown.image_missing", &[("decoded", decoded)])
            } else {
                i18n::tf(
                    "error.markdown.image_missing_alt",
                    &[("decoded", decoded), ("alt", alt.to_string())],
                )
            }
        });
        out.push_str(&replaced);
    }
    out
}
