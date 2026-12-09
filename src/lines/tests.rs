// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;
use crate::level::INFO;
use crate::timestamps::Stamper;

fn no_engine() -> Engine {
    crate::code::no_level_engine()
}

fn nc() -> crate::columns::Engine {
    crate::columns::Engine::compile(&[], &[])
}

fn plain_stamper() -> Stamper {
    Stamper::new(test_engine(), Some(1_700_000_000_000), 0)
}

#[test]
fn stamps_only_the_batch_it_belongs_to() {
    // 跟随读到的行带上接收时间;历史加载(at=None)的行不编造时间
    let eng = no_engine();
    let mut st = LineStore::new(100);
    let mut stamp = plain_stamper();
    st.push_bytes(
        b"a\nb\n",
        &eng,
        &nc(),
        Some(1_700_000_000_000),
        Some(&mut stamp),
        0,
    );
    st.push_bytes(b"c\n", &eng, &nc(), None, Some(&mut stamp), 0);
    assert_eq!(st.lines[0].at_ms(), Some(1_700_000_000_000));
    assert_eq!(st.lines[1].at_ms(), Some(1_700_000_000_000));
    assert_eq!(st.lines[2].at_ms(), None);
    // reset_with / 分隔行一律不带接收时间
    st.reset_with(b"d\n", 0, &eng, &nc(), None);
    st.insert_separator(crate::i18n::t("banner.rotation_short"));
    assert_eq!(st.lines[0].at_ms(), None);
    assert_eq!(st.lines[1].at_ms(), None);
}

#[test]
fn counts_of_only_sums_enabled_sources() {
    // 时间线来源开关:级别计数只汇总参与中的来源
    let cfg = crate::level::builtin_configs();
    let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
    let mut st = LineStore::new(100);
    st.push_bytes(b"ERROR a\nINFO b\n", &eng, &nc(), None, None, 0);
    st.push_bytes(b"ERROR c\n  stack\nWARN d\n", &eng, &nc(), None, None, 1);

    let all = st.counts_of(&[true, true], false);
    assert_eq!(all[crate::level::ERROR as usize], 2);
    assert_eq!(all[crate::level::INFO as usize], 1);
    assert_eq!(all[crate::level::WARN as usize], 1);

    let first = st.counts_of(&[true, false], false);
    assert_eq!(first[crate::level::ERROR as usize], 1);
    assert_eq!(first[crate::level::INFO as usize], 1);
    assert_eq!(first[crate::level::WARN as usize], 0);

    let second = st.counts_of(&[false, true], false);
    assert_eq!(second[crate::level::ERROR as usize], 1);
    assert_eq!(second[crate::level::WARN as usize], 1);
    // 跟随口径下,无级别续行计入同一来源上一条已知级别
    let follow = st.counts_of(&[false, true], true);
    assert_eq!(follow[crate::level::ERROR as usize], 2);
}

#[test]
fn source_counts_survive_merge_and_retain() {
    // 整体并入 / 删除来源后,按来源计数仍然正确
    let cfg = crate::level::builtin_configs();
    let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
    let mut src = LineStore::new(100);
    src.push_bytes(b"ERROR a\nINFO b\n", &eng, &nc(), None, None, 0);
    let block = std::mem::take(&mut src.lines);
    let mut st = LineStore::new(100);
    st.adopt_block(block, Vec::new(), 1);
    let only1 = st.counts_of(&[false, true], false);
    assert_eq!(only1[crate::level::ERROR as usize], 1);
    assert_eq!(only1[crate::level::INFO as usize], 1);

    st.retain_src(1);
    assert!(st.counts_of(&[true, true], false).iter().all(|c| *c == 0));
}

