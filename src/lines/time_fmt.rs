// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 本地时间格式化与推断段区间

/// Unix 毫秒 → 指定偏移下的 civil 时刻
fn civil_at(ms: i64, offset_secs: i32) -> Option<jiff::civil::DateTime> {
    let ts = jiff::Timestamp::from_millisecond(ms + offset_secs as i64 * 1000).ok()?;
    Some(ts.to_zoned_datetime(jiff::tz::TimeZone::UTC).datetime())
}
/// 本地时区偏移(秒)。每帧取一次即可,避免逐行查询时区(DST 切换也能跟上)
pub fn local_offset_secs() -> i32 {
    crate::timestamps::local_offset_secs()
}
/// 把时间格式化为本地 `HH:MM:SS.mmm`;offset_secs 为 `local_offset_secs()` 的结果
pub fn fmt_local_time(ms: i64, offset_secs: i32) -> String {
    match civil_at(ms, offset_secs) {
        Some(dt) => format!(
            "{:02}:{:02}:{:02}.{:03}",
            dt.hour(),
            dt.minute(),
            dt.second(),
            dt.millisecond()
        ),
        None => String::new(),
    }
}
/// 格式化结果的"推断段"区间:返回 (文本, 推断部分的字节范围列表)。
///
/// 界面据此把推算出来的部分淡显,与原文部分区分开——这是"事实 vs 推断"的
/// 直接证据:看起来完整的时间戳里,哪些数字是日志真有的、哪些是补的。
pub fn fmt_time_with_facts(
    ms: i64,
    offset_secs: i32,
    prec: crate::timestamps::Precision,
    fact: crate::timestamps::FactParts,
) -> (String, Vec<std::ops::Range<usize>>) {
    use crate::timestamps::{FactParts, Precision};
    let text = fmt_local_time_by_precision(ms, offset_secs, prec);
    if text.is_empty() {
        return (text, Vec::new());
    }
    // 逐段比对:哪一段不在原文里,就记为推断区间。
    // 分段与 fmt_local_time_by_precision 的输出格式严格对应。
    let mut inferred = Vec::new();
    let mut pos = 0usize;
    let mut mark = |seg: &str, from_fact: bool, pos: &mut usize| {
        if !from_fact {
            inferred.push(*pos..*pos + seg.len());
        }
        *pos += seg.len();
    };
    // 按精度拆段(段边界与 fmt_local_time_by_precision 的输出严格对应):
    match prec {
        Precision::Date => {
            // `YYYY-MM-DD`
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos); // 分隔符视为中性
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
        }
        Precision::Minute => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..16], fact.has(FactParts::TIME), &mut pos);
        }
        Precision::Second => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..19], fact.has(FactParts::TIME), &mut pos);
        }
        Precision::Fraction => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..19], fact.has(FactParts::TIME), &mut pos);
            // `.mmm` 毫秒段
            if text.len() >= 23 {
                mark(&text[19..20], true, &mut pos);
                mark(&text[20..23], fact.has(FactParts::FRACTION), &mut pos);
            }
        }
    }
    // 未被任何段覆盖的尾部(理论上不该有)不算推断
    (text, inferred)
}
/// 按原文精度格式化本地时间(表格视图时间列用)。
///
/// 显示层级与日志原文一致:原文到毫秒就显示到毫秒并补足年月日,
/// 原文只到秒就不显示毫秒,原文只有日期就不补时刻——
/// 不编造原文没有的精度,避免把 `13:29` 显示成 `13:29:00.000`。
pub fn fmt_local_time_by_precision(
    ms: i64,
    offset_secs: i32,
    prec: crate::timestamps::Precision,
) -> String {
    use crate::timestamps::Precision;
    let Some(dt) = civil_at(ms, offset_secs) else {
        return String::new();
    };
    let date = format!("{:04}-{:02}-{:02}", dt.year(), dt.month(), dt.day());
    match prec {
        // 只有日期:原文没有时刻,补 `00:00:00` 会编造精度,只给日期
        Precision::Date => date,
        Precision::Minute => format!("{date} {:02}:{:02}", dt.hour(), dt.minute()),
        Precision::Second => format!(
            "{date} {:02}:{:02}:{:02}",
            dt.hour(),
            dt.minute(),
            dt.second()
        ),
        Precision::Fraction => format!(
            "{date} {:02}:{:02}:{:02}.{:03}",
            dt.hour(),
            dt.minute(),
            dt.second(),
            dt.millisecond()
        ),
    }
}
#[cfg(test)]
pub(crate) fn test_engine() -> std::sync::Arc<crate::timestamps::Engine> {
    std::sync::Arc::new(crate::timestamps::Engine::compile(
        &crate::timestamps::builtin_configs(),
    ))
}
