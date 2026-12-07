// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 本机命令解析:按「设置目录 → 启动环境 PATH → 登录 shell PATH」查找可执行文件。
//!
//! GUI 进程的 PATH 在 macOS 上通常只有系统四个目录(由 launchd 决定),用户 shell
//! 里配置的目录不会自动继承。因此前两层都找不到时,按需读取一次登录 shell 的
//! `PATH` 作为兜底:采样带超时、结果在进程内缓存,失败按「无此来源」处理。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
#[cfg(unix)]
use std::time::Duration;

/// 登录 shell 采样超时:rc 里可能有网络操作或等待输入,不能让命令解析一直卡住
#[cfg(unix)]
const LOGIN_TIMEOUT: Duration = Duration::from_secs(2);
/// 采样输出上限:rc 可能打印大量内容,只需要其中的 `PATH=` 行
#[cfg(unix)]
const LOGIN_OUTPUT_LIMIT: u64 = 1 << 20;

/// 设置页「命令查找目录」,优先于进程 PATH 与登录 shell PATH
static EXTRA_DIRS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
/// 登录 shell PATH 的进程内缓存:外层 None = 尚未采样
static LOGIN_DIRS: Mutex<Option<Option<Vec<PathBuf>>>> = Mutex::new(None);

/// 更新设置中的附加查找目录(启动时与设置变更后调用)
pub fn set_extra_dirs(dirs: &[String]) {
    let list = dirs.iter().filter_map(|d| expand(d)).collect();
    if let Ok(mut cur) = EXTRA_DIRS.lock() {
        *cur = list;
    }
}

/// 解析本机命令为绝对路径;找不到返回 None(调用方照旧交给系统报错)
pub fn resolve(prog: &str) -> Option<PathBuf> {
    let prog = prog.trim();
    if prog.is_empty() {
        return None;
    }
    // 用户显式写了路径(绝对/相对/带分隔符):不做搜索,原样交给 spawn
    if has_separator(prog) {
        return Some(expand(prog).unwrap_or_else(|| PathBuf::from(prog)));
    }
    let extra = EXTRA_DIRS.lock().map(|d| d.clone()).unwrap_or_default();
    if let Some(p) = find_in(prog, &extra) {
        return Some(p);
    }
    if let Some(p) = find_in(prog, &process_dirs()) {
        return Some(p);
    }
    find_in(prog, &login_dirs())
}

/// 进程继承的 PATH(终端启动、Windows 资源管理器启动时都有效)
fn process_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default()
}

/// 登录 shell 的 PATH;每个进程最多成功采样一次,失败也不反复重试
fn login_dirs() -> Vec<PathBuf> {
    let mut guard = LOGIN_DIRS.lock().unwrap_or_else(|e| e.into_inner());
    match &*guard {
        Some(cached) => cached.clone().unwrap_or_default(),
        None => {
            let sampled = sample_login_path();
            *guard = Some(sampled.clone());
            sampled.unwrap_or_default()
        }
    }
}

/// 在给定目录里查找可执行文件;第一个命中即返回
fn find_in(prog: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| candidate(dir, prog))
}

