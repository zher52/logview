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

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use sha2::{Digest, Sha256};

use crate::i18n;
use crate::source::{JumpHost, SshAuth, SshProxy};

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
enum Trust<'a> {
    /// 新会话:交给 UI 确认
    AskUi(HostKeyAsk<'a>),
    /// 复连:沿用首次连接的确认结果(主机密钥变化仍会被 known_hosts 拒绝)
    Recorded(HostKeyDecision),
}

fn host_key_algo(key: &[u8]) -> String {
    (|| {
        let n = u32::from_be_bytes(key.get(..4)?.try_into().ok()?) as usize;
        std::str::from_utf8(key.get(4..4 + n)?)
            .ok()
            .map(str::to_owned)
    })()
    .unwrap_or_else(|| i18n::t("error.ssh.unknown_algorithm").into())
}

fn host_key_fingerprint(key: &[u8]) -> String {
    let digest = Sha256::digest(key);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}

fn known_hosts_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}

/// 把当前会话的主机密钥追加到 known_hosts(保留已有条目)
fn trust_host(sess: &ssh2::Session, host: &str, port: u16) -> Result<(), String> {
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
fn verify_known_host(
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

// ---------- 会话句柄 ----------

/// 共享的 SSH 会话句柄(可克隆);最后一个句柄释放后由清扫线程延迟关闭连接。
#[derive(Clone)]
pub struct SshSession {
    inner: Arc<Shared>,
}

/// 远端目录项(远程路径浏览用)
#[derive(Clone, Debug)]
pub struct RemoteEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// 修改时间(Unix 秒),0 表示服务器未提供
    pub mtime: i64,
}

impl SshSession {
    /// 远端登录用户的家目录(绝对路径)
    pub fn home_dir(&self) -> Result<String, String> {
        self.inner.with_sftp(|sftp| {
            let p = retry("error.sftp.realpath", || sftp.realpath(Path::new(".")))?;
            Ok(p.to_string_lossy().into_owned())
        })
    }

    /// 列出一层目录:目录在前、名称不区分大小写排序。
    ///
    /// 符号链接按目标类型判定(仅链接项多一次 `stat`),便于进入 `/var/log` 这类软链目录。
    pub fn list_dir(&self, path: &str) -> Result<Vec<RemoteEntry>, String> {
        self.inner.with_sftp(|sftp| {
            let items = retry("error.sftp.list", || sftp.readdir(Path::new(path)))?;
            let mut out: Vec<RemoteEntry> = Vec::with_capacity(items.len());
            for (p, st) in items {
                let Some(name) = p.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                    continue;
                };
                let mut is_dir = st.is_dir();
                if !is_dir && st.file_type().is_symlink() {
                    // 链接自身不是目录:跟随目标再判定,失败时按普通文件处理
                    if let Ok(t) = retry("error.sftp.stat", || sftp.stat(&p)) {
                        is_dir = t.is_dir();
                    }
                }
                out.push(RemoteEntry {
                    name,
                    is_dir,
                    size: st.size.unwrap_or(0),
                    mtime: st.mtime.map(|m| m as i64).unwrap_or(0),
                });
            }
            out.sort_by(|a, b| {
                b.is_dir
                    .cmp(&a.is_dir)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(out)
        })
    }

    /// 远端文件大小(与 `stat` 一致)
    pub fn stat(&self, path: &str) -> Result<u64, String> {
        self.inner.with_sftp(|sftp| {
            let st = retry("error.sftp.stat", || sftp.stat(Path::new(path)))?;
            Ok(st.size.unwrap_or(0))
        })
    }

    /// 读取 [off, off+max) 字节,返回 (数据, 文件总大小)
    pub fn read_at(&self, path: &str, off: u64, max: usize) -> Result<(Vec<u8>, u64), String> {
        self.inner.with_sftp(|sftp| {
            let st = retry("error.sftp.stat", || sftp.stat(Path::new(path)))?;
            let total = st.size.unwrap_or(0);
            if off >= total {
                return Ok((Vec::new(), total));
            }
            let mut f = retry("error.sftp.open", || sftp.open(Path::new(path)))?;
            f.seek(SeekFrom::Start(off)).map_err(|e| Fail {
                msg: i18n::tf("error.sftp.seek", &[("e", e.to_string())]),
                fatal: false,
            })?;
            let want = ((total - off) as usize).min(max);
            let mut buf = vec![0u8; want];
            let mut got = 0;
            while got < want {
                match retry_io("error.sftp.read", || f.read(&mut buf[got..]))? {
                    0 => break,
                    n => got += n,
                }
            }
            buf.truncate(got);
            Ok((buf, total))
        })
    }

    /// 在远端执行命令,stdout+stderr 合并为单向流
    pub fn exec_stream(&self, command: &str) -> Result<RemoteStream, String> {
        match self.inner.open_channel(command) {
            Ok((ch, generation)) => Ok(RemoteStream::new(ch, self.clone(), generation)),
            Err(f) => {
                let session_lost = f.fatal;
                let first = self.inner.fail(f);
                if !session_lost {
                    return Err(first);
                }
                // 会话刚断开:重连后只再试一次,避免把一次网络抖动放大成重复执行
                let (ch, generation) = self
                    .inner
                    .open_channel(command)
                    .map_err(|f| self.inner.fail(f))?;
                Ok(RemoteStream::new(ch, self.clone(), generation))
            }
        }
    }

    /// 执行一条短命令并返回 stdout(用于 adb pidof 之类的取值)
    pub fn capture(&self, command: &str) -> Result<String, String> {
        let (mut ch, generation) = self
            .inner
            .open_channel(command)
            .map_err(|f| self.inner.fail(f))?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 8 << 10];
        let deadline = Instant::now() + OP_TIMEOUT;
        loop {
            match ch.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        self.inner.mark_dead_if(generation);
                        return Err(timeout());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) => {
                    self.inner.mark_dead_if(generation);
                    return Err(i18n::tf(
                        "error.command.remote_value_read",
                        &[("e", e.to_string())],
                    ));
                }
            }
        }
        let _ = ch.wait_close();
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    #[cfg(test)]
    fn inner_is_connected(&self) -> bool {
        self.inner.state().conn.is_some()
    }
}

