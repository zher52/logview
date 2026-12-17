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

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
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
    /// 分词缓存(解析时与正则共用同一序列,避免重复分词)
    items: Vec<Item>,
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
                let Ok(items) = tokenize(fmt) else {
                    continue;
                };
                let body = fmt_to_regex_items(&items);
                if body.is_empty() {
                    continue;
                }
                let Ok(re) = Regex::new(&format!("\\A{body}")) else {
                    continue;
                };
                formats.push(CompiledFormat {
                    fmt: fmt.to_string(),
                    items,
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
/// 格式串分词结果。语义与 chrono 0.4.45 的 `StrftimeItems` 对齐(方言保持不变),
/// 分词与解析自研(RUSTSEC-2026-0543 后弃用 chrono;jiff 不暴露字段级解析,
/// 而 FactParts 逐段溯源需要知道原文里出现了哪些段)。
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Item {
    Literal(String),
    Space,
    /// 布尔 = 允许前置空白(chrono 的 pad `_`,正则 `\s*\d{1,2}`)
    Num(Num, bool),
    Fix(Fix),
}
/// 数值指令。语义决定解析槽位;正则宽度与 chrono 的映射逐条对应
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Num {
    /// `%Y`:4 位
    Year,
    /// `%G`:`[+-]?\d{4,}`(仅消费,不参与日期合成——chrono 里需配合 ISO 周)
    IsoYear,
    /// `%C`:与 `%y` 合成年
    Century,
    /// `%y`:1..=2 位,与 `%C` 合成年
    Year2,
    Month,
    Day,
    /// `%j`:1..=3 位(仅消费)
    Ordinal,
    Hour,
    /// `%I`:1..=12,需配 AM/PM(chrono:缺 ampm 时 to_naive_time 失败)
    Hour12,
    Minute,
    Second,
    /// `%f`:1..=9 位小数秒(无分隔符)
    Nanos,
    /// `%s`:仅消费(to_naive_* 不用它,纯 `%s` 格式解析失败走继承链)
    Timestamp,
    /// `%U %W %V %q %w %u`:仅消费
    Ignore,
}
/// 固定格式指令
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Fix {
    /// `%.f`:`[.,]\d{1,9}`
    FracAuto,
    Frac3,
    Frac6,
    Frac9,
    MonthShort,
    MonthLong,
    /// 仅消费(星期名不影响日期合成)
    WeekdayShort,
    WeekdayLong,
    AmPmLower,
    AmPmUpper,
    /// `%z`:`[+-]\d{2}:?\d{2}`
    Tz,
    /// `%:z`:`[+-]\d{2}:\d{2}`
    TzColon,
}
/// 格式串 → 分词序列(不支持的指令返回 Err,与 chrono 的 `Item::Error` 一致)
pub(super) fn tokenize(fmt: &str) -> Result<Vec<Item>, ()> {
    use std::iter::Peekable;
    use std::str::Chars;
    fn next_spec(chars: &mut Peekable<Chars>) -> Result<char, ()> {
        chars.next().ok_or(())
    }
    let mut out = Vec::new();
    let mut chars = fmt.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == '%' {
            chars.next();
            let spec = next_spec(&mut chars)?;
            // pad 修饰符(chrono:仅作用于单个数值项;展开型/固定型遇 pad 即非法)
            let mut space_pad = false;
            let spec = if matches!(spec, '-' | '0' | '_') {
                space_pad = spec == '_';
                next_spec(&mut chars)?
            } else {
                spec
            };
            if spec == '#' || spec == '+' {
                // %#* 在 chrono 里展开为不支持的内部固定项,%+ 是 RFC3339 固定项;
                // 两者经 fmt_to_regex 均判非法,此处直接保持一致
                return Err(());
            }
            macro_rules! lit {
                ($s:expr) => {
                    out.push(Item::Literal($s.into()))
                };
            }
            macro_rules! n {
                ($k:expr) => {
                    out.push(Item::Num($k, space_pad))
                };
            }
            match spec {
                'Y' => n!(Num::Year),
                'G' => n!(Num::IsoYear),
                'C' => n!(Num::Century),
                'y' | 'g' => n!(Num::Year2),
                'm' => n!(Num::Month),
                'd' => n!(Num::Day),
                'j' => n!(Num::Ordinal),
                'H' => n!(Num::Hour),
                'I' => n!(Num::Hour12),
                'M' => n!(Num::Minute),
                'S' => n!(Num::Second),
                'f' => n!(Num::Nanos),
                's' => n!(Num::Timestamp),
                'U' | 'W' | 'V' | 'q' | 'w' | 'u' => n!(Num::Ignore),
                // 空格 pad 只对数值生效(%e %k %l 本身就是 chrono 的 nums 空格 pad,
                // 这里叠加 '_' 与 chrono 行为一致)
                'e' => out.push(Item::Num(Num::Day, true)),
                'k' => out.push(Item::Num(Num::Hour, true)),
                'l' => out.push(Item::Num(Num::Hour12, true)),
                'A' => out.push(Item::Fix(Fix::WeekdayLong)),
                'a' => out.push(Item::Fix(Fix::WeekdayShort)),
                'B' => out.push(Item::Fix(Fix::MonthLong)),
                'b' | 'h' => out.push(Item::Fix(Fix::MonthShort)),
                'P' => out.push(Item::Fix(Fix::AmPmLower)),
                'p' => out.push(Item::Fix(Fix::AmPmUpper)),
                'z' => out.push(Item::Fix(Fix::Tz)),
                ':' => match chars.next() {
                    // %::z / %:::z 现状即非法
                    Some('z') => out.push(Item::Fix(Fix::TzColon)),
                    _ => return Err(()),
                },
                '.' => {
                    let sub = next_spec(&mut chars)?;
                    let fix = match sub {
                        'f' => Fix::FracAuto,
                        '3' => match next_spec(&mut chars)? {
                            'f' => Fix::Frac3,
                            _ => return Err(()),
                        },
                        '6' => match next_spec(&mut chars)? {
                            'f' => Fix::Frac6,
                            _ => return Err(()),
                        },
                        '9' => match next_spec(&mut chars)? {
                            'f' => Fix::Frac9,
                            _ => return Err(()),
                        },
                        _ => return Err(()),
                    };
                    if space_pad {
                        return Err(());
                    }
                    out.push(Item::Fix(fix));
                }
                // 展开型指令(pad 修饰符遇展开即非法,与 chrono 的 queue 非空分支一致)
                'D' => {
                    if space_pad {
                        return Err(());
                    }
                    n!(Num::Month);
                    lit!("/");
                    n!(Num::Day);
                    lit!("/");
                    n!(Num::Year2);
                }
                'F' => {
                    if space_pad {
                        return Err(());
                    }
                    n!(Num::Year);
                    lit!("-");
                    n!(Num::Month);
                    lit!("-");
                    n!(Num::Day);
                }
                'R' => {
                    if space_pad {
                        return Err(());
                    }
                    n!(Num::Hour);
                    lit!(":");
                    n!(Num::Minute);
                }
                'T' | 'X' => {
                    if space_pad {
                        return Err(());
                    }
                    n!(Num::Hour);
                    lit!(":");
                    n!(Num::Minute);
                    lit!(":");
                    n!(Num::Second);
                }
                'r' => {
                    if space_pad {
                        return Err(());
                    }
                    n!(Num::Hour12);
                    lit!(":");
                    n!(Num::Minute);
                    lit!(":");
                    n!(Num::Second);
                    out.push(Item::Space);
                    out.push(Item::Fix(Fix::AmPmUpper));
                }
                'c' => {
                    if space_pad {
                        return Err(());
                    }
                    out.push(Item::Fix(Fix::WeekdayShort));
                    out.push(Item::Space);
                    out.push(Item::Fix(Fix::MonthShort));
                    out.push(Item::Space);
                    out.push(Item::Num(Num::Day, true));
                    out.push(Item::Space);
                    n!(Num::Hour);
                    lit!(":");
                    n!(Num::Minute);
                    lit!(":");
                    n!(Num::Second);
                    out.push(Item::Space);
                    n!(Num::Year);
                }
                'v' => {
                    if space_pad {
                        return Err(());
                    }
                    out.push(Item::Num(Num::Day, true));
                    lit!("-");
                    out.push(Item::Fix(Fix::MonthShort));
                    lit!("-");
                    n!(Num::Year);
                }
                'n' | 't' => out.push(Item::Space),
                '%' => lit!("%"),
                _ => return Err(()),
            }
        } else if c.is_whitespace() {
            while chars.peek().is_some_and(|c| c.is_whitespace()) {
                chars.next();
            }
            out.push(Item::Space);
        } else {
            let mut lit = String::new();
            while let Some(&c) = chars.peek() {
                if c == '%' || c.is_whitespace() {
                    break;
                }
                lit.push(c);
                chars.next();
            }
            out.push(Item::Literal(lit));
        }
    }
    Ok(out)
}
/// 分词序列 → 锚定正则(只覆盖时间戳常用指令;宽度与 chrono 映射一致)
fn fmt_to_regex_items(items: &[Item]) -> String {
    let mut out = String::new();
    for item in items {
        let pat: String = match item {
            Item::Literal(s) => regex::escape(s),
            Item::Space => r"\s+".to_string(),
            Item::Num(kind, space) => {
                let p = match kind {
                    Num::Year => r"\d{4}",
                    Num::IsoYear => r"[+-]?\d{4,}",
                    Num::Century | Num::Year2 => r"\d{2}",
                    Num::Ordinal => r"\d{1,3}",
                    Num::Nanos => r"\d{1,9}",
                    Num::Timestamp => r"[+-]?\d{1,19}",
                    _ => {
                        if *space {
                            r"\s*\d{1,2}"
                        } else {
                            r"\d{1,2}"
                        }
                    }
                };
                p.to_string()
            }
            Item::Fix(kind) => match kind {
                Fix::FracAuto => r"[.,]\d{1,9}",
                Fix::Frac3 => r"[.,]\d{3}",
                Fix::Frac6 => r"[.,]\d{6}",
                Fix::Frac9 => r"[.,]\d{9}",
                Fix::MonthShort | Fix::WeekdayShort => r"[A-Za-z]{3}",
                Fix::MonthLong | Fix::WeekdayLong => r"[A-Za-z]{3,9}",
                Fix::AmPmLower | Fix::AmPmUpper => r"(?:[AaPp][Mm])",
                Fix::Tz => r"[+-]\d{2}:?\d{2}",
                Fix::TzColon => r"[+-]\d{2}:\d{2}",
            }
            .to_string(),
        };
        out.push_str(&pat);
    }
    out
}
/// chrono 格式串 → 锚定正则(只覆盖时间戳常用指令;其余判为非法格式)
fn fmt_to_regex(fmt: &str) -> Result<String, String> {
    let fmt = fmt.trim();
    if fmt.is_empty() {
        return Err("empty".into());
    }
    let items = tokenize(fmt).map_err(|_| fmt.to_string())?;
    let out = fmt_to_regex_items(&items);
    if out.is_empty() {
        return Err(fmt.to_string());
    }
    Ok(out)
}

mod stamper;
#[cfg(test)]
mod tests;
mod time_util;
pub(crate) use stamper::*;
pub(crate) use time_util::*;
