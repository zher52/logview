// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 连接目标与源参数的类型实现

use super::*;

// 调试输出不包含凭据
impl std::fmt::Debug for JumpHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JumpHost")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("user", &self.user)
            .field("remember", &self.remember)
            .finish_non_exhaustive()
    }
}
impl JumpHost {
    /// 列表/摘要里的地址形式
    pub fn addr(&self) -> String {
        let user = if self.user.is_empty() { "" } else { &self.user };
        if user.is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("{user}@{}:{}", self.host, self.port)
        }
    }
}
impl SshProxy {
    /// 从设置页/表单的文本解析:空 = 直连;`command:` 或 `!` 前缀 = 代理命令;
    /// 其余按 ProxyJump 语法处理
    pub fn parse_text(text: &str) -> Self {
        let t = text.trim();
        if t.is_empty() {
            Self::None
        } else if let Some(cmd) = t.strip_prefix("command:") {
            Self::Command {
                command: cmd.trim().to_string(),
            }
        } else if let Some(cmd) = t.strip_prefix('!') {
            Self::Command {
                command: cmd.trim().to_string(),
            }
        } else {
            Self::Jump {
                spec: t.to_string(),
                hosts: Vec::new(),
            }
        }
    }
    /// 结构化的跳板机列表;旧数据只有 `spec` 时按 ProxyJump 语法拆分
    pub fn jump_list(&self) -> Vec<JumpHost> {
        match self {
            Self::Jump { spec, hosts } if !hosts.is_empty() => hosts.clone(),
            Self::Jump { spec, .. } => crate::session::parse_jump_spec(spec)
                .unwrap_or_default()
                .into_iter()
                .map(|h| JumpHost {
                    host: h.host,
                    port: h.port,
                    user: h.user.unwrap_or_default(),
                    auth: SshAuth::Auto,
                    remember: false,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
    /// 设置页编辑框里的文本形式(与 [`Self::parse_text`] 互逆)
    pub fn as_text(&self) -> String {
        match self {
            Self::None => String::new(),
            Self::Command { command } => format!("command:{command}"),
            Self::Jump { spec, hosts } => {
                if hosts.is_empty() {
                    spec.clone()
                } else {
                    hosts
                        .iter()
                        .map(JumpHost::addr)
                        .collect::<Vec<_>>()
                        .join(",")
                }
            }
        }
    }
}
impl ExecTarget {
    pub fn auth_mut(&mut self) -> Option<&mut SshAuth> {
        match self {
            Self::Local => None,
            Self::Ssh { auth, .. } => Some(auth),
        }
    }
    pub fn auth(&self) -> Option<&SshAuth> {
        match self {
            Self::Local => None,
            Self::Ssh { auth, .. } => Some(auth),
        }
    }
    pub fn proxy_mut(&mut self) -> Option<&mut SshProxy> {
        match self {
            Self::Local => None,
            Self::Ssh { proxy, .. } => Some(proxy),
        }
    }
    pub fn proxy(&self) -> Option<&SshProxy> {
        match self {
            Self::Local => None,
            Self::Ssh { proxy, .. } => Some(proxy),
        }
    }
}
impl SourceParams {
    pub fn label(&self) -> String {
        match self {
            Self::Local { path } => std::path::Path::new(path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
            Self::Ssh {
                host, user, path, ..
            } => {
                let f = std::path::Path::new(path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("{f} · {user}@{host}")
            }
            Self::Http { url, .. } => url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(url)
                .to_string(),
            Self::Command { target, argv, .. } => {
                let cmd = crate::command::display(argv);
                let short = shorten(&cmd, 48);
                match target {
                    ExecTarget::Local => short,
                    ExecTarget::Ssh { host, user, .. } => format!("{short} · {user}@{host}"),
                }
            }
        }
    }
    /// 状态栏展示的位置信息:本地 = 路径,SSH = 地址:路径,HTTP = URL
    /// 非默认端口一并带上(`user@host:2222:/path`),默认 22 端口省略以免误读
    pub fn location(&self) -> String {
        match self {
            Self::Local { path } => path.clone(),
            Self::Ssh {
                host,
                port,
                user,
                path,
                ..
            } => {
                if *port == 22 {
                    format!("{user}@{host}:{path}")
                } else {
                    format!("{user}@{host}:{port}:{path}")
                }
            }
            Self::Http { url, .. } => url.clone(),
            Self::Command { target, argv, .. } => {
                let cmd = crate::command::display(argv);
                match target {
                    ExecTarget::Local => cmd,
                    ExecTarget::Ssh {
                        host, port, user, ..
                    } => {
                        if *port == 22 {
                            format!("{user}@{host}: {cmd}")
                        } else {
                            format!("{user}@{host}:{port}: {cmd}")
                        }
                    }
                }
            }
        }
    }
    pub fn summary(&self) -> String {
        match self {
            Self::Local { path } => i18n::tf("toolbar.source.local", &[("path", path.clone())]),
            Self::Ssh {
                host,
                port,
                user,
                path,
                ..
            } => format!("SSH {user}@{host}:{port} {path}"),
            Self::Http { url, user, .. } => match user {
                Some(u) if !u.is_empty() => format!("HTTP {u}@{url}"),
                _ => format!("HTTP {url}"),
            },
            Self::Command { target, argv, .. } => {
                let cmd = crate::command::display(argv);
                match target {
                    ExecTarget::Local => {
                        i18n::tf("toolbar.source.command_local", &[("cmd", cmd.clone())])
                    }
                    ExecTarget::Ssh {
                        host, port, user, ..
                    } => i18n::tf(
                        "toolbar.source.command_ssh",
                        &[
                            ("user", user.clone()),
                            ("host", host.clone()),
                            ("port", port.to_string()),
                            ("cmd", cmd.clone()),
                        ],
                    ),
                }
            }
        }
    }
    /// 去除秘密(密码/令牌/口令/私钥正文),用于"最近打开"的持久化。
    /// 私钥文件路径、HTTP 用户名与请求头名称不是秘密,保留以免重开后失效。
    pub fn sanitized(&self) -> Self {
        let mut c = self.clone();
        match &mut c {
            Self::Ssh { auth, proxy, .. } => {
                scrub_auth(auth);
                scrub_proxy(proxy);
            }
            Self::Http {
                password,
                token,
                header_value,
                ..
            } => {
                *password = None;
                *token = None;
                *header_value = None;
            }
            Self::Command { target, .. } => {
                if let Some(auth) = target.auth_mut() {
                    scrub_auth(auth);
                }
                if let Some(proxy) = target.proxy_mut() {
                    scrub_proxy(proxy);
                }
            }
            Self::Local { .. } => {}
        }
        c
    }
    /// 是否含有真实凭据材料(用于判断是否需要写入钥匙串)
    pub fn has_secret(&self) -> bool {
        match self {
            Self::Ssh { auth, proxy, .. } => auth_has_secret(auth) || proxy_has_secret(proxy),
            Self::Http {
                password,
                token,
                header_value,
                ..
            } => {
                password.as_ref().is_some_and(|p| !p.is_empty())
                    || token.as_ref().is_some_and(|t| !t.is_empty())
                    || header_value.as_ref().is_some_and(|v| !v.is_empty())
            }
            Self::Command { target, .. } => {
                target.auth().is_some_and(auth_has_secret)
                    || target.proxy().is_some_and(proxy_has_secret)
            }
            Self::Local { .. } => false,
        }
    }
    /// 按当前认证方式是否缺少必需凭据(仅覆盖界面可输入的组合,决定是否回填钥匙串/弹表单)
    pub fn needs_secret(&self) -> bool {
        match self {
            Self::Ssh {
                auth: SshAuth::Password(p),
                ..
            } => p.is_empty(),
            Self::Ssh { .. } => false,
            Self::Http {
                auth,
                password,
                token,
                header_value,
                ..
            } => match auth {
                HttpAuthKind::None => false,
                HttpAuthKind::Basic => !password.as_ref().is_some_and(|p| !p.is_empty()),
                HttpAuthKind::Bearer => !token.as_ref().is_some_and(|t| !t.is_empty()),
                HttpAuthKind::ApiKey | HttpAuthKind::Header => {
                    !header_value.as_ref().is_some_and(|v| !v.is_empty())
                }
            },
            Self::Command {
                target:
                    ExecTarget::Ssh {
                        auth: SshAuth::Password(p) | SshAuth::KeyboardInteractive(p),
                        ..
                    },
                ..
            } => p.is_empty(),
            Self::Command { .. } | Self::Local { .. } => false,
        }
    }
}
