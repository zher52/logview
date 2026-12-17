// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 逐行时间戳推导:原文优先、继承同源上一条、锚点兜底

use super::*;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;

/// 按格式串解析出的字段(对应 chrono `Parsed` 的子集;槽位见 [`Fields`])
///
/// 分词由 [`tokenize`] 完成,这里按同一序列消费匹配文本:数值项取指定位数、
/// 固定项查表/读时区。校验范围与 chrono 一致(月 1..=12、秒 0..=60 等)。
#[derive(Default)]
struct Fields {
    year: Option<i64>,
    century: Option<i64>,
    year2: Option<i64>,
    month: Option<i64>,
    day: Option<i64>,
    /// chrono `Parsed` 的 hour 分解:div(AM=0/PM=1)+mod(0..=11)
    hour_div_12: Option<i64>,
    hour_mod_12: Option<i64>,
    minute: Option<i64>,
    second: Option<i64>,
    nanos: Option<i64>,
    /// 时区偏移(秒)
    offset: Option<i64>,
}

impl Fields {
    fn set_num(&mut self, kind: Num, digits: &str) -> Option<()> {
        let v: i64 = digits.parse().ok()?;
        match kind {
            Num::Year => self.year = Some(v),
            Num::IsoYear | Num::Timestamp | Num::Ignore => {}
            Num::Century => self.century = Some(v),
            Num::Year2 => self.year2 = Some(v),
            Num::Month => self.month = (1..=12).contains(&v).then_some(v),
            Num::Day => self.day = (1..=31).contains(&v).then_some(v),
            Num::Ordinal => {}
            Num::Hour => {
                if !(0..=23).contains(&v) {
                    return None;
                }
                // chrono set_hour:分解为 div/mod,后者会被 %p 覆盖
                self.hour_div_12 = Some(v / 12);
                self.hour_mod_12 = Some(v % 12);
            }
            Num::Hour12 => {
                if !(1..=12).contains(&v) {
                    return None;
                }
                self.hour_mod_12 = Some(v % 12);
            }
            Num::Minute => self.minute = (0..=59).contains(&v).then_some(v),
            Num::Second => self.second = (0..=60).contains(&v).then_some(v),
            Num::Nanos => self.nanos = Some(scale_fraction(v, digits.len())),
        }
        Some(())
    }
    /// 固定项解析;返回消费后的剩余文本
    fn set_fix<'a>(&mut self, kind: Fix, rest: &'a str) -> Option<&'a str> {
        match kind {
            Fix::MonthShort | Fix::MonthLong => {
                let (name, r) = take_alpha(rest, if kind == Fix::MonthShort { 3 } else { 9 })?;
                self.month = Some(month_from_name(name, kind == Fix::MonthShort)?);
                Some(r)
            }
            Fix::WeekdayShort | Fix::WeekdayLong => {
                let (_, r) = take_alpha(rest, if kind == Fix::WeekdayShort { 3 } else { 9 })?;
                Some(r)
            }
            Fix::AmPmLower | Fix::AmPmUpper => {
                // 正则已保证 `[AaPp][Mm]`
                self.hour_div_12 = Some(if rest.starts_with('p') || rest.starts_with('P') {
                    1
                } else {
                    0
                });
                rest.get(2..)
            }
            Fix::FracAuto | Fix::Frac3 | Fix::Frac6 | Fix::Frac9 => {
                // 分隔符可有点/逗号(chrono 只认点号,这里原生兼容逗号毫秒)
                let rest = rest
                    .strip_prefix(['.', ','])
                    .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
                    .unwrap_or(rest);
                let n = rest.chars().take_while(|c| c.is_ascii_digit()).count();
                let (digits, r) = rest.split_at(n);
                if digits.is_empty() {
                    return None;
                }
                let v: i64 = digits.parse().ok()?;
                self.nanos = Some(scale_fraction(v, digits.len()));
                Some(r)
            }
            Fix::Tz | Fix::TzColon => {
                let b = rest.as_bytes();
                let sign = match b.first()? {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                let hh: i64 = rest.get(1..3)?.parse().ok()?;
                let mut i = 3;
                if kind == Fix::TzColon {
                    if b.get(3) != Some(&b':') {
                        return None;
                    }
                    i = 4;
                } else if b.get(3) == Some(&b':') {
                    i = 4;
                }
                let mm: i64 = rest.get(i..i + 2)?.parse().ok()?;
                self.offset = Some(sign * (hh * 3600 + mm * 60));
                Some(&rest[i + 2..])
            }
        }
    }
}

