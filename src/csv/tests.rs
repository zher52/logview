// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::*;

fn load(text: &str, d: Delimiter, header: HeaderMode) -> CsvDoc {
    CsvDoc::load(
        PathBuf::from("/tmp/test.csv"),
        CsvLoad {
            text: text.to_string(),
            bytes: Some(text.as_bytes().to_vec()),
            encoding: "UTF-8",
            bom: false,
            delimiter: Some(d),
            header,
            max_rows: DEFAULT_MAX_ROWS,
            prefer_tab: d == Delimiter::Tab,
            truncated: false,
        },
    )
}

// ---- 5.1 解析 ----

#[test]
fn detects_all_four_delimiters() {
    assert_eq!(detect_delimiter("a,b,c\n1,2,3\n", false), Delimiter::Comma);
    assert_eq!(
        detect_delimiter("a\tb\tc\n1\t2\t3\n", false),
        Delimiter::Tab
    );
    assert_eq!(
        detect_delimiter("a;b;c\n1;2;3\n", false),
        Delimiter::Semicolon
    );
    assert_eq!(detect_delimiter("a|b|c\n1|2|3\n", false), Delimiter::Pipe);
}

#[test]
fn tsv_prefers_tab_and_single_column_is_one() {
    assert_eq!(detect_delimiter("a\tb\n1\t2\n", true), Delimiter::Tab);
    let out = parse_text("only\nlines\n", Delimiter::Comma, HeaderMode::Never, 100);
    assert_eq!(out.ncols(), 1);
    assert_eq!(out.rows.len(), 2);
}

#[test]
fn quoted_fields_keep_delimiter_newline_and_escaped_quote() {
    let text = "a,b\n\"x,y\",\"line1\nline2\"\n\"say \"\"hi\"\"\",z\n";
    let out = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
    assert_eq!(out.rows.len(), 2);
    assert_eq!(out.rows[0][0], "x,y");
    assert_eq!(out.rows[0][1], "line1\nline2");
    assert_eq!(out.rows[1][0], "say \"hi\"");
    // 引号内的换行不应被当成新行
    assert_eq!(out.rows[1][1], "z");
}

#[test]
fn identifies_line_endings() {
    assert_eq!(LineEnding::detect("a,b\r\n1,2\r\n"), LineEnding::CrLf);
    assert_eq!(LineEnding::detect("a,b\n1,2\n"), LineEnding::Lf);
    assert_eq!(LineEnding::detect("a,b\r1,2\r"), LineEnding::Cr);
}

#[test]
fn blank_lines_trailing_empty_and_ragged() {
    let text = "a,b,c\n\n1,2,\n3,4,5,6\n";
    let out = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
    assert_eq!(out.ncols(), 4, "长行扩展列");
    assert_eq!(out.rows.len(), 2, "空行被跳过");
    assert_eq!(out.rows[0], vec!["1", "2", "", ""]);
    assert_eq!(out.rows[1], vec!["3", "4", "5", "6"]);
    assert_eq!(CsvIssue::ragged_count(&out.issues), 1);
}

#[test]
fn empty_and_header_only_files() {
    let out = parse_text("", Delimiter::Comma, HeaderMode::Auto, 100);
    assert_eq!(out.ncols(), 1);
    assert!(out.rows.is_empty());

    let out = parse_text("a,b\n", Delimiter::Comma, HeaderMode::Always, 100);
    assert_eq!(out.columns, vec!["a", "b"]);
    assert!(out.rows.is_empty());
}

#[test]
fn header_detection_and_manual_override() {
    // 首行非空、互不重复、且数据列全为数值
    let head = vec![
        vec!["id".to_string(), "name".to_string()],
        vec!["1".to_string(), "2".to_string()],
    ];
    assert!(detect_header(&head));
    // 首行有重复:不是表头
    let dup = vec![
        vec!["id".to_string(), "id".to_string()],
        vec!["1".to_string(), "2".to_string()],
    ];
    assert!(!detect_header(&dup));
    // 首行有空:不是表头
    let empty = vec![
        vec!["id".to_string(), String::new()],
        vec!["1".to_string(), "2".to_string()],
    ];
    assert!(!detect_header(&empty));

    let text = "1,2\n3,4\n";
    let auto = parse_text(text, Delimiter::Comma, HeaderMode::Auto, 100);
    assert!(auto.columns.iter().all(|c| c.is_empty()));
    let always = parse_text(text, Delimiter::Comma, HeaderMode::Always, 100);
    assert_eq!(always.columns, vec!["1", "2"]);
}