/// 命令输出流:非阻塞读,EOF 后补取退出码
pub struct RemoteStream {
    ch: ssh2::Channel,
    session: SshSession,
    /// 通道所属连接代次:过期通道的读错误不能把刚重建的连接标记为断开
    generation: u64,
    stop: Arc<AtomicBool>,
    exit: Arc<Mutex<Option<i32>>>,
}

impl RemoteStream {
    fn new(ch: ssh2::Channel, session: SshSession, generation: u64) -> Self {
        Self {
            ch,
            session,
            generation,
            stop: Arc::new(AtomicBool::new(false)),
            exit: Arc::new(Mutex::new(None)),
        }
    }

    /// 停止标志:读端据此尽快返回 EOF
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }

    /// 退出码槽位:读端读到 EOF 后写入
    pub fn exit_slot(&self) -> Arc<Mutex<Option<i32>>> {
        self.exit.clone()
    }
}

impl Read for RemoteStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(0);
        }
        match self.ch.read(buf) {
            Ok(0) => {
                // 读完后补取退出码(非阻塞模式下可能还要等一拍)
                for _ in 0..20 {
                    if let Ok(code) = self.ch.exit_status() {
                        if let Ok(mut slot) = self.exit.lock() {
                            *slot = Some(code);
                        }
                        break;
                    }
                    let _ = self.ch.wait_close();
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(0)
            }
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
                Err(io::Error::from(io::ErrorKind::WouldBlock))
            }
            Err(e) => {
                // 通道读失败通常意味着连接已断:标记后会由下一次操作重连
                self.session.inner.mark_dead_if(self.generation);
                Err(e)
            }
        }
    }
}

// ---------- 会话内部状态 ----------

struct Shared {
    target: SshTarget,
    state: Mutex<State>,
    /// 最近一次被使用的时刻(Unix 毫秒),用于空闲清扫
    last_used: AtomicI64,
    /// 本次会话成功用过的键盘交互答案(按轮次);仅内存,不落盘
    auth_answers: Mutex<Vec<Vec<String>>>,
}

struct State {
    conn: Option<Conn>,
    /// 首次连接时的主机密钥决定;复连沿用
    trust: Option<HostKeyDecision>,
    /// 最近一次连接尝试的时刻(失败后短时间内不再重试)
    last_attempt: Option<Instant>,
    /// 连接代次计数:重连后递增,用于忽略旧通道的迟到错误
    next_generation: u64,
}