#[test]
fn unlevelled_lines_inherit_previous_level() {
    // 无级别续行沿用上一条已知级别;分隔行之后重新开始;文件开头没有可跟随的级别
    let cfg = crate::level::builtin_configs();
    let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
    let mut st = LineStore::new(100);
    st.push_bytes(
        b"ERROR boom\n  at a\n  at b\nINFO ok\n  detail\n",
        &eng,
        &nc(),
        None,
        None,
        0,
    );
    st.insert_separator("rotated");
    st.push_bytes(b"  orphan\n", &eng, &nc(), None, None, 0);

    let inh: Vec<u8> = st.lines.iter().map(|l| l.inherit).collect();
    assert_eq!(
        inh,
        vec![
            crate::level::ERROR,
            crate::level::ERROR,
            crate::level::ERROR,
            crate::level::INFO,
            crate::level::INFO,
            crate::level::SEP,
            crate::level::NONE,
        ]
    );
    assert_eq!(st.counts[crate::level::NONE as usize], 4);
    assert_eq!(st.follow_counts[crate::level::ERROR as usize], 3);
    assert_eq!(st.follow_counts[crate::level::INFO as usize], 2);

    // 重判定后继承链同步重算:只保留 INFO 规则,原 ERROR 行变为无级别
    let only_info = crate::level::LevelConfig {
        id: "test-info".into(),
        name: "test-info".into(),
        enabled: true,
        built_in: false,
        rules: vec![crate::level::Rule {
            auto: true,
            level: crate::level::INFO,
            regex: r"\b(INFO)\b".into(),
            flags: "".into(),
        }],
    };
    let eng2 = crate::level::Engine::compile_ids(&[only_info], &["test-info".to_string()]);
    let n = st.lines.len();
    st.relevel_range(&eng2, &nc(), 0, n);
    assert_eq!(st.follow_counts[crate::level::ERROR as usize], 0);
    assert_eq!(st.follow_counts[crate::level::INFO as usize], 2);
    assert_eq!(
        st.lines[0].inherit,
        crate::level::NONE,
        "开头没有已知级别可跟随"
    );
}

#[test]
fn ansi_sequences_are_stripped_before_level_detection() {
    let cfg = crate::level::builtin_configs();
    let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
    let mut st = LineStore::new(10);
    st.push_bytes(b"\x1b[31mERROR\x1b[0m boom\n", &eng, &nc(), None, None, 0);

    assert_eq!(&*st.lines[0].text, "ERROR boom");
    assert_eq!(st.lines[0].level, crate::level::ERROR);
    assert_eq!(st.lines[0].ansi.len(), 1);
    assert_eq!(st.lines[0].ansi[0].start, 0);
    assert_eq!(st.lines[0].ansi[0].end, 5);
    assert_eq!(st.counts[crate::level::ERROR as usize], 1);
}

#[test]
fn formats_local_time_with_millis() {
    let cst = 8 * 3600; // UTC+8
    assert_eq!(fmt_local_time(0, cst), "08:00:00.000");
    assert_eq!(fmt_local_time(1_700_000_000_123, cst), "06:13:20.123");
    assert_eq!(fmt_local_time(0, 0), "00:00:00.000");
}

#[test]
fn merged_blocks_are_ordered_and_mid_insert_shifts_tail() {
    let mut st = LineStore::new(100);
    let mk = |ts: i64, text: &str, src: u8| Line {
        text: text.into(),
        ansi: Box::default(),
        level: NONE,
        inherit: NONE,
        at: NONE_TS,
        ts,
        est: false,
        src,
        ts_end: TS_END_NONE,
        ts_prec: crate::timestamps::Precision::Fraction,
        ts_fact: crate::timestamps::FactParts::none(),
    };
    // 源 0 先来两批
    assert_eq!(
        st.insert_block(vec![mk(10, "a", 0), mk(20, "b", 0)], Vec::new()),
        0
    );
    // 源 1 的行插到中间
    let pos = st.insert_block(vec![mk(15, "c", 1)], Vec::new());
    assert_eq!(pos, 1);
    let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
    assert_eq!(texts, vec!["a", "c", "b"]);
    // 同一毫秒按来源号排,保证确定性
    st.insert_block(vec![mk(20, "d", 1)], Vec::new());
    let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
    assert_eq!(texts, vec!["a", "c", "b", "d"]);
    assert_eq!(st.counts[NONE as usize], 4);
}

