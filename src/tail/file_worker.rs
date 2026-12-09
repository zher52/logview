// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 文件源轮询 worker 与退避、子进程回收

use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn worker(
    params: SourceParams,
    plan: Option<CommandPlan>,
    poll_ms: u64,
    initial_cap: u64,
    tail_cap: u64,
    encoding: Option<String>,
    cmd_rx: Receiver<Cmd>,
    tx: Sender<Msg>,
) {
    // 命令源是单向流,走独立循环(无 size/seek 概念)
    if matches!(params, SourceParams::Command { .. }) {
        worker_stream(params, plan, tail_cap, encoding, cmd_rx, tx);
        return;
    }
    let mut dec = StreamDecoder::new(encoding.as_deref());
    let mut reported = false;
    let mut host_ask = |info: &HostKeyInfo| ask_host_key(info, &cmd_rx, &tx);
    let mut auth_ask = |info: &AuthPromptInfo| ask_auth(info, &cmd_rx, &tx);
    let mut o = match source::open(
        &params,
        ConnAsk {
            host: &mut host_ask,
            auth: &mut auth_ask,
        },
    ) {
        Ok(o) => o,
        Err(e) => {
            let _ = tx.send(Msg::Error {
                msg: e,
                fatal: true,
            });
            return;
        }
    };
    let mut supports_range = match source::meta(&mut o) {
        Ok(m) => m.supports_range,
        Err(e) => {
            let _ = tx.send(Msg::Error {
                msg: e,
                fatal: true,
            });
            return;
        }
    };
    if let Opened::Http { .. } = &o {
        supports_range = match source::meta(&mut o) {
            Ok(m) => m.supports_range,
            Err(_) => supports_range,
        };
    }

    let mut paused = false;
    let mut offset: u64 = 0;
    let mut size: u64;
    let mut err_streak = 0u32;

    // ---- 初始加载:头部 initial_cap 字节 ----
    let mut stopped = false;
    loop {
        match cmd_rx.try_recv() {
            Ok(Cmd::Stop) => return,
            Ok(Cmd::Pause(p)) => paused = p,
            _ => {}
        }
        if paused {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        }
        match source::meta(&mut o) {
            Err(e) => {
                err_streak += 1;
                let _ = tx.send(Msg::Error {
                    msg: e.to_string(),
                    fatal: false,
                });
                if err_streak >= 5 {
                    let _ = tx.send(Msg::Error {
                        msg: e.to_string(),
                        fatal: true,
                    });
                    return;
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            Ok(m) => {
                err_streak = 0;
                size = m.size;
            }
        }
        let cap = initial_cap.min(size);
        while offset < cap {
            match source::read_at(&mut o, offset, CHUNK) {
                Ok((d, tot)) => {
                    if d.is_empty() {
                        break;
                    }
                    size = tot;
                    offset += d.len() as u64;
                    // 启动时的头部预读属于历史内容,时间不可知
                    let payload = push_decoded(&mut dec, &mut reported, &tx, &d, false);
                    if tx
                        .send(Msg::Append {
                            data: payload,
                            offset,
                            size,
                            at: None,
                        })
                        .is_err()
                    {
                        stopped = true;
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Msg::Error {
                        msg: e,
                        fatal: false,
                    });
                    break;
                }
            }
        }
        if stopped {
            return;
        }
        // 首载完成且文件较小(采样不足 16KiB):收口判定并补发缓冲内容
        if offset >= size {
            let flushed = finish_decoded(&mut dec, &mut reported, &tx);
            if !flushed.is_empty() {
                let _ = tx.send(Msg::Append {
                    data: flushed,
                    offset,
                    size,
                    at: None,
                });
            }
        }
        if offset < size {
            let _ = tx.send(Msg::Partial {
                loaded: offset,
                total: size,
            });
        }
        break;
    }

    // ---- HTTP 不支持 Range:无法跟随 ----
    if !supports_range {
        let _ = tx.send(Msg::NoFollow);
    }

    // ---- 跟随主循环 ----
    // 命令 100ms 内响应;轮询按 poll_ms 节拍
    let mut last_tick = std::time::Instant::now();
    loop {
        match cmd_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::Stop) => return,
            Ok(Cmd::Pause(p)) => paused = p,
            Ok(Cmd::HostKeyDecision { .. }) => {}
            // 字典映射只属于命令源;文件源忽略刷新请求
            Ok(Cmd::RefreshMaps) => {}
            // 文件源清屏只清视图,不需要动文件
            Ok(Cmd::Clear) => {}
            Ok(Cmd::SeekStart) => {
                offset = 0;
                let _ = tx.send(Msg::Replace {
                    data: Vec::new(),
                    offset: 0,
                    size,
                });
                while offset < size {
                    if let Ok((d, tot)) = source::read_at(&mut o, offset, CHUNK) {
                        if d.is_empty() {
                            break;
                        }
                        size = tot;
                        offset += d.len() as u64;
                        let payload = push_decoded(&mut dec, &mut reported, &tx, &d, false);
                        if tx
                            .send(Msg::Append {
                                data: payload,
                                offset,
                                size,
                                at: None,
                            })
                            .is_err()
                        {
                            return;
                        }
                    } else {
                        break;
                    }
                }
                if offset >= size {
                    let flushed = finish_decoded(&mut dec, &mut reported, &tx);
                    if !flushed.is_empty() {
                        let _ = tx.send(Msg::Append {
                            data: flushed,
                            offset,
                            size,
                            at: None,
                        });
                    }
                }
                let _ = tx.send(Msg::Complete);
                continue;
            }
            Ok(Cmd::SeekEnd) => {
                if debug_on() {
                    eprintln!("[dbg] worker 收到 SeekEnd(size={size})");
                }
                if let Ok(m) = source::meta(&mut o) {
                    size = m.size;
                }
                offset = size.saturating_sub(tail_cap);
                if offset > 0 {
                    // 对齐到下一行首
                    if let Ok((d, _)) = source::read_at(&mut o, offset, TAIL_ALIGN as usize) {
                        if let Some(p) = d.iter().position(|&b| b == b'\n') {
                            offset += p as u64 + 1;
                        }
                    }
                }
                let mut data = Vec::new();
                while offset < size && data.len() < (8 << 20) {
                    match source::read_at(&mut o, offset, CHUNK) {
                        Ok((d, tot)) => {
                            if d.is_empty() {
                                break;
                            }
                            size = tot;
                            offset += d.len() as u64;
                            let payload = push_decoded(&mut dec, &mut reported, &tx, &d, false);
                            data.extend(payload);
                        }
                        Err(_) => break,
                    }
                }
                // 跳尾后小文件可能仍有采样缓冲:收口并并入本次返回内容
                if offset >= size {
                    data.extend(finish_decoded(&mut dec, &mut reported, &tx));
                }
                if debug_on() {
                    eprintln!(
                        "[dbg] worker 发出 Replace(offset={offset}, size={size}, bytes={})",
                        data.len()
                    );
                }
                if tx.send(Msg::Replace { data, offset, size }).is_err() {
                    return;
                }
                continue;
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            // UI 已释放(关窗口/退出):接收端没了就不再继续轮询来源
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
        }

        if paused {
            continue;
        }
        if !supports_range {
            continue; // 无跟随能力
        }
        // 背压高水位:UI 端消费停滞时本轮不读,等队列排空再继续
        if tx.len() > MSG_HIGH_WATER {
            continue;
        }
        if last_tick.elapsed() < Duration::from_millis(poll_ms.max(200)) {
            continue;
        }
        last_tick = std::time::Instant::now();

        match source::meta(&mut o) {
            Err(e) => {
                err_streak += 1;
                let _ = tx.send(Msg::Error {
                    msg: crate::i18n::tf(
                        "error.command.retry_count",
                        &[("e", e.clone()), ("err_count", err_streak.to_string())],
                    ),
                    fatal: false,
                });
                if err_streak >= 5 {
                    let _ = tx.send(Msg::Error {
                        msg: e,
                        fatal: true,
                    });
                    return;
                }
            }
            Ok(m) => {
                err_streak = 0;
                if m.size < offset {
                    // 截断/轮换:回到 0 重新跟随;新流重新做编码判定
                    let _ = tx.send(Msg::Truncated { size: m.size });
                    offset = 0;
                    size = m.size;
                    dec = StreamDecoder::new(encoding.as_deref());
                    reported = false;
                } else {
                    size = m.size;
                }
                let mut budget = TICK_BUDGET;
                while offset < size && budget > 0 {
                    match source::read_at(&mut o, offset, CHUNK) {
                        Ok((d, tot)) => {
                            if d.is_empty() {
                                break;
                            }
                            size = tot;
                            offset += d.len() as u64;
                            budget = budget.saturating_sub(d.len() as u64);
                            // 跟随读取:这就是该批日志"输出"(写入文件)后我们观测到的时刻
                            let at = Some(now_ms());
                            let payload = push_decoded(&mut dec, &mut reported, &tx, &d, false);
                            if tx
                                .send(Msg::Append {
                                    data: payload,
                                    offset,
                                    size,
                                    at,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(Msg::Error {
                                msg: e,
                                fatal: false,
                            });
                            break;
                        }
                    }
                }
            }
        }
    }
}
// ---------- 命令流 worker ----------

/// 退出后重试的退避秒数:1,2,4,8,16,30…
pub(super) fn backoff(attempt: u32) -> u64 {
    (1u64 << attempt.min(5)).min(30)
}
/// 可被 Stop 打断的等待;返回 false 表示收到 Stop
pub(super) fn interruptible_sleep(secs: u64, cmd_rx: &Receiver<Cmd>) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    while std::time::Instant::now() < deadline {
        match cmd_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(Cmd::Stop) => return false,
            Ok(_) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(_) => return false,
        }
    }
    true
}
/// 回收子进程:最多等 2s,超时后 kill 再等
pub(super) fn reap(mut c: std::process::Child) -> Option<i32> {
    for _ in 0..100 {
        match c.try_wait() {
            Ok(Some(st)) => return st.code(),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => return None,
        }
    }
    let _ = c.kill();
    c.wait().ok().and_then(|s| s.code())
}
