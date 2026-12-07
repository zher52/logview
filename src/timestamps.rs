// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行内时间戳解析:按「时间格式配置」匹配,缺日期/缺时区按锚点补齐,无时间戳行继承上一条
//!
//! 与级别配置同构:内置多套命名配置 + 用户自定义配置,每条配置是一组 chrono 格式串
//! (`%Y-%m-%d %H:%M:%S%.3f` 这类)。合并视图的排序键来自这里,所以规则必须确定:
//! - 只在行首一小段内以「数字/月份首字母 + 词边界」的起点尝试,避免误命中正文数字
//! - 格式串按配置顺序尝试,先匹配先采用;失败则尝试下一个
//! - 没有日期的时间(`%H:%M:%S` / syslog)按锚点日期补齐,跨午夜向前滚动一天
//! - 识别不到则继承同源上一条时间(再不行用锚点),并用 `est` 标记为推算值

use std::sync::Arc;

use chrono::format::{
    parse as chrono_parse, Fixed, Item, Numeric, Pad, Parsed as ChronoParsed, StrftimeItems,
};
use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde::{Deserialize, Serialize};

/// 只在行首这么多字符内找时间戳
const WINDOW_CHARS: usize = 96;
/// 行首窗口内尝试的起点上限(JSON 键最长 `"timestamp":"` 也就十来个字符)
/// 判定「日期缺省」时允许向前滚动的半天阈值(毫秒)
const ROLLOVER_MS: i64 = 12 * 3600 * 1000;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// 「行内没有可剥离的时间戳」哨兵值(`Line.ts_end`;真实偏移不会取到 u32::MAX)
pub const TS_END_NONE: u32 = u32::MAX;

/// 一套时间格式配置(内置或自定义)
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TimestampConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub built_in: bool,
    /// 一行一个 chrono 格式串,按顺序尝试
    pub formats: Vec<String>,
}

fn cfg(id: &str, name: &str, formats: &[&str]) -> TimestampConfig {
    TimestampConfig {
        id: id.into(),
        name: name.into(),
        enabled: true,
        built_in: true,
        formats: formats.iter().map(|s| s.to_string()).collect(),
    }
}

/// 内置格式族。顺序即尝试顺序:先精确格式(带时区/小数秒),再宽松格式。
pub fn builtin_configs() -> Vec<TimestampConfig> {
    vec![
        cfg(
            "builtin-ts-iso",
            "ISO 8601 / RFC 3339",
            &[
                "%Y-%m-%dT%H:%M:%S%.fZ",
                "%Y-%m-%dT%H:%M:%SZ",
                "%Y-%m-%dT%H:%M:%S%.f%:z",
                "%Y-%m-%dT%H:%M:%S%:z",
                "%Y-%m-%dT%H:%M:%S%.f%z",
                "%Y-%m-%dT%H:%M:%S%z",
                "%Y-%m-%dT%H:%M:%S%.f",
                "%Y-%m-%dT%H:%M:%S",
            ],
        ),
        cfg(
            "builtin-ts-space",
            "日期时间 (YYYY-MM-DD HH:MM:SS)",
            &[
                "%Y-%m-%d %H:%M:%S%.f",
                "%Y-%m-%d %H:%M:%S",
                "%Y/%m/%d %H:%M:%S%.f",
                "%Y/%m/%d %H:%M:%S",
            ],
        ),
        cfg(
            "builtin-ts-syslog",
            "syslog (Mon DD HH:MM:SS)",
            &["%b %e %H:%M:%S"],
        ),
        cfg(
            "builtin-ts-clf",
            "访问日志 (DD/Mon/YYYY:HH:MM:SS +ZZZZ)",
            &["%d/%b/%Y:%H:%M:%S %z"],
        ),
        cfg(
            "builtin-ts-time",
            "只有时间 (HH:MM:SS)",
            &["%H:%M:%S%.f", "%H:%M:%S"],
        ),
    ]
}

/// `Stamper::stamp_end` 的结果:时刻 + 是否推算 + 可剥离前缀长度 + 原文精度 + 各段来源
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    /// Unix 毫秒(NONE_TS 表示无时间)
    pub ms: i64,
    /// 是否为推算值(非本行原文时间)
    pub est: bool,
    /// 原文时间戳的结束字节偏移(TS_END_NONE = 无可剥离前缀)
    pub end: u32,
    /// 原文时间精度(渲染时按此层级显示)
    pub precision: Precision,
    /// 哪些部分来自原文(缺的部分是按锚点推算的,界面据此淡显)
    pub fact: FactParts,
}

