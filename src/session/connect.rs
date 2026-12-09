// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 连接建立、主机密钥校验与认证

use super::*;

// ---------- 连接与重试 ----------

/// 建立连接:传输层(直连/代理命令/跳板机)→ 握手 → 主机密钥校验 → 认证,
/// 随后切换为非阻塞共享模式
pub(super) fn connect_transport(
    target: &SshTarget,
    mut trust: Trust<'_>,
    timeout_ms: u32,
    auth_ask: &mut Option<AuthAsk<'_>>,
    cached: &[Vec<String>],
) -> Result<(ssh2::Session, HostKeyDecision, Vec<Vec<String>>), String> {
    let tcp = open_transport(target, &mut trust, timeout_ms, auth_ask)?;
    let mut sess = ssh2::Session::new().map_err(|e| e.to_string())?;
    sess.set_tcp_stream(tcp);
    sess.set_timeout(timeout_ms);
    sess.handshake()
        .map_err(|e| i18n::tf("error.ssh.handshake", &[("e", e.to_string())]))?;
    let decision = verify_for(&mut trust, &sess, &target.host, target.port)?;
    let answers = authenticate(
        &sess,
        &target.user,
        &target.auth,
        &target.host,
        auth_ask,
        cached,
    )?;
    // 共享会话必须非阻塞:一个标签的读不能卡住其它标签
    sess.set_blocking(false);
    sess.set_keepalive(true, 30);
    // 已知主机复连时没有用户决定,统一按「仅本次」处理:主机密钥变化仍会被拒绝
    Ok((
        sess,
        decision.unwrap_or(HostKeyDecision::Accept { remember: false }),
        answers,
    ))
}
/// 按信任模式校验主机密钥(跳板机与目标主机走同一套规则)
pub(super) fn verify_for(
    trust: &mut Trust<'_>,
    sess: &ssh2::Session,
    host: &str,
    port: u16,
) -> Result<Option<HostKeyDecision>, String> {
    match trust {
        Trust::AskUi(ask) => verify_known_host(sess, host, port, &mut **ask),
        Trust::Recorded(d) => verify_known_host(sess, host, port, &mut |_| *d),
    }
}
/// 建立到目标主机的传输层(尚未握手)
pub(super) fn open_transport(
    target: &SshTarget,
    trust: &mut Trust<'_>,
    timeout_ms: u32,
    auth_ask: &mut Option<AuthAsk<'_>>,
) -> Result<TcpStream, String> {
    match &target.proxy {
        SshProxy::None => connect_tcp(&target.host, target.port),
        SshProxy::Command { command } => proxy_command_transport(command, target),
        SshProxy::Jump { spec, hosts } => {
            jump_transport(spec, hosts, target, trust, timeout_ms, auth_ask)
        }
    }
}
pub(super) fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, String> {
    let tcp = TcpStream::connect((host, port)).map_err(|e| {
        i18n::tf(
            "error.ssh.connect",
            &[
                ("host", host.to_string()),
                ("port", port.to_string()),
                ("e", e.to_string()),
            ],
        )
    })?;
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}
/// 握手 + 主机密钥校验(不认证),用于跳板机自身
pub(super) fn handshake_hop(
    tcp: TcpStream,
    host: &str,
    port: u16,
    trust: &mut Trust<'_>,
    timeout_ms: u32,
) -> Result<ssh2::Session, String> {
    let mut sess = ssh2::Session::new().map_err(|e| e.to_string())?;
    sess.set_tcp_stream(tcp);
    sess.set_timeout(timeout_ms);
    sess.handshake()
        .map_err(|e| i18n::tf("error.ssh.handshake", &[("e", e.to_string())]))?;
    verify_for(trust, &sess, host, port)?;
    Ok(sess)
}
// ---------- 认证 ----------

