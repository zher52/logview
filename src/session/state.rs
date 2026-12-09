// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 会话内部状态、注册表、复用与空闲清扫

use super::*;

// ---------- 会话内部状态 ----------

pub(super) struct Shared {
    pub(super) target: SshTarget,
    pub(super) state: Mutex<State>,
    /// 最近一次被使用的时刻(Unix 毫秒),用于空闲清扫
    pub(super) last_used: AtomicI64,
    /// 本次会话成功用过的键盘交互答案(按轮次);仅内存,不落盘
    pub(super) auth_answers: Mutex<Vec<Vec<String>>>,
}
pub(super) struct State {
    pub(super) conn: Option<Conn>,
    /// 首次连接时的主机密钥决定;复连沿用
    pub(super) trust: Option<HostKeyDecision>,
    /// 最近一次连接尝试的时刻(失败后短时间内不再重试)
    pub(super) last_attempt: Option<Instant>,
    /// 连接代次计数:重连后递增,用于忽略旧通道的迟到错误
    pub(super) next_generation: u64,
}
pub(super) struct Conn {
    pub(super) sess: ssh2::Session,
    /// 懒初始化的 SFTP 子系统,复用后每次读取不必重建通道
    pub(super) sftp: Option<ssh2::Sftp>,
    /// 本条连接的代次
    pub(super) generation: u64,
}
impl Drop for Conn {
    fn drop(&mut self) {
        // SFTP 子系统的 Drop 会访问会话内部指针,必须先于会话本身释放
        self.sftp = None;
    }
}
impl Shared {
    pub(super) fn new(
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
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn touch(&self) {
        self.last_used.store(now_ms(), Ordering::Relaxed);
    }
    pub(super) fn last_used(&self) -> i64 {
        self.last_used.load(Ordering::Relaxed)
    }
    /// 确保连接可用:已连接直接返回,否则按需重连。
    ///
    /// 上次尝试失败后先等满 [`RETRY_GAP`] 再试:多个标签轮询时不会各自发起重连,
    /// 也不会因“太快失败”把一次网络抖动累计成致命错误。
    pub(super) fn ensure_connected(&self) -> Result<(), String> {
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
    pub(super) fn mark_dead(&self) {
        let mut st = self.state();
        st.conn = None;
        st.last_attempt = None;
    }
    /// 只清掉指定代次的连接:迟到的旧通道错误不能把刚重建的连接标记为断开
    pub(super) fn mark_dead_if(&self, generation: u64) {
        let mut st = self.state();
        if st.conn.as_ref().is_some_and(|c| c.generation == generation) {
            st.conn = None;
            st.last_attempt = None;
        }
    }
    /// 主动关闭连接(空闲清扫 / 丢弃多余连接)
    pub(super) fn disconnect(&self) {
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
    pub(super) fn with_sftp<T>(
        &self,
        f: impl FnOnce(&ssh2::Sftp) -> Result<T, Fail>,
    ) -> Result<T, String> {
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
    pub(super) fn open_channel(&self, command: &str) -> Result<(ssh2::Channel, u64), Fail> {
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
    pub(super) fn fail(&self, f: Fail) -> String {
        if f.fatal {
            self.mark_dead();
        }
        f.msg
    }
}
// ---------- 注册表与清扫 ----------

pub(super) fn registry() -> &'static Mutex<HashMap<SessionKey, Arc<Shared>>> {
    static REG: OnceLock<Mutex<HashMap<SessionKey, Arc<Shared>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}
pub(super) fn registry_lock() -> MutexGuard<'static, HashMap<SessionKey, Arc<Shared>>> {
    registry().lock().unwrap_or_else(|e| e.into_inner())
}
/// 首次使用时启动清扫线程:关闭所有标签都已退出、且超过宽限期的连接
pub(super) fn start_janitor() {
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
pub(super) fn sweep(now: i64) {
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
pub(super) fn expired_keys(
    map: &HashMap<SessionKey, Arc<Shared>>,
    now: i64,
    grace_ms: i64,
) -> Vec<SessionKey> {
    map.iter()
        .filter(|(_, s)| Arc::strong_count(s) == 1 && now.saturating_sub(s.last_used()) > grace_ms)
        .map(|(k, _)| k.clone())
        .collect()
}