/// 时间戳里哪些部分来自原文(位标志)。渲染时把非原文的部分淡显,
/// 让"看起来完整"的时间能区分事实与推算。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FactParts(u8);

impl FactParts {
    /// 原文带年份
    pub const YEAR: u8 = 1 << 0;
    /// 原文带月/日
    pub const MONTH_DAY: u8 = 1 << 1;
    /// 原文带时刻(时:分[:秒])
    pub const TIME: u8 = 1 << 2;
    /// 原文带毫秒/小数秒
    pub const FRACTION: u8 = 1 << 3;

    pub fn has(self, bit: u8) -> bool {
        self.0 & bit != 0
    }
    pub fn insert(&mut self, bit: u8) {
        self.0 |= bit;
    }
    /// 全部为原文(无推算成分)。生产路径按段逐位插入,这里供测试与调用方快捷构造。
    #[allow(dead_code)]
    pub fn all_fact() -> Self {
        FactParts(Self::YEAR | Self::MONTH_DAY | Self::TIME | Self::FRACTION)
    }
    /// 无任何原文成分(推算值)
    pub fn none() -> Self {
        FactParts(0)
    }
}

/// 一次解析结果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// Unix 毫秒(已按解析到的时区换算到 UTC)
    pub ms: i64,
    /// 原文是否带日期(只带时刻的为 false)
    pub has_date: bool,
    /// 原文是否带时区
    pub has_tz: bool,
    /// 时间精度:原文表达到哪一层。渲染时按此层级显示,不编造原文没有的精度
    /// (如原文只有 `13:29`,就不硬补 `:00.000`)。
    pub precision: Precision,
    /// 哪些部分来自原文(缺的段是推算补的,渲染时淡显)
    pub fact: FactParts,
}

/// 行内时间戳表达到的精度层级
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Precision {
    /// 只有年月日
    Date,
    /// 到小时(`13:29` 这种缺秒的写法)
    Minute,
    /// 到秒(`13:29:31`)
    Second,
    /// 到毫秒/微秒(`13:29:31.123`)
    Fraction,
}

struct CompiledFormat {
    fmt: String,
    /// 按格式串生成的锚定正则:提供精确的「消费到哪里」,便于判断后面是否紧跟正文
    re: Regex,
}

/// 编译后的格式集(按配置顺序,先匹配先采用)
pub struct Engine {
    formats: Vec<CompiledFormat>,
}

impl Engine {
    pub fn compile(configs: &[TimestampConfig]) -> Engine {
        let mut formats = Vec::new();
        for c in configs.iter().filter(|c| c.enabled) {
            for f in &c.formats {
                let fmt = f.trim();
                if fmt.is_empty() {
                    continue;
                }
                let Ok(body) = fmt_to_regex(fmt) else {
                    continue;
                };
                let Ok(re) = Regex::new(&format!("\\A{body}")) else {
                    continue;
                };
                formats.push(CompiledFormat {
                    fmt: fmt.to_string(),
                    re,
                });
            }
        }
        Engine { formats }
    }

    pub fn is_empty(&self) -> bool {
        self.formats.is_empty()
    }
}

/// 格式串是否可用(未支持的指令或空串返回 Err)
pub fn validate_format(fmt: &str) -> Result<(), String> {
    fmt_to_regex(fmt).map(|_| ())
}

/// chrono 格式串 → 锚定正则(只覆盖时间戳常用指令;其余判为非法格式)
fn fmt_to_regex(fmt: &str) -> Result<String, String> {
    let fmt = fmt.trim();
    if fmt.is_empty() {
        return Err("empty".into());
    }
    let mut out = String::new();
    for item in StrftimeItems::new(fmt) {
        let pat: String = match item {
            Item::Literal(s) => regex::escape(s),
            Item::OwnedLiteral(s) => regex::escape(&s),
            Item::Space(_) | Item::OwnedSpace(_) => r"\s+".to_string(),
            Item::Numeric(kind, pad) => numeric_pat(kind, pad).ok_or_else(|| fmt.to_string())?,
            Item::Fixed(f) => fixed_pat(f).ok_or_else(|| fmt.to_string())?,
            Item::Error => return Err(fmt.to_string()),
        };
        out.push_str(&pat);
    }
    if out.is_empty() {
        return Err(fmt.to_string());
    }
    Ok(out)
}

