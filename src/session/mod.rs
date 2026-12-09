// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 会话层:连接复用、空闲自动关闭、断线按需重连。
//!
//! 同一「用户@主机:端口 + 凭据」只保留一条连接:多标签(SSH 文件源、SSH 命令源、
//! 日志里点开的远端路径)共享同一个 [`SshSession`],不再各自握手认证。
//! 所有标签关闭后连接保留 [`IDLE_GRACE`],超时由清扫线程断开;
//! 连接意外断开时,下一次操作按需重连(同一会话的所有标签共用这次重连)。
//!
//! 共享会话工作在**非阻塞**模式:一次读不会卡住其它标签(阻塞调用会锁住整个会话)。
//! 会话内的操作因此必须允许 `EAGAIN`:SFTP 调用用 [`retry`] 重试,命令通道由读端自己退避。

use crate::i18n;
use crate::source::{JumpHost, SshAuth, SshProxy};
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
/// 跳板机层层数上限:防环与失控递归
const MAX_PROXY_HOPS: usize = 8;
/// 首次连接(握手 + 主机密钥校验 + 认证)的超时
const CONNECT_TIMEOUT_MS: u32 = 20_000;
/// 复连超时:比首次短,断网时不至于长时间占住工作线程
const RECONNECT_TIMEOUT_MS: u32 = 10_000;
/// 单次会话操作(含非阻塞重试)的总预算
const OP_TIMEOUT: Duration = Duration::from_secs(10);
/// 两次重连尝试的最小间隔,避免断网时每个标签都阻塞重连
const RETRY_GAP: Duration = Duration::from_secs(2);
/// 所有标签关闭后保留连接的时间,便于立即重开时免重连
const IDLE_GRACE: Duration = Duration::from_secs(30);
/// 空闲清扫节拍
const SWEEP_EVERY: Duration = Duration::from_secs(1);
/// libssh2 的 `LIBSSH2_ERROR_EAGAIN`:非阻塞会话的正常返回值
const EAGAIN: i32 = -37;
// ---------- 连接目标与复用键 ----------

/// SSH 连接目标(不含路径):会话复用的依据
#[derive(Clone)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    /// 连接代理(直连 / 跳板机 / 代理命令)
    pub proxy: SshProxy,
}
impl SshTarget {
    pub fn new(host: impl Into<String>, port: u16, user: impl Into<String>, auth: SshAuth) -> Self {
        Self {
            host: host.into(),
            port,
            user: user.into(),
            auth,
            proxy: SshProxy::None,
        }
    }

    /// 设置连接代理(链式构造,便于现有调用点保持不变)
    pub fn with_proxy(mut self, proxy: SshProxy) -> Self {
        self.proxy = proxy;
        self
    }

    /// 复用键:主机、端口、用户、凭据摘要与代理。任一项不同都不共享会话。
    fn key(&self) -> SessionKey {
        SessionKey {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            auth: auth_digest(&self.auth),
            proxy: proxy_digest(&self.proxy),
        }
    }
}
#[derive(Clone, PartialEq, Eq, Hash)]
struct SessionKey {
    host: String,
    port: u16,
    user: String,
    /// 凭据材料的 SHA-256(只用于区分会话,不保留明文)
    auth: String,
    /// 代理配置摘要
    proxy: String,
}
impl std::fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let short = &self.auth[..self.auth.len().min(8)];
        write!(f, "{}@{}:{}#{short}", self.user, self.host, self.port)
    }
}
/// 凭据摘要:同一凭据得到同一摘要,不同凭据(含口令、私钥路径)互不相同
fn auth_digest(auth: &SshAuth) -> String {
    let mut h = Sha256::new();
    match auth {
        SshAuth::Password(p) => {
            h.update(b"password\0");
            h.update(p.as_bytes());
        }
        SshAuth::KeyboardInteractive(p) => {
            h.update(b"keyboard\0");
            h.update(p.as_bytes());
        }
        SshAuth::KeyText { key, passphrase } => {
            h.update(b"keytext\0");
            h.update(key.as_bytes());
            h.update(b"\0");
            h.update(passphrase.as_deref().unwrap_or("").as_bytes());
        }
        SshAuth::KeyFile { path, passphrase } => {
            h.update(b"keyfile\0");
            h.update(path.as_bytes());
            h.update(b"\0");
            h.update(passphrase.as_deref().unwrap_or("").as_bytes());
        }
        SshAuth::Agent => h.update(b"agent"),
        SshAuth::Auto => h.update(b"auto"),
    }
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(h.finalize())
}
/// 代理配置摘要:只有完全相同的代理配置才共享会话
fn proxy_digest(proxy: &SshProxy) -> String {
    let mut h = Sha256::new();
    match proxy {
        SshProxy::None => h.update(b"direct"),
        SshProxy::Command { command } => {
            h.update(b"command\0");
            h.update(command.as_bytes());
        }
        SshProxy::Jump { spec, hosts } => {
            h.update(b"jump\0");
            h.update(spec.as_bytes());
            // 每跳的认证材料也参与会话键,避免不同凭据误复用
            for hop in hosts {
                h.update(b"\0");
                h.update(hop.host.as_bytes());
                h.update(hop.port.to_be_bytes());
                h.update(hop.user.as_bytes());
                h.update([hop.remember as u8]);
                h.update(auth_digest(&hop.auth).as_bytes());
            }
        }
    }
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(h.finalize())
}

mod connect;
mod handle;
mod hostkey;
mod proxy;
mod state;
#[cfg(test)]
mod tests;
mod util;
use connect::*;
pub(crate) use handle::*;
pub(crate) use hostkey::*;
pub(crate) use proxy::*;
pub(crate) use state::*;
use util::*;
