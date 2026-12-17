// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

const CST: i32 = 8 * 3600;

fn engine() -> Arc<Engine> {
    Arc::new(Engine::compile(&builtin_configs()))
}

fn stamper(anchor: &str) -> Stamper {
    let d: jiff::civil::Date = anchor.parse().unwrap();
    let anchor_ms = d
        .to_datetime(jiff::civil::time(12, 0, 0, 0))
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond()
        - CST as i64 * 1000;
    Stamper::new(engine(), Some(anchor_ms), CST)
}

fn stamp_of(text: &str, anchor: &str) -> Option<(i64, bool)> {
    stamper(anchor).stamp(text)
}

fn iso_ms(s: &str) -> i64 {
    s.parse::<jiff::Timestamp>().unwrap().as_millisecond()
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
    let (ms, est) = stamp_of("2026-11-25T09:30:01.123Z INFO server started", "2026-11-25").unwrap();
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
    let d = jiff::civil::date(2026, 11, 25);
    let anchor_ms = d
        .to_datetime(jiff::civil::time(0, 0, 0, 0))
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .unwrap()
        .timestamp()
        .as_millisecond();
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