fn numeric_pat(kind: Numeric, pad: Pad) -> Option<String> {
    let p = match kind {
        Numeric::Year => r"\d{4}",
        Numeric::IsoYear => r"[+-]?\d{4,}",
        Numeric::YearDiv100 | Numeric::YearMod100 => r"\d{2}",
        Numeric::Ordinal => r"\d{1,3}",
        Numeric::WeekFromSun
        | Numeric::WeekFromMon
        | Numeric::IsoWeek
        | Numeric::WeekdayFromMon
        | Numeric::NumDaysFromSun => r"\d{1,2}",
        Numeric::Nanosecond => r"\d{1,9}",
        Numeric::Timestamp => r"[+-]?\d{1,19}",
        _ => {
            if pad == Pad::Space {
                r"\s*\d{1,2}"
            } else {
                r"\d{1,2}"
            }
        }
    };
    Some(p.to_string())
}

fn fixed_pat(f: Fixed) -> Option<String> {
    let p = match f {
        Fixed::Nanosecond => r"[.,]\d{1,9}",
        Fixed::Nanosecond3 => r"[.,]\d{3}",
        Fixed::Nanosecond6 => r"[.,]\d{6}",
        Fixed::Nanosecond9 => r"[.,]\d{9}",
        Fixed::ShortMonthName | Fixed::ShortWeekdayName => r"[A-Za-z]{3}",
        Fixed::LongMonthName | Fixed::LongWeekdayName => r"[A-Za-z]{3,9}",
        Fixed::LowerAmPm | Fixed::UpperAmPm => r"(?:[AaPp][Mm])",
        Fixed::TimezoneOffsetColon => r"[+-]\d{2}:\d{2}",
        Fixed::TimezoneOffset => r"[+-]\d{2}:?\d{2}",
        Fixed::TimezoneOffsetColonZ => r"(?:Z|[+-]\d{2}:\d{2})",
        Fixed::TimezoneOffsetZ => r"(?:Z|[+-]\d{2}:?\d{2})",
        _ => return None,
    };
    Some(p.to_string())
}

