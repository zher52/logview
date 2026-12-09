// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 表单校验与路径辅助

use super::*;

/// 是否为认证类错误(SSH 认证失败 / HTTP 401·403):需要让用户重填凭据
pub(super) fn is_auth_error(msg: &str) -> bool {
    msg.contains("认证失败") || msg.contains("HTTP 401") || msg.contains("HTTP 403")
}
/// URL 认证方式的中文标签(设置页凭据列表用)
pub(super) fn http_auth_label(k: crate::source::HttpAuthKind) -> &'static str {
    use crate::source::HttpAuthKind as K;
    match k {
        K::None => i18n::t("http.auth.none"),
        K::Basic => "Basic",
        K::Bearer => "Bearer",
        K::ApiKey => "API Key",
        K::Header => i18n::t("http.header.custom"),
    }
}
/// SSH 表单校验:主机/用户名、远程路径、端口依次校验,返回第一条错误
/// 远程路径浏览的起点:输入以 `/` 结尾视为目录本身,否则取其所在目录
pub(super) fn browse_start_dir(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        // 空路径:从家目录开始
        return String::new();
    }
    if p.ends_with('/') {
        return p.to_string();
    }
    match p.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => p[..i].to_string(),
        None => String::new(),
    }
}
/// 拼接远端路径:空目录名返回相对名,根目录不出现 `//`
pub(super) fn remote_join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir == "/" {
        return format!("/{name}");
    }
    format!("{}/{name}", dir.trim_end_matches('/'))
}
/// 远端路径的上一级;根目录与空路径没有上一级
pub(super) fn remote_parent(dir: &str) -> Option<String> {
    let d = dir.trim_end_matches('/');
    if d.is_empty() {
        return None;
    }
    match d.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(i) => Some(d[..i].to_string()),
        None => None,
    }
}
pub(super) fn validate_ssh(host: &str, user: &str, path: &str, port_txt: &str) -> Option<String> {
    if host.trim().is_empty() || user.trim().is_empty() {
        return Some(i18n::t("validation.host_user_required").to_string());
    }
    if path.trim().is_empty() {
        return Some(i18n::t("validation.remote_path_required").to_string());
    }
    validate_ssh_conn(host, user, port_txt)
}
/// SSH 命令模式:不需要远程路径
pub(super) fn validate_ssh_conn(host: &str, user: &str, port_txt: &str) -> Option<String> {
    if host.trim().is_empty() || user.trim().is_empty() {
        return Some(i18n::t("validation.host_user_required").to_string());
    }
    match port_txt.trim().parse::<u16>() {
        Ok(p) if p > 0 => None,
        Ok(_) => Some(i18n::t("validation.port_range").to_string()),
        Err(e) => Some(i18n::tf("error.port_invalid", &[("e", e.to_string())])),
    }
}
/// 由参数生成命令执行计划(预设按当前字段值重新展开,避免沿用旧 PID)
/// 切分并标注某个来源的一批字节(时间线用)
///
/// 残行、级别继承链、时间继承链都留在这个来源里:合并不打断各源自己的续行语义
pub(super) fn parse_member_block(
    member: &mut TlSrc,
    engine: &Engine,
    cols: &crate::columns::Engine,
    data: &[u8],
    at: Option<i64>,
    src: u8,
) -> (Vec<crate::lines::Line>, Vec<crate::lines::FieldSpans>) {
    let texts = member.splitter.push(data);
    let mut prev = member.prev_level;
    let mut block = Vec::with_capacity(texts.len());
    let mut spans = Vec::with_capacity(texts.len());
    for text in texts {
        let (line, fields) = crate::lines::annotate(
            text,
            engine,
            cols,
            Some(&mut member.stamp),
            at,
            src,
            &mut prev,
        );
        block.push(line);
        spans.push(fields);
    }
    member.prev_level = prev;
    (block, spans)
}
/// 源的时间锚点(Unix 毫秒):本地文件用 mtime,缺日期的时间戳据此补齐;
/// 其余源没有可用的历史时间,取打开时刻
pub(super) fn source_anchor_ms(params: &SourceParams) -> i64 {
    if let SourceParams::Local { path } = params {
        if let Ok(md) = std::fs::metadata(path) {
            if let Ok(t) = md.modified() {
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    return d.as_millis() as i64;
                }
            }
        }
    }
    crate::timestamps::now_ms()
}
