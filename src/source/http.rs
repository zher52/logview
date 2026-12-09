// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! HTTP 认证头、手动重定向 GET 与大小解析

use super::*;

// ---------- SSH ----------
// 连接、主机密钥校验与会话复用都在 `session` 模块:同一目标的标签共享一条连接,
// 关闭标签后由会话层自动断开(见 `src/session.rs`)。

// ---------- HTTP ----------

pub fn http_client(v: &Validated) -> Result<reqwest::blocking::Client, String> {
    let host = v.url.host_str().ok_or("URL 缺少主机名")?.to_owned();
    reqwest::blocking::Client::builder()
        .resolve(host.as_str(), v.addr)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .connect_timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("logview/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| i18n::tf("error.http.client_build", &[("e", e.to_string())]))
}
/// 根据源参数构造认证头(只保留用户显式填写的方式)
pub(super) fn build_http_auth(p: &SourceParams) -> Result<Option<HttpAuthHeader>, String> {
    let SourceParams::Http {
        auth,
        user,
        password,
        token,
        header_name,
        header_value,
        ..
    } = p
    else {
        return Ok(None);
    };
    match auth {
        HttpAuthKind::None => Ok(None),
        HttpAuthKind::Basic => {
            let Some(user) = user.as_ref().filter(|u| !u.is_empty()) else {
                return Ok(None);
            };
            Ok(Some(HttpAuthHeader::Basic {
                user: user.clone(),
                password: password.clone().unwrap_or_default(),
            }))
        }
        HttpAuthKind::Bearer => {
            let Some(token) = token.as_ref().filter(|t| !t.is_empty()) else {
                return Ok(None);
            };
            let value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|e| i18n::tf("error.http.token_invalid", &[("e", e.to_string())]))?;
            Ok(Some(HttpAuthHeader::Header {
                name: reqwest::header::AUTHORIZATION,
                value,
            }))
        }
        HttpAuthKind::ApiKey | HttpAuthKind::Header => {
            let name = header_name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or("X-API-Key");
            let Some(value) = header_value.as_deref().filter(|v| !v.is_empty()) else {
                return Ok(None);
            };
            if matches!(
                name.to_ascii_lowercase().as_str(),
                "host" | "content-length" | "transfer-encoding" | "connection"
            ) {
                return Err(i18n::tf(
                    "error.header_not_allowed",
                    &[("name", name.to_string())],
                ));
            }
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|e| i18n::tf("error.http.header_name_invalid", &[("e", e.to_string())]))?;
            let value = reqwest::header::HeaderValue::from_str(value).map_err(|e| {
                i18n::tf("error.http.header_value_invalid", &[("e", e.to_string())])
            })?;
            Ok(Some(HttpAuthHeader::Header { name, value }))
        }
    }
}
/// 带手动重定向的 GET(每一跳重新走 SSRF 校验并重建固定 IP 的 client)
pub(super) fn http_get(
    client: &mut reqwest::blocking::Client,
    v: &mut Validated,
    range: Option<&str>,
    auth: Option<&HttpAuthHeader>,
) -> Result<reqwest::blocking::Response, String> {
    let mut cur = v.url.clone();
    // 认证只发给初始主机,避免跟随重定向时泄露到其他域名
    let auth_host = auth.and_then(|_| v.url.host_str().map(|h| h.to_owned()));
    for _ in 0..6 {
        let mut req = client
            .get(cur.clone())
            .header(reqwest::header::ACCEPT, "*/*");
        if let Some(r) = range {
            req = req.header(reqwest::header::RANGE, r);
        }
        if let (Some(auth), Some(host)) = (auth, &auth_host) {
            if cur.host_str() == Some(host.as_str()) {
                req = match auth {
                    HttpAuthHeader::Basic { user, password } => {
                        req.basic_auth(user, Some(password))
                    }
                    HttpAuthHeader::Header { name, value } => {
                        req.header(name.clone(), value.clone())
                    }
                };
            }
        }
        let resp = req
            .send()
            .map_err(|e| i18n::tf("error.http.request", &[("e", e.to_string())]))?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|h| h.to_str().ok())
                .ok_or(i18n::t("error.http.redirect_location_missing"))?
                .to_owned();
            cur = v
                .url
                .join(&loc)
                .map_err(|_| i18n::t("error.http.redirect_location_invalid").to_string())?;
            *v = validate_url(cur.as_str())?;
            *client = http_client(v)?;
            continue;
        }
        return Ok(resp);
    }
    Err(i18n::t("error.http.too_many_redirects").into())
}
pub(super) fn total_from_headers(resp: &reqwest::blocking::Response, v: &Validated) -> Option<u64> {
    if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
        if let Ok(s) = cr.to_str() {
            if let Some(total) = s.rsplit('/').next() {
                if let Ok(n) = total.parse::<u64>() {
                    return Some(n);
                }
            }
        }
    }
    if let Some(cl) = resp.headers().get(reqwest::header::CONTENT_LENGTH) {
        if let Ok(s) = cl.to_str() {
            if let Ok(n) = s.parse::<u64>() {
                return Some(n);
            }
        }
    }
    let _ = v;
    None
}
pub(super) fn parse_content_range_total(h: Option<&reqwest::header::HeaderValue>) -> Option<u64> {
    let s = h?.to_str().ok()?;
    s.rsplit('/').next()?.parse::<u64>().ok()
}