/// 用给定凭据认证;密码类凭据在普通密码被拒时自动再试 keyboard-interactive。
///
/// 返回本次成功用过的键盘交互答案(按轮次),供复连时复用;普通认证为空。
pub(super) fn authenticate(
    sess: &ssh2::Session,
    user: &str,
    auth: &SshAuth,
    host: &str,
    auth_ask: &mut Option<AuthAsk<'_>>,
    cached: &[Vec<String>],
) -> Result<Vec<Vec<String>>, String> {
    let mut tried: Vec<&'static str> = Vec::new();
    let (authenticated, answers) = match auth {
        SshAuth::Password(p) => {
            tried.push("password");
            if sess.userauth_password(user, p).is_ok() && sess.authenticated() {
                (true, Vec::new())
            } else {
                // 许多服务器只开放 keyboard-interactive(PAM),普通密码会被拒绝
                tried.push("keyboard-interactive");
                let mut none_ask: Option<AuthAsk<'_>> = None;
                let a = keyboard_interactive(sess, user, host, p, &mut none_ask, &[])?;
                (sess.authenticated(), a)
            }
        }
        SshAuth::KeyboardInteractive(p) => {
            tried.push("keyboard-interactive");
            let a = keyboard_interactive(sess, user, host, p, auth_ask, cached)?;
            (sess.authenticated(), a)
        }
        SshAuth::KeyText { key, passphrase } => {
            tried.push("publickey");
            (
                sess.userauth_pubkey_memory(user, None, key, passphrase.as_deref())
                    .is_ok()
                    && sess.authenticated(),
                Vec::new(),
            )
        }
        SshAuth::KeyFile { path, passphrase } => {
            tried.push("publickey");
            (
                sess.userauth_pubkey_file(user, None, Path::new(path), passphrase.as_deref())
                    .is_ok()
                    && sess.authenticated(),
                Vec::new(),
            )
        }
        SshAuth::Agent => {
            tried.push("agent");
            (
                sess.userauth_agent(user).is_ok() && sess.authenticated(),
                Vec::new(),
            )
        }
        SshAuth::Auto => {
            // agent → 默认私钥(不需要用户输入),与 OpenSSH 的默认尝试顺序一致
            tried.push("agent");
            let mut ok = sess.userauth_agent(user).is_ok() && sess.authenticated();
            if !ok {
                for path in default_identity_files() {
                    tried.push("publickey");
                    if sess.userauth_pubkey_file(user, None, &path, None).is_ok()
                        && sess.authenticated()
                    {
                        ok = true;
                        break;
                    }
                }
            }
            (ok, Vec::new())
        }
    };
    if authenticated && sess.authenticated() {
        return Ok(answers);
    }
    Err(i18n::tf(
        "error.ssh.auth_tried",
        &[("methods", tried.join(", "))],
    ))
}
/// 键盘交互认证。
///
/// - `secret` 非空:旧数据的「单一口令」兼容路径,自动回答所有提示;
/// - 否则经 `ask` 在连接时逐项询问(一次性口令不会被保存);
/// - 无 `ask`(复连)时沿用本次会话缓存过的答案。
pub(super) fn keyboard_interactive<'a, 'k>(
    sess: &ssh2::Session,
    user: &'a str,
    host: &'a str,
    secret: &'a str,
    ask: &'a mut Option<AuthAsk<'k>>,
    cached: &'a [Vec<String>],
) -> Result<Vec<Vec<String>>, String> {
    struct Prompter<'a, 'k> {
        host: &'a str,
        user: &'a str,
        fixed: &'a str,
        ask: &'a mut Option<AuthAsk<'k>>,
        cached: &'a [Vec<String>],
        round: usize,
        captured: Vec<Vec<String>>,
        cancelled: bool,
    }
    impl ssh2::KeyboardInteractivePrompt for Prompter<'_, '_> {
        fn prompt(
            &mut self,
            username: &str,
            instructions: &str,
            prompts: &[ssh2::Prompt<'_>],
        ) -> Vec<String> {
            let answers = if !self.fixed.is_empty() {
                vec![self.fixed.to_string(); prompts.len()]
            } else if let Some(ask) = self.ask.as_mut() {
                let info = AuthPromptInfo {
                    host: self.host.to_string(),
                    user: self.user.to_string(),
                    title: username.to_string(),
                    instructions: instructions.to_string(),
                    prompts: prompts
                        .iter()
                        .map(|p| AuthPromptField {
                            text: p.text.to_string(),
                            echo: p.echo,
                        })
                        .collect(),
                };
                match (**ask)(&info) {
                    Some(v) if v.len() == prompts.len() => v,
                    _ => {
                        self.cancelled = true;
                        vec![String::new(); prompts.len()]
                    }
                }
            } else if let Some(v) = self
                .cached
                .get(self.round)
                .filter(|v| v.len() == prompts.len())
            {
                v.clone()
            } else {
                self.cancelled = true;
                vec![String::new(); prompts.len()]
            };
            self.captured.push(answers.clone());
            self.round += 1;
            answers
        }
    }
    let mut prompter = Prompter {
        host,
        user,
        fixed: secret,
        ask,
        cached,
        round: 0,
        captured: Vec::new(),
        cancelled: false,
    };
    let ok = sess
        .userauth_keyboard_interactive(user, &mut prompter)
        .is_ok()
        && sess.authenticated();
    if prompter.cancelled {
        return Err(i18n::t("error.ssh.auth_cancelled").to_string());
    }
    if !ok {
        return Err(i18n::tf(
            "error.ssh.auth_tried",
            &[("methods", "keyboard-interactive".into())],
        ));
    }
    Ok(prompter.captured)
}
/// 默认私钥路径(按 OpenSSH 优先级);不存在的直接跳过
pub(super) fn default_identity_files() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|name| home.join(".ssh").join(name))
        .filter(|p| p.is_file())
        .collect()
}
