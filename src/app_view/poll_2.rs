// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! poll 相关

use super::*;

impl AppView {
    /// 清屏:清空当前标签的行与派生视图,worker 继续追加。
    /// 命令源同时清掉输出缓存(临时文件),保证“从头加载”不会把已清掉的内容找回来。
    pub(super) fn clear_screen(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        t.store.clear();
        t.view.clear();
        t.rows.clear();
        t.rows_dirty = false;
        t.fold_state.clear();
        t.matched.clear();
        t.match_cursor = 0;
        t.pending_new = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.tail_banner = None;
        t.pending_tail_banner = false;
        t.pending_scroll_top = false;
        if t.stream {
            let _ = t.cmd_tx.send(Cmd::Clear);
        }
        if let Some(members) = t.timeline.as_mut() {
            // 时间线:清屏=所有来源一起清空(含各自的残行与继承链)
            for m in members {
                let _ = m.cmd_tx.send(Cmd::Clear);
                m.splitter.clear();
                m.stamp.reset(Some(m.anchor_ms));
                m.prev_level = crate::level::NONE;
                m.bytes = 0;
                m.total = 0;
                m.done = false;
            }
        }
        cx.notify();
    }
}