struct Conn {
    sess: ssh2::Session,
    /// 懒初始化的 SFTP 子系统,复用后每次读取不必重建通道
    sftp: Option<ssh2::Sftp>,
    /// 本条连接的代次
    generation: u64,
}

impl Drop for Conn {
    fn drop(&mut self) {
        // SFTP 子系统的 Drop 会访问会话内部指针,必须先于会话本身释放
        self.sftp = None;
    }
}

impl Shared {
    fn new(
        target: SshTarget,
        sess: ssh2::Session,
        trust: HostKeyDecision,
        auth_answers: Vec<Vec<String>>,
    ) -> Self {
        Self {
            target,
            state: Mutex::new(State {
                conn: Some(Conn {
                    sess,
                    sftp: None,
                    generation: 1,
                }),
                trust: Some(trust),
                last_attempt: Some(Instant::now()),
                next_generation: 2,
            }),
            last_used: AtomicI64::new(now_ms()),
            auth_answers: Mutex::new(auth_answers),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn touch(&self) {
        self.last_used.store(now_ms(), Ordering::Relaxed);
    }

    fn last_used(&self) -> i64 {
        self.last_used.load(Ordering::Relaxed)
    }

    /// 确保连接可用:已连接直接返回,否则按需重连。
    ///
    /// 上次尝试失败后先等满 [`RETRY_GAP`] 再试:多个标签轮询时不会各自发起重连,
    /// 也不会因“太快失败”把一次网络抖动累计成致命错误。
    fn ensure_connected(&self) -> Result<(), String> {
        let mut st = self.state();
        if st.conn.is_some() {
            return Ok(());
        }
        if let Some(t) = st.last_attempt {
            let waited = t.elapsed();
            if waited < RETRY_GAP {
                std::thread::sleep(RETRY_GAP - waited);
            }
            if st.conn.is_some() {
                // 等待期间别的标签已经重连成功
                return Ok(());
            }
        }
        st.last_attempt = Some(Instant::now());
        let trust = st
            .trust
            .ok_or_else(|| i18n::t("error.ssh.disconnected").to_string())?;
        // 持锁重连:其他标签的操作等待这次结果,不会各自再连一条
        // 键盘交互复连时沿用本次会话里成功用过的答案(仅内存);
        // 一次性口令已过期则认证失败,由 UI 重新弹出连接表单
        let cached = self
            .auth_answers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut no_ask: Option<AuthAsk<'_>> = None;
        let (sess, _, answers) = connect_transport(
            &self.target,
            Trust::Recorded(trust),
            RECONNECT_TIMEOUT_MS,
            &mut no_ask,
            &cached,
        )?;
        if !answers.is_empty() {
            *self.auth_answers.lock().unwrap_or_else(|e| e.into_inner()) = answers;
        }
        let generation = st.next_generation;
        st.next_generation = generation.wrapping_add(1);
        st.conn = Some(Conn {
            sess,
            sftp: None,
            generation,
        });
        self.touch();
        Ok(())
    }

    /// 标记连接失效:下一次操作会重连;重置节流以便立即重试
    fn mark_dead(&self) {
        let mut st = self.state();
        st.conn = None;
        st.last_attempt = None;
    }

    /// 只清掉指定代次的连接:迟到的旧通道错误不能把刚重建的连接标记为断开
    fn mark_dead_if(&self, generation: u64) {
        let mut st = self.state();
        if st.conn.as_ref().is_some_and(|c| c.generation == generation) {
            st.conn = None;
            st.last_attempt = None;
        }
    }

    /// 主动关闭连接(空闲清扫 / 丢弃多余连接)
    fn disconnect(&self) {
        let conn = {
            let mut st = self.state();
            st.conn.take()
        };
        if let Some(mut conn) = conn {
            // 先释放 SFTP 子系统,再断开并释放会话
            conn.sftp = None;
            let _ = conn.sess.disconnect(None, "logview: session closed", None);
            drop(conn);
        }
    }

    /// 在连接可用时执行一次 SFTP 操作;失败时按需标记连接失效
    fn with_sftp<T>(&self, f: impl FnOnce(&ssh2::Sftp) -> Result<T, Fail>) -> Result<T, String> {
        self.touch();
        let r = (|| -> Result<T, Fail> {
            self.ensure_connected()
                .map_err(|msg| Fail { msg, fatal: false })?;
            let mut st = self.state();
            let Some(conn) = st.conn.as_mut() else {
                return Err(disconnected());
            };
            if conn.sftp.is_none() {
                conn.sftp = Some(retry("error.sftp.channel", || conn.sess.sftp())?);
            }
            let sftp = conn.sftp.as_ref().expect("刚刚初始化");
            f(sftp)
        })();
        match r {
            Ok(v) => Ok(v),
            Err(f) => Err(self.fail(f)),
        }
    }

    /// 打开一个执行通道(与文件读取共用同一会话),同时返回连接代次
    fn open_channel(&self, command: &str) -> Result<(ssh2::Channel, u64), Fail> {
        self.ensure_connected()
            .map_err(|msg| Fail { msg, fatal: false })?;
        let conn = {
            let st = self.state();
            st.conn.as_ref().map(|c| (c.sess.clone(), c.generation))
        };
        let Some((sess, generation)) = conn else {
            return Err(disconnected());
        };
        let mut ch = retry("error.ssh.channel", || sess.channel_session())?;
        retry("error.ssh.stderr_merge", || {
            ch.handle_extended_data(ssh2::ExtendedData::Merge)
        })?;
        retry("error.command.remote_run", || ch.exec(command))?;
        Ok((ch, generation))
    }

    fn fail(&self, f: Fail) -> String {
        if f.fatal {
            self.mark_dead();
        }
        f.msg
    }
}

// ---------- 注册表与清扫 ----------

fn registry() -> &'static Mutex<HashMap<SessionKey, Arc<Shared>>> {
    static REG: OnceLock<Mutex<HashMap<SessionKey, Arc<Shared>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn registry_lock() -> MutexGuard<'static, HashMap<SessionKey, Arc<Shared>>> {
    registry().lock().unwrap_or_else(|e| e.into_inner())
}

/// 首次使用时启动清扫线程:关闭所有标签都已退出、且超过宽限期的连接
fn start_janitor() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("ssh-session-janitor".into())
            .spawn(|| loop {
                std::thread::sleep(SWEEP_EVERY);
                sweep(now_ms());
            });
    });
}

