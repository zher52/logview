// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行内时间戳解析:多格式自动识别、缺日期/缺时区按锚点补齐、无时间戳行继承上一条
//!
//! 合并视图的排序键来自这里,所以规则必须确定:
//! - 只在行首一小段内找时间(日志的时间几乎总在开头,避免误命中正文里的数字)
//! - 识别成功即采用该行的原文时间;识别不到则继承同源上一条时间戳(再不行才用
//!   锚点时间),并用 `est` 标记为推算值,供展示与合并区分
//! - 没有日期的时间(HH:MM:SS / syslog)按锚点日期补齐;跨午夜/跨年时向前滚动一天/一年

use chrono::{Datelike, NaiveDate};

/// 只在行首这么多字符内找时间戳
const WINDOW_CHARS: usize = 96;
/// 判定「日期缺省」时允许向前滚动的半天阈值(毫秒)
const ROLLOVER_MS: i64 = 12 * 3600 * 1000;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// 一次解析结果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// Unix 毫秒(已按解析到的时区换算到 UTC)
    pub ms: i64,
    /// 原文是否带日期(HH:MM:SS 这类只带时刻的为 false)
    pub has_date: bool,
    /// 原文是否带时区
    pub has_tz: bool,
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

/// 每行时间戳的推导状态(每个日志源一份)
pub struct Stamper {
    /// 缺日期时用的基准日期(本地文件取 mtime,实时源取打开时刻)
    anchor: NaiveDate,
    /// 缺时区时假定的本地偏移(秒)
    offset: i32,
    /// 同源上一条已知时间戳
    prev: Option<i64>,
    /// 完全没有可继承值时的兜底(锚点时刻;历史加载也不会是 None)
    fallback: Option<i64>,
}

impl Stamper {
    pub fn new(anchor_ms: Option<i64>, offset_secs: i32) -> Self {
        let anchor_ms = anchor_ms.filter(|v| *v > 0);
        let anchor = anchor_ms
            .map(|ms| local_date(ms, offset_secs))
            .unwrap_or_else(|| local_date(now_ms(), offset_secs));
        Self {
            anchor,
            offset: offset_secs,
            prev: None,
            fallback: anchor_ms,
        }
    }

    /// 重新定位(历史加载 / 跳到末尾后,不能沿用旧序列的时间)
    pub fn reset(&mut self, anchor_ms: Option<i64>) {
        self.prev = None;
        if let Some(ms) = anchor_ms.filter(|v| *v > 0) {
            self.anchor = local_date(ms, self.offset);
            self.fallback = Some(ms);
        }
    }

    /// 设置「无继承值时的兜底时间」(实时批次用接收时间,历史加载不传)
    pub fn set_fallback(&mut self, ms: Option<i64>) {
        self.fallback = ms.filter(|v| *v > 0);
    }

    /// 给一行取时间:返回 `(Unix 毫秒, 是否为推算值)`
    ///
    /// 原文有可识别时间 → 精确值;否则继承同源上一条 → 兜底 → None
    pub fn stamp(&mut self, text: &str) -> Option<(i64, bool)> {
        if let Some(p) = self.parse(text) {
            self.prev = Some(p.ms);
            return Some((p.ms, false));
        }
        let inherited = self.prev.or(self.fallback);
        if let Some(ms) = inherited {
            self.prev = Some(ms);
        }
        inherited.map(|ms| (ms, true))
    }

    fn parse(&self, text: &str) -> Option<Parsed> {
        let head = head_of(text);
        // 时间通常在第 0 位,或被 JSON 键 / 方括号等前缀包着:在行首窗口内找
        // 「数字或月份首字母」且处于词边界的起点,按位置从前往后试
        let bytes = head.as_bytes();
        for s in 0..bytes.len() {
            let c = bytes[s];
            let candidate = c.is_ascii_digit()
                || matches!(c, b'J' | b'F' | b'M' | b'A' | b'S' | b'O' | b'N' | b'D');
            if !candidate {
                continue;
            }
            if s > 0 && !is_boundary(bytes[s - 1]) {
                continue;
            }
            if let Some(p) = self.parse_at(head, s) {
                return Some(p);
            }
        }
        None
    }

    fn parse_at(&self, text: &str, s: usize) -> Option<Parsed> {
        self.iso(text, s)
            .or_else(|| self.ymd_slash(text, s))
            .or_else(|| self.clf(text, s))
            .or_else(|| self.syslog(text, s))
            .or_else(|| self.time_only(text, s))
    }

