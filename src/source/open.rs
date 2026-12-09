// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 四种源的打开、元信息与增量读取

use super::*;

pub fn open(p: &SourceParams, ask: ConnAsk<'_>) -> Result<Opened, String> {
    match p {
        SourceParams::Local { path } => {
            if !std::path::Path::new(path).is_file() {
                return Err(i18n::tf(
                    "error.file.not_regular",
                    &[("path", path.to_string())],
                ));
            }
            Ok(Opened::Local {
                path: PathBuf::from(path),
            })
        }
        SourceParams::Ssh {
            host,
            port,
            user,
            auth,
            proxy,
            path,
        } => {
            let target = SshTarget::new(host.clone(), *port, user.clone(), auth.clone())
                .with_proxy(proxy.clone());
            let sess = session::acquire(&target, ask)?;
            Ok(Opened::Ssh {
                sess,
                path: path.clone(),
            })
        }
        SourceParams::Command { .. } => Err("命令源需通过 open_command 打开".into()),
        SourceParams::Http { url, .. } => {
            let mut v = validate_url(url)?;
            let auth = build_http_auth(p)?;
            let mut client = http_client(&v)?;
            let resp = http_get(&mut client, &mut v, Some("bytes=0-0"), auth.as_ref())?;
            let status = resp.status();
            if status == reqwest::StatusCode::PARTIAL_CONTENT {
                let total =
                    parse_content_range_total(resp.headers().get(reqwest::header::CONTENT_RANGE));
                return Ok(Opened::Http {
                    v,
                    supports_range: true,
                    total,
                    auth,
                });
            }
            if status.is_success() {
                let total = resp.content_length();
                return Ok(Opened::Http {
                    v,
                    supports_range: false,
                    total,
                    auth,
                });
            }
            // 401/403 标记为认证失败,由界面弹出连接表单让用户重填凭据
            if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
            {
                return Err(i18n::tf(
                    "error.http.auth_status",
                    &[("status", status.to_string())],
                ));
            }
            Err(i18n::tf(
                "status.http_status",
                &[("status", status.to_string())],
            ))
        }
    }
}
pub fn meta(o: &mut Opened) -> Result<SourceMeta, String> {
    match o {
        Opened::Local { path } => {
            let m = std::fs::metadata(path)
                .map_err(|e| i18n::tf("error.stat", &[("e", e.to_string())]))?;
            Ok(SourceMeta {
                size: m.len(),
                supports_range: true,
            })
        }
        Opened::Ssh { sess, path, .. } => {
            let size = sess.stat(path)?;
            Ok(SourceMeta {
                size,
                supports_range: true,
            })
        }
        Opened::Http {
            total,
            supports_range,
            ..
        } => Ok(SourceMeta {
            size: total.unwrap_or(0),
            supports_range: *supports_range,
        }),
        Opened::Stream(_) => Err("命令流不支持大小/随机读取".into()),
    }
}
/// 读取 [off, off+max) 字节,返回 (数据, 文件总大小)
pub fn read_at(o: &mut Opened, off: u64, max: usize) -> Result<(Vec<u8>, u64), String> {
    match o {
        Opened::Local { path } => {
            let total = std::fs::metadata(path.as_path())
                .map_err(|e| i18n::tf("error.stat", &[("e", e.to_string())]))?
                .len();
            if off >= total {
                return Ok((Vec::new(), total));
            }
            let mut f = std::fs::File::open(path.as_path())
                .map_err(|e| i18n::tf("error.open", &[("e", e.to_string())]))?;
            f.seek(SeekFrom::Start(off))
                .map_err(|e| i18n::tf("error.seek", &[("e", e.to_string())]))?;
            let want = ((total - off) as usize).min(max);
            let mut buf = vec![0u8; want];
            let mut got = 0;
            while got < want {
                let n = f
                    .read(&mut buf[got..])
                    .map_err(|e| i18n::tf("error.read", &[("e", e.to_string())]))?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            buf.truncate(got);
            Ok((buf, total))
        }
        Opened::Ssh { sess, path, .. } => sess.read_at(path, off, max),
        Opened::Http {
            v,
            supports_range,
            auth,
            ..
        } => {
            let mut client = http_client(v)?;
            let range = if *supports_range {
                Some(format!("bytes={off}-"))
            } else {
                None
            };
            let resp = http_get(&mut client, v, range.as_deref(), auth.as_ref())?;
            let status = resp.status();
            if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
                return Err(format!("HTTP {status}"));
            }
            let total = total_from_headers(&resp, v).unwrap_or(0);
            if *supports_range && status.is_success() && off > 0 {
                return Err("服务器忽略 Range 请求,无法增量读取".into());
            }
            let mut buf = Vec::new();
            use std::io::Read;
            let mut limited = resp.take(max as u64);
            limited
                .read_to_end(&mut buf)
                .map_err(|e| i18n::tf("error.http.read", &[("e", e.to_string())]))?;
            drop(limited);
            Ok((buf, total))
        }
        Opened::Stream(_) => Err("命令流不支持随机读取".into()),
    }
}
