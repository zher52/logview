// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 消息轮询与分发

use super::*;

impl AppView {
    pub(super) fn poll(&mut self) {
        // 版本检查结果:由独立线程取回,这里只做无阻塞读取
        self.drain_update();
        // 远程路径浏览:取回后台列举结果
        self.drain_ssh_browse();
        // 命令字段候选值:取回后台读取结果
        self.drain_suggest();
        // 短提示到期即清除(渲染侧用同一截止时间判断是否展示)
        if self
            .toast
            .as_ref()
            .is_some_and(|t| Instant::now() >= t.until)
        {
            self.toast = None;
        }
        // 标题栏更新提示:「已是最新」3 秒后隐藏
        if self
            .bar_update
            .as_ref()
            .and_then(|b| b.until)
            .is_some_and(|until| Instant::now() >= until)
        {
            self.bar_update = None;
        }

        // 分帧重判定:每个标签最多 RELEVEL_CHUNK 行,期间状态栏提示
        for tab in self.tabs.iter_mut() {
            let Some(next) = tab.relevel else { continue };
            let end =
                tab.store
                    .relevel_range(&tab.engine, &tab.col_engine, next, next + RELEVEL_CHUNK);
            if end >= tab.store.len() {
                tab.relevel = None;
                tab.rebuild_matched();
                tab.rebuild_view();
            } else {
                tab.relevel = Some(end);
            }
        }

        let mut active_grew = 0usize;
        // 本帧发现的认证失败(标签页索引, 错误):轮询结束后再弹表单,避免嵌套借用
        let mut auth_fail: Option<(usize, String)> = None;
        // 本帧收到的未知主机确认请求(TOFU)
        let mut host_prompts: Vec<(u64, crate::session::HostKeyInfo)> = Vec::new();
        // 本帧收到的键盘交互询问
        let mut auth_prompts: Vec<PendingAuth> = Vec::new();
        // 本帧活动标签的视图被重建(跳尾 Replace / 日志轮换),跟随中需要重新贴底
        let mut active_view_reset = false;
        // 本帧活动标签要求滚到顶部(加载全部)
        let mut active_scroll_top = false;
        // 按行号读取窗口完成后的待跳转 / 越界错误
        let mut pending_goto_line: Option<(u64, u64)> = None;
        let mut goto_missing: Option<(u64, u64, u64)> = None;
        for ti in 0..self.tabs.len() {
            let mut grew = 0usize;
            // 派生视图(匹配集/可见行/折叠组/行高)需要全量重建:时间线中间插入、
            // 源重载、环形丢弃都会让行下标位移
            let mut resync = false;
            if self.tabs[ti].timeline.is_some() {
                let (g, r) = self.drain_timeline(ti, &mut host_prompts, &mut auth_prompts);
                grew += g;
                resync = r;
            } else {
                while let Ok(m) = self.tabs[ti].msg_rx.try_recv() {
                    let tab = &mut self.tabs[ti];
                    match m {
                        Msg::Append {
                            data,
                            offset,
                            size,
                            at,
                        } => {
                            let dropped_before = tab.store.dropped;
                            tab.exit_note = None;
                            let len_before = tab.store.len();
                            tab.store.push_bytes(
                                &data,
                                &tab.engine,
                                &tab.col_engine,
                                at,
                                Some(&mut tab.stamp),
                                0,
                            );
                            tab.store.bytes_loaded = offset;
                            tab.store.set_total(size);
                            tab.err = None;
                            let new_total = tab.store.len();
                            grew += new_total.saturating_sub(len_before);
                            if tab.store.dropped != dropped_before {
                                // 环形丢弃后索引整体前移,全量重建(折叠组按旧下标失效)
                                resync = true;
                            } else {
                                tab.incremental_grow(len_before);
                            }
                        }
                        Msg::Replace { data, offset, size } => {
                            tab.line_window = false;
                            tab.stamp.reset(None);
                            tab.store.reset_with(
                                &data,
                                offset,
                                &tab.engine,
                                &tab.col_engine,
                                Some(&mut tab.stamp),
                            );
                            tab.store.set_total(size);
                            tab.err = None;
                            tab.pending_new = 0;
                            // 行下标整体更换,折叠组不再有对应位置
                            tab.fold_state.clear();
                            // 跳尾请求的响应:显示「已跳至末尾」banner;其他 Replace 清除旧 banner
                            if tab.pending_tail_banner {
                                tab.tail_banner = Some((offset, size));
                                tab.pending_tail_banner = false;
                                if ti == self.active {
                                    active_view_reset = true;
                                }
                            } else {
                                tab.tail_banner = None;
                            }
                            if tab.pending_scroll_top {
                                tab.pending_scroll_top = false;
                                if ti == self.active {
                                    active_scroll_top = true;
                                }
                            }
                            tab.rebuild_matched();
                            tab.rebuild_view();
                        }
                        Msg::LineWindow {
                            data,
                            base_line,
                            target,
                            offset,
                            size,
                        } => {
                            tab.stamp.reset(None);
                            tab.store.reset_with(
                                &data,
                                offset,
                                &tab.engine,
                                &tab.col_engine,
                                Some(&mut tab.stamp),
                            );
                            tab.store.set_total(size);
                            tab.store.dropped = base_line;
                            tab.err = None;
                            tab.pending_new = 0;
                            tab.loading = None;
                            tab.fold_state.clear();
                            tab.heights.clear();
                            tab.heights_w = 0.0;
                            tab.match_cursor = 0;
                            tab.sel_anchor = None;
                            tab.sel_focus = None;
                            tab.drag_rows = None;
                            tab.tail_banner = None;
                            tab.line_window = true;
                            tab.follow = false;
                            tab.paused = false;
                            tab.rebuild_matched();
                            tab.rebuild_view();
                            pending_goto_line = Some((tab.id, target));
                        }
                        Msg::LineNotFound { target, total } => {
                            goto_missing = Some((tab.id, target, total));
                        }
                        Msg::Truncated { size } => {
                            tab.store.insert_separator(i18n::t("banner.rotation"));
                            tab.store.set_total(size);
                            tab.rebuild_matched();
                            tab.rebuild_view();
                            if ti == self.active {
                                active_view_reset = true;
                            }
                        }
                        Msg::Partial { loaded, total } => tab.loading = Some((loaded, total)),
                        Msg::Complete => tab.loading = None,
                        Msg::NoFollow => tab.no_follow = true,
                        Msg::EncodingDetected { name } => tab.encoding = name,
                        Msg::Map { key, pairs } => {
                            let dict = tab.dictionary.entry((0, key)).or_default();
                            dict.clear();
                            dict.extend(pairs);
                        }
                        Msg::Exited { code, retry_in } => {
                            let note = match (code, retry_in) {
                                (Some(c), Some(s)) => i18n::tf(
                                    "command.retry.after_exit",
                                    &[("code", c.to_string()), ("secs", s.to_string())],
                                ),
                                (Some(c), None) => {
                                    i18n::tf("command.exited.code", &[("code", c.to_string())])
                                }
                                (None, Some(s)) => {
                                    i18n::tf("command.retry.after_end", &[("secs", s.to_string())])
                                }
                                (None, None) => i18n::t("command.exited").to_string(),
                            };
                            let bad = code.is_some_and(|c| c != 0) || retry_in.is_some();
                            tab.exit_note = Some((note, bad));
                        }
                        Msg::Error { msg, fatal } => {
                            tab.err = Some(msg.clone());
                            if fatal {
                                tab.paused = true;
                                if is_auth_error(&msg) {
                                    auth_fail = Some((ti, msg));
                                }
                            }
                        }
                        Msg::HostKeyPrompt(info) => host_prompts.push((tab.id, info)),
                        Msg::AuthPrompt(info, responder) => auth_prompts.push(PendingAuth {
                            tab: Some(tab.id),
                            info,
                            responder,
                        }),
                    }
                }
            }
            let tab = &mut self.tabs[ti];
            if resync {
                // 行下标整体变化:折叠组/行高缓存/游标/选区不再对应,全部重置
                tab.fold_state.clear();
                tab.heights.clear();
                tab.heights_w = 0.0;
                tab.match_cursor = 0;
                tab.sel_anchor = None;
                tab.sel_focus = None;
                tab.drag_rows = None;
                tab.rebuild_matched();
                tab.rebuild_view();
                if ti == self.active {
                    active_view_reset = true;
                }
            }
            // 折叠组可能因新行加入而延长:本帧消息处理完后统一重建一次
            if tab.rows_dirty {
                tab.rebuild_rows();
            }
            // 批量加载完成后释放 Vec 翻倍扩容留下的多余空间(最多可省一半容量)
            if tab.loading.is_none()
                && tab.store.lines.capacity() > tab.store.lines.len().saturating_mul(2) + 1024
            {
                tab.store.lines.shrink_to_fit();
            }
            if grew > 0 {
                if tab.follow {
                    if ti == self.active {
                        active_grew += grew;
                    }
                } else {
                    tab.pending_new = tab.pending_new.saturating_add(grew);
                }
            }
        }

        if let Some((tab_id, target)) = pending_goto_line {
            self.pending_goto_jump = Some((tab_id, target));
        }
        if let Some((tab_id, target, total)) = goto_missing {
            if let Dialog::Goto(f) = &mut self.dialog {
                if f.tab == tab_id {
                    f.loading = false;
                    f.err = Some(i18n::tf(
                        "goto.file_out_of_range",
                        &[("line", target.to_string()), ("max", total.to_string())],
                    ));
                }
            }
        }
        // 活动标签的认证失败:标记为待弹表单,由下一帧渲染前处理(需要 window/cx 建输入框)
        if !host_prompts.is_empty() {
            self.host_key_queue.extend(host_prompts);
            self.show_next_host_key();
        }
        if !auth_prompts.is_empty() {
            self.auth_queue.extend(auth_prompts);
        }
        if let Some((ti, msg)) = auth_fail {
            if ti == self.active && matches!(self.dialog, Dialog::None) {
                if let Some(t) = self.tabs.get(ti) {
                    if let Some(params) = t.params.clone() {
                        self.auth_retry = Some((t.id, params, msg));
                    }
                }
            }
        }

        // 活动标签:粘底跟随(对齐 egui 版语义)
        // - 跟随中且本轮有新行:立即贴底,并刷新 1s 宽限(吸收触板惯性产生的残余滚动)
        // - 跟随中但视图已离开底部超过 2 行,连续 2 次轮询才解除跟随(去抖)
        // - 不自动恢复:回到底部后由用户点「继续/跳到末尾」显式恢复(egui 同)
        if active_scroll_top {
            self.rows_cache.invalidate();
            self.list.scroll_to_item(0, ScrollStrategy::Top);
            self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
        }
        let now = Instant::now();
        let following = self.tabs.get(self.active).is_some_and(|t| t.follow);
        if following && (active_grew > 0 || active_view_reset) {
            self.scroll_to_end();
            self.off_bottom_frames = 0;
            self.suppress_follow_until = Some(now + Duration::from_millis(1000));
        } else if following {
            let in_grace = self.suppress_follow_until.is_some_and(|u| now < u);
            if in_grace || self.at_bottom() {
                self.off_bottom_frames = 0;
            } else {
                self.off_bottom_frames = self.off_bottom_frames.saturating_add(1);
                if self.off_bottom_frames >= 2 {
                    self.off_bottom_frames = 0;
                    if let Some(t) = self.active_tab_mut() {
                        t.follow = false;
                    }
                }
            }
        } else {
            self.off_bottom_frames = 0;
        }
    }
}
