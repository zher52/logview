// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

fn target(password: &str) -> SshTarget {
    SshTarget::new("example.com", 22, "dev", SshAuth::Password(password.into()))
}

fn bare_shared() -> Arc<Shared> {
    // 不联网:仅用于注册表/空闲判定,连接从未使用
    let sess = ssh2::Session::new().expect("创建会话");
    Arc::new(Shared::new(
        target("pw"),
        sess,
        HostKeyDecision::Accept { remember: false },
        Vec::new(),
    ))
}

#[test]
fn same_target_shares_session_key() {
    assert_eq!(target("pw").key(), target("pw").key());
    let mut other = target("pw");
    other.port = 2222;
    assert_ne!(target("pw").key(), other.key());
    let mut other = target("pw");
    other.user = "ops".into();
    assert_ne!(target("pw").key(), other.key());
    let mut other = target("pw");
    other.host = "example.net".into();
    assert_ne!(target("pw").key(), other.key());
}

#[test]
fn different_credentials_do_not_share_session() {
    assert_ne!(target("one").key(), target("two").key());
    let key_auth = SshAuth::KeyFile {
        path: "/tmp/id_ed25519".into(),
        passphrase: None,
    };
    let with_pass = SshAuth::KeyFile {
        path: "/tmp/id_ed25519".into(),
        passphrase: Some("secret".into()),
    };
    let a = SshTarget::new("h", 22, "u", key_auth);
    let b = SshTarget::new("h", 22, "u", with_pass);
    assert_ne!(a.key(), b.key());
    assert_ne!(a.key(), SshTarget::new("h", 22, "u", SshAuth::Agent).key());
    // 摘要里不出现明文凭据
    assert!(!auth_digest(&SshAuth::Password("hunter2".into())).contains("hunter2"));
}

#[test]
fn expired_keys_respect_grace_and_users() {
    let key = target("pw").key();
    let shared = bare_shared();
    shared.last_used.store(1_000, Ordering::Relaxed);
    let mut map = HashMap::new();
    map.insert(key.clone(), shared.clone());
    drop(shared); // 只留注册表引用,模拟标签已关闭

    // 刚用过:不清理
    assert!(expired_keys(&map, 1_000 + 5_000, 30_000).is_empty());
    // 超过宽限期:清理
    assert_eq!(
        expired_keys(&map, 1_000 + 40_000, 30_000),
        vec![key.clone()]
    );
    // 仍有标签持有句柄:不清理
    let held = map.get(&key).cloned().expect("注册表条目");
    assert!(expired_keys(&map, 1_000 + 40_000, 30_000).is_empty());
    drop(held);
}

#[test]
fn retry_waits_for_nonblocking_session() {
    let mut calls = 0;
    let v = retry("error.sftp.stat", || {
        calls += 1;
        if calls < 3 {
            Err(ssh2::Error::new(
                ssh2::ErrorCode::Session(EAGAIN),
                "operation would block",
            ))
        } else {
            Ok(7u32)
        }
    })
    .expect("EAGAIN 后应重试成功");
    assert_eq!(v, 7);
    assert_eq!(calls, 3);
}

#[test]
fn retry_classifies_file_errors_as_non_fatal() {
    let err = retry::<()>("error.sftp.stat", || {
        Err(ssh2::Error::new(ssh2::ErrorCode::SFTP(2), "no such file"))
    })
    .expect_err("文件不存在应报错");
    assert!(!err.fatal);
    assert!(err.msg.contains("no such file"), "{}", err.msg);

    let err = retry::<()>("error.sftp.stat", || {
        Err(ssh2::Error::new(
            ssh2::ErrorCode::Session(-13),
            "socket disconnect",
        ))
    })
    .expect_err("连接错误应报错");
    assert!(err.fatal, "连接级错误应标记会话失效");
}

#[test]
fn reconnect_without_trust_fails_fast() {
    // 没有首次连接记录时不能静默复连(也就不会凭空信任主机密钥)
    let shared = Arc::new(Shared {
        target: target("pw"),
        state: Mutex::new(State {
            conn: None,
            trust: None,
            last_attempt: None,
            next_generation: 1,
        }),
        last_used: AtomicI64::new(now_ms()),
        auth_answers: Mutex::new(Vec::new()),
    });
    let err = shared.ensure_connected().expect_err("缺少信任记录应失败");
    assert_eq!(err, i18n::t("error.ssh.disconnected"));
    assert!(shared.state().conn.is_none());
}

#[test]
fn dead_session_is_not_reused() {
    // 会话被标记失效后,连接槽位为空,下一次操作会走重连分支
    let sess = ssh2::Session::new().expect("创建会话");
    let session = SshSession {
        inner: Arc::new(Shared::new(
            target("pw"),
            sess,
            HostKeyDecision::Accept { remember: false },
            Vec::new(),
        )),
    };
    assert!(session.inner_is_connected());
    session.inner.mark_dead();
    assert!(!session.inner_is_connected());
}

#[test]
fn host_key_algo_and_fingerprint() {
    let mut blob = Vec::new();
    blob.extend_from_slice(&11u32.to_be_bytes());
    blob.extend_from_slice(b"ssh-ed25519");
    blob.extend_from_slice(&32u32.to_be_bytes());
    blob.extend_from_slice(&[7u8; 32]);
    assert_eq!(host_key_algo(&blob), "ssh-ed25519");
    let fp = host_key_fingerprint(&blob);
    assert!(fp.starts_with("SHA256:"), "{fp}");
    // SHA-256 为 32 字节,base64 无填充后固定 43 字符
    assert_eq!(fp.len(), "SHA256:".len() + 43);
    assert_eq!(host_key_algo(&[0, 1]), "未知算法");
}

