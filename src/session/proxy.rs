// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 代理命令与跳板机传输、通道泵

use super::*;

// ---------- 代理传输 ----------

/// 代理命令:本地执行子进程,stdin/stdout 作为传输层
pub(super) fn proxy_command_transport(
    command: &str,
    target: &SshTarget,
) -> Result<TcpStream, String> {
    if command.trim().is_empty() {
        return Err(i18n::t("error.ssh.proxy_command_empty").to_string());
    }
    let line = expand_proxy_tokens(command, &target.host, target.port, &target.user);
    #[cfg(windows)]
    let mut cmd = {
        // Windows 不走 cmd /C:cmd 会把 %h 当成变量展开;代理命令已含 %h/%p/%r,
        // 按空白拆成 argv 直接执行(常见形式 `ssh -W %h:%p bastion` 足够覆盖)
        let mut parts = line.split_whitespace();
        let prog = parts
            .next()
            .ok_or_else(|| i18n::t("error.ssh.proxy_command_empty").to_string())?;
        let mut c = Command::new(prog);
        c.args(parts);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.arg("-c").arg(&line);
        c
    };
    let (local, remote) = socket_pair()?;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| {
        i18n::tf(
            "error.ssh.proxy_command_spawn",
            &[("cmd", line.clone()), ("e", e.to_string())],
        )
    })?;
    let child_in = child.stdin.take();
    let child_out = child.stdout.take();
    let child = Arc::new(Mutex::new(child));

    if let (Some(mut to_child), Ok(mut from_sock)) = (child_in, remote.try_clone()) {
        let child = child.clone();
        let _ = std::thread::Builder::new()
            .name("ssh-proxy-in".into())
            .spawn(move || {
                let mut buf = [0u8; 32 << 10];
                loop {
                    match from_sock.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if to_child.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
                // 关闭子进程 stdin,让它自行退出
                drop(to_child);
                kill_child(&child);
            });
    }
    if let (Some(mut from_child), Ok(mut to_sock)) = (child_out, remote.try_clone()) {
        let child = child.clone();
        let _ = std::thread::Builder::new()
            .name("ssh-proxy-out".into())
            .spawn(move || {
                let mut buf = [0u8; 32 << 10];
                loop {
                    match from_child.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if to_sock.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = to_sock.shutdown(Shutdown::Write);
                kill_child(&child);
            });
    }
    Ok(local)
}
pub(super) fn kill_child(child: &Arc<Mutex<Child>>) {
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
}
/// 展开 ProxyCommand 里的 `%h` / `%p` / `%r`(`%%` = 字面量 `%`)
pub(super) fn expand_proxy_tokens(cmd: &str, host: &str, port: u16, user: &str) -> String {
    let mut out = String::with_capacity(cmd.len());
    let mut chars = cmd.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('h') => out.push_str(host),
            Some('p') => out.push_str(&port.to_string()),
            Some('r') => out.push_str(user),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}
/// 跳板机:逐级握手认证,再经最后一级打开到目标的 direct-tcpip 通道
pub(super) fn jump_transport(
    spec: &str,
    hosts: &[JumpHost],
    target: &SshTarget,
    trust: &mut Trust<'_>,
    timeout_ms: u32,
    auth_ask: &mut Option<AuthAsk<'_>>,
) -> Result<TcpStream, String> {
    // 新数据用结构化列表;旧数据回退到 ProxyJump 文本
    let plan: Vec<(String, u16, String, SshAuth)> = if hosts.is_empty() {
        parse_jump_spec(spec)?
            .into_iter()
            .map(|h| {
                (
                    h.host,
                    h.port,
                    h.user.unwrap_or_else(|| target.user.clone()),
                    SshAuth::Auto,
                )
            })
            .collect()
    } else {
        if hosts.len() > MAX_PROXY_HOPS {
            return Err(i18n::tf(
                "error.ssh.proxy_too_many",
                &[("max", MAX_PROXY_HOPS.to_string())],
            ));
        }
        hosts
            .iter()
            .filter(|h| !h.host.trim().is_empty())
            .map(|h| {
                let host = h.host.clone();
                let port = if h.port == 0 { 22 } else { h.port };
                let user = if h.user.trim().is_empty() {
                    target.user.clone()
                } else {
                    h.user.clone()
                };
                let mut auth = h.auth.clone();
                // 记住的跳板机凭据只在钥匙串里,按跳取回后回填空字段
                if h.remember {
                    if let Ok(Some(sec)) =
                        crate::secrets::load(&crate::secrets::ssh_key(&user, &host, port))
                    {
                        if matches!(auth, SshAuth::Auto) {
                            if let Some(pw) = sec.password.clone() {
                                auth = SshAuth::Password(pw);
                            }
                        } else {
                            sec.apply_auth(&mut auth);
                        }
                    }
                }
                (host, port, user, auth)
            })
            .collect()
    };
    if plan.is_empty() {
        return Err(i18n::tf(
            "error.ssh.proxy_spec",
            &[("spec", spec.to_string())],
        ));
    }
    let mut parent: Option<ssh2::Session> = None;
    for (host, port, user, auth) in &plan {
        let tcp = match &parent {
            Some(p) => tunnel_socket(p, host, *port)?,
            None => connect_tcp(host, *port)?,
        };
        let sess = handshake_hop(tcp, host, *port, trust, timeout_ms)?;
        let mut none_ask: Option<AuthAsk<'_>> = None;
        let mut last: Option<String> = None;
        let mut ok = false;
        // 先按该跳配置的认证方式;键盘交互会在连接时提示输入
        if !matches!(auth, SshAuth::Auto) {
            let r = if matches!(auth, SshAuth::KeyboardInteractive(_)) {
                authenticate(&sess, user, auth, host, auth_ask, &[])
            } else {
                authenticate(&sess, user, auth, host, &mut none_ask, &[])
            };
            match r {
                Ok(_) => ok = true,
                Err(e) => last = Some(e),
            }
        }
        // 回退:agent / 默认私钥
        if !ok {
            match authenticate(&sess, user, &SshAuth::Auto, host, &mut none_ask, &[]) {
                Ok(_) => ok = true,
                Err(e) => last = Some(e),
            }
        }
        // 再回退到目标的口令类凭据(旧行为)
        if !ok {
            if let Some(shared) = shared_secret(&target.auth) {
                match authenticate(&sess, user, &shared, host, &mut none_ask, &[]) {
                    Ok(_) => ok = true,
                    Err(e) => last = Some(e),
                }
            }
        }
        if !ok {
            return Err(last.unwrap_or_else(|| {
                i18n::tf(
                    "error.ssh.auth_tried",
                    &[("methods", "agent, publickey".into())],
                )
            }));
        }
        parent = Some(sess);
    }
    match &parent {
        Some(p) => tunnel_socket(p, &target.host, target.port),
        None => connect_tcp(&target.host, target.port),
    }
}
/// 跳板机可复用的密码类凭据;空口令的「连接时输入」无可复用内容
pub(super) fn shared_secret(auth: &SshAuth) -> Option<SshAuth> {
    match auth {
        SshAuth::Password(p) => Some(SshAuth::Password(p.clone())),
        SshAuth::KeyboardInteractive(p) if !p.is_empty() => {
            Some(SshAuth::KeyboardInteractive(p.clone()))
        }
        _ => None,
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct JumpHop {
    pub(crate) user: Option<String>,
    pub(crate) host: String,
    pub(crate) port: u16,
}
/// 解析 OpenSSH ProxyJump 语法 `[user@]host[:port]`,逗号串联多级
pub(crate) fn parse_jump_spec(spec: &str) -> Result<Vec<JumpHop>, String> {
    let mut hops = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(i18n::tf(
                "error.ssh.proxy_spec",
                &[("spec", spec.to_string())],
            ));
        }
        if hops.len() >= MAX_PROXY_HOPS {
            return Err(i18n::tf(
                "error.ssh.proxy_too_many",
                &[("max", MAX_PROXY_HOPS.to_string())],
            ));
        }
        hops.push(
            parse_hop(part)
                .map_err(|_| i18n::tf("error.ssh.proxy_spec", &[("spec", spec.to_string())]))?,
        );
    }
    if hops.is_empty() {
        return Err(i18n::tf(
            "error.ssh.proxy_spec",
            &[("spec", spec.to_string())],
        ));
    }
    Ok(hops)
}
pub(super) fn parse_hop(part: &str) -> Result<JumpHop, ()> {
    let (user, rest) = match part.rsplit_once('@') {
        Some((u, h)) if !u.is_empty() => (Some(u.to_string()), h),
        Some(_) => return Err(()),
        None => (None, part),
    };
    let (host, port) = if let Some(stripped) = rest.strip_prefix('[') {
        let end = stripped.find(']').ok_or(())?;
        let host = &stripped[..end];
        let tail = &stripped[end + 1..];
        if host.is_empty() {
            return Err(());
        }
        let port = match tail.strip_prefix(':') {
            Some(p) => parse_port(p)?,
            None if tail.is_empty() => 22,
            None => return Err(()),
        };
        (host.to_string(), port)
    } else if rest.matches(':').count() == 1 {
        let (h, p) = rest.rsplit_once(':').ok_or(())?;
        (h.to_string(), parse_port(p)?)
    } else {
        // 无端口,或 IPv6 字面量(必须写成 [addr] 才带端口)
        (rest.to_string(), 22)
    };
    if host.is_empty() {
        return Err(());
    }
    Ok(JumpHop { user, host, port })
}
pub(super) fn parse_port(s: &str) -> Result<u16, ()> {
    s.parse::<u16>().ok().filter(|p| *p > 0).ok_or(())
}
/// 在本机建一对回环 TCP 连接:一端交给 libssh2,另一端交给转发线程
pub(super) fn socket_pair() -> Result<(TcpStream, TcpStream), String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| i18n::tf("error.ssh.socket_pair", &[("e", e.to_string())]))?;
    let addr = listener
        .local_addr()
        .map_err(|e| i18n::tf("error.ssh.socket_pair", &[("e", e.to_string())]))?;
    let a = TcpStream::connect(addr)
        .map_err(|e| i18n::tf("error.ssh.socket_pair", &[("e", e.to_string())]))?;
    let (b, _) = listener
        .accept()
        .map_err(|e| i18n::tf("error.ssh.socket_pair", &[("e", e.to_string())]))?;
    let _ = a.set_nodelay(true);
    let _ = b.set_nodelay(true);
    Ok((a, b))
}
/// 在父会话上打开 direct-tcpip 通道,并把通道与本地回环 socket 对接
pub(super) fn tunnel_socket(
    parent: &ssh2::Session,
    host: &str,
    port: u16,
) -> Result<TcpStream, String> {
    let (local, remote) = socket_pair()?;
    let ch = parent.channel_direct_tcpip(host, port, None).map_err(|e| {
        i18n::tf(
            "error.ssh.proxy_jump",
            &[
                ("host", host.to_string()),
                ("port", port.to_string()),
                ("e", e.to_string()),
            ],
        )
    })?;
    parent.set_blocking(false);
    let _ = std::thread::Builder::new()
        .name("ssh-jump-pump".into())
        .spawn(move || pump_channel(ch, remote));
    Ok(local)
}
/// 单线程双向搬运:非阻塞轮询,避免两个线程同时使用同一条 libssh2 会话
pub(super) fn pump_channel(mut ch: ssh2::Channel, mut sock: TcpStream) {
    let _ = sock.set_nonblocking(true);
    let mut buf = [0u8; 32 << 10];
    loop {
        let mut done = false;
        match sock.read(&mut buf) {
            Ok(0) => done = true,
            Ok(n) => {
                if write_channel_all(&mut ch, &buf[..n]).is_err() {
                    done = true;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => done = true,
        }
        if done {
            break;
        }
        match ch.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if sock.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = ch.close();
}
pub(super) fn write_channel_all(ch: &mut ssh2::Channel, mut data: &[u8]) -> io::Result<()> {
    let deadline = Instant::now() + OP_TIMEOUT;
    while !data.is_empty() {
        match ch.write(data) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero)),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
