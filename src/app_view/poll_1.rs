// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! poll 相关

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
    // ---- 行渲染(虚拟列表回调,只渲染可见区间) ----

    pub(super) fn row_sizes(
        &mut self,
        window: &mut Window,
        mono: &SharedString,
    ) -> Rc<Vec<Size<Pixels>>> {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t0) = self.tabs.get(ti) else {
            return Rc::new(Vec::new());
        };
        let key_tab = t0.id;
        let n = t0.row_count();
        let gen = t0.view_gen;
        let wrap = t0.wrap;
        let show_ln = self.settings.show_line_numbers;
        // 时间戳列只对真实日志源开放(代码/JSON/欢迎页没有「输出时间」概念);
        // 时间线必须显示时间,否则合并顺序无从判断
        let show_ts = shows_time_column(t0, self.settings.show_timestamps);
        // 来源色标列:只在时间线里出现
        let show_src = t0.timeline.as_ref().is_some_and(|m| !m.is_empty());
        // 折叠图标列只对真实日志源显示(代码/JSON/欢迎页没有多行记录概念)
        let show_fold = t0.follow_level && t0.params.is_some() && t0.is_log();
        // 可用文本宽度:优先用滚动区实际宽度(首帧回退到窗口宽度)
        let viewport_w = {
            let w = self.list.bounds().size.width;
            if w > px(1.0) {
                w
            } else {
                window.viewport_size().width
            }
        };
        // 表格视图的列宽来自设置(含扩展列),与表头/行渲染同一份
        let gutter = if let Some((_, g)) = self.table_cols() {
            px(g)
        } else {
            px(24.0)
                + if show_fold { px(FOLD_W) } else { px(0.0) }
                + if show_ln { px(52.0) } else { px(0.0) }
                + if show_ts { px(TS_W) } else { px(0.0) }
                + if show_src { px(SRC_W) } else { px(0.0) }
        };
        let wrap_w = f32::from((viewport_w - gutter).max(px(120.0)));
        let row_h = theme::row_h();
        let font_size = theme::log_scaled(13.0);

        // 自动换行:增量测量每行的真实高度(每帧限量,未测到的先用估算)
        // 表格标志先算好:下面的测量对 tab 是可借用,不能在里面调 &self 的判定
        let table_on =
            self.tabs[ti].table && self.tabs[ti].params.is_some() && self.tabs[ti].is_log();
        {
            let tab = &mut self.tabs[ti];
            if wrap {
                if (tab.heights_w - wrap_w).abs() > 0.5 {
                    tab.heights.clear();
                    tab.heights_w = wrap_w;
                }
                let len = tab.store.len();
                if tab.heights.len() > len {
                    tab.heights.truncate(len);
                }
                let mut budget = MEASURE_CHUNK;
                let font = gpui_kit::font(mono.clone());
                while tab.heights.len() < len && budget > 0 {
                    let i = tab.heights.len();
                    // 表格视图按剥离时间戳后的显示文本测量
                    let line = &tab.store.lines[i];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    let text = &line.text[off..];
                    let h = measure_row_height(window, text, &font, font_size, row_h, wrap_w);
                    tab.heights.push(h);
                    budget -= 1;
                }
            } else if !tab.heights.is_empty() {
                tab.heights.clear();
                tab.heights_w = 0.0;
            }
        }

        let tab = &self.tabs[ti];
        // 表格/经典切换会改变行显示内容(时间戳剥离),必须区分;
        // 判定口径与表头/行渲染一致(文本标签非日志源,恒为经典)
        let table_on = shows_table(tab);
        let key = (key_tab, n, gen, wrap, wrap_w, table_on);
        let measured_now = tab.heights.len();
        if self.rows_cache.key != key || measured_now < self.rows_cache.measured {
            // 结构变化(换标签/开关换行/重建视图/宽度变化/高度被截断):整表重建
            let char_w = font_size * 0.6;
            let mut v = Vec::with_capacity(n);
            for pos in 0..n {
                let li = match tab.row_line(pos) {
                    Some(l) => l as usize,
                    None => continue,
                };
                let height = if wrap {
                    let line = &tab.store.lines[li];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    tab.heights.get(li).copied().unwrap_or_else(|| {
                        estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                    })
                } else {
                    row_h
                };
                v.push(Size {
                    width: px(0.0),
                    height: px(height.max(row_h)),
                });
            }
            self.rows_cache = RowsCache {
                key,
                measured: measured_now,
                sizes: Rc::new(v),
            };
        } else if measured_now > self.rows_cache.measured && wrap {
            // 测量推进:rows 按行号单调递增,测量边界之前的行不受影响,
            // 只补算边界之后的尾部(此前整帧重算 20 万行是明显的 CPU 抖动源)
            let old = self.rows_cache.measured;
            let split = if tab.rows.is_empty() {
                tab.view.partition_point(|&l| (l as usize) < old)
            } else {
                tab.rows.partition_point(|r| (r.line as usize) < old)
            };
            let char_w = font_size * 0.6;
            let sizes_rc = Rc::make_mut(&mut self.rows_cache.sizes);
            sizes_rc.truncate(split);
            for pos in split..n {
                let li = match tab.row_line(pos) {
                    Some(l) => l as usize,
                    None => continue,
                };
                let line = &tab.store.lines[li];
                let off = AppView::message_offset(table_on, show_ts, line);
                let height = tab.heights.get(li).copied().unwrap_or_else(|| {
                    estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                });
                sizes_rc.push(Size {
                    width: px(0.0),
                    height: px(height.max(row_h)),
                });
            }
            self.rows_cache.measured = measured_now;
        }
        self.rows_cache.sizes.clone()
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
            t.follow
        };
        if follow {
            self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
            self.off_bottom_frames = 0;
            self.scroll_to_end();
        }
    }
}
