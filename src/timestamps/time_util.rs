// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 本地时间与时间过滤输入的工具函数

use super::*;

/// 当前本地时间(Unix 毫秒)
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
/// 本地时区偏移(秒)。每批取一次即可,避免逐行查询时区(DST 切换也能跟上)
pub fn local_offset_secs() -> i32 {
    use chrono::Offset as _;
    chrono::Local::now().offset().fix().local_minus_utc()
}
/// 某个本地时刻所在的日期(用于给缺日期的时间戳选锚点)
pub fn local_date(ms: i64, offset_secs: i32) -> NaiveDate {
    let shifted = ms + offset_secs as i64 * 1000;
    chrono::DateTime::from_timestamp_millis(shifted)
        .map(|d| d.date_naive())
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap())
}
/// 解析时间过滤的输入
///
/// - 空 → `Ok(None)`(该侧不限)
/// - `HH:MM[:SS[.mmm]]` → 按参考时刻的本地日期补齐
/// - `YYYY-MM-DD` → 起点取 00:00:00.000;`end = true` 时取 23:59:59.999
/// - `YYYY-MM-DD HH:MM[:SS]` / ISO8601 → 原文时间
pub fn parse_bound(
    text: &str,
    engine: Arc<Engine>,
    ref_ms: i64,
    offset_secs: i32,
    end: bool,
) -> Result<Option<i64>, ()> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        let ms = d
            .and_hms_opt(0, 0, 0)
            .ok_or(())?
            .and_utc()
            .timestamp_millis()
            - offset_secs as i64 * 1000;
        return Ok(Some(if end { ms + 86_399_999 } else { ms }));
    }
    // `09:30` / `2026-11-25 09:30` 这类缺秒的输入补上秒再解析
    let norm = if t.matches(':').count() == 1 {
        format!("{t}:00")
    } else {
        t.to_string()
    };
    let st = Stamper::new(engine, Some(ref_ms), offset_secs);
    st.parse_span(norm.trim())
        .map(|(p, _)| Some(p.ms))
        .ok_or(())
}
/// 从匹配到的时间戳原文判断精度层级。只看「时分秒」部分:
/// 有小数分隔符(点/逗号)且后面跟数字 → 到毫秒;冒号数 2 → 到秒;1 → 到分;
/// 一个冒号都没有则只有日期。
pub(super) fn precision_of(matched: &str, has_date: bool) -> Precision {
    // 时间部分:从最后一个日期分隔符之后开始(避免把 `2026-11-25` 的 `-` 当成分隔)
    // 更简单可靠的做法:直接数整个匹配串里的冒号个数——
    //   0 个 → 没有时刻(只有日期)
    //   1 个 → 时:分
    //   2 个 → 时:分:秒
    // 再看是否有小数秒。
    let colons = matched.matches(':').count();
    if colons == 0 {
        return if has_date {
            Precision::Date
        } else {
            Precision::Minute
        };
    }
    if has_fraction_digits(matched) {
        return Precision::Fraction;
    }
    if colons >= 2 {
        Precision::Second
    } else {
        // 一个冒号 = 时:分(缺秒)
        Precision::Minute
    }
}
/// 时间部分里是否跟着小数秒(点或逗号后接数字)
pub(super) fn has_fraction_digits(time_part: &str) -> bool {
    let bytes = time_part.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if (*b == b'.' || *b == b',') && bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}
/// 行首窗口(按字符截,避免切开 UTF-8)
pub(super) fn head_of_line(text: &str) -> &str {
    match text.char_indices().nth(WINDOW_CHARS) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}
pub(super) fn is_boundary(c: u8) -> bool {
    !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
/// 把「数字之间的逗号」换成点号(毫秒分隔符兼容);没有可替换的返回 None
pub(super) fn comma_to_dot(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let i = b.iter().position(|c| *c == b',' && b.get(1).is_some())?;
    if i > 0 && b[i - 1].is_ascii_digit() && b.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..i]);
        out.push('.');
        out.push_str(&text[i + 1..]);
        Some(out)
    } else {
        None
    }
}
pub(super) fn is_month_initial(c: u8) -> bool {
    matches!(c, b'J' | b'F' | b'M' | b'A' | b'S' | b'O' | b'N' | b'D')
}
/// 匹配结束后允许的内容:分隔符/行尾;紧跟数字或未消费的时区偏移都判为可疑
pub(super) fn rest_ok(rest: &str) -> bool {
    let Some(c) = rest.chars().next() else {
        return true;
    };
    if c.is_alphanumeric() || c == ':' || c == '.' || c == ',' {
        return false;
    }
    // 形如 " +0800" / "-08:00" 的偏移没被格式串消费,说明格式少写了 %z
    let t = rest.trim_start();
    let mut ch = t.chars();
    if matches!(ch.next(), Some('+' | '-')) {
        let two: String = ch.take(2).collect();
        if two.len() == 2 && two.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
    }
    true
}
