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

use chrono::format::{
    parse as chrono_parse, Fixed, Item, Numeric, Pad, Parsed as ChronoParsed, StrftimeItems,
};
use chrono::{Datelike, NaiveDate};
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

mod stamper;
#[cfg(test)]
mod tests;
mod time_util;
pub(crate) use stamper::*;
pub(crate) use time_util::*;