    /// `YYYY-MM-DD[T ]HH:MM:SS[.mmm][Z|±HH:MM]`
    fn iso(&self, t: &str, s: usize) -> Option<Parsed> {
        let (y, mo, d) = ymd_dash(t, s)?;
        let sep = *t.as_bytes().get(s + 10)?;
        if sep != b'T' && sep != b't' && sep != b' ' {
            return None;
        }
        self.with_date(t, s + 11, y, mo, d)
    }

    /// `YYYY/MM/DD HH:MM:SS[.mmm]`
    fn ymd_slash(&self, t: &str, s: usize) -> Option<Parsed> {
        let b = t.as_bytes();
        let y = digit(b, s, 4)?;
        if *b.get(s + 4)? != b'/' {
            return None;
        }
        let mo = digit(b, s + 5, 2)? as u32;
        if *b.get(s + 7)? != b'/' {
            return None;
        }
        let d = digit(b, s + 8, 2)? as u32;
        if *b.get(s + 10)? != b' ' {
            return None;
        }
        self.with_date(t, s + 11, y, mo, d)
    }

    /// 常见访问日志:`25/Nov/2026:09:30:01 +0800`
    fn clf(&self, t: &str, s: usize) -> Option<Parsed> {
        let b = t.as_bytes();
        let d = digit(b, s, 2)? as u32;
        if *b.get(s + 2)? != b'/' {
            return None;
        }
        let mo = month_name(t.get(s + 3..s + 6)?)?;
        if *b.get(s + 6)? != b'/' {
            return None;
        }
        let y = digit(b, s + 7, 4)?;
        if *b.get(s + 11)? != b':' {
            return None;
        }
        let (h, mi, sec, nano, next) = hms(t, s + 12)?;
        let (off, has_tz, _) = offset_at(t, next);
        let ms = to_ms(y, mo, d, h, mi, sec, nano, off.unwrap_or(self.offset))?;
        Some(Parsed {
            ms,
            has_date: true,
            has_tz,
        })
    }

    /// syslog:`Nov 25 09:30:01`(年份按锚点补齐)
    fn syslog(&self, t: &str, s: usize) -> Option<Parsed> {
        let b = t.as_bytes();
        let mo = month_name(t.get(s..s + 3)?)?;
        if *b.get(s + 3)? != b' ' {
            return None;
        }
        // 日期可能右对齐补空格:`Nov  5`
        let mut p = s + 4;
        while *b.get(p)? == b' ' {
            p += 1;
        }
        let d = (digit(b, p, 2).or_else(|| digit(b, p, 1))?) as u32;
        p += if b.get(p + 1).is_some_and(|c| c.is_ascii_digit()) {
            2
        } else {
            1
        };
        if *b.get(p)? != b' ' {
            return None;
        }
        let (h, mi, sec, nano, _) = hms(t, p + 1)?;
        let mut ms = to_ms(self.anchor.year(), mo, d, h, mi, sec, nano, self.offset)?;
        // 没有年份:锚点日期之后一天以上的,视为去年 12 月
        let anchor_start = to_ms(
            self.anchor.year(),
            self.anchor.month(),
            self.anchor.day(),
            0,
            0,
            0,
            0,
            self.offset,
        )?;
        if ms > anchor_start + DAY_MS {
            if let Some(prev_year) =
                to_ms(self.anchor.year() - 1, mo, d, h, mi, sec, nano, self.offset)
            {
                ms = prev_year;
            }
        }
        let ms = self.roll_forward(ms);
        Some(Parsed {
            ms,
            has_date: true,
            has_tz: false,
        })
    }

    /// 只有时刻:`09:30:01.123`(日期按锚点补齐)
    fn time_only(&self, t: &str, s: usize) -> Option<Parsed> {
        // `dur=12:34:56`、`1.2.3.4:80` 这类不是时间:前一个字符是 = . : / 时不算
        if s > 0 && matches!(t.as_bytes()[s - 1], b'=' | b'.' | b':' | b'/' | b'+' | b'-') {
            return None;
        }
        let (h, mi, sec, nano, next) = hms(t, s)?;
        // 时刻后面紧跟数字/冒号说明是别的结构(如 1:2:3:4),不认
        if t.as_bytes()
            .get(next)
            .is_some_and(|c| c.is_ascii_digit() || *c == b':')
        {
            return None;
        }
        let ms = to_ms(
            self.anchor.year(),
            self.anchor.month(),
            self.anchor.day(),
            h,
            mi,
            sec,
            nano,
            self.offset,
        )?;
        let ms = self.roll_forward(ms);
        Some(Parsed {
            ms,
            has_date: false,
            has_tz: false,
        })
    }