#[test]
fn separators_stay_at_tail_and_survive_merging() {
    let mut st = LineStore::new(100);
    let line = |ts: i64, text: &str| Line {
        text: text.into(),
        ansi: Box::default(),
        level: NONE,
        inherit: NONE,
        at: NONE_TS,
        ts,
        est: false,
        src: 0,
        ts_end: TS_END_NONE,
        ts_prec: crate::timestamps::Precision::Fraction,
        ts_fact: crate::timestamps::FactParts::none(),
    };
    st.insert_block(vec![line(100, "a")], Vec::new());
    st.insert_separator("rotated");
    st.insert_block(vec![line(90, "late")], Vec::new());
    let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
    assert_eq!(texts, vec!["late", "a", "rotated"]);
}

#[test]
fn adopted_block_is_remapped_and_merged_by_time() {
    // 聚合:A 标签的行接管成源 1,与源 0 按时间交错,来源号全部改写
    let mut st = LineStore::new(100);
    let line = |ts: i64, text: &str, src: u8| Line {
        text: text.into(),
        ansi: Box::default(),
        level: NONE,
        inherit: NONE,
        at: NONE_TS,
        ts,
        est: false,
        src,
        ts_end: TS_END_NONE,
        ts_prec: crate::timestamps::Precision::Fraction,
        ts_fact: crate::timestamps::FactParts::none(),
    };
    st.adopt_block(vec![line(10, "a1", 0), line(30, "a2", 0)], Vec::new(), 0);
    st.adopt_block(vec![line(20, "b1", 9), line(25, "b2", 9)], Vec::new(), 1);
    let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
    assert_eq!(texts, vec!["a1", "b1", "b2", "a2"]);
    assert!(st.lines.iter().all(|l| l.src <= 1));
    assert_eq!(st.counts[NONE as usize], 4);
}

#[test]
fn retain_src_drops_only_that_source_and_recounts() {
    let mut st = LineStore::new(100);
    let line = |text: &str, src: u8| Line {
        text: text.into(),
        ansi: Box::default(),
        level: INFO,
        inherit: INFO,
        at: NONE_TS,
        ts: 1,
        est: false,
        src,
        ts_end: TS_END_NONE,
        ts_prec: crate::timestamps::Precision::Fraction,
        ts_fact: crate::timestamps::FactParts::none(),
    };
    st.insert_block(vec![line("a", 0), line("b", 1)], Vec::new());
    st.retain_src(1);
    assert_eq!(st.len(), 1);
    assert_eq!(st.counts[INFO as usize], 1);
}

#[test]
fn two_sources_merge_by_time_without_mixing_inheritance() {
    // 两个来源交替追加:按时间并入,级别/时间继承各自独立
    let cfg = crate::level::builtin_configs();
    let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
    let mut st = LineStore::new(1000);
    let mut a = Stamper::new(test_engine(), Some(1_700_000_000_000), 0);
    let mut b = Stamper::new(test_engine(), Some(1_700_000_000_000), 0);
    let (mut pa, mut pb) = (NONE, NONE);

    let mut block_a: Vec<Line> = vec![
        annotate(
            "2026-11-25T09:30:03Z ERROR boom".to_string(),
            &eng,
            &nc(),
            Some(&mut a),
            None,
            0,
            &mut pa,
        )
        .0,
        annotate(
            "  at Foo.java:42".to_string(),
            &eng,
            &nc(),
            Some(&mut a),
            None,
            0,
            &mut pa,
        )
        .0,
    ];
    st.insert_block(std::mem::take(&mut block_a), Vec::new());

    let block_b = vec![
        annotate(
            "2026-11-25T09:30:01Z INFO started".to_string(),
            &eng,
            &nc(),
            Some(&mut b),
            None,
            1,
            &mut pb,
        )
        .0,
        annotate(
            "2026-11-25T09:30:05Z INFO ready".to_string(),
            &eng,
            &nc(),
            Some(&mut b),
            None,
            1,
            &mut pb,
        )
        .0,
    ];
    // 源 1 的历史整体晚到:插到源 0 的时间前面/中间
    assert_eq!(st.insert_block(block_b, Vec::new()), 0);

    let texts: Vec<(&str, u8)> = st.lines.iter().map(|l| (l.text.as_ref(), l.src)).collect();
    assert_eq!(texts[0].1, 1);
    assert_eq!(texts[1].0, "2026-11-25T09:30:03Z ERROR boom");
    assert_eq!(texts[2].0, "  at Foo.java:42");
    assert_eq!(texts[3].1, 1);
    // 续行的时间与级别都继承同一个来源
    assert_eq!(st.lines[2].ts, st.lines[1].ts);
    assert!(st.lines[2].est);
    assert_eq!(st.lines[2].inherit, crate::level::ERROR);
    assert_eq!(st.lines[3].level, crate::level::INFO);
}

