// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;
use crate::session::{AuthPromptInfo, HostKeyDecision, HostKeyInfo};
fn http(
    auth: HttpAuthKind,
    user: Option<&str>,
    password: Option<&str>,
    token: Option<&str>,
    name: Option<&str>,
    value: Option<&str>,
) -> SourceParams {
    SourceParams::Http {
        url: "https://example.com/app.log".into(),
        auth,
        user: user.map(str::to_string),
        password: password.map(str::to_string),
        token: token.map(str::to_string),
        header_name: name.map(str::to_string),
        header_value: value.map(str::to_string),
    }
}

#[test]
fn basic_auth_builds_credentials() {
    let p = http(HttpAuthKind::Basic, Some("u"), Some("p"), None, None, None);
    match build_http_auth(&p).unwrap() {
        Some(HttpAuthHeader::Basic { user, password }) => {
            assert_eq!(user, "u");
            assert_eq!(password, "p");
        }
        _ => panic!("应构造 Basic 认证"),
    }
}

#[test]
fn bearer_auth_builds_authorization_header() {
    let p = http(HttpAuthKind::Bearer, None, None, Some("abc"), None, None);
    match build_http_auth(&p).unwrap() {
        Some(HttpAuthHeader::Header { name, value }) => {
            assert_eq!(name, reqwest::header::AUTHORIZATION);
            assert_eq!(value, "Bearer abc");
        }
        _ => panic!("应构造 Bearer 头"),
    }
}

#[test]
fn api_key_defaults_to_x_api_key() {
    let p = http(HttpAuthKind::ApiKey, None, None, None, None, Some("secret"));
    match build_http_auth(&p).unwrap() {
        Some(HttpAuthHeader::Header { name, value }) => {
            assert_eq!(name.as_str(), "x-api-key");
            assert_eq!(value, "secret");
        }
        _ => panic!("应构造 API Key 头"),
    }
}

#[test]
fn custom_header_and_invalid_name() {
    let p = http(
        HttpAuthKind::Header,
        None,
        None,
        None,
        Some("X-Token"),
        Some("v"),
    );
    match build_http_auth(&p).unwrap() {
        Some(HttpAuthHeader::Header { name, value }) => {
            assert_eq!(name.as_str(), "x-token");
            assert_eq!(value, "v");
        }
        _ => panic!("应构造自定义头"),
    }
    let bad = http(
        HttpAuthKind::Header,
        None,
        None,
        None,
        Some("bad name"),
        Some("v"),
    );
    assert!(build_http_auth(&bad).is_err());
}

#[test]
fn sanitized_drops_all_http_secrets() {
    let p = http(
        HttpAuthKind::Bearer,
        Some("u"),
        Some("p"),
        Some("t"),
        Some("X-Key"),
        Some("v"),
    );
    match p.sanitized() {
        SourceParams::Http {
            password,
            token,
            header_value,
            ..
        } => {
            assert!(password.is_none() && token.is_none() && header_value.is_none());
        }
        _ => panic!("类型不应改变"),
    }
}

#[cfg(unix)]
#[test]
fn command_stream_merges_stderr_and_reports_exit() {
    let argv: Vec<String> = vec![
        "/bin/sh".into(),
        "-c".into(),
        "printf 'a\\nb\\n'; printf 'e\\n' 1>&2; exit 3".into(),
    ];
    let plan = CommandPlan {
        argv: argv.clone(),
        resolve: Vec::new(),
        maps: Vec::new(),
        raw: true,
    };
    let params = SourceParams::Command {
        target: ExecTarget::Local,
        argv,
        preset: None,
        values: Default::default(),
        restart: false,
        raw: true,
    };
    let mut host = |_: &HostKeyInfo| HostKeyDecision::Accept { remember: false };
    let mut auth = |_: &AuthPromptInfo| None;
    let mut o = open_command(
        &params,
        &plan,
        ConnAsk {
            host: &mut host,
            auth: &mut auth,
        },
    )
    .expect("启动命令");
    let Opened::Stream(s) = &mut o else {
        panic!("应为流式句柄")
    };
    let mut buf = String::new();
    s.reader.read_to_string(&mut buf).expect("读取输出");
    assert!(buf.contains("a\n"), "{buf}");
    assert!(buf.contains("e\n"), "stderr 未合并: {buf}");
    let code = s
        .child
        .take()
        .and_then(|mut c| c.wait().ok())
        .and_then(|st| st.code());
    assert_eq!(code, Some(3));
}

#[test]
fn ssh_proxy_defaults_to_direct_for_old_settings() {
    let old =
        r#"{"type":"ssh","host":"h","port":22,"user":"u","auth":{"password":"p"},"path":"/a.log"}"#;
    let p: SourceParams = serde_json::from_str(old).expect("旧数据应能读取");
    match p {
        SourceParams::Ssh { proxy, auth, .. } => {
            assert_eq!(proxy, SshProxy::None);
            assert!(matches!(auth, SshAuth::Password(p) if p == "p"));
        }
        _ => panic!("应为 SSH 源"),
    }
}

