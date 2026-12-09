// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 更新检查辅助

use super::*;

// ---- 设置页小部件(VS Code 风格) ----

/// 设置页一行:左侧标题/说明,右侧控件
/// 查询 GitHub 最新发布(blocking,调用方必须放到独立线程)。
///
/// 404(尚无发布 / 仓库未公开)与缺 `tag_name` 都返回 `Ok(None)`,按「没有更新」处理;
/// 其余非 2xx 与网络错误返回可读错误文本。只发版本号作 User-Agent,不上报任何本地信息。
pub(super) fn fetch_latest_release() -> Result<Option<Release>, String> {
    // reqwest 默认走系统/环境代理(HTTPS_PROXY 等),国内网络由用户自行配置
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("logview/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        // 403/429 多半不是「仓库没权限」:匿名接口按出口 IP 计数(60 次/小时),公司/校园
        // NAT、公共 VPN 或代理网关都会让额度被别人吃掉,也有的网关直接回 403。
        // 先把响应头与正文取出来,再翻译成人话,避免用户只看到一句「HTTP 403」。
        let remaining = header_u64(resp.headers(), "x-ratelimit-remaining");
        let reset_at = header_u64(resp.headers(), "x-ratelimit-reset");
        let retry_after = header_u64(resp.headers(), "retry-after");
        let body = resp.text().unwrap_or_default();
        return Err(update_failure_text(
            status.as_u16(),
            remaining,
            reset_at,
            retry_after,
            &body,
            now_unix(),
        ));
    }
    let body = resp.text().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if tag.is_empty() {
        return Ok(None);
    }
    let url = v["html_url"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("{REPO_URL}/releases"));
    Ok(Some(Release { tag, url }))
}
/// 读取响应头里的整数;缺失或不是数字都返回 `None`
pub(super) fn header_u64(headers: &reqwest::header::HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}
pub(super) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
/// GitHub 是否在限流:主限流会把 `x-ratelimit-remaining` 打成 0,
/// 次级限流(abuse 检测)没这个头,只能看正文措辞。
/// 只有 403/429 才可能是限流:2xx 带 remaining=0 只说明最后一个额度刚用完。
pub(super) fn looks_rate_limited(status: u16, remaining: Option<u64>, body: &str) -> bool {
    if status != 403 && status != 429 {
        return false;
    }
    status == 429 || remaining == Some(0) || body.to_ascii_lowercase().contains("rate limit")
}
/// 还要等多久(分钟):优先 `Retry-After`,其次按配额重置时间估算;至少 1 分钟。
pub(super) fn retry_minutes(
    reset_at: Option<u64>,
    retry_after: Option<u64>,
    now: u64,
) -> Option<u64> {
    let secs = retry_after.or_else(|| reset_at.map(|t| t.saturating_sub(now)))?;
    Some(secs.div_ceil(60).max(1))
}
/// 把更新检查的失败响应翻成用户能据以行动的一句话
pub(super) fn update_failure_text(
    status: u16,
    remaining: Option<u64>,
    reset_at: Option<u64>,
    retry_after: Option<u64>,
    body: &str,
    now: u64,
) -> String {
    if looks_rate_limited(status, remaining, body) {
        // 额度按网络出口计算,换网络(手机热点)通常立刻可用,所以把这条出路一并写出来
        return match retry_minutes(reset_at, retry_after, now) {
            Some(mins) => i18n::tf("about.update.rate_limit", &[("mins", mins.to_string())]),
            None => i18n::t("about.update.rate_limit.plain").to_string(),
        };
    }
    if status == 403 {
        return i18n::t("about.update.forbidden").to_string();
    }
    format!("HTTP {status}")
}
/// 标题栏更新提示的到期时间:「已是最新」3 秒后隐藏;有更新/失败保持显示
pub(super) fn bar_update_deadline(state: &UpdateState, now: Instant) -> Option<Instant> {
    matches!(state, UpdateState::Latest(_)).then(|| now + Duration::from_secs(3))
}
/// 拆语义化版本:`v1.2.3-rc.1` → ([1, 2, 3], Some("rc.1"))
pub(super) fn split_version(s: &str) -> (Vec<u64>, Option<String>) {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (s, None),
    };
    let nums = core
        .split('.')
        .map(|p| p.trim().parse::<u64>().unwrap_or(0))
        .collect();
    (nums, pre)
}
/// `a` 是否比 `b` 新:缺失段补 0;核心号相同时预发布低于正式版,预发布之间按字符串比。
pub(super) fn version_newer(a: &str, b: &str) -> bool {
    let (mut an, ap) = split_version(a);
    let (mut bn, bp) = split_version(b);
    an.resize(3, 0);
    bn.resize(3, 0);
    match an.cmp(&bn) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (ap, bp) {
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (Some(x), Some(y)) => x > y,
            (None, None) => false,
        },
    }
}