    /// `HH:MM:SS[.mmm]` 之后可带时区
    fn with_date(&self, t: &str, p: usize, y: i32, mo: u32, d: u32) -> Option<Parsed> {
        let (h, mi, sec, nano, next) = hms(t, p)?;
        let (off, has_tz, _) = offset_at(t, next);
        let ms = to_ms(y, mo, d, h, mi, sec, nano, off.unwrap_or(self.offset))?;
        Some(Parsed {
            ms,
            has_date: true,
            has_tz,
        })
    }

    /// 跨午夜:同源下一条比上一条早半天以上,按次日处理
    fn roll_forward(&self, mut ms: i64) -> i64 {
        if let Some(prev) = self.prev {
            while ms < prev - ROLLOVER_MS {
                ms += DAY_MS;
            }
        }
        ms
    }
}

/// 当前本地时间(Unix 毫秒)
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 行首窗口(按字符截,避免切开 UTF-8)
/// 解析时间过滤的输入
///
/// - 空 → `Ok(None)`(该侧不限)
/// - `HH:MM[:SS[.mmm]]` → 按参考时刻的本地日期补齐
/// - `YYYY-MM-DD` → 起点取 00:00:00.000;`end = true` 时取 23:59:59.999
/// - `YYYY-MM-DD HH:MM[:SS]` / ISO8601 → 原文时间
pub fn parse_bound(
    text: &str,
    ref_ms: i64,
    offset_secs: i32,
    end: bool,
) -> Result<Option<i64>, ()> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if let Ok(d) = NaiveDate::parse_from_str(t, "%Y-%m-%d") {
        let ms = to_ms(d.year(), d.month(), d.day(), 0, 0, 0, 0, offset_secs).ok_or(())?;
        return Ok(Some(if end { ms + 86_399_999 } else { ms }));
    }
    // `09:30` / `2026-11-25 09:30` 这类缺秒的输入补上秒再交给行内解析
    let norm = if t.matches(':').count() == 1 {
        format!("{t}:00")
    } else {
        t.to_string()
    };
    let st = Stamper::new(Some(ref_ms), offset_secs);
    st.parse(norm.trim()).map(|p| Some(p.ms)).ok_or(())
}

fn head_of(text: &str) -> &str {
    match text.char_indices().nth(WINDOW_CHARS) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

fn is_boundary(c: u8) -> bool {
    !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

#[allow(clippy::too_many_arguments)]
fn to_ms(
    y: i32,
    mo: u32,
    d: u32,
    h: u32,
    mi: u32,
    s: u32,
    nano: u32,
    offset_secs: i32,
) -> Option<i64> {
    let date = NaiveDate::from_ymd_opt(y, mo, d)?;
    let local = date.and_hms_nano_opt(h, mi, s, nano)?;
    Some(local.and_utc().timestamp_millis() - offset_secs as i64 * 1000)
}

/// 固定宽度十进制数
fn digit(b: &[u8], s: usize, n: usize) -> Option<i32> {
    let mut v = 0i32;
    for i in 0..n {
        let c = *b.get(s + i)?;
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + (c - b'0') as i32;
    }
    Some(v)
}

fn ymd_dash(t: &str, s: usize) -> Option<(i32, u32, u32)> {
    let b = t.as_bytes();
    let y = digit(b, s, 4)?;
    if *b.get(s + 4)? != b'-' {
        return None;
    }
    let mo = digit(b, s + 5, 2)? as u32;
    if *b.get(s + 7)? != b'-' {
        return None;
    }
    let d = digit(b, s + 8, 2)? as u32;
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, mo, d))
}

