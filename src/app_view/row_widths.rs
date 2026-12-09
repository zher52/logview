// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 日志行的列宽与扩展列清单计算(与表头严格同源)

use super::*;

/// 表格行各列宽度结果:时间 / 行号 / 级别列宽 + 扩展列清单 + 字典映射
pub(super) type RowWidths = (
    f32,
    f32,
    f32,
    Vec<(u8, String, f32, crate::columns::Ellipsis)>,
    BTreeMap<(u8, String), BTreeMap<String, String>>,
);

impl AppView {
    /// 计算日志行各列宽度与扩展列清单(与表头共用 `table_cols()`,保证行列对齐)
    pub(super) fn row_widths(&self, t: &Tab, table_on: bool) -> RowWidths {
        // 表格视图:所有列宽统一从 table_cols() 取(表头/行严格同源)。
        // 曾分开取默认值,导致动态宽度(时间列按精度、级别列按字号、扩展列按配置)
        // 只在表头生效、行内容按固定值 → 表头与内容错位。
        let (w_time, w_line, w_level) = if table_on {
            self.table_cols()
                .map(|(cols, _)| {
                    let get = |k: &str| cols.iter().find(|c| c.key.as_deref() == Some(k));
                    (
                        get("time").map(|c| c.width).unwrap_or(TS_W),
                        get("line").map(|c| c.width).unwrap_or(LINE_W),
                        get("level").map(|c| c.width).unwrap_or(LEVEL_W),
                    )
                })
                .unwrap_or((TS_W, LINE_W, LEVEL_W))
        } else {
            (TS_W, 52.0, LEVEL_W)
        };
        // 扩展列:(列序号, 列 id, 宽度, 省略方式)。宽度/省略方式从 table_cols()
        // 取,与表头严格同源——否则预设覆盖与动态宽度会让表头与内容错位。
        let ext_cols: Vec<(u8, String, f32, crate::columns::Ellipsis)> = if table_on {
            self.table_cols()
                .map(|(cols, _)| {
                    cols.into_iter()
                        .filter_map(|c| {
                            let key = c.key?;
                            if key == "message" || key == "time" || key == "level" || key == "line"
                            {
                                return None;
                            }
                            let idx = t.enabled_cols.iter().position(|e| *e == key)? as u8;
                            Some((idx, key, c.width, c.ellipsis))
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let dict = if ext_cols.is_empty() {
            BTreeMap::new()
        } else {
            t.dictionary.clone()
        };
        (w_time, w_line, w_level, ext_cols, dict)
    }
}