#[test]
fn scrub_removes_keyboard_secret_but_keeps_proxy() {
    let p = SourceParams::Ssh {
        host: "h".into(),
        port: 22,
        user: "u".into(),
        auth: SshAuth::KeyboardInteractive("otp-123".into()),
        proxy: SshProxy::Jump {
            spec: "bastion".into(),
            hosts: Vec::new(),
        },
        path: "/a.log".into(),
    };
    // 键盘交互应答(可能是一次性口令)不进入钥匙串;仍应被 sanitized 清除
    assert!(!p.has_secret());
    let clean = p.sanitized();
    assert!(!clean.has_secret());
    match clean {
        SourceParams::Ssh { auth, proxy, .. } => {
            assert!(matches!(auth, SshAuth::KeyboardInteractive(p) if p.is_empty()));
            assert_eq!(
                proxy,
                SshProxy::Jump {
                    spec: "bastion".into(),
                    hosts: Vec::new(),
                }
            );
        }
        _ => panic!("应为 SSH 源"),
    }
    assert!(!SourceParams::Ssh {
        host: "h".into(),
        port: 22,
        user: "u".into(),
        auth: SshAuth::Auto,
        proxy: SshProxy::None,
        path: "/a.log".into(),
    }
    .has_secret());
}

#[test]
fn ssh_auth_serde_roundtrip() {
    for auth in [
        SshAuth::Password("p".into()),
        SshAuth::KeyboardInteractive("otp".into()),
        SshAuth::Agent,
        SshAuth::Auto,
        SshAuth::KeyFile {
            path: "/k".into(),
            passphrase: Some("x".into()),
        },
    ] {
        let json = serde_json::to_string(&auth).expect("序列化");
        let back: SshAuth = serde_json::from_str(&json).expect("反序列化");
        assert!(back == auth, "{json}");
    }
}

#[test]
fn command_reports_missing_program() {
    let argv = vec!["logview-no-such-command-xyz".to_string()];
    let plan = CommandPlan {
        argv: argv.clone(),
        resolve: Vec::new(),
        maps: Vec::new(),
        raw: true,
    };
    let params = SourceParams::Command {
        target: ExecTarget::Local,
        argv,
        preset: None,
        values: Default::default(),
        restart: false,
        raw: true,
    };
    let mut host = |_: &HostKeyInfo| HostKeyDecision::Accept { remember: false };
    let mut auth = |_: &AuthPromptInfo| None;
    let err = match open_command(
        &params,
        &plan,
        ConnAsk {
            host: &mut host,
            auth: &mut auth,
        },
    ) {
        Err(e) => e,
        Ok(_) => panic!("不存在的命令不应启动成功"),
    };
    assert!(
        err.contains("未找到命令") || err.contains("Command not found"),
        "{err}"
    );
}

#[test]
fn keyboard_interactive_needs_no_stored_secret() {
    // 键盘交互在连接时实时询问,不应触发钥匙串回填或保存
    let p = SourceParams::Ssh {
        host: "example.com".into(),
        port: 22,
        user: "dev".into(),
        auth: SshAuth::KeyboardInteractive(String::new()),
        proxy: SshProxy::None,
        path: "/tmp/a.log".into(),
    };
    assert!(!p.needs_secret());
    assert!(!p.has_secret());
    assert!(crate::secrets::Secret::from_params(&p).is_empty());
}

#[cfg(unix)]
#[test]
fn run_maps_is_generic_and_skips_failed_or_empty_outputs() {
    // 映射机制只认「键 值」输出,不依赖 adb / logcat / PID 等具体语义。
    let maps = vec![
        MapSpec {
            key: "unit-id".into(),
            argv: vec![
                "/bin/sh".into(),
                "-c".into(),
                "printf '1 alpha\\n2 beta\\n'".into(),
            ],
        },
        MapSpec {
            key: "empty".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), "true".into()],
        },
        MapSpec {
            key: "failed".into(),
            argv: vec!["/bin/sh".into(), "-c".into(), "exit 3".into()],
        },
    ];
    let mut host = |_: &HostKeyInfo| HostKeyDecision::Reject;
    let mut auth = |_: &AuthPromptInfo| None;
    let got = run_maps(
        &ExecTarget::Local,
        &maps,
        ConnAsk {
            host: &mut host,
            auth: &mut auth,
        },
    );
    assert_eq!(got.len(), 1, "失败与空输出不应进入字典");
    assert_eq!(got[0].0, "unit-id");
    assert_eq!(
        got[0].1,
        vec![
            ("1".to_string(), "alpha".to_string()),
            ("2".to_string(), "beta".to_string())
        ]
    );
}
