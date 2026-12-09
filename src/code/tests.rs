// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;
use gpui_kit::base::input::Point;

fn test_palette() -> CodePalette {
    CodePalette::from_theme(crate::theme::palette(true))
}

/// 行内区间是否覆盖了指定类别(按范围重叠判定,容忍精确边界差异)
fn classes_overlapping(spans: &[(u32, u32, Class)], range: (usize, usize)) -> Vec<Class> {
    spans
        .iter()
        .filter(|(a, b, _)| (*a as usize) < range.1 && (*b as usize) > range.0)
        .map(|(_, _, c)| *c)
        .collect()
}

#[test]
fn detects_language_by_extension() {
    assert_eq!(lang_for_path("a/b/main.rs"), Some(Lang::Rust));
    assert_eq!(lang_for_path("config.JSON"), Some(Lang::Json));
    assert_eq!(lang_for_path("x.yaml"), Some(Lang::Yaml));
    assert_eq!(lang_for_path("app.log"), None);
    assert_eq!(lang_for_path("Makefile"), None);
    assert_eq!(lang_for_path("query.sql"), Some(Lang::Sql));
    assert_eq!(lang_for_path("setup.bat"), Some(Lang::Bat));
    assert_eq!(lang_for_path("run.cmd"), Some(Lang::Bat));
    assert_eq!(lang_for_path("deploy.ps1"), Some(Lang::Ps1));
    assert_eq!(lang_for_path("mod.psm1"), Some(Lang::Ps1));
}

#[test]
fn json_line_highlights_key_string_number() {
    let spans = doc_spans(Lang::Json, r#"  "name": "logview", "n": 42, "ok": true"#);
    let row = spans.row(0);
    assert!(
        classes_overlapping(row, (2, 8)).contains(&Class::Key),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (10, 19)).contains(&Class::Str),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (26, 28)).contains(&Class::Number),
        "{row:?}"
    );
    assert!(row.iter().any(|s| s.2 == Class::Keyword), "{row:?}");
}

#[test]
fn rust_line_highlights_keyword_fn_and_comment() {
    let spans = doc_spans(Lang::Rust, "pub fn main() { // 入口");
    let row = spans.row(0);
    assert!(
        classes_overlapping(row, (0, 3)).contains(&Class::Keyword),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (4, 6)).contains(&Class::Keyword),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (16, 18)).contains(&Class::Comment),
        "{row:?}"
    );
}

#[test]
fn python_comment_and_string() {
    let spans = doc_spans(Lang::Python, "def f(x):  # 注释");
    let row = spans.row(0);
    assert_eq!(
        classes_overlapping(row, (0, 3)).first(),
        Some(&Class::Keyword)
    );
    assert!(
        classes_overlapping(row, (11, 13)).contains(&Class::Comment),
        "{row:?}"
    );
}

#[test]
fn sql_keywords_and_strings() {
    let spans = doc_spans(
        Lang::Sql,
        "SELECT name, age FROM users WHERE id = 1; -- 备注",
    );
    let row = spans.row(0);
    assert!(
        classes_overlapping(row, (0, 6)).contains(&Class::Keyword),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (39, 40)).contains(&Class::Number),
        "{row:?}"
    );
    assert!(
        classes_overlapping(row, (42, 44)).contains(&Class::Comment),
        "{row:?}"
    );
}

#[test]
fn bat_and_powershell_have_comments() {
    // Batch 文法把 REM 词本身标为关键字,注释从其后开始
    let bat = doc_spans(Lang::Bat, "REM 初始化\n@echo off");
    assert!(
        classes_overlapping(bat.row(0), (4, 8)).contains(&Class::Comment),
        "{:?}",
        bat.row(0)
    );
    let ps1 = doc_spans(Lang::Ps1, "# 注释\nGet-Process");
    assert!(
        classes_overlapping(ps1.row(0), (0, 2)).contains(&Class::Comment),
        "{:?}",
        ps1.row(0)
    );
    assert!(!ps1.row(1).is_empty(), "PowerShell 函数应有任意着色");
}

/// Markdown 预览围栏着色入口:代码块对象 + 语言标签 → 非空样式区间
#[test]
fn code_block_highlighter_colors_fenced_sql() {
    let cb = CodeBlock::from_code("SELECT 1; -- 备注", Some("sql"));
    let spans = highlight_code_block(&cb);
    assert!(!spans.is_empty(), "围栏代码块应着色");
    assert!(spans.iter().all(|(_, st)| st.color.is_some()));
}

/// 未知语言的围栏返回空区间(按纯文本),不 panic
#[test]
fn code_block_highlighter_ignores_unknown_language() {
    let cb = CodeBlock::from_code("plain text", Some("no-such-lang"));
    assert!(highlight_code_block(&cb).is_empty());
    let cb = CodeBlock::from_code("plain text", Option::<&str>::None);
    assert!(highlight_code_block(&cb).is_empty());
}

/// syntect 升级的核心收益:块注释跨行延续(旧逐行实现做不到)
#[test]
fn block_comment_spans_lines() {
    let text = "let a = 1; /* 多行\n注释继续 */\nlet b = 2;\n";
    let spans = doc_spans(Lang::Rust, text);
    assert!(
        classes_overlapping(spans.row(1), (0, 5)).contains(&Class::Comment),
        "第二行应整体在注释内:{:?}",
        spans.row(1)
    );
    assert!(
        classes_overlapping(spans.row(2), (0, 3)).contains(&Class::Keyword),
        "注释结束后的行应恢复正常着色:{:?}",
        spans.row(2)
    );
}

