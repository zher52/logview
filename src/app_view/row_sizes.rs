// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行高估算

use super::*;

impl AppView {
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
                let Some(vrow) = tab.row_at(pos) else {
                    continue;
                };
                let li = vrow.line as usize;
                let height = if wrap && vrow.kind == RowKind::Line {
                    let line = &tab.store.lines[li];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    tab.heights.get(li).copied().unwrap_or_else(|| {
                        estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                    })
                } else {
                    // 折叠占位行/尾部行固定一个行高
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
                let Some(vrow) = tab.row_at(pos) else {
                    continue;
                };
                let li = vrow.line as usize;
                let height = if vrow.kind == RowKind::Line {
                    let line = &tab.store.lines[li];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    tab.heights.get(li).copied().unwrap_or_else(|| {
                        estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                    })
                } else {
                    row_h
                };
                sizes_rc.push(Size {
                    width: px(0.0),
                    height: px(height.max(row_h)),
                });
            }
            self.rows_cache.measured = measured_now;
        }
        self.rows_cache.sizes.clone()
    }
}