/// 小数秒补齐到纳秒:`123`(3 位)→ 123_000_000
fn scale_fraction(v: i64, digits: usize) -> i64 {
    v * 10i64.pow((9 - digits.min(9)) as u32)
}

/// 取一段 ASCII 字母(上限 max;不足即失败)
fn take_alpha(rest: &str, max: usize) -> Option<(&str, &str)> {
    let n = rest.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    if n < 3 {
        return None;
    }
    let n = n.min(max);
    Some((&rest[..n], &rest[n..]))
}

/// 月份名 → 1..=12(chrono 无 locale 即英文,大小写不敏感;`%B` 也可读 3 位缩写)
fn month_from_name(name: &str, short_only: bool) -> Option<i64> {
    const SHORT: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    const LONG: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let lower = name.to_ascii_lowercase();
    if let Some(i) = SHORT.iter().position(|m| *m == lower) {
        return Some(i as i64 + 1);
    }
    if !short_only {
        if let Some(i) = LONG.iter().position(|m| *m == lower) {
            return Some(i as i64 + 1);
        }
    }
    None
}

/// 按分词序列消费文本,提取字段。字面量精确匹配、空白跳过、数值按指定位数
fn parse_fields(text: &str, items: &[Item]) -> Option<Fields> {
    let mut f = Fields::default();
    let mut rest = text;
    for item in items {
        match item {
            Item::Literal(lit) => rest = rest.strip_prefix(lit.as_str())?,
            Item::Space => rest = rest.trim_start(),
            Item::Num(kind, space) => {
                if *space {
                    rest = rest.trim_start();
                }
                let signed = matches!(kind, Num::IsoYear | Num::Timestamp);
                let max = match kind {
                    Num::Year => 4,
                    Num::Ordinal => 3,
                    Num::Nanos => 9,
                    Num::Timestamp => 19,
                    Num::IsoYear => rest.len(),
                    _ => 2,
                };
                let b = rest.as_bytes();
                let mut i = 0;
                if signed && matches!(b.first(), Some(b'+') | Some(b'-')) {
                    i = 1;
                }
                let start = i;
                while i < b.len() && i - start < max && b[i].is_ascii_digit() {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let (digits, r) = rest.split_at(i);
                f.set_num(*kind, digits)?;
                rest = r;
            }
            Item::Fix(kind) => rest = f.set_fix(*kind, rest)?,
        }
    }
    Some(f)
}

/// 时间戳推导状态(每个日志源一份)
#[derive(Clone)]
pub struct Stamper {
    engine: Arc<Engine>,
    /// 缺日期时用的基准日期(本地文件取 mtime,实时源取打开时刻)
    anchor: Date,
    /// 缺时区时假定的本地偏移(秒)
    offset: i32,
    /// 同源上一条已知时间戳
    prev: Option<i64>,
    /// 完全没有可继承值时的兜底(锚点时刻)
    fallback: Option<i64>,
    /// 是否允许按锚点推算缺年/缺日期(见 `Settings::infer_dates`)。
    /// 关闭时:原文没有年份或日期的行解析失败 → 该行无时间,不编造。
    infer_dates: bool,
}
impl Stamper {
    pub fn new(engine: Arc<Engine>, anchor_ms: Option<i64>, offset_secs: i32) -> Self {
        let anchor_ms = anchor_ms.filter(|v| *v > 0);
        let anchor = anchor_ms
            .map(|ms| local_date(ms, offset_secs))
            .unwrap_or_else(|| local_date(now_ms(), offset_secs));
        Self {
            engine,
            anchor,
            offset: offset_secs,
            prev: None,
            fallback: anchor_ms,
            infer_dates: true,
        }
    }
    /// 关闭日期推算(缺年/缺日期不再用锚点补齐);链式写法便于构造处使用
    pub fn without_date_inference(mut self) -> Self {
        self.infer_dates = false;
        self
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
    /// 给一行取时间:返回 `(Unix 毫秒, 是否为推算值)`(生产路径走 `stamp_end`)
    ///
    /// 原文有可识别时间 → 精确值;否则继承同源上一条 → 兜底 → None
    #[cfg(test)]
    pub fn stamp(&mut self, text: &str) -> Option<(i64, bool)> {
        if let Some((p, _)) = self.parse_span(text) {
            self.prev = Some(p.ms);
            return Some((p.ms, false));
        }
        let inherited = self.prev.or(self.fallback);
        if let Some(ms) = inherited {
            self.prev = Some(ms);
        }
        inherited.map(|ms| (ms, true))
    }
    /// 给一行取时间并给出时间戳原文的结束偏移(表格视图剥离前缀用)
    ///
    /// 返回 `(Unix 毫秒, 是否为推算值, 时间戳结束字节偏移)`;
    /// 推算值与完全无时间时偏移为 [`TS_END_NONE`](不剥离)。
    pub fn stamp_end(&mut self, text: &str) -> Stamp {
        if let Some((p, end)) = self.parse_span(text) {
            self.prev = Some(p.ms);
            return Stamp {
                ms: p.ms,
                est: false,
                end: end as u32,
                precision: p.precision,
                fact: p.fact,
            };
        }
        let inherited = self.prev.or(self.fallback);
        if let Some(ms) = inherited {
            self.prev = Some(ms);
        }
        match inherited {
            // 推算值:没有原文时间戳,精度按继承链上升(用上一行的层级即可)
            Some(ms) => Stamp {
                ms,
                est: true,
                end: TS_END_NONE,
                precision: Precision::Fraction,
                fact: FactParts::none(),
            },
            None => Stamp {
                ms: crate::lines::NONE_TS,
                est: false,
                end: TS_END_NONE,
                precision: Precision::Fraction,
                fact: FactParts::none(),
            },
        }
    }
    /// 行内时间戳解析:返回 `(解析结果, 结束字节偏移)`(偏移相对整行)
    pub(super) fn parse_span(&self, text: &str) -> Option<(Parsed, usize)> {
        if self.engine.is_empty() {
            return None;
        }
        let head = head_of_line(text);
        let bytes = head.as_bytes();
        for s in 0..bytes.len() {
            let c = bytes[s];
            let candidate = c.is_ascii_digit() || is_month_initial(c);
            if !candidate {
                continue;
            }
            if s > 0 {
                let prev = bytes[s - 1];
                // 词边界;`dur=12:34:56`、`1.2.3.4:80` 这类不是时间
                if !is_boundary(prev) || matches!(prev, b'=' | b'.' | b':' | b'/' | b'+' | b'-') {
                    continue;
                }
            }
            for f in &self.engine.formats {
                if let Some((p, end)) = self.parse_one(&head[s..], f) {
                    return Some((p, s + end));
                }
            }
        }
        None
    }
    fn parse_one(&self, sub: &str, f: &CompiledFormat) -> Option<(Parsed, usize)> {
        let m = f.re.find(sub)?;
        if !rest_ok(&sub[m.end()..]) {
            return None;
        }
        let mut c = parse_fields(m.as_str(), &f.items)?;
        // syslog 这类没有年份:用锚点年份补齐(之后按「不晚于锚点太多」回退一年)
        // 缺年份(syslog 类):按锚点补当年。关闭日期推算时视为解析失败
        // (无从得知年份,编造会让人误信时间)
        let year_from_anchor = c.year.is_none() && c.month.is_some() && c.day.is_some();
        if year_from_anchor {
            if !self.infer_dates {
                return None;
            }
            c.year = Some(self.anchor.year() as i64);
        }
        let has_date = c.year.is_some() && c.month.is_some() && c.day.is_some();
        // 精度按「匹配到的原文」判定,而不是格式串:同一条格式(如 `%H:%M:%S%.f`)
        // 可能匹配到带/不带毫秒的两种原文,按原文才准确。
        let precision = precision_of(m.as_str(), has_date);
        // 各段来源:原文匹配文本里没有的段就是推算补的。注意 `has_date` 是补齐
        // 之后的结果,不能用来判断"原文是否有日期",所以这里看 year_from_anchor。
        let fact = {
            let mut f = FactParts::default();
            if !year_from_anchor {
                f.insert(FactParts::YEAR);
            }
            // 月日:原文里有日期(即使年份是补的,syslog 的 `Aug 17` 月日是原文)
            if c.month.is_some() && c.day.is_some() && (year_from_anchor || has_date) {
                f.insert(FactParts::MONTH_DAY);
            }
            if precision != Precision::Date {
                f.insert(FactParts::TIME);
            }
            if precision == Precision::Fraction {
                f.insert(FactParts::FRACTION);
            }
            f
        };
        // 时刻合成(对齐 chrono `to_naive_time`):时两分量与分钟必须齐,秒/纳秒缺省 0
        let div = c.hour_div_12?;
        let md = c.hour_mod_12?;
        let minute = c.minute?;
        let hour = (div * 12 + md) as i8;
        let second = c.second.unwrap_or(0);
        // 闰秒 `23:59:60`:按下一秒计(chrono 以纳秒 1e9 表示,效果相同)
        let leap_ms = if second == 60 { 1000i64 } else { 0 };
        let time = Time::new(
            hour,
            minute as i8,
            second.min(59) as i8,
            c.nanos.unwrap_or(0) as i32,
        )
        .ok()?;
        // 无日期(只有时刻):按锚点补当天。关闭推算时视为解析失败
        let date = if has_date {
            Date::new(
                c.year? as i16,
                c.month.unwrap_or(1) as i8,
                c.day.unwrap_or(1) as i8,
            )
            .ok()?
        } else {
            if !self.infer_dates {
                return None;
            }
            self.anchor
        };
        // 格式串以字面 `Z` 结尾(如 `%Y-%m-%dT%H:%M:%SZ`):不当时区,这里按 UTC 处理
        let utc_z = f.fmt.ends_with('Z') && !f.fmt.ends_with("%Z");
        let has_tz = c.offset.is_some() || utc_z;
        // offset 已是「秒」
        let off = if utc_z {
            0
        } else {
            c.offset.unwrap_or(self.offset as i64) as i32
        };
        let mut ms = to_unix_ms(date, time)? + leap_ms - off as i64 * 1000;
        if year_from_anchor {
            let Some(anchor_date) = to_unix_ms(self.anchor, MIDNIGHT) else {
                return None;
            };
            let anchor_start = anchor_date - self.offset as i64 * 1000;
            if ms > anchor_start + DAY_MS {
                if let (Some(mo), Some(d)) = (c.month, c.day) {
                    if let Ok(nd) = Date::new(self.anchor.year() - 1, mo as i8, d as i8) {
                        if let Some(v) = to_unix_ms(nd, time) {
                            ms = v + leap_ms - off as i64 * 1000;
                        }
                    }
                }
            }
        }
        if !has_date {
            ms = self.roll_forward(ms);
        }
        Some((
            Parsed {
                ms,
                has_date,
                has_tz,
                precision,
                fact,
            },
            m.end(),
        ))
    }
    /// 跨午夜:同源下一条比上一条早半天以上,按次日处理
    pub(super) fn roll_forward(&self, mut ms: i64) -> i64 {
        if let Some(prev) = self.prev {
            while ms < prev - ROLLOVER_MS {
                ms += DAY_MS;
            }
        }
        ms
    }
}
/// civil 时刻 → Unix 毫秒(按 UTC 折算,偏移由调用方处理)
fn to_unix_ms(date: Date, time: Time) -> Option<i64> {
    Some(
        date.to_datetime(time)
            .to_zoned_datetime(TimeZone::UTC)
            .ok()?
            .timestamp()
            .as_millisecond(),
    )
}
/// 当天零点(复用的便捷值)
const MIDNIGHT: Time = jiff::civil::time(0, 0, 0, 0);