/// 连接复用入口:命中已有会话则直接共享,否则新建并登记。
///
/// `ask` 只在新会话建立时使用;命中复用不会再次询问。
pub fn acquire(target: &SshTarget, ask: ConnAsk<'_>) -> Result<SshSession, String> {
    start_janitor();
    let key = target.key();
    if let Some(shared) = {
        let reg = registry_lock();
        reg.get(&key).cloned()
    } {
        shared.touch();
        // 复用前确认连接仍可用(已连接时是空操作)
        shared.ensure_connected()?;
        return Ok(SshSession { inner: shared });
    }

    let mut auth_ask = Some(ask.auth);
    let (sess, trust, answers) = connect_transport(
        target,
        Trust::AskUi(ask.host),
        CONNECT_TIMEOUT_MS,
        &mut auth_ask,
        &[],
    )?;
    let fresh = Arc::new(Shared::new(target.clone(), sess, trust, answers));
    // 并发打开同一主机时可能已有人先建好:优先复用,丢弃本次多余的连接
    let chosen = {
        let mut reg = registry_lock();
        match reg.get(&key) {
            Some(existing) => {
                existing.touch();
                existing.clone()
            }
            None => {
                reg.insert(key, fresh.clone());
                fresh.clone()
            }
        }
    };
    if !Arc::ptr_eq(&chosen, &fresh) {
        fresh.disconnect();
        chosen.ensure_connected()?;
    }
    Ok(SshSession { inner: chosen })
}

/// 关闭全部会话(退出或测试清理用)
pub fn close_all() {
    let all: Vec<Arc<Shared>> = {
        let mut reg = registry_lock();
        reg.drain().map(|(_, s)| s).collect()
    };
    for s in all {
        s.disconnect();
    }
}

/// 关闭已无标签使用、且空闲超过宽限期的会话
fn sweep(now: i64) {
    let expired = {
        let mut reg = registry_lock();
        let keys = expired_keys(&reg, now, IDLE_GRACE.as_millis() as i64);
        keys.into_iter()
            .filter_map(|k| reg.remove(&k))
            .collect::<Vec<_>>()
    };
    for s in expired {
        s.disconnect();
    }
}

