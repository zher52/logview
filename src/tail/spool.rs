// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令源输出缓存(spool)与暂停/回放补发

use super::*;

// ---------- 命令输出缓存(spool) ----------

/// 每个命令标签一份的临时缓存:读线程读到的字节先落盘,worker 再从缓存补发。
/// 因此暂停不会丢日志,“加载全部 / 跳到末尾”与文件源使用同一套字节偏移语义。
pub(super) const SPOOL_MAX: u64 = 128 << 20;
/// 每次控制循环最多向 UI 补发的字节数,保证 Stop/Pause 仍能快速响应
pub(super) const PUMP_BUDGET: u64 = 4 << 20;
pub(super) fn spool_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("logview")
        .join("spool")
}
/// 启动时清理崩溃/强杀留下的缓存(正常退出由 `Spool::drop` 删除)
pub fn cleanup_stale_spools() {
    let Ok(rd) = std::fs::read_dir(spool_dir()) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(Duration::from_secs(24 * 3600))
        .unwrap_or(std::time::UNIX_EPOCH);
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().and_then(|s| s.to_str()) != Some("log") {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .map(|t| t < cutoff)
            .unwrap_or(false);
        if old {
            let _ = std::fs::remove_file(p);
        }
    }
}
pub(super) struct Spool {
    pub(super) file: File,
    pub(super) path: PathBuf,
    pub(super) len: u64,
    pub(super) max: u64,
}
impl Spool {
    pub(super) fn create() -> io::Result<Self> {
        Self::create_in(&spool_dir(), SPOOL_MAX)
    }
    pub(super) fn create_in(dir: &std::path::Path, max: u64) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(dir)?;

        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = dir.join(format!(
            "cmd-{}-{}-{}.log",
            std::process::id(),
            nanos,
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        Ok(Self {
            file: opts.open(&path)?,
            path,
            len: 0,
            max,
        })
    }
    pub(super) fn append(&mut self, data: &[u8]) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(self.len))?;
        self.file.write_all(data)?;
        self.len += data.len() as u64;
        Ok(())
    }
    pub(super) fn read_at(&mut self, off: u64, max: usize) -> io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(off))?;
        let mut buf = vec![0u8; max];
        let n = self.file.read(&mut buf)?;
        buf.truncate(n);
        Ok(buf)
    }
    pub(super) fn clear(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.seek(SeekFrom::Start(0))?;
        self.len = 0;
        Ok(())
    }
    /// 超过上限时丢掉前半段,保留尾部并返回被丢弃的字节数(偏移基准随之前移)。
    /// 逐块前移改写,避免一次分配几十 MB。
    pub(super) fn compact_if_needed(&mut self) -> io::Result<u64> {
        if self.len <= self.max {
            return Ok(0);
        }
        let keep = (self.max / 2).max(1).min(self.len);
        let mut start = self.len - keep;
        // 对齐到下一行首,避免留下半行
        if start > 0 {
            if let Ok(d) = self.read_at(start, TAIL_ALIGN as usize) {
                if let Some(p) = d.iter().position(|&b| b == b'\n') {
                    start += p as u64 + 1;
                }
            }
        }
        let dropped = start;
        if dropped == 0 {
            return Ok(0);
        }
        let mut off = start;
        let mut write = 0u64;
        let mut buf = vec![0u8; CHUNK];
        while off < self.len {
            self.file.seek(SeekFrom::Start(off))?;
            let n = self.file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            off += n as u64;
            self.file.seek(SeekFrom::Start(write))?;
            self.file.write_all(&buf[..n])?;
            write += n as u64;
        }
        self.file.set_len(write)?;
        self.len = write;
        Ok(dropped)
    }
}
impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
/// 把缓存里尚未送给 UI 的部分按块补发;返回 false 表示 UI 端已关闭
pub(super) fn pump(spool: &mut Spool, sent: &mut u64, tx: &Sender<Msg>) -> bool {
    let mut budget = PUMP_BUDGET;
    while *sent < spool.len && budget > 0 {
        let want = (spool.len - *sent).min(CHUNK as u64).min(budget) as usize;
        match spool.read_at(*sent, want) {
            Ok(d) if d.is_empty() => break,
            Ok(d) => {
                budget = budget.saturating_sub(d.len() as u64);
                *sent += d.len() as u64;
                let msg = Msg::Append {
                    data: d,
                    offset: *sent,
                    size: spool.len,
                    at: Some(now_ms()),
                };
                if tx.send(msg).is_err() {
                    return false;
                }
            }
            Err(_) => break,
        }
    }
    true
}
/// 取缓存尾部 tail_cap 字节,并向前对齐到行首
pub(super) fn read_tail(spool: &mut Spool, tail_cap: u64) -> (Vec<u8>, u64) {
    let len = spool.len;
    let mut start = len.saturating_sub(tail_cap);
    if start > 0 {
        if let Ok(d) = spool.read_at(start, TAIL_ALIGN as usize) {
            if let Some(p) = d.iter().position(|&b| b == b'\n') {
                start += p as u64 + 1;
            }
        }
    }
    // 单次最多送 16MB,避免用户把 tail_mb 设得很大时一次分配过多
    let want = (len - start).min(16 << 20) as usize;
    let data = spool.read_at(start, want).unwrap_or_default();
    (data, start)
}
/// 命令结束后继续服务缓存:加载全部 / 跳出尾 / 清屏仍然可用,直到标签关闭。
/// 返回 false 表示收到 Stop 或 UI 端已关闭。
pub(super) fn idle_stream(
    spool: &mut Spool,
    sent: &mut u64,
    tail_cap: u64,
    cmd_rx: &Receiver<Cmd>,
    tx: &Sender<Msg>,
) -> bool {
    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Cmd::Stop) => return false,
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return false,
            Ok(Cmd::Pause(_)) | Ok(Cmd::HostKeyDecision { .. }) | Ok(Cmd::RefreshMaps) => {}
            Ok(Cmd::LoadLine(_)) => {}
            Ok(Cmd::SeekStart) => {
                *sent = 0;
                let size = spool.len;
                let _ = tx.send(Msg::Replace {
                    data: Vec::new(),
                    offset: 0,
                    size,
                });
            }
            Ok(Cmd::SeekEnd) => {
                let (data, start) = read_tail(spool, tail_cap);
                let size = spool.len;
                *sent = size;
                let _ = tx.send(Msg::Replace {
                    data,
                    offset: start,
                    size,
                });
            }
            Ok(Cmd::Clear) => {
                let _ = spool.clear();
                *sent = 0;
                let _ = tx.send(Msg::Replace {
                    data: Vec::new(),
                    offset: 0,
                    size: 0,
                });
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        if !pump(spool, sent, tx) {
            return false;
        }
    }
}