/// `HH:MM:SS[.,]fraction`;返回 (时, 分, 秒, 纳秒, 结束位置)
fn hms(t: &str, s: usize) -> Option<(u32, u32, u32, u32, usize)> {
    let b = t.as_bytes();
    let h = digit(b, s, 2)?;
    if *b.get(s + 2)? != b':' {
        return None;
    }
    let mi = digit(b, s + 3, 2)?;
    if *b.get(s + 5)? != b':' {
        return None;
    }
    let sec = digit(b, s + 6, 2)?;
    if !(0..=23).contains(&h) || !(0..=59).contains(&mi) || !(0..=60).contains(&sec) {
        return None;
    }
    let mut p = s + 8;
    let mut nano = 0u32;
    if b.get(p).is_some_and(|c| *c == b'.' || *c == b',') {
        let mut q = p + 1;
        let mut scale = 100_000_000u32;
        let mut any = false;
        while let Some(c) = b.get(q) {
            if !c.is_ascii_digit() {
                break;
            }
            any = true;
            if scale > 0 {
                nano += (c - b'0') as u32 * scale;
                scale /= 10;
            }
            q += 1;
        }
        if any {
            p = q;
        }
    }
    Some((h as u32, mi as u32, sec as u32, nano, p))
}

/// 时区后缀:`Z` / `+HH:MM` / `+HHMM` / `+HH`;返回 (偏移秒, 是否带时区, 结束位置)
fn offset_at(t: &str, p: usize) -> (Option<i32>, bool, usize) {
    let b = t.as_bytes();
    match b.get(p) {
        Some(b'Z') | Some(b'z') => (Some(0), true, p + 1),
        Some(c @ (b'+' | b'-')) => {
            let sign = if *c == b'-' { -1 } else { 1 };
            let Some(h) = digit(b, p + 1, 2) else {
                return (None, false, p);
            };
            let mut q = p + 3;
            let mut mi = 0;
            if b.get(q) == Some(&b':') {
                if let Some(v) = digit(b, q + 1, 2) {
                    mi = v;
                    q += 3;
                }
            } else if let Some(v) = digit(b, q, 2) {
                mi = v;
                q += 2;
            }
            if h > 14 || mi > 59 {
                return (None, false, p);
            }
            (Some(sign * (h * 3600 + mi * 60)), true, q)
        }
        _ => (None, false, p),
    }
}

