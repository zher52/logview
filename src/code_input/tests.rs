// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

#[test]
fn shell_tokens_cover_and_classify() {
    let src = "ssh -W %h:%p bastion # 跳板机\necho \"$HOME\" | grep 'x' 2>&1";
    let out = shell_decorations(src, false);
    let mut at = 0;
    for d in &out {
        assert!(d.range.start >= at, "区间重叠: {src:?}");
        assert!(src.is_char_boundary(d.range.start));
        assert!(src.is_char_boundary(d.range.end));
        at = d.range.end;
    }
    let has = |needle: &str| out.iter().any(|d| &src[d.range.clone()] == needle);
    assert!(has("ssh"), "命令名应着色");
    assert!(has("-W"), "选项应着色");
    assert!(has("%h"), "代理占位符应着色");
    assert!(has("# 跳板机"), "注释应着色");
    assert!(has("\"$HOME\""), "双引号字符串应着色");
    assert!(has(">&1"), "重定向应着色");
}

#[test]
fn chrono_format_directives_are_tokenized() {
    let src = "%Y-%m-%d %H:%M:%S%.3f %:z %Q 文本";
    let out = chrono_decorations(src, false);
    // 覆盖全文、区间不重叠
    let mut at = 0;
    for d in &out {
        assert!(d.range.start >= at);
        assert!(src.is_char_boundary(d.range.start) && src.is_char_boundary(d.range.end));
        at = d.range.end;
    }
    assert_eq!(at, src.len());
    // %Q 非法:该片段用错误色(与合法指令不同)
    let bad = out
        .iter()
        .find(|d| &src[d.range.clone()] == "%Q")
        .expect("应包含 %Q 片段");
    let good = out
        .iter()
        .find(|d| &src[d.range.clone()] == "%Y")
        .expect("应包含 %Y 片段");
    assert_ne!(
        bad.style.color, good.style.color,
        "非法指令必须与合法指令不同色"
    );
}

/// 词法片段必须首尾相接、覆盖全文,且不切断 UTF-8 字符
fn check(src: &str) -> Vec<(Range<usize>, RxTok)> {
    let toks = tokenize(src);
    let mut at = 0;
    for (r, _) in &toks {
        assert_eq!(r.start, at, "区间不连续: {src:?}");
        assert!(src.is_char_boundary(r.start) && src.is_char_boundary(r.end));
        at = r.end;
    }
    assert_eq!(at, src.len(), "未覆盖全文: {src:?}");
    toks
}

#[test]
fn covers_text_without_gaps() {
    for src in [
        "",
        r"\b(TRACE|DEBUG|INFO|NOTICE|WARN|WARNING|ERROR|ERR|FATAL)\b",
        r#"(?:^|[\s"'\[])(?:level|lvl|severity)[=:](\w+)"#,
        r"\[([TDIWEVF])\]",
        r"^a{2,4}?b+?c*?$",
        r"[^\d]+\.\d{3}",
        "中文[日志]级别",
    ] {
        check(src);
    }
}

#[test]
fn classifies_common_tokens() {
    let toks = tokenize(r"\b(ERROR)\b");
    let kinds: Vec<RxTok> = toks.iter().map(|(_, k)| *k).collect();
    assert_eq!(
        kinds,
        vec![
            RxTok::Escape,  // \b
            RxTok::Group,   // (
            RxTok::Literal, // ERROR
            RxTok::Group,   // )
            RxTok::Escape,  // \b
        ]
    );
}

#[test]
fn non_quantifier_braces_stay_literal() {
    let toks = tokenize("a{b}");
    assert!(toks.iter().all(|(_, k)| *k == RxTok::Literal));
    let toks = tokenize("a{2,3}");
    assert_eq!(toks.last().map(|(_, k)| *k), Some(RxTok::Quant));
}

#[test]
fn character_class_swallows_escapes() {
    let toks = tokenize(r"[\]]\d");
    assert_eq!(toks[0].1, RxTok::Class);
    assert_eq!(toks[1].1, RxTok::Escape);
}
