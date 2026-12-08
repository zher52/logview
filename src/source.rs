// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 日志源:本地文件 / SSH(SFTP) / HTTP(Range 增量,SSRF 校验)

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::command::{CommandPlan, MapSpec};
use crate::i18n;
use crate::session::{self, ConnAsk, SshSession, SshTarget};
use crate::ssrf::{validate_url, Validated};

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub enum SshAuth {
    #[serde(rename = "password")]
    Password(String),
    /// 键盘交互(PAM/OTP 等):同一口令回答所有提示;
    /// 部分服务器只开启 keyboard-interactive,普通密码认证会被拒绝
    #[serde(rename = "keyboardInteractive")]
    KeyboardInteractive(String),
    #[serde(rename = "keyText")]
    KeyText {
        key: String,
        passphrase: Option<String>,
    },
    #[serde(rename = "keyFile")]
    KeyFile {
        path: String,
        passphrase: Option<String>,
    },
    #[serde(rename = "agent")]
    Agent,
    /// 自动:ssh-agent → `~/.ssh/id_*` 默认私钥(无需用户输入);
    /// 用于跳板机等由系统既有配置负责认证的场景
    #[serde(rename = "auto")]
    Auto,
}

/// 跳板机列表项:每跳独立的主机、端口、用户名与认证方式
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct JumpHost {
    #[serde(default)]
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    #[serde(default)]
    pub user: String,
    #[serde(default = "default_jump_auth")]
    pub auth: SshAuth,
    /// 勾选后该跳的凭据写入系统钥匙串
    #[serde(default)]
    pub remember: bool,
}

fn default_ssh_port() -> u16 {
    22
}

fn default_jump_auth() -> SshAuth {
    SshAuth::Auto
}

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