fn test_edit(start: usize, old_end: usize, new_end: usize) -> InputEdit {
    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: Point { row: 0, column: 0 },
        old_end_position: Point { row: 0, column: 0 },
        new_end_position: Point { row: 0, column: 0 },
    }
}

/// 样式区间必须升序、不重叠且铺满请求区间
fn assert_cover(hl: &CodeHighlighter, range: Range<usize>) {
    let seg = hl.styles_in(range.clone());
    assert_eq!(seg.first().map(|(r, _)| r.start), Some(range.start));
    assert_eq!(seg.last().map(|(r, _)| r.end), Some(range.end));
    let mut pos = range.start;
    for (r, _) in &seg {
        assert_eq!(r.start, pos, "{seg:?}");
        assert!(r.end > r.start, "{seg:?}");
        pos = r.end;
    }
}

#[test]
fn highlighter_styles_cover_the_whole_range() {
    let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
    hl.set_text("fn main() { // 中文注释 🚀\nlet x = 1;\n}\n");
    assert_cover(&hl, 0..hl.len());
}

#[test]
fn highlighter_incremental_edit_keeps_coverage() {
    let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
    hl.set_text("aaa\nbbb\nccc\n");
    // 把 "bbb" 改成 "bxx /* c" 并在下一行延续注释:跨行状态必须随之更新
    let new_text = "aaa\nbxx /* c\nd */\nccc\n";
    hl.apply_edit(new_text, test_edit(4, 7, 14));
    assert_eq!(hl.text(), new_text);
    assert_cover(&hl, 0..hl.len());
    let spans = &hl.spans;
    assert!(
        spans
            .get(1)
            .map(|s| s.iter().any(|(_, _, c)| *c == Class::Comment))
            == Some(true),
        "编辑行应有注释:{:?}",
        spans.get(1)
    );
}

#[test]
fn highlighter_multibyte_ranges_never_panic() {
    let mut hl = CodeHighlighter::new(Lang::Rust, test_palette());
    hl.set_text("fn main() { let 变量 = \"值\"; // 🚀\n}\n");
    // 任意区间(含字符中间)都不 panic 且落在字符边界
    for start in 0..hl.len() {
        let seg = hl.styles_in(start..hl.len());
        if let Some((r, _)) = seg.first() {
            assert!(hl.text().is_char_boundary(r.start), "start={start}");
        }
    }
}

/// 回归:注释/字符串之外的裸多字节字符不得 panic
#[test]
fn bare_multibyte_outside_strings_and_comments_is_safe() {
    let cases = [
        (Lang::Python, "日志 = get_logger()"),
        (Lang::Yaml, "title: 中文值"),
        (Lang::Rust, "let 变量 = 1; // 注释 🚀"),
        (Lang::Toml, "name = 张三"),
        (Lang::Sh, "echo 你好"),
        (Lang::Js, "const x = 变量; // λ"),
        (Lang::Markdown, "这是**普通**文本段落"),
        (Lang::Sql, "SELECT 备注 FROM 日志表;"),
        (Lang::Bat, "echo 你好 > log.txt"),
        (Lang::Ps1, "Write-Host 中文消息"),
    ];
    for (lang, line) in cases {
        let spans = doc_spans(lang, line);
        for (a, b, _) in spans.row(0) {
            assert!(
                line.is_char_boundary(*a as usize) && line.is_char_boundary(*b as usize),
                "{lang:?} {line:?} 区间 {a}..{b} 切进字符中间"
            );
        }
        let _ = highlight_text(lang, line, test_palette());
    }
}

#[test]
fn percent_decoding_handles_spaces_and_utf8() {
    assert_eq!(percent_decode("a%20b.png"), "a b.png");
    assert_eq!(percent_decode("%E4%B8%AD%20x"), "中 x");
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("%zz"), "%zz");
}

#[test]
fn fence_tags_map_to_languages() {
    assert_eq!(lang_for_tag("rust"), Some(Lang::Rust));
    assert_eq!(lang_for_tag("JS"), Some(Lang::Js));
    assert_eq!(lang_for_tag("bash"), Some(Lang::Sh));
    assert_eq!(lang_for_tag("sql"), Some(Lang::Sql));
    assert_eq!(lang_for_tag("bat"), Some(Lang::Bat));
    assert_eq!(lang_for_tag("powershell"), Some(Lang::Ps1));
    assert_eq!(lang_for_tag("no-such-lang"), None);
}

#[test]
fn missing_local_images_become_hint_text() {
    let dir = std::env::temp_dir();
    let md = "![图](./no-such-file-xyz.png)\n![](https://example.com/a.png)\n```\n![x](./no-such.png)\n```\n";
    let out = stub_missing_images(md, &dir);
    // 提示文案跟随界面语言，用同一个 i18n 入口生成期望值，避免测试并行切换 locale 时误判
    let expected = crate::i18n::tf(
        "error.markdown.image_missing_alt",
        &[
            ("decoded", "./no-such-file-xyz.png".to_string()),
            ("alt", "图".to_string()),
        ],
    );
    assert!(out.contains(&expected), "{out}");
    assert!(out.contains("https://example.com/a.png"), "{out}");
    assert_eq!(out.matches('⚠').count(), 1, "围栏内不应改写:{out}");
}

#[test]
fn code_block_highlights_use_absolute_offsets() {
    let pal = test_palette();
    let spans = highlight_text(Lang::Rust, "let a = 1;\nfn b() {}\n", pal);
    assert!(
        spans
            .iter()
            .any(|(r, st)| r.start >= 11 && st.color == Some(pal.keyword)),
        "{spans:?}"
    );
}
