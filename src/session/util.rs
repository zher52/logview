// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 非阻塞重试与错误封装

use super::*;

#[derive(Debug)]
pub(super) struct Fail {
    pub(super) msg: String,
    pub(super) fatal: bool,
}
pub(super) fn disconnected() -> Fail {
    Fail {
        msg: i18n::t("error.ssh.disconnected").to_string(),
        fatal: false,
    }
}
pub(super) fn timeout() -> String {
    i18n::tf(
        "error.ssh.timeout",
        &[("secs", OP_TIMEOUT.as_secs().to_string())],
    )
}
/// 非阻塞重试:会话为非阻塞模式,`EAGAIN` 需要在预算内反复调用
pub(super) fn retry<T>(
    id: &'static str,
    mut op: impl FnMut() -> Result<T, ssh2::Error>,
) -> Result<T, Fail> {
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
pub(super) fn io_fatal(kind: io::ErrorKind) -> bool {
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
pub(super) fn retry_io<T>(
    id: &'static str,
    mut op: impl FnMut() -> io::Result<T>,
) -> Result<T, Fail> {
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
pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
