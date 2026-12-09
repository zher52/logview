// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 时间区间过滤与浏览

use super::*;

impl AppView {
    /// 时间线里挑本地文件(与欢迎页同一套系统文件选择器)
    pub(super) fn timeline_browse(&mut self, ti: usize, cx: &mut Context<Self>) {
        let id = self.tabs.get(ti).map(|t| t.id);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let files: Vec<String> = paths
                    .into_iter()
                    .filter(|p| p.is_file())
                    .filter_map(|p| p.to_str().map(str::to_string))
                    .collect();
                if !files.is_empty() {
                    this.update(cx, |v, _cx| {
                        for path in files {
                            let params = SourceParams::Local { path };
                            match id.and_then(|id| {
                                v.tabs
                                    .iter()
                                    .position(|t| t.id == id && t.timeline.is_some())
                            }) {
                                Some(ti) => v.add_timeline_member(ti, params, None),
                                None => v.open_source(params, false),
                            }
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();
    }
    /// 打开时间过滤弹窗(回填当前区间)
    pub(super) fn open_time_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let (tab_id, from, to) = (t.id, t.time_from, t.time_to);
        let off = crate::timestamps::local_offset_secs();
        let fmt = |ms: Option<i64>| {
            ms.map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_default()
        };
        let (from_txt, to_txt) = (fmt(from), fmt(to));
        let ph = SharedString::from(i18n::t("timeline.time.placeholder"));
        let mut mk = |text: String| {
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph.clone());
                st.set_value(text, window, cx);
                st
            })
        };
        let from_e = mk(from_txt);
        let to_e = mk(to_txt);
        self.dialog = Dialog::Time(TimeForm {
            tab: tab_id,
            from: from_e,
            to: to_e,
            err: None,
        });
    }
    /// 应用时间过滤:空输入表示该侧不限
    pub(super) fn time_apply(&mut self, cx: &mut Context<Self>) {
        let Dialog::Time(f) = &self.dialog else {
            return;
        };
        let (tab_id, from_txt, to_txt) = (
            f.tab,
            f.from.read(cx).value().to_string(),
            f.to.read(cx).value().to_string(),
        );
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab_id) else {
            self.dialog = Dialog::None;
            return;
        };
        let off = crate::timestamps::local_offset_secs();
        // 只有时刻时按「当前视图里最后一行的时间」补齐日期,符合用户看到的内容
        let ref_ms = self.tabs[ti]
            .store
            .lines
            .iter()
            .rev()
            .find_map(|l| l.ts_ms())
            .unwrap_or_else(crate::timestamps::now_ms);
        let ts_engine = std::sync::Arc::new(TsEngine::compile(&self.settings.ts_configs));
        let mut bad = false;
        let from = match crate::timestamps::parse_bound(
            &from_txt,
            ts_engine.clone(),
            ref_ms,
            off,
            false,
        ) {
            Ok(v) => v,
            Err(_) => {
                bad = true;
                None
            }
        };
        let to = match crate::timestamps::parse_bound(&to_txt, ts_engine, ref_ms, off, true) {
            Ok(v) => v,
            Err(_) => {
                bad = true;
                None
            }
        };
        if bad {
            if let Dialog::Time(f) = &mut self.dialog {
                f.err = Some(i18n::t("timeline.time.invalid").to_string());
            }
            return;
        }
        if from.zip(to).is_some_and(|(a, b)| a > b) {
            if let Dialog::Time(f) = &mut self.dialog {
                f.err = Some(i18n::t("timeline.time.order").to_string());
            }
            return;
        }
        let tab = &mut self.tabs[ti];
        tab.time_from = from;
        tab.time_to = to;
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.match_cursor = 0;
        tab.sel_anchor = None;
        tab.sel_focus = None;
        tab.rebuild_matched();
        tab.rebuild_view();
        self.dialog = Dialog::None;
        self.rows_cache.invalidate();
        if self.tabs.get(ti).is_some_and(|t| t.row_count() > 0) {
            self.list.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(600));
    }
    /// 清除时间过滤
    pub(super) fn time_clear(&mut self, cx: &mut Context<Self>) {
        if self.active >= self.tabs.len() {
            return;
        }
        let ti = self.active;
        let tab = &mut self.tabs[ti];
        tab.time_from = None;
        tab.time_to = None;
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.rebuild_matched();
        tab.rebuild_view();
        self.dialog = Dialog::None;
        self.rows_cache.invalidate();
        cx.notify();
    }
    /// 切换时间线成员参与状态(列过滤弹层入口;与来源条同一状态)
    pub(super) fn toggle_timeline_member_active(&mut self, k: usize, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        self.toggle_timeline_member(ti, k, cx);
    }
}
