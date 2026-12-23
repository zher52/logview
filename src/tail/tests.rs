// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "logview-spool-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    dir
}

#[test]
fn spool_append_read_clear() {
    let dir = temp_dir("basic");
    let mut sp = Spool::create_in(&dir, 1 << 20).unwrap();
    sp.append(b"a\nbb\n").unwrap();
    assert_eq!(sp.len, 5);
    assert_eq!(sp.read_at(2, 2).unwrap(), b"bb");
    // 偏移越界时读到空
    assert!(sp.read_at(99, 8).unwrap().is_empty());
    sp.clear().unwrap();
    assert_eq!(sp.len, 0);
    assert!(sp.read_at(0, 8).unwrap().is_empty());
    let path = sp.path.clone();
    drop(sp);
    assert!(!path.exists(), "缓存文件应在 drop 时删除");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn spool_compaction_keeps_tail_aligned() {
    let dir = temp_dir("compact");
    // 上限 32 字节:反复追加,压缩后必须保留尾部完整行
    let mut sp = Spool::create_in(&dir, 32).unwrap();
    for i in 0..80 {
        sp.append(format!("line-{i:03}\n").as_bytes()).unwrap();
        sp.compact_if_needed().unwrap();
        assert!(sp.len <= 32, "压缩后仍超上限: {}", sp.len);
    }
    let all = sp.read_at(0, sp.len as usize).unwrap();
    let text = String::from_utf8_lossy(&all);
    assert!(text.starts_with("line-"), "尾部对齐失败: {text:?}");
    assert!(text.ends_with('\n'));
    drop(sp);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pump_sends_appends_with_offsets() {
    let dir = temp_dir("pump");
    let mut sp = Spool::create_in(&dir, 1 << 20).unwrap();
    sp.append(b"one\ntwo\n").unwrap();
    let (tx, rx) = crossbeam_channel::unbounded();
    let mut sent = 0;
    assert!(pump(&mut sp, &mut sent, &tx));
    assert_eq!(sent, 8);
    match rx.try_recv().unwrap() {
        Msg::Append {
            data,
            offset,
            size,
            at,
        } => {
            assert_eq!(data, b"one\ntwo\n");
            assert_eq!(offset, 8);
            assert_eq!(size, 8);
            assert!(at.is_some());
        }
        _ => panic!("应收到 Append"),
    }
    assert!(rx.try_recv().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn file_worker_decodes_non_utf8() {
    // GBK 编码的小文件:worker 应自动识别为 GB18030 并解码为 UTF-8
    let dir = std::env::temp_dir().join(format!(
        "logview-enc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("gbk.log");
    let (cow, _, _) = encoding_rs::GB18030.encode("第一行中文日志\n第二行\n");
    std::fs::write(&path, cow).unwrap();
    let params = crate::source::SourceParams::Local {
        path: path.display().to_string(),
    };
    let (cmd_tx, msg_rx) = spawn(params, None, 500, 1 << 20, 1 << 20, None);
    let mut text = String::new();
    let mut detected = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        match msg_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Append { data, .. }) => text.push_str(&String::from_utf8_lossy(&data)),
            Ok(Msg::EncodingDetected { name }) => detected = name,
            Ok(_) => {}
            Err(_) => break,
        }
        if text.contains("第二行") {
            break;
        }
    }
    let _ = cmd_tx.send(Cmd::Stop);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(detected.as_deref(), Some("GB18030"), "应识别编码");
    assert!(text.contains("第一行中文日志"), "应解码中文: {text:?}");
}

#[test]
fn file_worker_exits_after_ui_dropped() {
    // 关窗/退出时 UI 先释放接收端:worker 必须在 channel 断开后退出,不能继续轮询来源
    let dir = temp_dir("exit");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("app.log");
    std::fs::write(&path, b"one\n").unwrap();
    let params = crate::source::SourceParams::Local {
        path: path.display().to_string(),
    };
    let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
    let (msg_tx, msg_rx) = crossbeam_channel::unbounded();
    let (done_tx, done_rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        worker(params, None, 50, 1 << 20, 1 << 20, None, cmd_rx, msg_tx);
        let _ = done_tx.send(());
    });
    // 模拟窗口关闭:命令、消息两端都已释放
    drop(cmd_tx);
    drop(msg_rx);
    assert!(
        done_rx.recv_timeout(Duration::from_secs(3)).is_ok(),
        "UI 释放后 worker 仍未退出"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn stream_pause_seek_clear_keeps_history() {
    use crate::source::{ExecTarget, SourceParams};
    let argv = vec![
        "/bin/sh".to_string(),
        "-c".to_string(),
        "printf 'one\\ntwo\\n'; sleep 0.5; printf 'three\\n'; sleep 0.1".to_string(),
    ];
    let params = SourceParams::Command {
        target: ExecTarget::Local,
        argv: argv.clone(),
        preset: None,
        values: Default::default(),
        restart: false,
        raw: true,
    };
    let plan = Some(CommandPlan {
        argv,
        resolve: Vec::new(),
        maps: Vec::new(),
        raw: true,
    });
    let (cmd_tx, msg_rx) = spawn(params, plan, 1000, 1 << 20, 1 << 20, None);

    // 先暂停:此后的输出只落盘不补发,恢复后必须全部拿回来
    let _ = cmd_tx.send(Cmd::Pause(true));
    std::thread::sleep(Duration::from_millis(700));
    let _ = cmd_tx.send(Cmd::Pause(false));

    let mut text = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline && !text.contains("three") {
        if let Ok(Msg::Append { data, .. }) = msg_rx.recv_timeout(Duration::from_millis(100)) {
            text.push_str(&String::from_utf8_lossy(&data));
        }
    }
    assert!(text.contains("one"), "暂停期间的输出丢失: {text:?}");
    assert!(text.contains("three"), "恢复后未补发: {text:?}");

    // 命令结束后 worker 仍保留缓存:从头加载可用
    let _ = cmd_tx.send(Cmd::SeekStart);
    let mut replaced = false;
    let mut replayed = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        match msg_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Replace { size, .. }) => {
                replaced = true;
                assert!(size > 0, "缓存不应为空");
            }
            Ok(Msg::Append { data, .. }) => {
                replayed.push_str(&String::from_utf8_lossy(&data));
            }
            Ok(_) => {}
            Err(_) => {}
        }
        if replaced && replayed.contains("three") {
            break;
        }
    }
    assert!(replaced, "应收到 Replace");
    assert!(
        replayed.contains("one") && replayed.contains("three"),
        "回放不完整: {replayed:?}"
    );

    // 清屏:缓存截断
    let _ = cmd_tx.send(Cmd::Clear);
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut cleared = false;
    while std::time::Instant::now() < deadline {
        if let Ok(Msg::Replace { size, .. }) = msg_rx.recv_timeout(Duration::from_millis(100)) {
            assert_eq!(size, 0);
            cleared = true;
            break;
        }
    }
    assert!(cleared, "清屏应收到空 Replace");
    let _ = cmd_tx.send(Cmd::Stop);
}

#[cfg(unix)]
#[test]
fn map_refresh_retries_after_initial_failure() {
    use crate::command::MapSpec;
    // 模拟“打开时设备未就绪”:映射命令首次失败,流启动后应自动补算。
    let dir = temp_dir("map-retry");
    std::fs::create_dir_all(&dir).unwrap();
    let marker = dir.join("ready");
    let script = dir.join("map.sh");
    std::fs::write(
        &script,
        format!(
            "if [ -f '{}' ]; then printf '42 demo\\n'; else : > '{}'; exit 1; fi\n",
            marker.display(),
            marker.display()
        ),
    )
    .unwrap();
    let maps = vec![MapSpec {
        key: "unit".into(),
        argv: vec!["/bin/sh".into(), script.to_string_lossy().into_owned()],
    }];
    let argv = vec![
        "/bin/sh".into(),
        "-c".into(),
        "printf 'hello\\n'; sleep 3".into(),
    ];
    let params = SourceParams::Command {
        target: ExecTarget::Local,
        argv: argv.clone(),
        preset: None,
        values: Default::default(),
        restart: false,
        raw: true,
    };
    let plan = Some(CommandPlan {
        argv,
        resolve: Vec::new(),
        maps,
        raw: true,
    });
    let (cmd_tx, msg_rx) = spawn(params, plan, 1000, 1 << 20, 1 << 20, None);
    let mut got = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Msg::Map { key, pairs }) = msg_rx.recv_timeout(Duration::from_millis(100)) {
            if key == "unit" {
                got = Some(pairs);
                break;
            }
        }
    }
    assert_eq!(
        got,
        Some(vec![("42".into(), "demo".into())]),
        "首次失败后应自动重试并上报映射"
    );
    let _ = cmd_tx.send(Cmd::Stop);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn load_line_window_reads_uncached_lines_and_reports_eof() {
    let dir = temp_dir("load-line");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("many.log");
    let mut text = String::new();
    for i in 1..=1000 {
        text.push_str(&format!("line-{i:04}\n"));
    }
    std::fs::write(&path, text).unwrap();
    let params = crate::source::SourceParams::Local {
        path: path.display().to_string(),
    };
    let (cmd_tx, msg_rx) = spawn(params, None, 500, 128, 128, None);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let _ = cmd_tx.send(Cmd::LoadLine(800));
    let mut window = None;
    while std::time::Instant::now() < deadline {
        match msg_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::LineWindow {
                data,
                base_line,
                target,
                ..
            }) => {
                window = Some((
                    String::from_utf8_lossy(&data).into_owned(),
                    base_line,
                    target,
                ));
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let (data, base_line, target) = window.expect("应返回目标行窗口");
    assert_eq!(base_line, 499);
    assert_eq!(target, 800);
    assert!(data.contains("line-0800"));
    assert!(!data.contains("line-0001"));
    let _ = cmd_tx.send(Cmd::LoadLine(2000));
    let mut missing = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        match msg_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::LineNotFound { target, total }) => {
                missing = Some((target, total));
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = cmd_tx.send(Cmd::Stop);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(missing, Some((2000, 1000)));
}