#[test]
fn truncates_at_max_rows() {
    let text: String = (0..10).map(|i| format!("{i}\n")).collect();
    let out = parse_text(&text, Delimiter::Comma, HeaderMode::Never, 4);
    assert_eq!(out.rows.len(), 4);
    assert!(out.truncated);
}

#[test]
fn bold_round_trip_keeps_shape() {
    let text = "a,b\n\"x,y\",\"p\nq\"\n";
    let doc = load(text, Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.column_count(), 2);
    assert_eq!(doc.row_count(), 1);
    let again = doc.to_text();
    let reparsed = parse_text(&again, Delimiter::Comma, HeaderMode::Always, 100);
    assert_eq!(reparsed.rows[0][0], "x,y");
    assert_eq!(reparsed.rows[0][1], "p\nq");
}

// ---- 5.2 模型与编辑 ----

#[test]
fn cell_edit_and_undo_redo() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    assert!(doc.set_cell(0, 0, "9", false));
    assert_eq!(doc.cell(0, 0), "9");
    assert!(doc.can_undo());
    assert!(doc.undo());
    assert_eq!(doc.cell(0, 0), "1");
    assert!(doc.redo());
    assert_eq!(doc.cell(0, 0), "9");
}

#[test]
fn cell_session_coalesces_into_one_edit() {
    let mut doc = load("a\n1\n", Delimiter::Comma, HeaderMode::Always);
    doc.set_cell(0, 0, "12", true);
    doc.set_cell(0, 0, "123", true);
    assert_eq!(doc.undo.len(), 1, "连续输入合并为一条撤销记录");
    doc.undo();
    assert_eq!(doc.cell(0, 0), "1");
    assert!(!doc.can_undo());
}

#[test]
fn row_insert_and_delete_keep_shape() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    let ids = doc.insert_rows(0, 2);
    assert_eq!(doc.row_count(), 3);
    assert!(doc.rows.iter().all(|r| r.cells.len() == 2));
    assert_eq!(doc.delete_rows(&ids), 2);
    assert_eq!(doc.row_count(), 1);
    assert!(doc.undo());
    assert_eq!(doc.row_count(), 3);
}

#[test]
fn column_ops_keep_rows_aligned() {
    let mut doc = load("a,b\n1,2\n3,4\n", Delimiter::Comma, HeaderMode::Always);
    let id = doc.insert_column(1, None);
    assert_eq!(doc.column_count(), 3);
    assert!(doc.rows.iter().all(|r| r.cells.len() == 3));
    doc.rename_column(1, "mid").unwrap();
    assert_eq!(doc.column_name(1), "mid");
    assert_eq!(doc.cell(0, 2), "2", "右侧列右移");
    doc.move_column(1, 2);
    assert_eq!(doc.column_name(2), "mid");
    assert_eq!(doc.cell(0, 0), "1");
    assert_eq!(doc.cell(0, 1), "2");
    assert!(doc.delete_column(0));
    assert_eq!(doc.column_count(), 2);
    assert!(doc.undo());
    assert_eq!(doc.column_count(), 3);
    assert_eq!(doc.cell(0, 0), "1");
    let _ = id;
}

#[test]
fn rename_rejects_empty_and_duplicate() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    assert!(doc.rename_column(0, "").is_err());
    assert!(doc.rename_column(0, "b").is_err());
    assert!(doc.rename_column(0, "c").is_ok());
}

#[test]
fn cannot_delete_last_column() {
    let mut doc = load("a\n1\n", Delimiter::Comma, HeaderMode::Always);
    assert!(!doc.delete_column(0));
}

#[test]
fn hidden_columns_stay_in_model_and_payload() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    let id = doc.column_id_at(1).unwrap();
    doc.set_hidden(id, true);
    assert_eq!(doc.visible_columns(), vec![0]);
    assert_eq!(doc.column_count(), 2);
    let text = doc.to_text();
    assert!(text.contains("a,b"), "隐藏列仍写盘: {text}");
}

