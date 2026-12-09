// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 日志源:本地文件 / SSH(SFTP) / HTTP(Range 增量,SSRF 校验)

use crate::command::{CommandPlan, MapSpec};
use crate::i18n;
use crate::session::{self, ConnAsk, SshSession, SshTarget};
use crate::ssrf::{validate_url, Validated};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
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

mod command;
mod http;
mod impls;
mod open;
#[cfg(test)]
mod tests;
mod util;
pub(crate) use command::*;
pub(crate) use http::*;
pub(crate) use open::*;
use util::*;
