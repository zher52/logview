// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! update 相关

use super::*;

impl AppView {
    // ---- 更新检查 ----

    /// 启动一次版本检查:阻塞请求放到独立线程,不占用 UI 线程
    pub(super) fn check_update(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.update_rx = Some(rx);
        self.update_state = UpdateState::Checking;
        std::thread::spawn(move || {
            // 接收端被丢弃时 send 会失败，忽略即可
            let _ = tx.send(fetch_latest_release());
        });
        cx.notify();
    }
    /// 标题栏图标发起检查:结果提示贴在图标左侧
    ///
    /// 提示的显隐与「关于」页互不影响:只有从这里发起才置位 `bar_update`;
    /// 若已有在途请求(例如刚从「关于」页点了检查),接管这次请求的展示。
    pub(super) fn check_update_from_bar(&mut self, cx: &mut Context<Self>) {
        self.bar_update = Some(BarUpdate { until: None });
        self.check_update(cx);
    }
    /// 取回在途检查的结果(由 poll 每帧调用)
    pub(super) fn drain_update(&mut self) {
        let Some(rx) = self.update_rx.as_ref() else {
            return;
        };
        let Ok(res) = rx.try_recv() else { return };
        self.update_rx = None;
        let cur = env!("CARGO_PKG_VERSION");
        self.update_state = match res {
            // 404(尚无发布/仓库未公开)与空标签都当作「没有更新」
            Ok(None) => UpdateState::Latest(cur.to_string()),
            Ok(Some(rel)) => {
                if version_newer(&rel.tag, cur) {
                    UpdateState::Available(rel)
                } else {
                    UpdateState::Latest(rel.tag)
                }
            }
            Err(e) => UpdateState::Failed(e),
        };
        if self.bar_update.is_some() {
            let until = bar_update_deadline(&self.update_state, Instant::now());
            self.bar_update = Some(BarUpdate { until });
        }
    }
}