#[test]
fn column_reorder_is_reflected_in_output() {
    let mut doc = load("a,b,c\n1,2,3\n", Delimiter::Comma, HeaderMode::Always);
    assert!(doc.move_column(0, 2));
    let text = doc.to_text();
    let first = text.lines().next().unwrap();
    assert_eq!(first, "b,c,a");
}

#[test]
fn filter_maps_to_source_rows() {
    let mut doc = load("a,b\n1,x\n2,y\n3,x\n", Delimiter::Comma, HeaderMode::Always);
    let col = doc.column_id_at(1).unwrap();
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "x".into(),
            regex: false,
            case_sensitive: false,
        }),
    );
    assert_eq!(doc.visible_rows(), &[0, 2]);
    // 编辑命中正确的源行
    assert!(doc.set_cell(2, 1, "z", false));
    assert_eq!(doc.visible_rows(), &[0], "提交后按当前筛选重算可见性");
    assert_eq!(doc.cell(2, 1), "z");
}

#[test]
fn row_visible_matches_visible_rows_without_rebuild() {
    let mut doc = load("a,b\n1,x\n2,y\n3,x\n", Delimiter::Comma, HeaderMode::Always);
    let col = doc.column_id_at(1).unwrap();
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "x".into(),
            regex: false,
            case_sensitive: false,
        }),
    );
    assert_eq!(doc.visible_rows(), &[0, 2]);
    assert!(doc.row_visible(0) && doc.row_visible(2));
    assert!(!doc.row_visible(1));
    assert!(!doc.row_visible(99), "越界行按不可见处理");
    // 新增行按同一谓词判定:被筛选隐藏时要能提示(与 visible_rows 一致)
    let ids = doc.insert_rows(1, 1);
    let ix = doc.row_index(ids[0]).unwrap();
    assert!(!doc.row_visible(ix), "空单元格不匹配列过滤");
    assert!(!doc.visible_rows().contains(&ix));
}

#[test]
fn regex_filter_and_bad_pattern_keeps_last_result() {
    let mut doc = load("a\nfoo\nbar\n", Delimiter::Comma, HeaderMode::Always);
    let col = doc.column_id_at(0).unwrap();
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "^f".into(),
            regex: true,
            case_sensitive: true,
        }),
    );
    assert_eq!(doc.visible_rows(), &[0]);
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "(".into(),
            regex: true,
            case_sensitive: true,
        }),
    );
    assert!(doc.filter_err.is_some());
    assert_eq!(doc.visible_rows(), &[0], "非法正则保留上一次有效结果");
    doc.clear_filters();
    assert_eq!(doc.visible_rows(), &[0, 1]);
}

#[test]
fn case_sensitivity_respected() {
    let mut doc = load("a\nFoo\n", Delimiter::Comma, HeaderMode::Always);
    let col = doc.column_id_at(0).unwrap();
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "foo".into(),
            regex: false,
            case_sensitive: true,
        }),
    );
    assert!(doc.visible_rows().is_empty());
    doc.set_filter(
        col,
        Some(ColumnFilter {
            text: "foo".into(),
            regex: false,
            case_sensitive: false,
        }),
    );
    assert_eq!(doc.visible_rows(), &[0]);
}

#[test]
fn paste_tsv_extends_rows_and_columns() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    assert!(doc.paste_tsv(1, 1, "x\ty\nz\tw\n"));
    assert_eq!(doc.column_count(), 3);
    assert_eq!(doc.row_count(), 3);
    assert_eq!(doc.cell(1, 1), "x");
    assert_eq!(doc.cell(1, 2), "y");
    assert_eq!(doc.cell(2, 1), "z");
    assert_eq!(doc.cell(2, 2), "w");
    assert!(doc.rows.iter().all(|r| r.cells.len() == 3));
}

#[test]
fn copy_tsv_quotes_when_needed() {
    let mut doc = load("a,b\n\"x,y\",z\n", Delimiter::Comma, HeaderMode::Always);
    // 字段内的制表符/换行在 TSV 里必须加引号;普通逗号不需要
    let _ = doc.set_cell(0, 1, "p\tq", false);
    let out = doc.copy_tsv(&[0], &[0, 1]);
    assert_eq!(out, "x,y\t\"p\tq\"\n");
}