#[test]
fn proxy_config_participates_in_session_key() {
    let direct = target("pw");
    let jump = target("pw").with_proxy(SshProxy::Jump {
        spec: "bastion".into(),
        hosts: Vec::new(),
    });
    let command = target("pw").with_proxy(SshProxy::Command {
        command: "ssh -W %h:%p bastion".into(),
    });
    assert_ne!(direct.key(), jump.key());
    assert_ne!(direct.key(), command.key());
    assert_ne!(jump.key(), command.key());
    // 同一代理配置稳定复用
    assert_eq!(
        jump.key(),
        target("pw")
            .with_proxy(SshProxy::Jump {
                spec: "bastion".into(),
                hosts: Vec::new()
            })
            .key()
    );
}

#[test]
fn parses_single_and_chained_jump_hosts() {
    let hops = parse_jump_spec("ops@bastion:2222").expect("单级");
    assert_eq!(
        hops,
        vec![JumpHop {
            user: Some("ops".into()),
            host: "bastion".into(),
            port: 2222
        }]
    );
    let hops = parse_jump_spec("a, dev@b:2200").expect("多级");
    assert_eq!(hops.len(), 2);
    assert_eq!(hops[0].user, None);
    assert_eq!(hops[0].port, 22);
    assert_eq!(hops[1].user.as_deref(), Some("dev"));
    assert_eq!(hops[1].port, 2200);
    // IPv6 字面量必须带方括号才能附端口
    let v6 = parse_jump_spec("[2001:db8::1]:2200").expect("IPv6");
    assert_eq!(v6[0].host, "2001:db8::1");
    assert_eq!(v6[0].port, 2200);
    assert!(parse_jump_spec("").is_err());
    assert!(parse_jump_spec("user@").is_err());
    assert!(parse_jump_spec("host:0").is_err());
    assert!(parse_jump_spec("h1,h2,h3,h4,h5,h6,h7,h8,h9").is_err());
}

#[test]
fn expands_proxy_command_tokens() {
    assert_eq!(
        expand_proxy_tokens("ssh -W %h:%p %r", "db.internal", 2222, "ops"),
        "ssh -W db.internal:2222 ops"
    );
    assert_eq!(
        expand_proxy_tokens("nc %h 100%%", "h", 22, "u"),
        "nc h 100%"
    );
    // 未知占位符原样保留
    assert_eq!(expand_proxy_tokens("%x %", "h", 22, "u"), "%x %");
}

/// 代理命令传输层:子进程 stdin/stdout 经本地回环对接到 libssh2 的 socket
#[cfg(unix)]
#[test]
fn proxy_command_transport_pumps_bytes_both_ways() {
    let t = target("pw").with_proxy(SshProxy::Command {
        command: "cat".into(),
    });
    let mut sock = proxy_command_transport("cat", &t).expect("启动代理命令");
    sock.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("读超时");
    sock.set_write_timeout(Some(Duration::from_secs(5)))
        .expect("写超时");
    let payload = b"hello-proxy\n";
    sock.write_all(payload).expect("写入传输层");
    let mut buf = vec![0u8; payload.len()];
    sock.read_exact(&mut buf).expect("读回传输层");
    assert_eq!(&buf, payload);
}

/// 真机/容器联调,默认跳过:
/// `LOGVIEW_SSH_TEST='user:pass@host:port' cargo test --locked live_reuse -- --ignored --nocapture`
#[test]
#[ignore = "需要 LOGVIEW_SSH_TEST 指向可登录的 SSH 服务器"]
fn live_reuse_against_real_server() {
    let spec = std::env::var("LOGVIEW_SSH_TEST").expect("缺少 LOGVIEW_SSH_TEST");
    let (cred, addr) = spec.split_once('@').expect("格式 user:pass@host:port");
    let (user, pass) = cred.split_once(':').expect("格式 user:pass@host:port");
    let (host, port) = match addr.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().expect("端口")),
        None => (addr.to_string(), 22),
    };
    let target = SshTarget::new(host, port, user, SshAuth::Password(pass.into()));
    let mut ask = |_: &HostKeyInfo| HostKeyDecision::Accept { remember: false };
    let mut auth = |_: &AuthPromptInfo| None;
    let path = "/home/tester/test.log";

    let a = acquire(
        &target,
        ConnAsk {
            host: &mut ask,
            auth: &mut auth,
        },
    )
    .expect("首次连接");
    let total = a.stat(path).expect("stat");
    assert!(total > 0, "远端文件应有内容");
    let (data, _) = a.read_at(path, 0, 4096).expect("read_at");
    let text = String::from_utf8_lossy(&data);
    assert!(text.contains("line3 ERROR failed"), "{text}");
    let generation = a.inner.state().next_generation;

    // 同目标的第二个标签:应命中注册表,不重新握手
    let b = acquire(
        &target,
        ConnAsk {
            host: &mut ask,
            auth: &mut auth,
        },
    )
    .expect("复用连接");
    assert!(Arc::ptr_eq(&a.inner, &b.inner), "同一目标应复用同一会话");
    assert_eq!(
        generation,
        b.inner.state().next_generation,
        "复用时不应重新握手"
    );
    let cmd = b.capture("echo reuse-ok").expect("命令通道");
    assert!(cmd.contains("reuse-ok"), "{cmd}");

    // 连接被判定失效后，下一次操作应按需重连，且所有标签共用这次重连
    let before = b.inner.state().next_generation;
    b.inner.mark_dead();
    assert!(b.stat(path).is_ok(), "标记失效后应自动重连");
    assert!(
        b.inner.state().next_generation > before,
        "重连后连接代次应递增"
    );
    let (again, _) = b.read_at(path, 0, 4096).expect("重连后读取");
    assert!(String::from_utf8_lossy(&again).contains("line1 INFO boot"));
    close_all();
}