fn candidate(dir: &Path, prog: &str) -> Option<PathBuf> {
    let direct = dir.join(prog);
    #[cfg(windows)]
    {
        // Windows:显式扩展名直接查;否则按 PATHEXT 依次补全
        if direct.is_file() {
            return Some(direct);
        }
        if Path::new(prog).extension().is_none() {
            for ext in windows_extensions() {
                let p = dir.join(format!("{prog}{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        is_executable(&direct).then_some(direct)
    }
}

#[cfg(windows)]
fn windows_extensions() -> Vec<String> {
    let raw = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    raw.split(';')
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .collect()
}

#[cfg(not(windows))]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// 命令里是否带路径分隔符(带分隔符就不再按 PATH 搜索)
fn has_separator(prog: &str) -> bool {
    #[cfg(windows)]
    {
        prog.contains('/') || prog.contains('\\') || prog.get(1..2) == Some(":")
    }
    #[cfg(not(windows))]
    {
        prog.contains('/')
    }
}

/// 展开 `~` 与 `$VAR` / `${VAR}`;未定义变量原样保留,避免静默丢项
fn expand(raw: &str) -> Option<PathBuf> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    if s == "~" || s.starts_with("~/") {
        out.push_str(&home_dir().to_string_lossy());
        out.push_str(&s[1..]);
    } else {
        out.push_str(s);
    }
    Some(PathBuf::from(expand_vars(&out)))
}

fn home_dir() -> PathBuf {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE");
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME");
    home.map(PathBuf::from).unwrap_or_default()
}

fn expand_vars(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            let next = s[i..].chars().next().unwrap_or('\0');
            out.push(next);
            i += next.len_utf8();
            continue;
        }
        // ${NAME} 或 $NAME
        let (name, end) = if bytes.get(i + 1) == Some(&b'{') {
            match s[i + 2..].find('}') {
                Some(rel) => (&s[i + 2..i + 2 + rel], i + 2 + rel + 1),
                None => {
                    out.push('$');
                    i += 1;
                    continue;
                }
            }
        } else {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            if j == start {
                out.push('$');
                i += 1;
                continue;
            }
            (&s[start..j], j)
        };
        match std::env::var(name) {
            Ok(v) => out.push_str(&v),
            Err(_) => out.push_str(&s[i..end]),
        }
        i = end;
    }
    out
}

/// 解析登录 shell 里 `env` 输出的 PATH 行(纯函数,便于单测)
#[cfg(any(unix, test))]
fn parse_login_path(out: &str) -> Option<Vec<PathBuf>> {
    let line = out
        .lines()
        .rev()
        .find(|l| l.starts_with("PATH="))?
        .trim_end_matches('\r');
    let value = line.strip_prefix("PATH=")?;
    let mut dirs: Vec<PathBuf> = std::env::split_paths(value)
        .filter(|p| !p.as_os_str().is_empty())
        .collect();
    dedup(&mut dirs);
    Some(dirs)
}

#[cfg(any(unix, test))]
fn dedup(dirs: &mut Vec<PathBuf>) {
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|d| seen.insert(key_of(d)));
}

#[cfg(windows)]
#[allow(dead_code)] // 仅测试路径用到(非测试构建里登录 shell 采样在 Windows 上直接返回空)
fn key_of(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

#[cfg(not(windows))]
fn key_of(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// 采样登录 shell 的 PATH
#[cfg(unix)]
fn sample_login_path() -> Option<Vec<PathBuf>> {
    use std::io::Read;
    use std::process::Stdio;

    let shell = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.exists())
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));
    let mut child = std::process::Command::new(&shell)
        // -l: 登录配置(.zprofile/.profile);-i: 交互配置(.zshrc/.bashrc)
        .args(["-lic", "env"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("login-path".into())
        .spawn(move || {
            let mut out = String::new();
            let _ = stdout.take(LOGIN_OUTPUT_LIMIT).read_to_string(&mut out);
            let _ = tx.send(out);
        })
        .ok()?;
    let out = match rx.recv_timeout(LOGIN_TIMEOUT) {
        Ok(out) => {
            let _ = child.wait();
            out
        }
        Err(_) => {
            // 超时只杀直接子进程;登录 shell 自己派生的子进程通常随会话结束
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    };
    let mut dirs = parse_login_path(&out)?;
    dirs.retain(|d| d.is_dir());
    (!dirs.is_empty()).then_some(dirs)
}

#[cfg(not(unix))]
fn sample_login_path() -> Option<Vec<PathBuf>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_last_path_line_and_dedups() {
        let out = "HOME=/tmp\nPATH=/a:/b:/a\n";
        let dirs = parse_login_path(out).unwrap();
        assert_eq!(
            dirs,
            vec![PathBuf::from("/a"), PathBuf::from("/b")],
            "取最后一处 PATH= 并去重保序"
        );
    }

    #[test]
    fn ignores_output_without_path() {
        assert!(parse_login_path("noise\n").is_none());
    }

    #[test]
    fn expands_tilde_and_vars() {
        let home = home_dir();
        assert_eq!(expand("~/bin").unwrap(), home.join("bin"));
        // 未定义变量原样保留,不做静默丢弃
        let raw = "$__LOGVIEW_TEST_UNDEFINED__/bin";
        assert_eq!(expand(raw).unwrap(), PathBuf::from(raw));
    }

    #[cfg(unix)]
    #[test]
    fn finds_executable_in_search_order() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "logview-program-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let first = root.join("first");
        let second = root.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let exe = second.join("demo-cmd");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        // 非可执行文件不能被命中
        let plain = first.join("demo-cmd");
        std::fs::write(&plain, "x").unwrap();
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644)).unwrap();

        let dirs = vec![first.clone(), second.clone()];
        assert_eq!(find_in("demo-cmd", &dirs), Some(exe));
        assert_eq!(find_in("missing", &dirs), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn path_with_separator_is_not_searched() {
        assert_eq!(
            resolve("/nonexistent/demo"),
            Some(PathBuf::from("/nonexistent/demo"))
        );
    }
}