#[test]
fn line_struct_stays_slim() {
    // 内存优化的回归锚点:Line 64B,AnsiSpan 20B(打包样式)。
    //
    // 56B → 64B 的由来:新增 ts_prec(时间精度,1 字节)时原布局已恰好占满
    // 56B(8 的倍数),再加 1 字节即跳一档对齐。收益是表格时间列能按原文粒度
    // 显示(不编造毫秒),代价约 8B/行(20 万行 ≈ 1.6MB)。
    // 另:把 ts_prec 打包进 ts_end 的高位可回到 56B,但会让偏移读写处处做位运算,
    // 可读性代价大于这点收益,故不采用。若将来字段再涨,请一并复核该决定。
    assert_eq!(std::mem::size_of::<Line>(), 64);
    assert_eq!(std::mem::size_of::<crate::ansi::AnsiSpan>(), 20);
}

#[test]
fn inferred_parts_are_marked_for_dimming() {
    use crate::timestamps::{FactParts, Precision};
    let cst = 8 * 3600;
    // 原文完整(年月日时分秒毫秒都有):无推断段,不淡显
    let (t, inf) = fmt_time_with_facts(
        1_700_000_000_123,
        cst,
        Precision::Fraction,
        FactParts::all_fact(),
    );
    assert_eq!(t, "2023-11-15 06:13:20.123");
    assert!(inf.is_empty(), "全部来自原文时不应有推断段");

    // syslog 类:月日是原文,年是推算 → 年的 4 个字符淡显
    let mut f = FactParts::default();
    f.insert(FactParts::MONTH_DAY);
    f.insert(FactParts::TIME);
    let (t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Second, f);
    assert_eq!(t, "2023-11-15 06:13:20");
    assert_eq!(inf, vec![0..4], "只有年份段是推断");

    // 只有时刻(日期全推算):年月日淡显,时刻保留原文色
    let mut f = FactParts::default();
    f.insert(FactParts::TIME);
    let (_t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Second, f);
    assert_eq!(inf, vec![0..4, 5..7, 8..10], "年月日三段为推断");

    // 到秒但原文无毫秒:不显示毫秒(无推断段在该位置)
    let (t, inf) = fmt_time_with_facts(
        1_700_000_000_000,
        cst,
        Precision::Second,
        FactParts::all_fact(),
    );
    assert_eq!(t, "2023-11-15 06:13:20");
    assert!(inf.is_empty());

    // 毫秒为推算(原文到秒,格式仍显示毫秒时):仅毫秒段淡显
    let mut f = FactParts::default();
    f.insert(FactParts::YEAR);
    f.insert(FactParts::MONTH_DAY);
    f.insert(FactParts::TIME);
    let (_t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Fraction, f);
    assert_eq!(inf, vec![20..23], "毫秒段为推断");
}

#[test]
fn ts_end_marks_the_raw_timestamp_prefix() {
    // 表格视图剥离的依据:有行内时间戳时记录结束偏移,续行/无时间行不剥离
    let eng = no_engine();
    let mut st = LineStore::new(100);
    let mut stamp = plain_stamper();
    st.push_bytes(
        b"2026-11-25T09:30:01Z hello\nno stamp here\n",
        &eng,
        &nc(),
        None,
        Some(&mut stamp),
        0,
    );
    assert_eq!(st.lines[0].ts_end, 20);
    assert_eq!(st.lines[1].ts_end, crate::timestamps::TS_END_NONE);
    // 分隔行同样没有可剥离前缀
    st.insert_separator("rotated");
    assert_eq!(st.lines[2].ts_end, crate::timestamps::TS_END_NONE);
}

