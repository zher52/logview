// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 多行记录折叠:分组行构造、折叠状态记忆与汇总

use super::*;

/// 折叠状态记忆的键:组首行文本 hash(清屏/重载后行号会变,文本不变)
pub(super) fn fold_line_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// 由可见行构造虚拟列表行。
/// 连续的无级别行视为一条多行记录(异常堆栈等),超过 `limit` 行时:
/// - 保留前 `limit` 行(不显示折叠图标);
/// - 收起态:隐藏续行的位置插入一条占位行(整行点击展开,图标朝右);
/// - 展开态:占位行位置改为「收起」行(图标朝下),输出剩余行,并在组尾再插入一条
///   「收起」行(图标朝上),两处整行点击都可收起。
///
/// 展开状态优先级:本次会话的 `state`(组首行下标) > `memory`(组首行文本 hash,
/// 清屏/重载后仍保留) > 默认值 `!fold_default`。
#[allow(clippy::too_many_arguments)] // 逐项传入视图/级别/折叠参数,与调用方数据来源一一对应
pub(super) fn build_rows(
    view: &[u32],
    raw_level: impl Fn(u32) -> u8,
    inherit_level: impl Fn(u32) -> u8,
    fold: bool,
    fold_default: bool,
    limit: usize,
    state: &HashMap<u32, bool>,
    memory: &HashMap<u64, bool>,
    line_hash: impl Fn(u32) -> u64,
) -> Vec<Row> {
    let mut out = Vec::with_capacity(view.len());
    let mut push = |line: u32, fold: Option<FoldMark>, kind: RowKind| {
        out.push(Row { line, fold, kind });
    };
    if !fold {
        for &line in view {
            push(line, None, RowKind::Line);
        }
        return out;
    }
    let limit = limit.max(1);
    let mut i = 0usize;
    while i < view.len() {
        let li = view[i];
        if raw_level(li) != crate::level::NONE {
            push(li, None, RowKind::Line);
            i += 1;
            continue;
        }
        let start = i;
        while i < view.len() && raw_level(view[i]) == crate::level::NONE {
            i += 1;
        }
        let count = i - start;
        // 没有上一条已知级别可跟随(文件开头)时不折叠
        if count <= limit || inherit_level(view[start]) == crate::level::NONE {
            for &line in &view[start..i] {
                push(line, None, RowKind::Line);
            }
            continue;
        }
        let first = view[start];
        let expanded = state
            .get(&first)
            .copied()
            .or_else(|| memory.get(&line_hash(first)).copied())
            .unwrap_or(!fold_default);
        let mark = FoldMark {
            start: first,
            hidden: (count - limit) as u32,
            expanded,
        };
        // 保留前缀行不再显示折叠图标
        for &line in &view[start..start + limit] {
            push(line, None, RowKind::Line);
        }
        if expanded {
            // 原折叠位置改为「收起」行(图标朝下,整行可点收起)
            push(view[start + limit - 1], Some(mark), RowKind::FoldHead);
            for &line in &view[start + limit..i] {
                push(line, None, RowKind::Line);
            }
            // 展开组末尾的「收起」行(图标朝上,整行可点收起)
            push(view[i - 1], Some(mark), RowKind::FoldTail);
        } else {
            // 被折叠续行的位置插入占位行(图标朝右,整行可点展开)
            push(view[start + limit - 1], Some(mark), RowKind::FoldGap);
        }
    }
    out
}

impl Tab {
    /// 折叠组当前是否展开:本次会话切换 > 文本记忆 > 默认值
    pub(super) fn group_expanded(&self, start: u32) -> bool {
        if let Some(&expanded) = self.fold_state.get(&start) {
            return expanded;
        }
        if let Some(&expanded) = self
            .store
            .lines
            .get(start as usize)
            .and_then(|l| self.fold_memory.get(&fold_line_hash(&l.text)))
        {
            return expanded;
        }
        !self.fold_default
    }
    /// 记录一次折叠切换:行号键(本次会话)+ 首行文本 hash(清屏/重载后保留)
    pub(super) fn record_fold(&mut self, start: u32, expanded: bool) {
        self.fold_state.insert(start, expanded);
        if let Some(line) = self.store.lines.get(start as usize) {
            self.fold_memory
                .insert(fold_line_hash(&line.text), expanded);
        }
    }
    /// 折叠汇总:(被折叠隐藏的行数, 折叠组数, 是否全部展开)
    pub(super) fn fold_summary(&self) -> (usize, usize, bool) {
        let mut hidden = 0usize;
        let mut starts: Vec<u32> = Vec::new();
        let mut all_expanded = true;
        for r in &self.rows {
            if let Some(m) = r.fold {
                if !starts.contains(&m.start) {
                    starts.push(m.start);
                    if !m.expanded {
                        hidden += m.hidden as usize;
                        all_expanded = false;
                    }
                }
            }
        }
        (hidden, starts.len(), all_expanded)
    }
    /// 由可见行构造虚拟列表行;多行记录(两条有级别行之间的连续无级别行)
    /// 超过保留行数时,把折叠图标挂在其前一行的行首
    pub(super) fn rebuild_rows(&mut self) {
        if !self.folding() {
            // 折叠关闭:行序与视图一致,不再重复物化一份 rows
            self.rows.clear();
            self.rows.shrink_to_fit();
            self.rows_dirty = false;
            return;
        }
        let levels = &self.store.lines;
        let rows = build_rows(
            &self.view,
            |i| levels[i as usize].level,
            |i| levels[i as usize].inherit,
            self.folding(),
            self.fold_default,
            self.fold_lines,
            &self.fold_state,
            &self.fold_memory,
            |i| fold_line_hash(&levels[i as usize].text),
        );
        self.rows = rows;
        self.rows_dirty = false;
    }
    /// 设置变更后同步展示参数;跟随时会改变级别口径,需要重建可见行
    pub(super) fn apply_display_settings(
        &mut self,
        follow: bool,
        fold_default: bool,
        fold_lines: usize,
    ) {
        if self.follow_level == follow
            && self.fold_default == fold_default
            && self.fold_lines == fold_lines
        {
            return;
        }
        let level_changed = self.follow_level != follow;
        self.follow_level = follow;
        self.fold_default = fold_default;
        self.fold_lines = fold_lines;
        // 默认状态/保留行数变化后,让所有折叠组回到新的默认值
        self.fold_state.clear();
        self.heights.clear();
        self.heights_w = 0.0;
        if level_changed {
            self.rebuild_view();
        } else {
            self.rebuild_rows();
            self.view_gen = self.view_gen.wrapping_add(1);
        }
    }
}