/// 时间戳推导状态(每个日志源一份)
#[derive(Clone)]
pub struct Stamper {
    engine: Arc<Engine>,
    /// 缺日期时用的基准日期(本地文件取 mtime,实时源取打开时刻)
    anchor: NaiveDate,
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
    fn parse_span(&self, text: &str) -> Option<(Parsed, usize)> {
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
        let mut c = ChronoParsed::new();
        if chrono_parse(&mut c, m.as_str(), StrftimeItems::new(&f.fmt)).is_err() {
            // 日志里毫秒分隔符有时是逗号(`09:30:01,500`),chrono 只认点号
            let fixed = comma_to_dot(m.as_str())?;
            c = ChronoParsed::new();
            chrono_parse(&mut c, &fixed, StrftimeItems::new(&f.fmt)).ok()?;
        }
        // syslog 这类没有年份:用锚点年份补齐(之后按「不晚于锚点太多」回退一年)
        // 缺年份(syslog 类):按锚点补当年。关闭日期推算时视为解析失败
        // (无从得知年份,编造会让人误信时间)
        let year_from_anchor = c.year.is_none() && c.month.is_some() && c.day.is_some();
        if year_from_anchor {
            if !self.infer_dates {
                return None;
            }
            c.year = Some(self.anchor.year());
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
        let time = c.to_naive_time().ok()?;
        // 无日期(只有时刻):按锚点补当天。关闭推算时视为解析失败
        let date = if has_date {
            c.to_naive_date().ok()?
        } else {
            if !self.infer_dates {
                return None;
            }
            self.anchor
        };
        // 格式串以字面 `Z` 结尾(如 `%Y-%m-%dT%H:%M:%SZ`):chrono 不把它当时区,这里按 UTC 处理
        let utc_z = f.fmt.ends_with('Z') && !f.fmt.ends_with("%Z");
        let has_tz = c.offset.is_some() || utc_z;
        // chrono::format::Parsed 的 offset 已经是「秒」
        let off = if utc_z {
            0
        } else {
            c.offset.unwrap_or(self.offset)
        };
        let mut ms = date.and_time(time).and_utc().timestamp_millis() - off as i64 * 1000;
        if year_from_anchor {
            let anchor_start = self
                .anchor
                .and_hms_opt(0, 0, 0)?
                .and_utc()
                .timestamp_millis()
                - self.offset as i64 * 1000;
            if ms > anchor_start + DAY_MS {
                if let Some(d) = date.with_year(self.anchor.year() - 1) {
                    ms = d.and_time(time).and_utc().timestamp_millis() - off as i64 * 1000;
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
fn precision_of(matched: &str, has_date: bool) -> Precision {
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
fn has_fraction_digits(time_part: &str) -> bool {
    let bytes = time_part.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if (*b == b'.' || *b == b',') && bytes.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
            return true;
        }
    }
    false
}

/// 行首窗口(按字符截,避免切开 UTF-8)
fn head_of_line(text: &str) -> &str {
    match text.char_indices().nth(WINDOW_CHARS) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

fn is_boundary(c: u8) -> bool {
    !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// 把「数字之间的逗号」换成点号(毫秒分隔符兼容);没有可替换的返回 None
fn comma_to_dot(text: &str) -> Option<String> {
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

fn is_month_initial(c: u8) -> bool {
    matches!(c, b'J' | b'F' | b'M' | b'A' | b'S' | b'O' | b'N' | b'D')
}

/// 匹配结束后允许的内容:分隔符/行尾;紧跟数字或未消费的时区偏移都判为可疑
fn rest_ok(rest: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    const CST: i32 = 8 * 3600;

    fn engine() -> Arc<Engine> {
        Arc::new(Engine::compile(&builtin_configs()))
    }

    fn stamper(anchor: &str) -> Stamper {
        let d = NaiveDate::parse_from_str(anchor, "%Y-%m-%d").unwrap();
        let anchor_ms = d
            .and_hms_opt(12, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
            - CST as i64 * 1000;
        Stamper::new(engine(), Some(anchor_ms), CST)
    }

    fn stamp_of(text: &str, anchor: &str) -> Option<(i64, bool)> {
        stamper(anchor).stamp(text)
    }

    fn iso_ms(s: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(s)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn precision_reflects_what_the_raw_text_expresses() {
        // 精度按「原文表达到哪一层」判定,渲染据此显示,不编造原文没有的精度
        assert_eq!(
            precision_of("2026-11-25T09:30:01.123Z", true),
            Precision::Fraction
        );
        assert_eq!(
            precision_of("2026-11-25 09:30:01,500", true),
            Precision::Fraction
        );
        assert_eq!(
            precision_of("2026-11-25T09:30:01Z", true),
            Precision::Second
        );
        assert_eq!(precision_of("09:30:01", false), Precision::Second);
        // 缺秒的写法(一个冒号)判为只到分——内置格式不含 %H:%M,但用户自定义
        // 格式可能有,precision_of 要能正确处理
        assert_eq!(precision_of("09:30", false), Precision::Minute);
        // 只有日期(无冒号):内置格式也不含纯日期配置,但同样要判对
        assert_eq!(precision_of("2026-11-25", true), Precision::Date);
    }

    #[test]
    fn stamped_lines_carry_precision_for_rendering() {
        // 端到端:解析结果里的精度会随 Stamp 传出,供表格时间列使用
        let mut st = stamper("2026-11-25");
        let a = st.stamp_end("2026-11-25T09:30:01.123Z x");
        assert_eq!(a.precision, Precision::Fraction);
        assert!(!a.est);
        let b = st.stamp_end("2026-11-25 09:30:01 y");
        assert_eq!(b.precision, Precision::Second);
        // 只有日期且无时刻:内置格式不含纯日期配置,解析不到 → 走继承(推算值)
        let c = st.stamp_end("报告开始");
        assert!(c.est, "无原文时间戳应为推算值");
        assert_eq!(c.precision, Precision::Fraction, "推算值用默认精度");
        // 推断值(无原文时间戳):标记为推算且不可剥离
        let d = st.stamp_end("no time at all");
        assert!(d.est);
        assert_eq!(d.end, TS_END_NONE);
    }

    #[test]
    fn date_inference_can_be_disabled() {
        // 缺年份(syslog 类):开启推算时按锚点补当年;关闭后解析失败 → 无时间
        let mut on = stamper("2026-11-25");
        let a = on.stamp_end("Nov 25 09:30:01 svc started");
        assert!(!a.est, "推算出的年份仍算精确解析(原文确有时刻)");
        assert_ne!(a.end, TS_END_NONE);

        let mut off = stamper("2026-11-25").without_date_inference();
        let b = off.stamp_end("Nov 25 09:30:01 svc started");
        assert!(b.est, "关闭推算后应落在继承链上(推算值)");
        assert_eq!(b.end, TS_END_NONE, "不可剥离(没有可用的原文时间戳)");
    }

    #[test]
    fn time_only_stamp_needs_date_inference() {
        // 只有时刻(无日期):开启时按锚点补当天;关闭后无时间
        let mut on = stamper("2026-11-25");
        let a = on.stamp_end("09:30:01 tick");
        assert!(!a.est);
        assert_eq!(a.precision, Precision::Second);

        let mut off = stamper("2026-11-25").without_date_inference();
        let b = off.stamp_end("09:30:01 tick");
        assert!(b.est, "关闭推算后不应凭空补出日期");
        assert_eq!(b.end, TS_END_NONE);
    }

    #[test]
    fn full_dates_still_parse_with_inference_off() {
        // 关闭推算不影响原文本身完整的日志(年月日齐全的不需要推算)
        let mut off = stamper("2026-11-25").without_date_inference();
        let a = off.stamp_end("2026-11-25T09:30:01.123Z full date");
        assert!(!a.est);
        assert_ne!(a.end, TS_END_NONE);
        assert_eq!(a.precision, Precision::Fraction);
    }

    #[test]
    fn parses_iso8601_utc_with_millis() {
        let (ms, est) =
            stamp_of("2026-11-25T09:30:01.123Z INFO server started", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T09:30:01.123Z"));
        assert!(!est);
    }

    #[test]
    fn parses_iso_without_fraction_and_with_space_separator() {
        let (ms, _) = stamp_of("2026-11-25T09:30:01Z INFO x", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T09:30:01Z"));
        let (ms, _) = stamp_of("2026-11-25 09:30:01,500 INFO x", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01.500Z"));
    }

    #[test]
    fn parses_explicit_offset() {
        let (ms, _) = stamp_of("2026-11-25T09:30:01.123+08:00 WARN y", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01.123Z"));
        let (ms, _) = stamp_of("2026-11-25T09:30:01.123+0800 WARN y", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01.123Z"));
    }

    #[test]
    fn parses_json_embedded_timestamp() {
        let line = r#"{"level":"error","msg":"upstream timeout","trace":"abc","ts":"2026-11-25T09:30:02.250Z"}"#;
        let (ms, est) = stamp_of(line, "2026-11-25").unwrap();
        assert!(!est);
        assert_eq!(ms, iso_ms("2026-11-25T09:30:02.250Z"));
    }

    #[test]
    fn fills_date_from_anchor_for_time_only() {
        let (ms, _) = stamp_of("[09:30:01] INFO health probe", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
    }

    #[test]
    fn rolls_midnight_forward() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let anchor_ms = d.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp_millis();
        let mut st = Stamper::new(engine(), Some(anchor_ms), 0);
        let (a, _) = st.stamp("23:59:59 last").unwrap();
        let (b, _) = st.stamp("00:00:01 first").unwrap();
        assert_eq!(b - a, 2000, "跨午夜应滚到次日");
    }

    #[test]
    fn parses_syslog_month_day() {
        let (ms, _) = stamp_of("Nov 25 09:30:01 host app: ready", "2026-11-25").unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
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
        let mut st = stamper("2026-11-25");
        let (first, est) = st.stamp("2026-11-25T09:30:01Z INFO a").unwrap();
        assert!(!est);
        let (second, est) = st.stamp("  at com.example.Foo(Foo.java:42)").unwrap();
        assert_eq!(second, first);
        assert!(est);
        let mut st = stamper("2026-11-25");
        let (_, est) = st.stamp("plain text line").unwrap();
        assert!(est);
    }

    #[test]
    fn ignores_numbers_inside_words_and_durations() {
        let est = |t: &str| stamp_of(t, "2026-11-25").map(|(_, e)| e);
        assert_eq!(est("request done dur=12:34:56 code=200"), Some(true));
        assert_eq!(
            est("id=a9f3 method=GET path=/v1/users status=200"),
            Some(true)
        );
        let (ms, e) = stamp_of("app[12] started 09:30:01", "2026-11-25").unwrap();
        assert!(!e);
        assert_eq!(ms, iso_ms("2026-11-25T01:30:01Z"));
    }

    #[test]
    fn custom_config_is_used_and_can_be_disabled() {
        // 自定义:`25.11.2026 09:30:01`(点分日期)
        let custom = TimestampConfig {
            id: "custom-dot".into(),
            name: "dot".into(),
            enabled: true,
            built_in: false,
            formats: vec!["%m/%d/%Y %H:%M".into()],
        };
        let mut configs = builtin_configs();
        configs.push(custom.clone());
        let engine = Arc::new(Engine::compile(&configs));
        let mut st = Stamper::new(engine.clone(), Some(iso_ms("2026-11-25T00:00:00Z")), CST);
        let (ms, est) = st.stamp("11/25/2026 09:30 INFO x").unwrap();
        assert!(!est);
        assert_eq!(ms, iso_ms("2026-11-25T01:30:00Z"));

        // 关掉自定义配置后,同一行不再有原文时间
        let mut custom = custom;
        custom.enabled = false;
        let mut configs = builtin_configs();
        configs.push(custom);
        let engine = Arc::new(Engine::compile(&configs));
        let mut st = Stamper::new(engine, Some(iso_ms("2026-11-25T00:00:00Z")), CST);
        let (_, est) = st.stamp("11/25/2026 09:30 INFO x").unwrap();
        assert!(est);
    }

    #[test]
    fn invalid_formats_are_rejected() {
        assert!(validate_format("%Y-%m-%d %H:%M:%S").is_ok());
        assert!(validate_format("%Q").is_err());
        assert!(validate_format("  ").is_err());
        // 非法格式在编译时被跳过,不会让整套解析失效
        let bad = TimestampConfig {
            id: "bad".into(),
            name: "bad".into(),
            enabled: true,
            built_in: false,
            formats: vec!["%Q".into()],
        };
        let mut configs = builtin_configs();
        configs.push(bad);
        let (ms, _) = Stamper::new(
            Arc::new(Engine::compile(&configs)),
            Some(iso_ms("2026-11-25T00:00:00Z")),
            CST,
        )
        .stamp("2026-11-25T09:30:01Z x")
        .unwrap();
        assert_eq!(ms, iso_ms("2026-11-25T09:30:01Z"));
    }

    #[test]
    fn parses_time_filter_bounds() {
        let ref_ms = iso_ms("2026-11-25T03:00:00Z"); // 本地 11:00
        assert_eq!(parse_bound("", engine(), ref_ms, CST, false), Ok(None));
        assert_eq!(
            parse_bound("09:30", engine(), ref_ms, CST, false),
            Ok(Some(iso_ms("2026-11-25T01:30:00Z")))
        );
        assert_eq!(
            parse_bound("09:30:01.250", engine(), ref_ms, CST, false),
            Ok(Some(iso_ms("2026-11-25T01:30:01.250Z")))
        );
        assert_eq!(
            parse_bound("2026-11-25", engine(), ref_ms, CST, true),
            Ok(Some(iso_ms("2026-11-25T15:59:59.999Z")))
        );
        assert!(parse_bound("昨天下午", engine(), ref_ms, CST, false).is_err());
    }

    #[test]
    fn reset_drops_previous_chain() {
        let mut st = stamper("2026-11-25");
        let (a, _) = st.stamp("2026-11-25T09:30:01Z x").unwrap();
        st.reset(Some(iso_ms("2026-11-26T00:00:00Z")));
        let (b, est) = st.stamp("no timestamp here").unwrap();
        assert!(est);
        assert_ne!(b, a);
        assert_eq!(b, iso_ms("2026-11-26T00:00:00Z"));
    }
}
