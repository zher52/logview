// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令流 worker:读线程 → spool → UI 主循环

use super::*;

/// 映射刷新最多尝试次数(设备启动/授权可能需要几十秒)
pub(super) const MAP_RETRY_MAX: u32 = 8;
/// 映射刷新退避:1s、2s、4s、8s,之后每 15s 一次
pub(super) fn map_retry_delay(attempt: u32) -> Duration {
    Duration::from_secs(match attempt {
        1 => 1,
        2 => 2,
        3 => 4,
        4 => 8,
        _ => 15,
    })
}
/// 命令源主循环:读线程 → spool → UI。
/// 暂停时继续落盘但不再补发,恢复后从上次位置补发,日志不会丢。
pub(super) fn worker_stream(
    params: SourceParams,
    plan: Option<CommandPlan>,
    tail_cap: u64,
    encoding: Option<String>,
    cmd_rx: Receiver<Cmd>,
    tx: Sender<Msg>,
) {
    let restart = matches!(&params, SourceParams::Command { restart: true, .. });
    let mut attempt: u32 = 0;
    // 暂停状态跨重连保留:设备重连不应把“暂停”悄悄变回“继续”
    let mut paused = false;
    // 已送给 UI 的缓存偏移(degraded 模式下退化为累计字节数)
    let mut sent: u64 = 0;
    // “加载全部”补发中:期间即使暂停也要把历史加载完
    let mut replay = false;
    let mut spool = match Spool::create() {
        Ok(s) => Some(s),
        Err(e) => {
            let _ = tx.send(Msg::Error {
                msg: crate::i18n::tf("error.command.spool", &[("e", e.to_string())]),
                fatal: false,
            });
            None
        }
    };

    let SourceParams::Command { target, .. } = &params else {
        let _ = tx.send(Msg::Error {
            msg: "命令源参数缺失".into(),
            fatal: true,
        });
        return;
    };
    // SSH 共享会话不是线程安全的:刷新映射时与读线程串行使用同一会话。
    // 本地命令各自是独立进程,不需要互斥。
    let read_gate: Option<Arc<Mutex<()>>> =
        matches!(target, ExecTarget::Ssh { .. }).then(|| Arc::new(Mutex::new(())));

    loop {
        let Some(plan) = plan.clone() else {
            let _ = tx.send(Msg::Error {
                msg: "命令源缺少执行计划".into(),
                fatal: true,
            });
            return;
        };
        let started = std::time::Instant::now();
        // 每次命令(重)启动都是新流:编码重新判定
        let mut dec = StreamDecoder::new(encoding.as_deref());
        let mut reported = false;
        let mut host_ask = |info: &HostKeyInfo| ask_host_key(info, &cmd_rx, &tx);
        let mut auth_ask = |info: &AuthPromptInfo| ask_auth(info, &cmd_rx, &tx);
        let mut handle = match source::open_command(
            &params,
            &plan,
            ConnAsk {
                host: &mut host_ask,
                auth: &mut auth_ask,
            },
        ) {
            Ok(Opened::Stream(h)) => h,
            Ok(_) => {
                let _ = tx.send(Msg::Error {
                    msg: "命令源返回了非流式句柄".into(),
                    fatal: true,
                });
                return;
            }
            Err(e) => {
                if restart && attempt < 6 {
                    let secs = backoff(attempt);
                    let _ = tx.send(Msg::Exited {
                        code: None,
                        retry_in: Some(secs),
                    });
                    let _ = tx.send(Msg::Error {
                        msg: e,
                        fatal: false,
                    });
                    attempt += 1;
                    if !interruptible_sleep(secs, &cmd_rx) {
                        return;
                    }
                    continue;
                }
                let _ = tx.send(Msg::Error {
                    msg: e,
                    fatal: true,
                });
                return;
            }
        };

        let exit_slot = handle.exit.clone();
        let stop = handle.stop.clone();
        let mut child = handle.child.take();
        let reader = std::mem::replace(&mut handle.reader, Box::new(std::io::empty()));
        // 字典映射结果先于数据流上报:UI 拿到后合并进标签查表。
        // 设备尚未就绪时映射可能为空,记录缺失项并在流运行期间退避重试。
        let mut map_pending: Vec<String> = plan
            .maps
            .iter()
            .map(|m| m.key.clone())
            .filter(|k| {
                !handle
                    .maps
                    .iter()
                    .any(|(hk, pairs)| hk == k && !pairs.is_empty())
            })
            .collect();
        map_pending.sort();
        map_pending.dedup();
        for (key, pairs) in std::mem::take(&mut handle.maps) {
            let _ = tx.send(Msg::Map { key, pairs });
        }
        let mut map_attempt: u32 = 0;
        let mut map_next_at =
            (!map_pending.is_empty()).then(|| Instant::now() + Duration::from_millis(500));

        // 读线程:阻塞读由 MergedReader/非阻塞 SSH 读端负责,这里只管攒批转发
        let (rtx, rrx) = crossbeam_channel::bounded::<ReaderMsg>(64);
        {
            let stop = stop.clone();
            let gate = read_gate.clone();
            let _ = std::thread::Builder::new()
                .name("cmd-read".into())
                .spawn(move || {
                    let mut r = reader;
                    let mut buf = vec![0u8; 64 << 10];
                    loop {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let read = {
                            let _g = gate
                                .as_ref()
                                .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()));
                            r.read(&mut buf)
                        };
                        match read {
                            Ok(0) => {
                                let _ = rtx.send(ReaderMsg::Eof);
                                return;
                            }
                            Ok(n) => {
                                if rtx.send(ReaderMsg::Chunk(buf[..n].to_vec())).is_err() {
                                    return;
                                }
                            }
                            Err(e) if source::is_retryable(&e) => {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            Err(e) => {
                                let _ = rtx.send(ReaderMsg::Fail(e.to_string()));
                                return;
                            }
                        }
                    }
                });
        }

        let mut eof = false;
        loop {
            crossbeam_channel::select! {
                recv(cmd_rx) -> m => match m {
                    Ok(Cmd::Stop) | Err(_) => {
                        stop.store(true, Ordering::Relaxed);
                        if let Some(c) = child.take() {
                            let _ = reap(c);
                        }
                        return;
                    }
                    Ok(Cmd::Pause(p)) => paused = p,
                    Ok(Cmd::HostKeyDecision { .. }) => {}
                    Ok(Cmd::LoadLine(_)) => {}
                    Ok(Cmd::RefreshMaps) => {
                        map_pending = plan.maps.iter().map(|m| m.key.clone()).collect();
                        map_pending.sort();
                        map_pending.dedup();
                        map_attempt = 0;
                        map_next_at = Some(Instant::now());
                    }
                    Ok(Cmd::SeekStart) => {
                        // 从头加载:清空视图后由 pump 按块补发,期间不受暂停影响
                        if let Some(sp) = spool.as_ref() {
                            sent = 0;
                            replay = true;
                            let size = sp.len;
                            let _ = tx.send(Msg::Replace {
                                data: Vec::new(),
                                offset: 0,
                                size,
                            });
                        }
                    }
                    Ok(Cmd::SeekEnd) => {
                        if let Some(sp) = spool.as_mut() {
                            let (data, start) = read_tail(sp, tail_cap);
                            let size = sp.len;
                            sent = size;
                            replay = false;
                            let _ = tx.send(Msg::Replace { data, offset: start, size });
                        }
                    }
                    Ok(Cmd::Clear) => {
                        let mut size = 0;
                        if let Some(sp) = spool.as_mut() {
                            let _ = sp.clear();
                            size = sp.len;
                        }
                        sent = 0;
                        replay = false;
                        let _ = tx.send(Msg::Replace {
                            data: Vec::new(),
                            offset: 0,
                            size,
                        });
                    }
                },
                recv(rrx) -> m => match m {
                    Ok(ReaderMsg::Chunk(d)) => {
                        // 解码为 UTF-8 后落盘:缓存里自此都是 UTF-8,补发时无需二次解码
                        let d = push_decoded(&mut dec, &mut reported, &tx, &d, false);
                        let mut fallback: Option<Vec<u8>> = None;
                        if !d.is_empty() {
                            if let Some(sp) = spool.as_mut() {
                                match sp.append(&d) {
                                Ok(()) => match sp.compact_if_needed() {
                                    Ok(0) => {}
                                    Ok(dropped) => {
                                        if sent >= dropped {
                                            sent -= dropped;
                                        } else {
                                            // UI 还停在已被裁掉的历史上:重置视图,避免行内容与偏移错位
                                            sent = 0;
                                            let size = sp.len;
                                            let _ = tx.send(Msg::Replace {
                                                data: Vec::new(),
                                                offset: 0,
                                                size,
                                            });
                                        }
                                    }
                                    Err(e) => {
                                        let _ = tx.send(Msg::Error {
                                            msg: crate::i18n::tf(
                                                "error.command.spool_write",
                                                &[("e", e.to_string())],
                                            ),
                                            fatal: false,
                                        });
                                    }
                                },
                                Err(e) => {
                                    let _ = tx.send(Msg::Error {
                                        msg: crate::i18n::tf(
                                            "error.command.spool_write",
                                            &[("e", e.to_string())],
                                        ),
                                        fatal: false,
                                    });
                                    fallback = Some(d);
                                }
                            }
                        } else {
                            fallback = Some(d);
                        }
                        }
                        // 缓存不可用:退回直通模式(暂停仍会丢弃,但预览继续)
                        if let Some(d) = fallback {
                            spool = None;
                            if !paused {
                                sent += d.len() as u64;
                                if tx
                                    .send(Msg::Append {
                                        data: d,
                                        offset: sent,
                                        // 退化模式没有缓存长度,用累计字节数充当“已接收”
                                        size: sent,
                                        at: Some(now_ms()),
                                    })
                                    .is_err()
                                {
                                    stop.store(true, Ordering::Relaxed);
                                    if let Some(c) = child.take() {
                                        let _ = reap(c);
                                    }
                                    return;
                                }
                            }
                        }
                    }
                    Ok(ReaderMsg::Eof) => {
                        // 冲刷解码器:残余多字节序列与未判定完的采样缓冲
                        let tail = push_decoded(&mut dec, &mut reported, &tx, &[], true);
                        if !tail.is_empty() {
                            match spool.as_mut() {
                                Some(sp) => {
                                    let _ = sp.append(&tail);
                                }
                                None => {
                                    if !paused {
                                        sent += tail.len() as u64;
                                        let _ = tx.send(Msg::Append {
                                            data: tail,
                                            offset: sent,
                                            size: sent,
                                            at: Some(now_ms()),
                                        });
                                    }
                                }
                            }
                        }
                        eof = true;
                    }
                    Ok(ReaderMsg::Fail(e)) => {
                        let _ = tx.send(Msg::Error { msg: e, fatal: false });
                        eof = true;
                    }
                    Err(_) => eof = true,
                },
                default(Duration::from_millis(20)) => {}
            }

            if eof {
                break;
            }
            // 映射刷新:设备后接入、进程表变化或用户手动触发时补算。
            // 失败的映射不清空 UI 旧字典,只保留在待刷新集合里继续退避。
            if !map_pending.is_empty() && map_next_at.is_some_and(|t| Instant::now() >= t) {
                let got = {
                    let _g = read_gate
                        .as_ref()
                        .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()));
                    source::run_maps(
                        target,
                        &plan.maps,
                        ConnAsk {
                            host: &mut host_ask,
                            auth: &mut auth_ask,
                        },
                    )
                };
                let got_keys: Vec<String> = got.iter().map(|(k, _)| k.clone()).collect();
                for (key, pairs) in got {
                    let _ = tx.send(Msg::Map { key, pairs });
                }
                if !got_keys.is_empty() {
                    map_pending.retain(|k| !got_keys.iter().any(|gk| gk == k));
                }
                if map_pending.is_empty() || map_attempt + 1 >= MAP_RETRY_MAX {
                    map_next_at = None;
                } else {
                    map_attempt += 1;
                    map_next_at = Some(Instant::now() + map_retry_delay(map_attempt));
                }
            }
            if let Some(sp) = spool.as_mut() {
                // 暂停时停止补发;SeekStart 的补发不受暂停影响
                if (!paused || replay) && !pump(sp, &mut sent, &tx) {
                    stop.store(true, Ordering::Relaxed);
                    if let Some(c) = child.take() {
                        let _ = reap(c);
                    }
                    return;
                }
                if replay && sent >= sp.len {
                    replay = false;
                    let _ = tx.send(Msg::Complete);
                }
            }
        }

        // 进程结束后把缓存里剩余内容全部送出(暂停也送出:worker 即将退出,没人再补发)
        if let Some(sp) = spool.as_mut() {
            let _ = pump(sp, &mut sent, &tx);
            if replay {
                replay = false;
                let _ = tx.send(Msg::Complete);
            }
        }

        let code = match child.take() {
            Some(c) => reap(c),
            None => exit_slot.lock().ok().and_then(|v| *v),
        };
        if started.elapsed().as_secs() > 30 {
            attempt = 0;
        }

        if restart && attempt < 6 {
            let secs = backoff(attempt);
            let _ = tx.send(Msg::Exited {
                code,
                retry_in: Some(secs),
            });
            attempt += 1;
            if !interruptible_sleep(secs, &cmd_rx) {
                stop.store(true, Ordering::Relaxed);
                return;
            }
            continue;
        }
        let _ = tx.send(Msg::Exited {
            code,
            retry_in: None,
        });
        // 命令已结束,但缓存还在:继续响应“加载全部 / 跳到末尾 / 清屏”,
        // 直到用户关闭标签(通道断开)或显式 Stop。
        if let Some(sp) = spool.as_mut() {
            let _ = idle_stream(sp, &mut sent, tail_cap, &cmd_rx, &tx);
            return;
        }
        loop {
            match cmd_rx.recv() {
                Ok(Cmd::Stop) | Err(_) => return,
                _ => {}
            }
        }
    }
}
