// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! tail worker:每标签一个线程,轮询增量读取,推送 Append/Replace/Truncated 消息

use crate::command::CommandPlan;
use crate::encoding::StreamDecoder;
use crate::session::{AuthPromptInfo, ConnAsk, HostKeyDecision, HostKeyInfo};
use crate::source::{self, ExecTarget, Opened, SourceParams};
use crossbeam_channel::{Receiver, Sender};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
#[derive(Clone)]
pub enum Cmd {
    Stop,
    Pause(bool),
    SeekStart, // 清空并从头全量加载(加载全部)
    SeekEnd,   // 跳到末尾:取尾部 tail_cap 字节
    /// 清屏:命令源同时清空输出缓存(临时文件)
    Clear,
    /// 重新执行命令源的字典映射(设备后接入、进程表变化或用户手动触发)
    RefreshMaps,
    /// 读取指定绝对行号附近的行窗口(仅可随机读取的文件源支持)
    LoadLine(u64),
    /// 对未知 SSH 主机密钥的确认结果(TOFU)
    HostKeyDecision {
        accept: bool,
        remember: bool,
    },
}
pub enum Msg {
    /// `at`:该批数据的本地接收时间(Unix 毫秒);历史加载为 None(输出时间不可知)
    Append {
        data: Vec<u8>,
        offset: u64,
        size: u64,
        at: Option<i64>,
    },
    Replace {
        data: Vec<u8>,
        offset: u64,
        size: u64,
    },
    /// 按行号读取的窗口:base_line 为窗口前已有的行数(用于延续行号)
    LineWindow {
        data: Vec<u8>,
        base_line: u64,
        target: u64,
        offset: u64,
        size: u64,
    },
    /// 目标行超出文件总行数
    LineNotFound {
        target: u64,
        total: u64,
    },
    Partial {
        loaded: u64,
        total: u64,
    },
    Complete,
    Truncated {
        size: u64,
    },
    NoFollow,
    Error {
        msg: String,
        fatal: bool,
    },
    /// 命令/远端命令已退出;`retry_in` 为自动重试倒计时(秒)
    Exited {
        code: Option<i32>,
        retry_in: Option<u64>,
    },
    /// 首次连接未知主机:等用户核对指纹后回 `Cmd::HostKeyDecision`
    HostKeyPrompt(HostKeyInfo),
    /// 连接时服务器要求键盘交互输入:UI 应答后经随附通道回传(不写入配置/钥匙串)
    AuthPrompt(AuthPromptInfo, Sender<Option<Vec<String>>>),
    /// 来源编码已判定(自动识别或显式指定);None = 尚未判定
    EncodingDetected {
        name: Option<String>,
    },
    /// 字典映射结果(命令源打开/重连时求值):列 id → 键值对,UI 按列合并查表
    Map {
        key: String,
        pairs: Vec<(String, String)>,
    },
}
/// 询问 UI 是否信任未知主机;等待期间仍响应 Stop
fn ask_host_key(info: &HostKeyInfo, cmd_rx: &Receiver<Cmd>, tx: &Sender<Msg>) -> HostKeyDecision {
    if tx.send(Msg::HostKeyPrompt(info.clone())).is_err() {
        return HostKeyDecision::Reject;
    }
    loop {
        match cmd_rx.recv_timeout(std::time::Duration::from_millis(200)) {
            Ok(Cmd::HostKeyDecision { accept, remember }) => {
                return if accept {
                    HostKeyDecision::Accept { remember }
                } else {
                    HostKeyDecision::Reject
                };
            }
            Ok(Cmd::Stop) => return HostKeyDecision::Reject,
            Ok(_) => {}
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                return HostKeyDecision::Reject;
            }
        }
    }
}
/// 询问 UI 键盘交互应答;返回 None 表示用户取消。等待期间仍响应 Stop
fn ask_auth(
    info: &AuthPromptInfo,
    cmd_rx: &Receiver<Cmd>,
    tx: &Sender<Msg>,
) -> Option<Vec<String>> {
    let (resp_tx, resp_rx) = crossbeam_channel::bounded(1);
    if tx.send(Msg::AuthPrompt(info.clone(), resp_tx)).is_err() {
        return None;
    }
    loop {
        crossbeam_channel::select! {
            recv(resp_rx) -> r => return r.ok().flatten(),
            recv(cmd_rx) -> c => match c {
                Ok(Cmd::Stop) | Err(_) => return None,
                Ok(_) => {}
            },
            default(Duration::from_millis(200)) => {}
        }
    }
}
/// 命令输出:读线程 → 控制循环
enum ReaderMsg {
    Chunk(Vec<u8>),
    Eof,
    Fail(String),
}
const CHUNK: usize = 1 << 20;
// 单次读取 1MB
const TICK_BUDGET: u64 = 8 << 20;
// 每个轮询周期最多读 8MB
/// 消息队列高水位:UI 端长时间不消费(全量重建/换行测量)时暂停读取,
/// 避免无界通道积压上百 MB 的 Append;数据留在文件里,下轮补读,不丢。
const MSG_HIGH_WATER: usize = 128;
const TAIL_ALIGN: u64 = 64 << 10;
// 跳到末尾时行对齐窗口

/// 当前本地时间(Unix 毫秒),用于给跟随读到的行打接收时间戳
fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
/// 诊断日志开关(LOGVIEW_DEBUG=1)
pub fn debug_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("LOGVIEW_DEBUG")
            .map(|v| v == "1")
            .unwrap_or(false)
    })
}
pub fn spawn(
    params: SourceParams,
    plan: Option<CommandPlan>,
    poll_ms: u64,
    initial_cap: u64,
    tail_cap: u64,
    encoding: Option<String>,
) -> (Sender<Cmd>, Receiver<Msg>) {
    let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
    let (msg_tx, msg_rx) = crossbeam_channel::unbounded();
    let _ = std::thread::Builder::new()
        .name("tail-worker".into())
        .spawn(move || {
            worker(
                params,
                plan,
                poll_ms,
                initial_cap,
                tail_cap,
                encoding,
                cmd_rx,
                msg_tx,
            )
        });
    (cmd_tx, msg_rx)
}
/// 解码一批原始字节并保证编码判定上报一次(UI 用于显示当前编码)
fn push_decoded(
    dec: &mut StreamDecoder,
    reported: &mut bool,
    tx: &Sender<Msg>,
    raw: &[u8],
    eof: bool,
) -> Vec<u8> {
    let out = dec.push(raw, eof);
    if !*reported && dec.encoding_name().is_some() {
        *reported = true;
        let _ = tx.send(Msg::EncodingDetected {
            name: dec.encoding_name().map(|s| s.to_string()),
        });
    }
    out
}
/// 收口采样(首载/跳尾完成、缓冲不足 16KiB 的小文件)并触发编码上报
fn finish_decoded(dec: &mut StreamDecoder, reported: &mut bool, tx: &Sender<Msg>) -> Vec<u8> {
    let out = dec.finish_sampling();
    if !*reported && dec.encoding_name().is_some() {
        *reported = true;
        let _ = tx.send(Msg::EncodingDetected {
            name: dec.encoding_name().map(|s| s.to_string()),
        });
    }
    out
}

mod file_worker;
mod spool;
mod stream;
#[cfg(test)]
mod tests;
use file_worker::*;
pub(crate) use spool::*;
use stream::*;
