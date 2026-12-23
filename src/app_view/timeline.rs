// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 时间线聚合与成员管理

use super::*;

impl AppView {
    /// 新建时间线标签页;已存在空时间线时直接切过去,避免堆空页
    pub(super) fn add_timeline_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.timeline.as_ref().is_some_and(|m| m.is_empty()))
        {
            self.dialog = Dialog::None;
            self.switch_tab(i, window, cx);
            return;
        }
        let mut t = Tab::timeline(&self.settings, self.settings_rev, &mut self.engines);
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.dialog = Dialog::None;
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }
    /// 给时间线标签追加一个来源(同一来源可以加多次:例如两台机器上的同名日志)
    ///
    /// `label` 覆盖来源条上的名称(多包 logcat 用「预设名 · 包名」区分,其余为 `None`)。
    pub(super) fn add_timeline_member(
        &mut self,
        ti: usize,
        params: SourceParams,
        label: Option<String>,
    ) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        if tab.timeline.is_none() {
            return;
        }
        let plan = command_plan(&self.settings, &params);
        let (cmd_tx, msg_rx) = tail::spawn(
            params.clone(),
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            None, // 编码自动识别
        );
        let anchor_ms = source_anchor_ms(&params);
        let offset = crate::timestamps::local_offset_secs();
        let member = TlSrc {
            id: self.next_tab_id,
            label: label.unwrap_or_else(|| params.label()),
            params: params.clone(),
            enabled: true,
            cmd_tx,
            msg_rx,
            stamp: apply_infer_dates(
                Stamper::new(tab.ts.clone(), Some(anchor_ms), offset),
                tab.infer_dates,
            ),
            prev_level: crate::level::NONE,
            splitter: LineSplitter::new(),
            anchor_ms,
            bytes: 0,
            total: 0,
            loading: None,
            err: None,
            note: None,
            no_follow: false,
            done: false,
            encoding: None,
            encoding_choice: None,
        };
        self.next_tab_id += 1;
        if let Some(members) = tab.timeline.as_mut() {
            members.push(member);
        }
        // 命令源(如 logcat)可能需要额外的级别配置:补进本标签页并重判定
        let extra = Tab::command_level_configs(&self.settings, &params);
        let configs = &self.settings.configs;
        let mut changed = false;
        for id in extra {
            if !tab.enabled_ids.contains(&id) {
                tab.enabled_ids.push(id);
                changed = true;
            }
        }
        if changed {
            tab.recompile_with(self.settings_rev, configs, &mut self.engines);
            tab.relevel = Some(0);
        }
    }
    /// 能否被聚合:已打开具体来源的普通标签(时间线/欢迎页/设置页/代码页除外)
    pub(super) fn can_aggregate(t: &Tab) -> bool {
        t.timeline.is_none() && t.params.is_some() && !t.welcome && !t.settings && t.is_log()
    }
    /// 把若干已打开的标签聚合成一个新的时间线标签
    ///
    /// 接管各自的「行数据 + worker 通道 + 时间/级别继承链」,不重新读取来源
    /// (命令源因此不会二次执行);聚合后原标签关闭。
    pub(super) fn aggregate_tabs(
        &mut self,
        picks: &[u64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut idxs: Vec<usize> = Vec::new();
        let mut ids: Vec<u64> = Vec::new();
        for id in picks {
            let Some(i) = self.tabs.iter().position(|t| t.id == *id) else {
                continue;
            };
            if Self::can_aggregate(&self.tabs[i]) && !idxs.contains(&i) {
                idxs.push(i);
                ids.push(*id);
            }
        }
        idxs.sort_unstable();
        if idxs.len() < 2 {
            return false;
        }
        // 先取出(留空占位)再倒序删除,避免下标漂移
        let mut taken: Vec<Tab> = Vec::new();
        for &i in &idxs {
            let t = std::mem::replace(
                &mut self.tabs[i],
                Tab::blank(&self.settings, self.settings_rev, &mut self.engines),
            );
            taken.push(t);
        }
        for &i in idxs.iter().rev() {
            self.tabs.remove(i);
        }
        // 原标签的待确认主机等附属状态一并清理(worker 不 Stop:它已交给成员)
        self.host_key_queue.retain(|(t, _)| !ids.contains(t));
        self.tab_pick.retain(|t| !ids.contains(t));
        if let Dialog::Time(f) = &self.dialog {
            if ids.contains(&f.tab) {
                self.dialog = Dialog::None;
            }
        }

        let mut tl = Tab::timeline(&self.settings, self.settings_rev, &mut self.engines);
        tl.id = self.next_tab_id;
        self.next_tab_id += 1;
        tl.follow = true;
        let mut members: Vec<TlSrc> = Vec::new();
        let mut agg_src: Vec<AggSrc> = Vec::new();
        // 级别配置取并集:命令源带自己的配置(如 logcat),否则后续实时行判级会变
        let mut enabled = tl.enabled_ids.clone();
        for mut t in taken {
            let Some(params) = t.params.clone() else {
                continue;
            };
            // 取消聚合时按这份快照重新打开原标签
            agg_src.push(AggSrc {
                title: t.display_title(),
                title_id: t.title_id,
                params: params.clone(),
                enabled_ids: t.enabled_ids.clone(),
                anchor_ms: t.anchor_ms,
            });
            let src = members.len() as u8;
            // 级别继承链从原标签最后一条已知级别接上(时间继承链直接沿用 Stamper)
            let prev_level = t.store.last_level();
            let lines = std::mem::take(&mut t.store.lines);
            let fields = std::mem::take(&mut t.store.fields);
            // 未成行的残行交给成员自己的切行器,避免尾部半行丢失
            let mut splitter = LineSplitter::new();
            splitter.adopt(t.store.take_partial());
            let done = t.loading.is_none();
            members.push(TlSrc {
                id: t.id,
                label: t.display_title(),
                params,
                enabled: true,
                cmd_tx: t.cmd_tx.clone(),
                msg_rx: t.msg_rx.clone(),
                stamp: t.stamp.clone(),
                prev_level,
                splitter,
                anchor_ms: t.anchor_ms,
                bytes: t.store.bytes_loaded,
                total: t.store.total_size,
                loading: t.loading,
                err: t.err.clone(),
                note: t.exit_note.clone(),
                no_follow: t.no_follow,
                done,
                encoding: t.encoding.clone(),
                encoding_choice: t.encoding_choice.clone(),
            });
            // worker 已交给时间线成员，原标签 Drop 时不要 Stop
            t.worker_handed_off = true;
            tl.store.adopt_block(lines, fields, src);
            for id in &t.enabled_ids {
                if !enabled.contains(id) {
                    enabled.push(id.clone());
                }
            }
        }
        // can_aggregate 保证每个被取出的标签都有 params,这里只是防御性断言
        debug_assert!(members.len() >= 2);
        tl.timeline = Some(members);
        tl.agg_src = agg_src;
        tl.enabled_ids = enabled;
        self.engines.set_rev(self.settings_rev);
        let tl_configs = self.settings.configs.clone();
        let tl_prefer = tl.prefer_ids();
        tl.engine = self
            .engines
            .level_engine(&tl_configs, &tl.enabled_ids, &tl_prefer);
        tl.rebuild_view();
        self.tabs.push(tl);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        let q = self.tabs[self.active].query.clone();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
        cx.notify();
        true
    }
    /// 取消聚合:关闭时间线,按快照把原标签重新打开(来源会重新读取)
    pub(super) fn ungroup_timeline(
        &mut self,
        ti: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ti >= self.tabs.len() || self.tabs[ti].agg_src.is_empty() {
            return;
        }
        let srcs = std::mem::take(&mut self.tabs[ti].agg_src);
        self.close_tab(ti, window, cx);
        let start = self.tabs.len();
        for s in srcs {
            let mut t = Tab::open(
                &self.settings,
                s.params,
                self.settings_rev,
                &mut self.engines,
            );
            t.id = self.next_tab_id;
            self.next_tab_id += 1;
            t.title = s.title;
            t.title_id = s.title_id;
            t.enabled_ids = s.enabled_ids;
            t.anchor_ms = s.anchor_ms;
            self.tabs.push(t);
        }
        self.active = start.min(self.tabs.len().saturating_sub(1));
        self.rows_cache.invalidate();
        cx.notify();
    }
    /// ⌘/Ctrl+点击标签:加入或移出待聚合集合
    pub(super) fn toggle_tab_pick(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(pos) = self.tab_pick.iter().position(|x| *x == id) {
            self.tab_pick.remove(pos);
        } else if self
            .tabs
            .iter()
            .any(|t| t.id == id && Self::can_aggregate(t))
        {
            self.tab_pick.push(id);
        }
        cx.notify();
    }
    /// 打开聚合弹窗:默认勾选全部可聚合的标签,`seed` 指定的那个一定在列表里
    pub(super) fn open_aggregate_dialog(&mut self, seed: Option<u64>, cx: &mut Context<Self>) {
        let mut picks: Vec<u64> = Vec::new();
        for t in &self.tabs {
            if Self::can_aggregate(t) {
                picks.push(t.id);
            }
        }
        if let Some(id) = seed {
            if self
                .tabs
                .iter()
                .any(|t| t.id == id && Self::can_aggregate(t))
                && !picks.contains(&id)
            {
                picks.push(id);
            }
        }
        self.dialog = Dialog::Aggregate(AggForm { picks, err: None });
        cx.notify();
    }
    pub(super) fn toggle_agg_pick(&mut self, id: u64, cx: &mut Context<Self>) {
        let Dialog::Aggregate(f) = &mut self.dialog else {
            return;
        };
        if let Some(pos) = f.picks.iter().position(|x| *x == id) {
            f.picks.remove(pos);
        } else {
            f.picks.push(id);
        }
        f.err = None;
        cx.notify();
    }
    pub(super) fn agg_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Aggregate(f) = &self.dialog else {
            return;
        };
        let picks = f.picks.clone();
        if !self.aggregate_tabs(&picks, window, cx) {
            if let Dialog::Aggregate(f) = &mut self.dialog {
                f.err = Some(i18n::t("agg.need_two").into());
            }
            cx.notify();
            return;
        }
        self.dialog = Dialog::None;
        cx.notify();
    }
    /// 切换某个来源是否参与合并视图
    pub(super) fn toggle_timeline_member(&mut self, ti: usize, k: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = tab.timeline.as_mut() else {
            return;
        };
        let Some(m) = members.get_mut(k) else {
            return;
        };
        m.enabled = !m.enabled;
        tab.rebuild_matched();
        tab.rebuild_view();
        if tab.match_cursor >= tab.matched.len() {
            tab.match_cursor = 0;
        }
        cx.notify();
    }
    /// 从时间线里移除一个来源:停掉 worker 并抽掉它的行(其余来源序号顺延)
    pub(super) fn remove_timeline_member(&mut self, ti: usize, k: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = tab.timeline.as_mut() else {
            return;
        };
        if k >= members.len() {
            return;
        }
        let m = members.remove(k);
        let _ = m.cmd_tx.send(Cmd::Stop);
        tab.store.remove_source(k as u8);
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.rebuild_matched();
        tab.rebuild_view();
        cx.notify();
    }
    /// 时间线标签:排空各来源的消息,把新行按时间有序并入共享行存储
    ///
    /// 返回 `(新增行数, 是否需要全量重建派生视图)`。两种情况下行下标会整体位移,
    /// 不能沿用「只在尾部追加」的增量维护:迟到行插到中间,或某个源重载/被环形丢弃。
    pub(super) fn drain_timeline(
        &mut self,
        ti: usize,
        host_prompts: &mut Vec<(u64, crate::session::HostKeyInfo)>,
        auth_prompts: &mut Vec<PendingAuth>,
    ) -> (usize, bool) {
        let tab = &mut self.tabs[ti];
        let Tab {
            timeline,
            engine,
            col_engine,
            store,
            dictionary: tab_dictionary,
            ..
        } = tab;
        let Some(members) = timeline.as_mut() else {
            return (0, false);
        };
        let mut grew = 0usize;
        let mut resync = false;
        for (k, member) in members.iter_mut().enumerate() {
            let src = k as u8;
            while let Ok(m) = member.msg_rx.try_recv() {
                match m {
                    Msg::Append {
                        data,
                        offset,
                        size,
                        at,
                    } => {
                        let dropped_before = store.dropped;
                        let len_before = store.len();
                        member.bytes = offset;
                        member.total = size;
                        member.err = None;
                        member.note = None;
                        member.done = false;
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, at, src);
                        if !block.is_empty() {
                            let pos = store.insert_block(block, spans);
                            if pos < len_before {
                                resync = true;
                            }
                        }
                        grew += store.len().saturating_sub(len_before);
                        if store.dropped != dropped_before {
                            resync = true;
                        }
                    }
                    Msg::Replace { data, offset, size } => {
                        member.stamp.reset(Some(member.anchor_ms));
                        member.prev_level = crate::level::NONE;
                        member.splitter.clear();
                        member.bytes = offset;
                        member.total = size;
                        member.loading = None;
                        member.err = None;
                        member.no_follow = false;
                        member.done = true;
                        // 该源的历史整体替换:先抽掉旧行,再按新内容并入
                        store.retain_src(src);
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, None, src);
                        if !block.is_empty() {
                            store.insert_block(block, spans);
                        }
                        resync = true;
                    }
                    Msg::Truncated { size } => {
                        member.total = size;
                        member.done = false;
                        store.insert_separator(i18n::t("banner.rotation"));
                        resync = true;
                    }
                    Msg::LineWindow { .. } | Msg::LineNotFound { .. } => {}
                    Msg::Partial { loaded, total } => member.loading = Some((loaded, total)),
                    Msg::Complete => member.loading = None,
                    Msg::NoFollow => {
                        member.no_follow = true;
                        member.done = true;
                    }
                    Msg::EncodingDetected { name } => member.encoding = name,
                    Msg::Map { key, pairs } => {
                        let dict = tab_dictionary.entry((src, key)).or_default();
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
                        member.note = Some((note, bad));
                        member.done = true;
                    }
                    Msg::Error { msg, fatal } => {
                        member.err = Some(msg);
                        if fatal {
                            member.done = true;
                        }
                    }
                    Msg::HostKeyPrompt(info) => host_prompts.push((member.id, info)),
                    Msg::AuthPrompt(info, responder) => auth_prompts.push(PendingAuth {
                        tab: Some(member.id),
                        info,
                        responder,
                    }),
                }
            }
        }
        (grew, resync)
    }
}
