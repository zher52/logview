// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 主机密钥 TOFU 校验与键盘交互询问结构

use super::*;

// ---------- 主机密钥(TOFU) ----------

/// 待确认的未知主机密钥
#[derive(Clone, Debug)]
pub struct HostKeyInfo {
    pub host: String,
    pub port: u16,
    /// 密钥算法,如 ssh-ed25519
    pub algo: String,
    /// OpenSSH 风格指纹:SHA256:...
    pub fingerprint: String,
}
/// 未知主机的处理结果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostKeyDecision {
    /// 接受;`remember` 为 true 时写入 known_hosts
    Accept {
        remember: bool,
    },
    Reject,
}
/// 未知主机询问回调:在 worker 线程中等待 UI 决策(期间仍可响应 Stop)
pub type HostKeyAsk<'a> = &'a mut dyn FnMut(&HostKeyInfo) -> HostKeyDecision;
/// 服务器下发的键盘交互提示项
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthPromptField {
    pub text: String,
    /// 服务器要求回显明文(如验证码);false 表示按密码掩码
    pub echo: bool,
}
/// 连接时需要用户输入的键盘交互提示
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthPromptInfo {
    pub host: String,
    pub user: String,
    /// 服务器给出的标题/说明(可为空)
    pub title: String,
    pub instructions: String,
    pub prompts: Vec<AuthPromptField>,
}
/// 键盘交互应答回调:返回与 `prompts` 等长的答案;`None` = 用户取消
pub type AuthAsk<'a> = &'a mut dyn FnMut(&AuthPromptInfo) -> Option<Vec<String>>;
/// 连接期的两类询问:主机密钥(TOFU)与键盘交互
pub struct ConnAsk<'a> {
    pub host: HostKeyAsk<'a>,
    pub auth: AuthAsk<'a>,
}
impl ConnAsk<'_> {
    /// 在多次 `acquire` 之间借用同一个回调
    pub fn reborrow(&mut self) -> ConnAsk<'_> {
        ConnAsk {
            host: &mut *self.host,
            auth: &mut *self.auth,
        }
    }
}
/// 首次连接时如何对待未知主机密钥
pub(super) enum Trust<'a> {
    /// 新会话:交给 UI 确认
    AskUi(HostKeyAsk<'a>),
    /// 复连:沿用首次连接的确认结果(主机密钥变化仍会被 known_hosts 拒绝)
    Recorded(HostKeyDecision),
}
pub(super) fn host_key_algo(key: &[u8]) -> String {
    (|| {
        let n = u32::from_be_bytes(key.get(..4)?.try_into().ok()?) as usize;
        std::str::from_utf8(key.get(4..4 + n)?)
            .ok()
            .map(str::to_owned)
    })()
    .unwrap_or_else(|| i18n::t("error.ssh.unknown_algorithm").into())
}
pub(super) fn host_key_fingerprint(key: &[u8]) -> String {
    let digest = Sha256::digest(key);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}
pub(super) fn known_hosts_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}
/// 把当前会话的主机密钥追加到 known_hosts(保留已有条目)
pub(super) fn trust_host(sess: &ssh2::Session, host: &str, port: u16) -> Result<(), String> {
    let path = known_hosts_path().ok_or(i18n::t("error.known_hosts.no_home").to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| i18n::tf("error.known_hosts.mkdir", &[("e", e.to_string())]))?;
    }
    let mut known_hosts = sess
        .known_hosts()
        .map_err(|e| i18n::tf("error.known_hosts.init", &[("e", e.to_string())]))?;
    if path.is_file() {
        known_hosts
            .read_file(&path, ssh2::KnownHostFileKind::OpenSSH)
            .map_err(|e| i18n::tf("error.known_hosts.read", &[("e", e.to_string())]))?;
    }
    let (key, kind) = sess
        .host_key()
        .ok_or(i18n::t("error.ssh.host_key_missing").to_string())?;
    // 非默认端口需写成 [host]:port,与 OpenSSH 一致
    let name = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    known_hosts
        .add(
            &name,
            key,
            "added by logview",
            ssh2::KnownHostKeyFormat::from(kind),
        )
        .map_err(|e| i18n::tf("error.known_hosts.write", &[("e", e.to_string())]))?;
    known_hosts
        .write_file(&path, ssh2::KnownHostFileKind::OpenSSH)
        .map_err(|e| i18n::tf("error.known_hosts.save", &[("e", e.to_string())]))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
/// 已知主机密钥不一致时拒绝;未知主机交由 `ask` 决定(TOFU)。
///
/// 返回 `None` 表示密钥与 known_hosts 一致,`Some(…)` 表示用户对未知主机的决定。
pub(super) fn verify_known_host(
    sess: &ssh2::Session,
    host: &str,
    port: u16,
    ask: HostKeyAsk,
) -> Result<Option<HostKeyDecision>, String> {
    let Some((key, _kind)) = sess.host_key() else {
        return Ok(None);
    };
    let mut known_hosts = match sess.known_hosts() {
        Ok(kh) => kh,
        Err(_) => return Ok(None),
    };
    if let Some(path) = known_hosts_path() {
        if path.is_file()
            && known_hosts
                .read_file(&path, ssh2::KnownHostFileKind::OpenSSH)
                .is_err()
        {
            return Err(i18n::tf(
                "error.known_hosts.unreadable",
                &[("host", host.to_string()), ("port", port.to_string())],
            ));
        }
    }
    match known_hosts.check_port(host, port, key) {
        ssh2::CheckResult::Match => Ok(None),
        ssh2::CheckResult::Mismatch => Err(i18n::tf(
            "error.known_hosts.mismatch",
            &[("host", host.to_string()), ("port", port.to_string())],
        )),
        ssh2::CheckResult::Failure => Err(i18n::tf(
            "error.known_hosts.unreadable",
            &[("host", host.to_string()), ("port", port.to_string())],
        )),
        ssh2::CheckResult::NotFound => {
            let info = HostKeyInfo {
                host: host.to_string(),
                port,
                algo: host_key_algo(key),
                fingerprint: host_key_fingerprint(key),
            };
            match ask(&info) {
                HostKeyDecision::Accept { remember } => {
                    if remember {
                        trust_host(sess, host, port)?;
                    }
                    Ok(Some(HostKeyDecision::Accept { remember }))
                }
                HostKeyDecision::Reject => Err(i18n::tf(
                    "error.ssh.host_key_unconfirmed",
                    &[("host", host.to_string()), ("port", port.to_string())],
                )),
            }
        }
    }
}
