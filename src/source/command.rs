// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 本机/SSH 命令源的 spawn、短命令取值与字典映射

use super::*;

// ---------- 命令源 ----------

pub(crate) fn is_retryable(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
    )
}
/// 本机 stdout/stderr 合并读端(两个转发线程写入同一通道)
pub(super) struct MergedReader {
    pub(super) rx: crossbeam_channel::Receiver<Vec<u8>>,
    pub(super) buf: Vec<u8>,
    pub(super) pos: usize,
}
impl Read for MergedReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.buf.len() {
                let n = (self.buf.len() - self.pos).min(out.len());
                out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            match self.rx.recv_timeout(std::time::Duration::from_millis(100)) {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
    }
}
pub(super) fn spawn_pipe_reader(
    mut r: impl Read + Send + 'static,
    tx: crossbeam_channel::Sender<Vec<u8>>,
) {
    let _ = std::thread::Builder::new()
        .name("cmd-out".into())
        .spawn(move || {
            let mut buf = vec![0u8; 32 << 10];
            loop {
                match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        });
}
pub(super) fn spawn_error(prog: &str, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => {
            i18n::tf("error.command.not_found", &[("prog", prog.to_string())])
        }
        std::io::ErrorKind::PermissionDenied => i18n::tf(
            "error.command.permission_denied",
            &[("prog", prog.to_string())],
        ),
        _ => i18n::tf(
            "error.command.spawn",
            &[("prog", prog.to_string()), ("e", e.to_string())],
        ),
    }
}
pub(super) fn spawn_local(
    argv: Vec<String>,
    maps: Vec<(String, Vec<(String, String)>)>,
) -> Result<Opened, String> {
    let prog = argv
        .first()
        .filter(|s| !s.trim().is_empty())
        .ok_or("命令为空")?;
    // 按设置目录 / 进程 PATH / 登录 shell PATH 解析;解析不到时仍交给系统报错
    let exe = crate::program::resolve(prog);
    let mut cmd =
        std::process::Command::new(exe.as_deref().unwrap_or_else(|| std::path::Path::new(prog)));
    cmd.args(&argv[1..])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW:GUI 进程拉起控制台程序时不闪黑框
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| spawn_error(prog, &e))?;
    let (tx, rx) = crossbeam_channel::unbounded::<Vec<u8>>();
    if let Some(out) = child.stdout.take() {
        spawn_pipe_reader(out, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        spawn_pipe_reader(err, tx.clone());
    }
    drop(tx);
    Ok(Opened::Stream(StreamHandle {
        reader: Box::new(MergedReader {
            rx,
            buf: Vec::new(),
            pos: 0,
        }),
        child: Some(child),
        stop: Arc::new(AtomicBool::new(false)),
        exit: Arc::new(Mutex::new(None)),
        maps,
    }))
}
/// 执行一条短命令并返回 stdout(用于 adb pidof 之类的取值)
///
/// 也供命令表单的候选值面板复用(如 `pm list packages`)。
pub(crate) fn capture_local(argv: &[String]) -> Result<String, String> {
    let prog = argv
        .first()
        .filter(|s| !s.trim().is_empty())
        .ok_or(i18n::t("error.command.value_empty").to_string())?;
    let exe = crate::program::resolve(prog);
    let mut cmd =
        std::process::Command::new(exe.as_deref().unwrap_or_else(|| std::path::Path::new(prog)));
    cmd.args(&argv[1..]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| spawn_error(prog, &e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let err = err.trim();
        return Err(if err.is_empty() {
            i18n::tf(
                "error.command.value_exit",
                &[("code", out.status.code().unwrap_or(-1).to_string())],
            )
        } else {
            i18n::tf("error.command.value_failed", &[("err", err.to_string())])
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
/// 执行一组字典映射命令,返回成功的 `(列 id, 键值对)`。
///
/// 单条失败或输出为空时跳过该项:调用方保留旧字典,渲染侧回退原始提取值。
/// 命令源打开时与流运行期间刷新时共用这一入口。
pub fn run_maps(
    target: &ExecTarget,
    maps: &[MapSpec],
    mut ask: ConnAsk<'_>,
) -> Vec<(String, Vec<(String, String)>)> {
    let mut out = Vec::new();
    for m in maps {
        let got = match target {
            ExecTarget::Local => capture_local(&m.argv),
            t => capture_ssh(t, &m.argv, ask.reborrow()),
        };
        if let Ok(text) = got {
            let pairs = crate::command::parse_map_output(&text);
            if !pairs.is_empty() {
                out.push((m.key.clone(), pairs));
            }
        }
    }
    out
}
/// 打开命令源:先求值(如 PID),再 spawn 子进程 / 建立 SSH exec 通道
pub fn open_command(
    p: &SourceParams,
    plan: &CommandPlan,
    mut ask: ConnAsk<'_>,
) -> Result<Opened, String> {
    let SourceParams::Command { target, .. } = p else {
        return Err("不是命令源".into());
    };
    let mut argv = plan.argv.clone();
    for r in &plan.resolve {
        let out = match target {
            ExecTarget::Local => capture_local(&r.argv)?,
            t => capture_ssh(t, &r.argv, ask.reborrow())?,
        };
        let value = out.split_whitespace().next().unwrap_or("").to_string();
        if value.is_empty() {
            return Err(i18n::tf(
                "error.command.value_empty_output",
                &[("key", r.key.clone())],
            ));
        }
        let token = format!("${{{}}}", r.key);
        for a in &mut argv {
            *a = a.replace(&token, &value);
        }
    }
    if let Some(a) = argv.iter().find(|a| a.contains("${")) {
        return Err(i18n::tf(
            "error.command.unresolved_placeholder",
            &[("a", a.to_string())],
        ));
    }
    // 字典映射命令:逐条执行;单条失败只跳过该项,不影响日志流本身
    // (单元格退回显示原始提取值)。worker 在流启动后还会按需刷新。
    let maps = run_maps(target, &plan.maps, ask.reborrow());
    match target {
        ExecTarget::Local => spawn_local(argv, maps),
        ExecTarget::Ssh {
            host,
            port,
            user,
            auth,
            proxy,
        } => {
            let remote = if plan.raw {
                argv.join(" ")
            } else {
                argv.iter()
                    .map(|s| crate::command::shell_quote(s))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let sess = session::acquire(
                &SshTarget::new(host.clone(), *port, user.clone(), auth.clone())
                    .with_proxy(proxy.clone()),
                ask,
            )?;
            let stream = sess.exec_stream(&remote)?;
            let stop = stream.stop_flag();
            let exit = stream.exit_slot();
            Ok(Opened::Stream(StreamHandle {
                reader: Box::new(stream),
                child: None,
                stop,
                exit,
                maps,
            }))
        }
    }
}
/// 在远端执行一条短命令并取回 stdout(取值字段用,如 adb pidof)
pub(super) fn capture_ssh(
    target: &ExecTarget,
    argv: &[String],
    ask: ConnAsk<'_>,
) -> Result<String, String> {
    let ExecTarget::Ssh {
        host,
        port,
        user,
        auth,
        proxy,
    } = target
    else {
        return Err("不是 SSH 目标".into());
    };
    let remote = argv
        .iter()
        .map(|s| crate::command::shell_quote(s))
        .collect::<Vec<_>>()
        .join(" ");
    let sess = session::acquire(
        &SshTarget::new(host.clone(), *port, user.clone(), auth.clone()).with_proxy(proxy.clone()),
        ask,
    )?;
    sess.capture(&remote)
}
