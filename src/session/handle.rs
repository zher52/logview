// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! SSH 会话句柄与远端流/目录项

use super::*;

// ---------- 会话句柄 ----------

/// 共享的 SSH 会话句柄(可克隆);最后一个句柄释放后由清扫线程延迟关闭连接。
#[derive(Clone)]
pub struct SshSession {
    pub(super) inner: Arc<Shared>,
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
    pub(super) fn inner_is_connected(&self) -> bool {
        self.inner.state().conn.is_some()
    }
}
/// 命令输出流:非阻塞读,EOF 后补取退出码
pub struct RemoteStream {
    pub(super) ch: ssh2::Channel,
    pub(super) session: SshSession,
    /// 通道所属连接代次:过期通道的读错误不能把刚重建的连接标记为断开
    pub(super) generation: u64,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) exit: Arc<Mutex<Option<i32>>>,
}
impl RemoteStream {
    pub(super) fn new(ch: ssh2::Channel, session: SshSession, generation: u64) -> Self {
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
