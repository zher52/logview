// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 凭据清理与文本截断小工具

use super::*;

// ---------- 小工具 ----------

/// 按字符截断并补省略号(标题/最近打开用)
pub(super) fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
pub(super) fn auth_has_secret(auth: &SshAuth) -> bool {
    match auth {
        SshAuth::Password(p) => !p.is_empty(),
        SshAuth::KeyboardInteractive(_) => false,
        SshAuth::KeyText { key, passphrase } => {
            !key.is_empty() || passphrase.as_ref().is_some_and(|s| !s.is_empty())
        }
        SshAuth::KeyFile { passphrase, .. } => passphrase.as_ref().is_some_and(|s| !s.is_empty()),
        SshAuth::Agent | SshAuth::Auto => false,
    }
}
pub(super) fn proxy_has_secret(proxy: &SshProxy) -> bool {
    match proxy {
        SshProxy::Jump { hosts, .. } => {
            hosts.iter().any(|h| h.remember && auth_has_secret(&h.auth))
        }
        _ => false,
    }
}
pub(super) fn scrub_proxy(proxy: &mut SshProxy) {
    if let SshProxy::Jump { hosts, .. } = proxy {
        for h in hosts {
            scrub_auth(&mut h.auth);
        }
    }
}
pub(super) fn scrub_auth(auth: &mut SshAuth) {
    match auth {
        SshAuth::Password(p) | SshAuth::KeyboardInteractive(p) => *p = String::new(),
        SshAuth::KeyText { key, passphrase } => {
            *key = String::new();
            *passphrase = None;
        }
        SshAuth::KeyFile { passphrase, .. } => *passphrase = None,
        SshAuth::Agent | SshAuth::Auto => {}
    }
}