#[test]
fn numeric_columns_sample_ratio_decides_alignment() {
    // id / price 全为数值;name 是文本;note 的非空样本 ["ok","3"] 里只有一半是数值
    let doc = load(
        "id,name,price,note\n1,w,9.99,ok\n2,g,19.5,\n3,d,5,3\n",
        Delimiter::Comma,
        HeaderMode::Always,
    );
    assert_eq!(doc.numeric_columns(), vec![true, false, true, false]);
    // 无表头时所有行都是数据,两列都判数值
    let doc = load("1,2\n3,4\n", Delimiter::Comma, HeaderMode::Never);
    assert_eq!(doc.numeric_columns(), vec![true, true]);
}

#[test]
fn numeric_columns_ratio_threshold_empty_and_ragged() {
    // a 列 5/5 数值;b 列 4/5 = 80% 仍算数值;c 列非空样本 x / y 都不是数值
    let doc = load(
        "a,b,c\n1,1,x\n2,2,y\n3,3,\n4,4,\n5,oops,\n",
        Delimiter::Comma,
        HeaderMode::Always,
    );
    assert_eq!(doc.numeric_columns(), vec![true, true, false]);
    // 恰好 80%(4/5)算数值列,75%(3/4)不算
    let doc = load("a\n1\n2\n3\n4\nx\n", Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.numeric_columns(), vec![true]);
    let doc = load("a\n1\n2\n3\nx\n", Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.numeric_columns(), vec![false]);
    // 全空列不算数值列;两侧空白不影响判定
    let doc = load("a,b\n 1 ,\n 2 ,\n", Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.numeric_columns(), vec![true, false]);
    // 参差行不越界:缺列的行不会把后面的列错位
    let doc = load("a,b\n1\n2,3,x\n", Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.numeric_columns(), vec![true, true, false]);
}

#[test]
fn numeric_columns_stop_sampling_per_column() {
    // 每列只看前 NUMERIC_SAMPLE 个非空单元格:前面全是数值、后面全是文本时仍判数值列
    let mut text = String::from("a\n");
    for i in 0..NUMERIC_SAMPLE {
        text.push_str(&i.to_string());
        text.push('\n');
    }
    for _ in 0..100 {
        text.push_str("word\n");
    }
    let doc = load(&text, Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.numeric_columns(), vec![true]);
}

// ---- 5.3 保存 ----