/// SSH 连接代理:直连 / 跳板机 / 代理命令
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SshProxy {
    /// 直连目标主机
    #[default]
    None,
    /// 代理命令:本地执行,stdin/stdout 作为 SSH 传输层;
    /// `%h` / `%p` / `%r` 分别替换为目标主机、端口、用户名
    Command {
        #[serde(default)]
        command: String,
    },
    /// 跳板机:结构化列表(每跳可单独认证);`spec` 兼容旧数据与设置页文本
    Jump {
        #[serde(default)]
        spec: String,
        #[serde(default)]
        hosts: Vec<JumpHost>,
    },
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

/// URL(HTTP)认证方式:无 / Basic / Bearer / API Key / 自定义请求头
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum HttpAuthKind {
    #[default]
    None,
    Basic,
    Bearer,
    ApiKey,
    Header,
}

/// 已校验、可直接附加到请求上的认证信息
#[derive(Clone)]
pub enum HttpAuthHeader {
    Basic {
        user: String,
        password: String,
    },
    Header {
        name: reqwest::header::HeaderName,
        value: reqwest::header::HeaderValue,
    },
}

/// 命令在何处执行(本机 / 远端 SSH)
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExecTarget {
    Local,
    Ssh {
        host: String,
        port: u16,
        user: String,
        auth: SshAuth,
        /// 连接代理(旧数据缺省为直连)
        #[serde(default)]
        proxy: SshProxy,
    },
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceParams {
    Local {
        path: String,
    },
    Ssh {
        host: String,
        port: u16,
        user: String,
        auth: SshAuth,
        /// 连接代理(旧数据缺省为直连)
        #[serde(default)]
        proxy: SshProxy,
        path: String,
    },
    Http {
        url: String,
        /// 认证方式(旧数据缺省为无认证)
        #[serde(default)]
        auth: HttpAuthKind,
        /// HTTP Basic 用户名
        #[serde(default)]
        user: Option<String>,
        /// HTTP Basic 密码(默认不写入最近打开)
        #[serde(default)]
        password: Option<String>,
        /// Bearer token(默认不写入最近打开)
        #[serde(default)]
        token: Option<String>,
        /// 自定义请求头名称(API Key 默认 X-API-Key)
        #[serde(default)]
        header_name: Option<String>,
        /// 自定义请求头值(默认不写入最近打开)
        #[serde(default)]
        header_value: Option<String>,
    },
    /// 命令源:本机子进程或 SSH 远端命令,stdout 作为日志流
    Command {
        target: ExecTarget,
        /// 已展开的 argv(展示 + 无预设时的执行依据);SSH 自定义命令时只有一项
        #[serde(default)]
        argv: Vec<String>,
        /// 预设 id(重新打开时按预设 + values 重新展开,避免沿用旧 PID)
        #[serde(default)]
        preset: Option<String>,
        /// 预设字段值
        #[serde(default)]
        values: BTreeMap<String, String>,
        /// 退出后自动重试(SSH 断线、adb 设备重连等)
        #[serde(default)]
        restart: bool,
        /// 自定义命令原文(SSH 时不加引号,允许管道/重定向)
        #[serde(default)]
        raw: bool,
    },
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

pub struct SourceMeta {
    pub size: u64,
    pub supports_range: bool,
}

pub enum Opened {
    Local {
        path: PathBuf,
    },
    /// SSH 文件:共享会话由会话层管理,关闭标签时自动释放
    Ssh {
        sess: SshSession,
        path: String,
    },
    Http {
        v: Validated,
        supports_range: bool,
        total: Option<u64>,
        auth: Option<HttpAuthHeader>,
    },
    Stream(StreamHandle),
}

/// 命令输出流:单向、不可 seek
pub struct StreamHandle {
    /// stdout(本机已把 stderr 并入同一通道)
    pub reader: Box<dyn Read + Send>,
    /// 本机子进程;停止时 kill。SSH 命令为 None(靠 stop 标志关通道)
    pub child: Option<std::process::Child>,
    /// 停止标志:读端据此尽快退出
    pub stop: Arc<AtomicBool>,
    /// SSH 通道退出码(读端读到 EOF 后写入)
    pub exit: Arc<Mutex<Option<i32>>>,
    /// 字典映射结果:(列 id, 键值对);命令源打开/重连时求值,worker 以 Msg::Map 上报
    pub maps: Vec<(String, Vec<(String, String)>)>,
}

pub fn open(p: &SourceParams, ask: ConnAsk<'_>) -> Result<Opened, String> {
    match p {
        SourceParams::Local { path } => {
            if !std::path::Path::new(path).is_file() {
                return Err(i18n::tf(
                    "error.file.not_regular",
                    &[("path", path.to_string())],
                ));
            }
            Ok(Opened::Local {
                path: PathBuf::from(path),
            })
        }
        SourceParams::Ssh {
            host,
            port,
            user,
            auth,
            proxy,
            path,
        } => {
            let target = SshTarget::new(host.clone(), *port, user.clone(), auth.clone())
                .with_proxy(proxy.clone());
            let sess = session::acquire(&target, ask)?;
            Ok(Opened::Ssh {
                sess,
                path: path.clone(),
            })
        }
        SourceParams::Command { .. } => Err("命令源需通过 open_command 打开".into()),
        SourceParams::Http { url, .. } => {
            let mut v = validate_url(url)?;
            let auth = build_http_auth(p)?;
            let mut client = http_client(&v)?;
            let resp = http_get(&mut client, &mut v, Some("bytes=0-0"), auth.as_ref())?;
            let status = resp.status();
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                let total =
                    parse_content_range_total(resp.headers().get(reqwest::header::CONTENT_RANGE));
                return Ok(Opened::Http {
                    v,
                    supports_range: true,
                    total,
                    auth,
                });
            }
            if status.is_success() {
                let total = resp.content_length();
                return Ok(Opened::Http {
                    v,
                    supports_range: false,
                    total,
                    auth,
                });
            }
            // 401/403 标记为认证失败,由界面弹出连接表单让用户重填凭据
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                return Err(i18n::tf(
                    "error.http.auth_status",
                    &[("status", status.to_string())],
                ));
            }
            Err(i18n::tf(
                "status.http_status",
                &[("status", status.to_string())],
            ))
        }
    }
}

pub fn meta(o: &mut Opened) -> Result<SourceMeta, String> {
    match o {
        Opened::Local { path } => {
            let m = std::fs::metadata(path)
                .map_err(|e| i18n::tf("error.stat", &[("e", e.to_string())]))?;
            Ok(SourceMeta {
                size: m.len(),
                supports_range: true,
            })
        }
        Opened::Ssh { sess, path, .. } => {
            let size = sess.stat(path)?;
            Ok(SourceMeta {
                size,
                supports_range: true,
            })
        }
        Opened::Http {
            total,
            supports_range,
            ..
        } => Ok(SourceMeta {
            size: total.unwrap_or(0),
            supports_range: *supports_range,
        }),
        Opened::Stream(_) => Err("命令流不支持大小/随机读取".into()),
    }
}

/// 读取 [off, off+max) 字节,返回 (数据, 文件总大小)
pub fn read_at(o: &mut Opened, off: u64, max: usize) -> Result<(Vec<u8>, u64), String> {
    match o {
        Opened::Local { path } => {
            let total = std::fs::metadata(path.as_path())
                .map_err(|e| i18n::tf("error.stat", &[("e", e.to_string())]))?
                .len();
            if off >= total {
                return Ok((Vec::new(), total));
            }
            let mut f = std::fs::File::open(path.as_path())
                .map_err(|e| i18n::tf("error.open", &[("e", e.to_string())]))?;
            f.seek(SeekFrom::Start(off))
                .map_err(|e| i18n::tf("error.seek", &[("e", e.to_string())]))?;
            let want = ((total - off) as usize).min(max);
            let mut buf = vec![0u8; want];
            let mut got = 0;
            while got < want {
                let n = f
                    .read(&mut buf[got..])
                    .map_err(|e| i18n::tf("error.read", &[("e", e.to_string())]))?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            buf.truncate(got);
            Ok((buf, total))
        }
        Opened::Ssh { sess, path, .. } => sess.read_at(path, off, max),
        Opened::Http {
            v,
            supports_range,
            auth,
            ..
        } => {
            let mut client = http_client(v)?;
            let range = if *supports_range {
                Some(format!("bytes={off}-"))
            } else {
                None
            };
            let resp = http_get(&mut client, v, range.as_deref(), auth.as_ref())?;
            let status = resp.status();
            if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
                return Err(format!("HTTP {status}"));
            }
            let total = total_from_headers(&resp, v).unwrap_or(0);
            if *supports_range && status.is_success() && off > 0 {
                return Err("服务器忽略 Range 请求,无法增量读取".into());
            }
            let mut buf = Vec::new();
            use std::io::Read;
            let mut limited = resp.take(max as u64);
            limited
                .read_to_end(&mut buf)
                .map_err(|e| i18n::tf("error.http.read", &[("e", e.to_string())]))?;
            drop(limited);
            Ok((buf, total))
        }
        Opened::Stream(_) => Err("命令流不支持随机读取".into()),
    }
}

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
fn build_http_auth(p: &SourceParams) -> Result<Option<HttpAuthHeader>, String> {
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
fn http_get(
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

fn total_from_headers(resp: &reqwest::blocking::Response, v: &Validated) -> Option<u64> {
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

fn parse_content_range_total(h: Option<&reqwest::header::HeaderValue>) -> Option<u64> {
    let s = h?.to_str().ok()?;
    s.rsplit('/').next()?.parse::<u64>().ok()
}

// ---------- 命令源 ----------

pub(crate) fn is_retryable(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}

/// 本机 stdout/stderr 合并读端(两个转发线程写入同一通道)
struct MergedReader {
    rx: crossbeam_channel::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for MergedReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.buf.len() {
                let n = (self.buf.len() - self.pos).min(out.len());
                out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            match self.rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
    }
}

fn spawn_pipe_reader(mut r: impl Read + Send + 'static, tx: crossbeam_channel::Sender<Vec<u8>>) {
    let _ = std::thread::Builder::new()
        .name("cmd-out".into())
        .spawn(move || {
            let mut buf = vec![0u8; 32 << 10];
            loop {
                match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
}

fn spawn_error(prog: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => {
            i18n::tf("error.command.not_found", &[("prog", prog.to_string())])
        }
        std::io::ErrorKind::PermissionDenied => i18n::tf(
            "error.command.permission_denied",
            &[("prog", prog.to_string())],
        ),
        _ => i18n::tf(
            "error.command.spawn",
            &[("prog", prog.to_string()), ("e", e.to_string())],
        ),
    }
}

fn spawn_local(
    argv: Vec<String>,
    maps: Vec<(String, Vec<(String, String)>)>,
) -> Result<Opened, String> {
    let prog = argv
        .first()
        .filter(|s| !s.trim().is_empty())
        .ok_or("命令为空")?;
    // 按设置目录 / 进程 PATH / 登录 shell PATH 解析;解析不到时仍交给系统报错
    let exe = crate::program::resolve(prog);
    let mut cmd =
        std::process::Command::new(exe.as_deref().unwrap_or_else(|| std::path::Path::new(prog)));
    cmd.args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW:GUI 进程拉起控制台程序时不闪黑框
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| spawn_error(prog, &e))?;
    let (tx, rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    if let Some(out) = child.stdout.take() {
        spawn_pipe_reader(out, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        spawn_pipe_reader(err, tx.clone());
    }
    drop(tx);
    Ok(Opened::Stream(StreamHandle {
        reader: Box::new(MergedReader {
            rx,
            buf: Vec::new(),
            pos: 0,
        }),
        child: Some(child),
        stop: Arc::new(AtomicBool::new(false)),
        exit: Arc::new(Mutex::new(None)),
        maps,
    }))
}

/// 执行一条短命令并返回 stdout(用于 adb pidof 之类的取值)
///
/// 也供命令表单的候选值面板复用(如 `pm list packages`)。
pub(crate) fn capture_local(argv: &[String]) -> Result<String, String> {
    let prog = argv
        .first()
        .filter(|s| !s.trim().is_empty())
        .ok_or(i18n::t("error.command.value_empty").to_string())?;
    let exe = crate::program::resolve(prog);
    let mut cmd =
        std::process::Command::new(exe.as_deref().unwrap_or_else(|| std::path::Path::new(prog)));
    cmd.args(&argv[1..]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| spawn_error(prog, &e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        return Err(if err.is_empty() {
            i18n::tf(
                "error.command.value_exit",
                &[("code", out.status.code().unwrap_or(-1).to_string())],
            )
        } else {
            i18n::tf("error.command.value_failed", &[("err", err.to_string())])
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 执行一组字典映射命令,返回成功的 `(列 id, 键值对)`。
///
/// 单条失败或输出为空时跳过该项:调用方保留旧字典,渲染侧回退原始提取值。
/// 命令源打开时与流运行期间刷新时共用这一入口。
pub fn run_maps(
    target: &ExecTarget,
    maps: &[MapSpec],
    mut ask: ConnAsk<'_>,
) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    for m in maps {
        let got = match target {
            ExecTarget::Local => capture_local(&m.argv),
            t => capture_ssh(t, &m.argv, ask.reborrow()),
        };
        if let Ok(text) = got {
            let pairs = crate::command::parse_map_output(&text);
            if !pairs.is_empty() {
                out.push((m.key.clone(), pairs));
            }
        }
    }
    out
}

/// 打开命令源:先求值(如 PID),再 spawn 子进程 / 建立 SSH exec 通道
pub fn open_command(
    p: &SourceParams,
    plan: &CommandPlan,
    mut ask: ConnAsk<'_>,
) -> Result<Opened, String> {
    let SourceParams::Command { target, .. } = p else {
        return Err("不是命令源".into());
    };
    let mut argv = plan.argv.clone();
    for r in &plan.resolve {
        let out = match target {
            ExecTarget::Local => capture_local(&r.argv)?,
            t => capture_ssh(t, &r.argv, ask.reborrow())?,
        };
        let value = out.split_whitespace().next().unwrap_or("").to_string();
        if value.is_empty() {
            return Err(i18n::tf(
                "error.command.value_empty_output",
                &[("key", r.key.clone())],
            ));
        }
        let token = format!("${{{}}}", r.key);
        for a in &mut argv {
            *a = a.replace(&token, &value);
        }
    }
    if let Some(a) = argv.iter().find(|a| a.contains("${")) {
        return Err(i18n::tf(
            "error.command.unresolved_placeholder",
            &[("a", a.to_string())],
        ));
    }
    // 字典映射命令:逐条执行;单条失败只跳过该项,不影响日志流本身
    // (单元格退回显示原始提取值)。worker 在流启动后还会按需刷新。
    let maps = run_maps(target, &plan.maps, ask.reborrow());
    match target {
        ExecTarget::Local => spawn_local(argv, maps),
        ExecTarget::Ssh {
            host,
            port,
            user,
            auth,
            proxy,
        } => {
            let remote = if plan.raw {
                argv.join(" ")
            } else {
                argv.iter()
                    .map(|s| crate::command::shell_quote(s))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let sess = session::acquire(
                &SshTarget::new(host.clone(), *port, user.clone(), auth.clone())
                    .with_proxy(proxy.clone()),
                ask,
            )?;
            let stream = sess.exec_stream(&remote)?;
            let stop = stream.stop_flag();
            let exit = stream.exit_slot();
            Ok(Opened::Stream(StreamHandle {
                reader: Box::new(stream),
                child: None,
                stop,
                exit,
                maps,
            }))
        }
    }
}

/// 在远端执行一条短命令并取回 stdout(取值字段用,如 adb pidof)
fn capture_ssh(target: &ExecTarget, argv: &[String], ask: ConnAsk<'_>) -> Result<String, String> {
    let ExecTarget::Ssh {
        host,
        port,
        user,
        auth,
        proxy,
    } = target
    else {
        return Err("不是 SSH 目标".into());
    };
    let remote = argv
        .iter()
        .map(|s| crate::command::shell_quote(s))
        .collect::<Vec<_>>()
        .join(" ");
    let sess = session::acquire(
        &SshTarget::new(host.clone(), *port, user.clone(), auth.clone()).with_proxy(proxy.clone()),
        ask,
    )?;
    sess.capture(&remote)
}

// ---------- 小工具 ----------

/// 按字符截断并补省略号(标题/最近打开用)
fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn auth_has_secret(auth: &SshAuth) -> bool {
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

fn proxy_has_secret(proxy: &SshProxy) -> bool {
    match proxy {
        SshProxy::Jump { hosts, .. } => {
            hosts.iter().any(|h| h.remember && auth_has_secret(&h.auth))
        }
        _ => false,
    }
}

fn scrub_proxy(proxy: &mut SshProxy) {
    if let SshProxy::Jump { hosts, .. } = proxy {
        for h in hosts {
            scrub_auth(&mut h.auth);
        }
    }
}

fn scrub_auth(auth: &mut SshAuth) {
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

#[cfg(test)]
mod tests {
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
        let old = r#"{"type":"ssh","host":"h","port":22,"user":"u","auth":{"password":"p"},"path":"/a.log"}"#;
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
}
