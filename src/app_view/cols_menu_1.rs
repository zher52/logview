// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! cols_menu 相关

use super::*;

impl AppView {
    // —— 表格视图:表头 / 列过滤弹层 / 列宽拖拽 ——

    /// 表头是否处于过滤激活态(漏斗常亮)
    pub(super) fn col_filter_active(&self, key: &str) -> bool {
        let Some(t) = self.active_tab() else {
            return false;
        };
        match key {
            "level" => t.hidden.iter().any(|h| *h),
            "time" => t.time_from.is_some() || t.time_to.is_some(),
            "src" => t
                .timeline
                .as_ref()
                .is_some_and(|m| m.iter().any(|x| !x.enabled)),
            "message" => t.msg_filter.is_some(),
            id => t.col_filters.get(id).is_some_and(|f| f.active()),
        }
    }
    /// 表格视图表头:与 render_rows 共用列清单与宽度;漏斗点开列过滤弹层
    pub(super) fn render_table_header(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (cols, _) = self.table_cols()?;
        // 表头属日志区:字号跟日志字号(与列内容一致),字体也用等宽,
        // 这样列标题与列内容左右对齐。字号调大时表头一并变高。
        let hh = header_h();
        let mono = self.log_font(cx);
        let mut header = div()
            .h(px(hh))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.0))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .text_size(px(theme::log_scaled(11.0)))
            .font_family(mono)
            .text_color(theme::hex(pal.text3));
        // 首个有内容的列不加左边框:否则会贴着日志区左缘画一条多余的线
        let mut first_col = true;
        for c in cols {
            let Some(key) = c.key.clone() else {
                // 折叠 gutter:无表头、无交互
                header = header.child(div().w(px(c.width)).flex_shrink_0().h_full());
                continue;
            };
            // 列分隔线:用绝对定位的 1px 竖线画,不参与 flex 布局也不占列宽
            // (用 border_l 会在列宽内侧吃掉 1px,逐列累积后表头与行内容会错位)
            let with_sep = !first_col;
            first_col = false;
            let base = if c.width == 0.0 {
                div().flex_1().min_w(px(0.0))
            } else {
                div().w(px(c.width)).flex_shrink_0()
            };
            let base = base.relative().children(with_sep.then(|| {
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .w(px(1.0))
                    .bg(theme::hex(pal.split))
                    .into_any_element()
            }));
            let active = self.col_filter_active(&key);
            let title = c.title.clone().unwrap_or_default();
            // 窄列(来源 26px、级别默认 46px)放不下「文字 + 漏斗」:省掉文字,
            // 只留漏斗,列名进 tooltip;宽列照常显示文字。阈值按文字实测宽度定
            // 无 text_system 可量:按 11pt 估宽(ASCII ≈ 6px、其余 ≈ 11px),
            // 只用于「要不要显示列名」这个二选一,误差可容忍
            let text_w: f32 = title
                .chars()
                .map(|ch| if ch.is_ascii() { 6.0 } else { 11.0 })
                .sum();
            // 可用宽度 = 列宽 - 左右留白 - 漏斗(图标 10 + 左右内边距 4)
            let avail = if c.width == 0.0 {
                f32::MAX
            } else {
                c.width - 22.0
            };
            // 标题按可用宽度截断:放得下就完整显示,放不下则保留能容纳的字符并加
            // 省略号;连一个字都放不下时退化为纯省略号(至少提示这里有列名)。
            // 注意 avail 已经扣掉了漏斗与内边距,这里不能再扣一次(会双算导致误截断)。
            // 字符宽随日志字号缩放:ASCII ≈ 0.85 倍等宽字符宽,中文 ≈ 1.5 倍
            let cw = Self::log_char_w();
            let char_w = move |ch: char| if ch.is_ascii() { cw * 0.85 } else { cw * 1.5 };
            let label: Option<SharedString> = if title.is_empty() {
                None
            } else if text_w <= avail {
                Some(title.clone())
            } else {
                // 逐字累加,留出省略号的位置
                let budget = (avail - char_w('…')).max(0.0);
                let mut acc = 0.0f32;
                let mut cut = 0usize;
                for (i, ch) in title.chars().enumerate() {
                    acc += char_w(ch);
                    if acc > budget {
                        break;
                    }
                    cut = i + 1;
                }
                Some(if cut == 0 {
                    SharedString::from("…")
                } else {
                    SharedString::from(format!("{}…", title.chars().take(cut).collect::<String>()))
                })
            };
            // 过滤入口放在标题**前面**:列窄时标题先被裁掉,漏斗仍在,
            // 否则(图标在尾部)一窄就被挤出可视区,列就再也过滤不了。
            let mut cell = base
                .h(px(hh))
                .flex()
                .items_center()
                .gap(px(2.0))
                .overflow_hidden();
            if c.filter {
                // tooltip 始终带上列名:列标题可能被截断或省略,这里给出完整信息
                let tip = if title.is_empty() {
                    SharedString::from(i18n::t("table.filter"))
                } else {
                    SharedString::from(format!("{} · {}", title, i18n::t("table.filter")))
                };
                let key2 = key.clone();
                cell = cell.child(
                    div()
                        .id(SharedString::from(format!("col-filter-{}", key)))
                        .cursor(CursorStyle::PointingHand)
                        .flex_shrink_0()
                        .p(px(2.0))
                        .rounded(px(3.0))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                            let pos = e.position();
                            let (x, y) = (f32::from(pos.x), f32::from(pos.y) + 4.0);
                            v.open_col_menu(&key2, x, y, w, cx);
                        }))
                        .child(
                            svg()
                                .path("icons/funnel.svg")
                                .w(px(10.0))
                                .h(px(10.0))
                                .text_color(if active {
                                    theme::hex(pal.primary)
                                } else {
                                    theme::hex(pal.text3)
                                }),
                        ),
                );
            }
            // 标题:占剩余宽度(漏斗已先占位);内容已按可用宽度截断并带省略号
            if let Some(label) = label {
                cell = cell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(label),
                );
            }
            // 拖拽把手:右缘 6px 热区(flex 的消息列不调宽)
            if c.width > 0.0 {
                let resize_key = key.clone();
                let w0 = c.width;
                cell = cell.child(
                    div()
                        .id(SharedString::from(format!("col-resize-{}", key)))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .w(px(6.0))
                        .h_full()
                        .flex_shrink_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                let x = f32::from(e.position.x);
                                v.begin_col_resize(&resize_key, x, w0);
                            }),
                        ),
                );
            }
            header = header.child(cell);
        }
        Some(header.into_any_element())
    }
    /// 重新执行指定列对应的字典映射。
    ///
    /// 通用逻辑:按预设声明的 `map_specs` 找列,不假设具体列名或命令。
    /// 单源直接通知;时间线只通知声明了该映射的成员。
    pub(super) fn refresh_col_map(&mut self, key: &str) {
        let presets = self.settings.command_presets.clone();
        if !self
            .active_tab()
            .is_some_and(|t| t.map_keys(&presets).iter().any(|k| k == key))
        {
            return;
        }
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if let Some(members) = t.timeline.as_ref() {
            for m in members {
                if command_map_keys(&presets, &m.params)
                    .iter()
                    .any(|k| k == key)
                {
                    let _ = m.cmd_tx.send(Cmd::RefreshMaps);
                }
            }
        } else {
            let _ = t.cmd_tx.send(Cmd::RefreshMaps);
        }
    }
    /// 打开列过滤弹层:聚合扩展列的当前可见值清单(按出现次数降序,截断 200)
    pub(super) fn open_col_menu(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab() else {
            return;
        };
        let tab_id = t.id;
        // 值清单:全量聚合(见 refresh_col_menu_values),清单筛选框留空
        let is_ext_col = t.enabled_cols.iter().any(|c| c == key);
        let mut values_opt: Option<(Vec<(String, u64)>, u64)> = None;
        if is_ext_col {
            // 记录该列是否存在无值行(供渲染「(未匹配)」项);明细在 refresh 里算
            let n = t.store.lines.len();
            values_opt = Some((Vec::new(), 0));
            let _ = n;
        }
        let (regex, cs) = t
            .msg_filter
            .as_ref()
            .map(|f| match &f.matcher {
                Matcher::Re { .. } => (true, f.case_sensitive),
                Matcher::Text { cs, .. } => (false, *cs),
            })
            .unwrap_or((false, false));
        self.col_menu_input = Some(cx.new(|icx| {
            let mut st = InputState::new(window, icx)
                .placeholder(SharedString::from(i18n::t("table.filter_message_ph")));
            if let Some(f) = &t.msg_filter {
                st.set_value(f.query.clone(), window, icx);
            }
            st
        }));
        // 值清单筛选框:输入即刷新清单(按值名过滤,不改变过滤结果)
        if is_ext_col {
            let vals = cx.new(|icx| {
                InputState::new(window, icx)
                    .placeholder(SharedString::from(i18n::t("table.filter_values_ph")))
            });
            cx.subscribe(&vals, |v, _e, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.refresh_col_menu_values(cx);
                }
            })
            .detach();
            self.col_menu_values_input = Some(vals);
        } else {
            self.col_menu_values_input = None;
        }
        // 贴右缘时往回收,保证弹层完整可见(弹层宽约 220–260)
        let max_x = f32::from(window.viewport_size().width).max(280.0) - 280.0;
        self.col_menu = Some(ColMenu {
            tab: tab_id,
            key: key.to_string(),
            x: x.min(max_x),
            y,
            regex,
            cs,
        });
        self.col_menu_values = values_opt;
        self.col_menu_scroll.set_offset(point(px(0.0), px(0.0)));
        // 清单明细在弹层建立后聚合(需要已就绪的筛选框取值)
        self.refresh_col_menu_values(cx);
    }
    pub(super) fn close_col_menu(&mut self) {
        self.col_menu = None;
        self.col_menu_input = None;
        self.col_menu_values = None;
        self.col_menu_values_input = None;
    }
    /// 打开「列显隐」下拉(工具栏按钮),锚定到按钮下方
    pub(super) fn open_col_vis_menu(
        &mut self,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab() else {
            return;
        };
        let tab_id = t.id;
        // 贴右缘时往回收,保证弹层完整可见(弹层宽固定 236)
        let max_x = f32::from(window.viewport_size().width).max(280.0) - 280.0;
        self.col_vis_menu = Some((tab_id, x.min(max_x), y));
        cx.notify();
    }
    pub(super) fn close_col_vis_menu(&mut self, cx: &mut Context<Self>) {
        if self.col_vis_menu.is_some() {
            self.col_vis_menu = None;
            cx.notify();
        }
    }
    /// 切换当前标签页某列的显示/隐藏(消息列不可隐藏,由调用方保证)
    pub(super) fn toggle_col_visible(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "message" {
            return;
        }
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if let Some(pos) = t.hidden_cols.iter().position(|h| h == key) {
            t.hidden_cols.remove(pos);
        } else {
            t.hidden_cols.push(key.to_string());
        }
        // 列宽缓存与滚动位置依赖列集合,变更后重建派生视图
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }
    pub(super) fn menu_title(&self, pal: &'static Palette, text: &str) -> AnyElement {
        let text = text.to_string();
        div()
            .px(px(6.0))
            .py(px(2.0))
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(pal.text3))
            .child(text)
            .into_any_element()
    }
}
