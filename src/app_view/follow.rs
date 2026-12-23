// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 跟随/跳转/清屏等视图动作

use super::*;

impl AppView {
    /// 贴底(跟随/跳尾用):按当前可见行数定位到最后一行。
    ///
    /// 不能用 `VirtualListScrollHandle::scroll_to_bottom()` —— 它读的是 handle
    /// 里上一次 prepaint 记录的 items_count,刚追加完新行时调用会退化成「滚到上一批的末行」,
    /// 于是视图与滚动条永远比真实末尾少一批行(表现为「日志在滚、滚动条停住不动」
    /// 以及跟随被 `at_bottom` 判定连续失败后自行解除)。
    pub(super) fn scroll_to_end(&self) {
        let n = self.tabs.get(self.active).map_or(0, |t| t.row_count());
        if n == 0 {
            return;
        }
        self.list.scroll_to_item(n - 1, ScrollStrategy::Top);
    }
    /// 视图是否贴底:gpui 的 offset 自底部累加且符号约定随版本变化,
    /// 用与 max_offset 的绝对差值判断(内容不足一屏时两者同为 0)
    pub(super) fn at_bottom(&self) -> bool {
        bottom_distance(self.list.offset().y, self.list.max_offset().y) <= px(theme::row_h() * 2.0)
    }
    // ---- 滚动行为 ----

    /// 把某行 JSON 格式化后开到新标签页(egui 版同)
    pub(super) fn open_json_tab(
        &mut self,
        li: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(line) = self
            .tabs
            .get(self.active)
            .and_then(|t| t.store.lines.get(li))
        else {
            return;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.text.trim()) else {
            return;
        };
        let Ok(pretty) = serde_json::to_string_pretty(&v) else {
            return;
        };
        let mut tab = Tab::text(
            &self.settings,
            format!("JSON · {}", self.tabs[self.active].display_title()),
            &pretty,
            self.settings_rev,
            &mut self.engines,
        );
        tab.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }
    /// 跳到末尾:重取尾部并恢复跟随(暂停中也一并恢复,否则新日志不会追加)
    pub(super) fn jump_to_end(&mut self) {
        {
            let Some(t) = self.active_tab_mut() else {
                return;
            };
            if t.line_window {
                t.line_window = false;
            }
            if let Some(members) = t.timeline.as_ref() {
                // 时间线:每个来源各自跳到末尾;合并视图没有单一 Replace,不挂「已跳至末尾」banner
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::SeekEnd);
                    let _ = m.cmd_tx.send(Cmd::Pause(false));
                }
                t.pending_tail_banner = false;
            } else {
                let _ = t.cmd_tx.send(Cmd::SeekEnd);
                t.pending_tail_banner = true;
                let _ = t.cmd_tx.send(Cmd::Pause(false));
            }
            t.follow = true;
            t.pending_new = 0;
            t.paused = false;
        }
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
        self.off_bottom_frames = 0;
        self.scroll_to_end();
    }
    /// 从头部全量加载:进入浏览状态(停止跟随但不暂停 worker),加载完停在顶部。
    /// 命令源从输出缓存(spool)回放,文件源照旧重读文件;两者语义一致。
    pub(super) fn load_all(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            if let Some(members) = t.timeline.as_mut() {
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::SeekStart);
                    m.loading = None;
                    m.done = false;
                }
            } else {
                let _ = t.cmd_tx.send(Cmd::SeekStart);
            }
            t.line_window = false;
            t.follow = false;
            t.pending_new = 0;
            t.tail_banner = None;
            t.loading = None;
            t.pending_scroll_top = true;
        }
    }
    /// 关闭「已跳至末尾」banner
    pub(super) fn dismiss_tail_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.active_tab_mut() {
            t.tail_banner = None;
        }
        cx.notify();
    }
    /// 跟随开关(对齐 egui 版:暂停跟随时同时暂停 worker,恢复时继续并贴底)
    pub(super) fn toggle_follow(&mut self) {
        let follow = {
            let Some(t) = self.active_tab_mut() else {
                return;
            };
            t.follow = !t.follow;
            t.pending_new = 0;
            t.paused = !t.follow; // 跟进中→暂停;暂停→恢复
            if let Some(members) = t.timeline.as_ref() {
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::Pause(t.paused));
                }
            } else {
                let _ = t.cmd_tx.send(Cmd::Pause(t.paused));
            }
            if t.line_window && t.follow {
                let _ = t.cmd_tx.send(Cmd::SeekEnd);
                t.line_window = false;
            }
            t.follow
        };
        if follow {
            self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
            self.off_bottom_frames = 0;
            self.scroll_to_end();
        }
    }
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
        t.drag_rows = None;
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