fn month_name(s: &str) -> Option<u32> {
    const MONTHS: [&[u8; 3]; 12] = [
        b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov",
        b"dec",
    ];
    let b = s.as_bytes();
    if b.len() < 3 {
        return None;
    }
    let m = b[..3]
        .iter()
        .map(|c| c.to_ascii_lowercase())
        .collect::<Vec<u8>>();
    MONTHS
        .iter()
        .position(|c| c.as_slice() == m.as_slice())
        .map(|i| i as u32 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CST: i32 = 8 * 3600;

    fn stamp_of(text: &str, anchor: &str) -> Option<(i64, bool)> {
        let d = NaiveDate::parse_from_str(anchor, "%Y-%m-%d").unwrap();
        let anchor_ms = d
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
            - CST as i64 * 1000;
        let mut st = Stamper::new(Some(anchor_ms), CST);
        st.stamp(text)
    }

    fn iso_ms(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn parses_iso8601_utc_with_millis() {
        let (ms, est) = stamp_of("2026-11-25T09:30:01.123Z INFO server started", "2026-11-25")
            .expect("should parse");
        assert_eq!(ms, iso_ms("2026-11-25T09:30:01.123Z"));
        assert!(!est);
    }

    #[test]
    fn parses_iso_with_space_and_comma_and_local_offset() {
        // 无时区 → 按本地(CST)解释
        let (ms, _) = stamp_of("2026-11-25 09:30:01,500 INFO x", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01.500Z"));
        // 带 +08:00 → 原样换算
        let (ms, _) = stamp_of("2026-11-25T09:30:01.123+08:00 WARN y", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01.123Z"));
    }

    #[test]
    fn parses_json_embedded_timestamp() {
        let (ms, _) = stamp_of(
            r#"{"level":"error","ts":"2026-11-25T09:30:02.5Z","msg":"x"}"#,
            "2026-11-25",
        )
        .unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T09:30:02.500Z"));
    }

    #[test]
    fn finds_timestamp_later_in_json_line() {
        let line = r#"{"level":"error","msg":"upstream timeout","trace":"abc","ts":"2026-11-25T09:30:02.250Z"}"#;
        let (ms, est) = stamp_of(line, "2026-11-25").unwrap();
        assert!(!est);
        assert_eq!(ms, iso_ms("2026-11-25T09:30:02.250Z"));
    }

    #[test]
    fn fills_date_from_anchor_for_time_only() {
        // 只带时刻:补锚点日期;输出可能是前一天,不应变成 1970 或当天零点
        let (ms, _) = stamp_of("[09:30:01] INFO health probe", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
    }

    #[test]
    fn rolls_midnight_forward() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let anchor_ms = d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis();
        let mut st = Stamper::new(Some(anchor_ms), 0);
        let (a, _) = st.stamp("23:59:59 last").unwrap();
        let (b, _) = st.stamp("00:00:01 first").unwrap();
        assert_eq!(b - a, 2000, "跨午夜应滚到次日");
        assert!(b > a);
    }

    #[test]
    fn parses_syslog_month_day() {
        let (ms, _) = stamp_of("Nov 25 09:30:01 host app: ready", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
        // 右对齐的一天:`Nov  5`
        let (ms, _) = stamp_of("Nov  5 09:30:01 host app: x", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-05T01:30:01Z"));
    }

    #[test]
    fn parses_clf_with_offset() {
        let (ms, _) = stamp_of(
            r#"10.0.0.1 - - [25/Nov/2026:09:30:01 +0800] "GET / HTTP/1.1" 200"#,
            "2026-11-25",
        )
        .unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
    }

    #[test]
    fn inherits_previous_and_marks_estimated() {
        let mut st = Stamper::new(Some(iso_ms("2026-11-24T00:00:00Z")), CST);
        let (first, est) = st.stamp("2026-11-25T09:30:01Z INFO a").unwrap();
        assert!(!est);
        // 续行没有时间:沿用上一条
        let (second, est) = st.stamp("  at com.example.Foo(Foo.java:42)").unwrap();
        assert_eq!(second, first);
        assert!(est);
        // 完全没有可继承的上下文时用兜底锚点
        let mut st = Stamper::new(Some(iso_ms("2026-11-24T00:00:00Z")), CST);
        let (ms, est) = st.stamp("plain text line").unwrap();
        assert!(est);
        assert_eq!(ms, iso_ms("2026-11-24T00:00:00Z"));
    }

    #[test]
    fn ignores_numbers_inside_words_and_durations() {
        // 识别不到时返回兜底锚点(est = true),不会误采正文里的数字
        let est = |t: &str| stamp_of(t, "2026-11-25").map(|(_, e)| e);
        assert_eq!(est("request done dur=12:34:56 code=200"), Some(true));
        assert_eq!(
            est("id=a9f3 method=GET path=/v1/users status=200"),
            Some(true)
        );
        // 行内较靠后的正常时刻仍可识别(带边界)
        let (ms, e) = stamp_of("app[12] started 09:30:01", "2026-11-25").unwrap();
        assert!(!e);
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
    }

    #[test]
    fn parses_time_filter_bounds() {
        let ref_ms = iso_ms("2026-11-25T03:00:00Z"); // 本地 11:00
        assert_eq!(parse_bound("", ref_ms, CST, false), Ok(None));
        // 只有时刻:补参考日期的本地日
        assert_eq!(
            parse_bound("09:30", ref_ms, CST, false),
            Ok(Some(iso_ms("2026-11-25T01:30:00Z")))
        );
        assert_eq!(
            parse_bound("09:30:01.250", ref_ms, CST, false),
            Ok(Some(iso_ms("2026-11-25T01:30:01.250Z")))
        );
        // 纯日期:终点取当天最后一毫秒
        assert_eq!(
            parse_bound("2026-11-25", ref_ms, CST, true),
            Ok(Some(iso_ms("2026-11-25T15:59:59.999Z")))
        );
        assert!(parse_bound("昨天下午", ref_ms, CST, false).is_err());
    }

    #[test]
    fn reset_drops_previous_chain() {
        let mut st = Stamper::new(Some(iso_ms("2026-11-24T00:00:00Z")), CST);
        let (a, _) = st.stamp("2026-11-25T09:30:01Z x").unwrap();
        st.reset(Some(iso_ms("2026-11-26T00:00:00Z")));
        let (b, est) = st.stamp("no timestamp here").unwrap();
        assert!(est);
        assert_ne!(b, a);
        assert_eq!(b, iso_ms("2026-11-26T00:00:00Z"));
    }
}