#[test]
fn unchanged_save_writes_original_bytes() {
    let dir = std::env::temp_dir().join(format!("logview-csv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.csv");
    let raw = b"a,b\r\n1,2\r\n";
    std::fs::write(&path, raw).unwrap();
    let text = String::from_utf8(raw.to_vec()).unwrap();
    let mut doc = CsvDoc::load(
        path.clone(),
        CsvLoad {
            text,
            bytes: Some(raw.to_vec()),
            encoding: "UTF-8",
            bom: false,
            delimiter: Some(Delimiter::Comma),
            header: HeaderMode::Always,
            max_rows: 100,
            prefer_tab: false,
            truncated: false,
        },
    );
    doc.disk = DiskState {
        mtime: disk_state(&path).0,
        len: raw.len() as u64,
    };
    doc.save().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), raw, "字节级一致");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn modified_save_round_trips_and_keeps_shape() {
    let dir = std::env::temp_dir().join(format!("logview-csv2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("b.csv");
    let raw = "a;b\n1;2\n";
    std::fs::write(&path, raw).unwrap();
    let mut doc = CsvDoc::load(
        path.clone(),
        CsvLoad {
            text: raw.to_string(),
            bytes: Some(raw.as_bytes().to_vec()),
            encoding: "UTF-8",
            bom: false,
            delimiter: Some(Delimiter::Semicolon),
            header: HeaderMode::Always,
            max_rows: 100,
            prefer_tab: false,
            truncated: false,
        },
    );
    doc.disk = DiskState {
        mtime: disk_state(&path).0,
        len: raw.len() as u64,
    };
    doc.set_cell(0, 0, "9", false);
    doc.save().unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(saved, "a;b\n9;2\n", "分隔符保持不变");
    assert!(!doc.dirty);
    // 保存后可重新解析且内容一致
    let out = parse_text(&saved, Delimiter::Semicolon, HeaderMode::Always, 100);
    assert_eq!(out.rows[0][0], "9");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn code_pane_text_follows_dirty_state() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    assert_eq!(doc.editor_text(), "a,b\n1,2\n");
    doc.set_cell(0, 0, "9", false);
    assert_eq!(doc.editor_text(), "a,b\n9,2\n");
}

#[test]
fn replace_from_text_rebuilds_model_and_reports_errors() {
    let mut doc = load("a,b\n1,2\n", Delimiter::Comma, HeaderMode::Always);
    doc.replace_from_text("a,b\n5,6\n7,8\n").unwrap();
    assert_eq!(doc.row_count(), 2);
    assert_eq!(doc.cell(1, 1), "8");
    assert!(doc.dirty);
    // 未闭合引号:csv 解析器报错,调用方应停留在代码面板
    assert!(doc.replace_from_text("a,b\n\"oops,2\n").is_err());
    assert_eq!(doc.row_count(), 2, "解析失败不改动模型");
}

#[test]
fn auto_column_name_is_empty_in_model() {
    let doc = load("1,2\n3,4\n", Delimiter::Comma, HeaderMode::Never);
    assert!(doc.column_name(0).is_empty());
    assert_eq!(doc.column_count(), 2);
}

#[test]
fn externally_modified_detects_change() {
    let dir = std::env::temp_dir().join(format!("logview-csv3-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("c.csv");
    std::fs::write(&path, "a\n1\n").unwrap();
    let raw = "a\n1\n";
    let mut doc = CsvDoc::load(
        path.clone(),
        CsvLoad {
            text: raw.to_string(),
            bytes: Some(raw.as_bytes().to_vec()),
            encoding: "UTF-8",
            bom: false,
            delimiter: Some(Delimiter::Comma),
            header: HeaderMode::Always,
            max_rows: 100,
            prefer_tab: false,
            truncated: false,
        },
    );
    doc.disk = DiskState {
        mtime: disk_state(&path).0,
        len: raw.len() as u64,
    };
    assert!(!doc.externally_modified());
    std::thread::sleep(std::time::Duration::from_millis(10));
    std::fs::write(&path, "a\n1\n2\n").unwrap();
    assert!(doc.externally_modified());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unencodable_cell_is_located() {
    let mut doc = load("a\n中文\n", Delimiter::Comma, HeaderMode::Always);
    doc.encoding = "KOI8-R";
    assert_eq!(doc.first_unencodable_cell(), Some((0, 0)));
    doc.encoding = "UTF-8";
    assert_eq!(doc.first_unencodable_cell(), None);
}

#[test]
fn undo_limit_is_bounded() {
    let mut doc = load("a\n0\n", Delimiter::Comma, HeaderMode::Always);
    for i in 0..(UNDO_LIMIT + 20) {
        doc.set_cell(0, 0, &i.to_string(), false);
    }
    assert_eq!(doc.undo.len(), UNDO_LIMIT);
}

#[test]
fn delimiter_for_path_recognises_csv_and_tsv() {
    assert_eq!(Delimiter::for_path("X.CSV"), Some(Delimiter::Comma));
    assert_eq!(Delimiter::for_path("a/b.TsV"), Some(Delimiter::Tab));
    assert_eq!(Delimiter::for_path("a.log"), None);
}

#[test]
fn gb18030_payload_round_trips_and_utf8_bom_is_prepended() {
    // 有修改保存按当前编码回写:GB18030 能无损表示中文,解回与模型文本一致
    let mut doc = load("a,b\n中文,2\n", Delimiter::Comma, HeaderMode::Always);
    doc.encoding = "GB18030";
    doc.bom = false;
    doc.dirty = true;
    let gb = doc.payload();
    let (txt, _, had_errors) = encoding_rs::GB18030.decode(&gb);
    assert!(!had_errors, "GB18030 回写不应丢字");
    assert_eq!(txt.to_string(), doc.to_text());
    // UTF-8 时保留 BOM:payload 前置 EF BB BF
    doc.encoding = "UTF-8";
    doc.bom = true;
    let utf = doc.payload();
    assert_eq!(&utf[..3], &[0xEF, 0xBB, 0xBF]);
}