#[test]
fn field_spans_stay_parallel_across_operations() {
    // 扩展列提取结果与行平行:追加、并入、环形丢弃、按源清理后都不错位
    let cfgs = vec![crate::columns::ColumnConfig {
        id: "pid".into(),
        name: "pid".into(),
        regex: r"pid=(?<v>\d+)".into(),
        enabled: true,
        width: 0.0,
        ellipsis: crate::columns::Ellipsis::default(),
    }];
    let cols = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
    let eng = no_engine();
    let mut st = LineStore::new(100);
    st.push_bytes(b"pid=1 a\nplain\npid=2 b\n", &eng, &cols, None, None, 0);
    assert_eq!(st.fields.len(), 3);
    assert_eq!(st.fields[0].as_ref(), [(0u8, 4u32, 5u32)]);
    assert!(st.fields[1].is_empty());

    // 中间插入块:提取结果随行同位置并入(全部无时间时按原有顺序追加在尾部)
    let mut prev = NONE;
    let (l, f) = annotate(
        "pid=9 mid".to_string(),
        &eng,
        &cols,
        None,
        None,
        1,
        &mut prev,
    );
    st.insert_block(vec![l], vec![f]);
    let mid = st
        .lines
        .iter()
        .position(|l| l.text.as_ref() == "pid=9 mid")
        .unwrap();
    assert_eq!(st.fields[mid].as_ref(), [(0u8, 4u32, 5u32)]);
    assert_eq!(st.fields.len(), st.lines.len());

    // 环形丢弃:平行表同步缩短
    st.max_lines = 2;
    st.push_bytes(b"pid=3 c\n", &eng, &cols, None, None, 0);
    assert_eq!(st.fields.len(), st.lines.len());
    assert!(st.fields.iter().all(|f| f.len() == 1));

    // 按源清理:行与提取结果一起消失
    st.retain_src(0);
    assert_eq!(st.fields.len(), st.lines.len());
    st.clear();
    assert!(st.fields.is_empty());
}

#[test]
fn byte_budget_drops_oldest_lines() {
    // 字节预算:纯文本累计超过上限时从头丢弃,至少保留最后一行
    let eng = no_engine();
    let mut st = LineStore::new(1000);
    st.max_bytes = 8;
    st.push_bytes(b"aaaa\nbbbb\ncccc\n", &eng, &nc(), None, None, 0);
    assert_eq!(st.len(), 2, "12B 文本超出 8B 预算,应从头丢弃到只剩 2 行");
    assert_eq!(st.dropped, 1);
    assert!(st.text_bytes <= 8);

    // 行数上限仍然同时生效
    st.max_bytes = 0;
    st.max_lines = 1;
    st.push_bytes(b"dddd\n", &eng, &nc(), None, None, 0);
    assert!(st.len() <= 1);
}

#[test]
fn heap_bytes_tracks_lines_and_text() {
    let eng = no_engine();
    let mut st = LineStore::new(100);
    assert_eq!(st.heap_bytes(), 0);
    st.push_bytes(b"hello\n", &eng, &nc(), None, None, 0);
    let expect = std::mem::size_of::<Line>() * st.lines.capacity() + 5;
    assert_eq!(st.heap_bytes(), expect);
}

#[test]
fn splitter_partial_transfer_keeps_tail() {
    // 标签被并入时间线:未成行的尾巴要交给新成员的切行器,不能丢
    let mut a = LineSplitter::new();
    assert_eq!(a.push(b"done\nhalf"), vec!["done".to_string()]);
    let rest = a.take();
    assert_eq!(rest, b"half".to_vec());
    assert!(a.push(b"x").is_empty());
    let mut b = LineSplitter::new();
    b.adopt(rest);
    assert_eq!(b.push(b"-more\n"), vec!["half-more".to_string()]);
}

#[test]
fn splitter_keeps_partial_line_across_batches() {
    let mut sp = LineSplitter::new();
    assert!(sp.push(b"abc").is_empty());
    let v = sp.push(b"def\nxy");
    assert_eq!(v, vec!["abcdef".to_string()]);
    assert_eq!(sp.push(b"z\n"), vec!["xyz".to_string()]);
}