/// 仅剩注册表持有(所有标签已关闭)且空闲超过宽限期的会话键
fn expired_keys(
    map: &HashMap<SessionKey, Arc<Shared>>,
    now: i64,
    grace_ms: i64,
) -> Vec<SessionKey> {
    map.iter()
        .filter(|(_, s)| Arc::strong_count(s) == 1 && now.saturating_sub(s.last_used()) > grace_ms)
        .map(|(k, _)| k.clone())
        .collect()
}

// ---------- 连接与重试 ----------

/// 建立连接:传输层(直连/代理命令/跳板机)→ 握手 → 主机密钥校验 → 认证,
/// 随后切换为非阻塞共享模式
fn connect_transport(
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
fn verify_for(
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
fn open_transport(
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

fn connect_tcp(host: &str, port: u16) -> Result<TcpStream, String> {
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
fn handshake_hop(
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
fn authenticate(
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
fn keyboard_interactive<'a, 'k>(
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
fn default_identity_files() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|name| home.join(".ssh").join(name))
        .filter(|p| p.is_file())
        .collect()
}

// ---------- 代理传输 ----------

/// 代理命令:本地执行子进程,stdin/stdout 作为传输层
fn proxy_command_transport(command: &str, target: &SshTarget) -> Result<TcpStream, String> {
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

fn kill_child(child: &Arc<Mutex<Child>>) {
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// 展开 ProxyCommand 里的 `%h` / `%p` / `%r`(`%%` = 字面量 `%`)
fn expand_proxy_tokens(cmd: &str, host: &str, port: u16, user: &str) -> String {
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
fn jump_transport(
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
fn shared_secret(auth: &SshAuth) -> Option<SshAuth> {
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

fn parse_hop(part: &str) -> Result<JumpHop, ()> {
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

fn parse_port(s: &str) -> Result<u16, ()> {
    s.parse::<u16>().ok().filter(|p| *p > 0).ok_or(())
}

/// 在本机建一对回环 TCP 连接:一端交给 libssh2,另一端交给转发线程
fn socket_pair() -> Result<(TcpStream, TcpStream), String> {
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
fn tunnel_socket(parent: &ssh2::Session, host: &str, port: u16) -> Result<TcpStream, String> {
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
fn pump_channel(mut ch: ssh2::Channel, mut sock: TcpStream) {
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

fn write_channel_all(ch: &mut ssh2::Channel, mut data: &[u8]) -> io::Result<()> {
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

#[derive(Debug)]
struct Fail {
    msg: String,
    fatal: bool,
}

fn disconnected() -> Fail {
    Fail {
        msg: i18n::t("error.ssh.disconnected").to_string(),
        fatal: false,
    }
}

fn timeout() -> String {
    i18n::tf(
        "error.ssh.timeout",
        &[("secs", OP_TIMEOUT.as_secs().to_string())],
    )
}

/// 非阻塞重试:会话为非阻塞模式,`EAGAIN` 需要在预算内反复调用
fn retry<T>(id: &'static str, mut op: impl FnMut() -> Result<T, ssh2::Error>) -> Result<T, Fail> {
    let deadline = Instant::now() + OP_TIMEOUT;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if e.code() == ssh2::ErrorCode::Session(EAGAIN) => {
                if Instant::now() >= deadline {
                    return Err(Fail {
                        msg: timeout(),
                        fatal: true,
                    });
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => {
                // SFTP 状态码是文件级问题(不存在、无权限),不代表连接断开
                let fatal = !matches!(e.code(), ssh2::ErrorCode::SFTP(_));
                return Err(Fail {
                    msg: i18n::tf(id, &[("e", e.message().to_string())]),
                    fatal,
                });
            }
        }
    }
}

/// 文件级错误不视为连接断开
fn io_fatal(kind: io::ErrorKind) -> bool {
    matches!(
        kind,
        io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::NotConnected
            | io::ErrorKind::UnexpectedEof
            | io::ErrorKind::TimedOut
    )
}

/// 与 [`retry`] 相同,但用于只暴露 `io::Error` 的接口(SFTP `File` 读写)
fn retry_io<T>(id: &'static str, mut op: impl FnMut() -> io::Result<T>) -> Result<T, Fail> {
    let deadline = Instant::now() + OP_TIMEOUT;
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(Fail {
                        msg: timeout(),
                        fatal: true,
                    });
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(e) => {
                return Err(Fail {
                    msg: i18n::tf(id, &[("e", e.to_string())]),
                    fatal: io_fatal(e.kind()),
                });
            }
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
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
}
