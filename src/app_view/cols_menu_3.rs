// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! cols_menu 相关

use super::*;

impl AppView {
    /// 列显隐下拉:列出当前标签页所有列(基础列 + 扩展列),勾选切换显示。
    /// 消息列固定显示(不可隐藏),因此不出现勾选框。
    pub(super) fn render_col_vis_menu(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (tab_id, x, y) = self.col_vis_menu?;
        let ti = self.tabs.iter().position(|t| t.id == tab_id)?;
        let t = &self.tabs[ti];
        let is_timeline = t.timeline.as_ref().is_some_and(|m| !m.is_empty());
        let hidden = t.hidden_cols.clone();

        // 当前列清单(与表头一致):key + 名称;按 shows_table 判定是否在表格视图
        // 折叠列不出现在这里:它是行内的展开/收起图标(功能按钮),不是数据列,
        // 是否显示由「跟随上一条级别」等设置驱动,不该被当成可隐藏的列。
        let mut items: Vec<(String, String)> = Vec::new();
        if is_timeline {
            items.push(("src".into(), i18n::t("table.col.src").into()));
        }
        if shows_time_column(t, self.settings.show_timestamps) {
            items.push(("time".into(), i18n::t("table.col.time").into()));
        }
        if self.settings.show_line_numbers {
            items.push(("line".into(), i18n::t("table.col.line").into()));
        }
        items.push(("level".into(), i18n::t("configs.level").into()));
        for id in t.enabled_cols.iter() {
            let name = self
                .settings
                .column_configs
                .iter()
                .find(|c| &c.id == id)
                .map(|c| i18n::td(&c.name))
                .unwrap_or_else(|| id.clone());
            items.push((id.clone(), name));
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        for (key, name) in items {
            let on = !hidden.iter().any(|h| h == &key);
            let key2 = key.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("colvis-{key}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.border)
                            })
                            .bg(if on {
                                theme::hex(pal.primary)
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .text_size(px(10.0))
                            .text_color(theme::hex(pal.on_primary))
                            .child(if on { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if on {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(name),
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_col_visible(&key2, cx)))
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("col-vis-overlay")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, _e: &MouseDownEvent, _w, cx| v.close_col_vis_menu(cx)),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("col-vis-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(236.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .p(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation()
                        })
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("table.colvis.title")),
                        )
                        .children(rows),
                ),
        )
        .map(|d| d.into_any_element())
    }
    /// 消息过滤弹层:切换正则/大小写(重开时生效于「应用」)
    pub(super) fn flip_col_menu_msg_kind(&mut self) {
        if let Some(m) = &mut self.col_menu {
            m.regex = !m.regex;
        }
    }
    pub(super) fn flip_col_menu_msg_case(&mut self) {
        if let Some(m) = &mut self.col_menu {
            m.cs = !m.cs;
        }
    }
    // —— 列宽拖拽 ——

    pub(super) fn begin_col_resize(&mut self, key: &str, start_x: f32, start_w: f32) {
        self.col_resize = Some(ColResize {
            key: key.to_string(),
            start_x,
            start_w,
        });
    }
    /// 拖拽中的全窗覆盖层:接住鼠标移动实时调宽,松手防抖落盘
    pub(super) fn render_col_resize_overlay(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.col_resize.as_ref()?;
        let _ = pal;
        Some(
            div()
                .id("col-resize-overlay")
                .absolute()
                .inset_0()
                // 吞掉按下的那一下:否则起手会穿透到表头/行,顺带触发行选中
                .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation()
                })
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _w, cx| {
                    let Some(r) = v.col_resize.clone() else {
                        return;
                    };
                    let new_w = r.start_w + (f32::from(e.position.x) - r.start_x);
                    let new_w = new_w.clamp(Self::col_min_w(), 800.0);
                    if v.col_width(&r.key, 0.0) != new_w {
                        v.settings.table_col_widths.insert(r.key.clone(), new_w);
                        v.rows_cache.invalidate();
                        if let Some(t) = v.active_tab_mut() {
                            t.heights.clear();
                            t.heights_w = 0.0;
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _e, _w, cx| {
                        if v.col_resize.take().is_some() {
                            v.schedule_save(cx);
                        }
                    }),
                ),
        )
        .map(|d| d.into_any_element())
    }
    // —— 表格过滤处理器 ——

    /// 应用消息列过滤(表格视图):与检索同一套匹配语义,按显示文本判定
    pub(super) fn apply_col_msg_filter(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.col_menu.clone() else {
            return;
        };
        let query = self
            .col_menu_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let matcher = if query.is_empty() {
            None
        } else {
            search::compile(&search::SearchState {
                query: query.clone(),
                regex: menu.regex,
                case_sensitive: menu.cs,
            })
            .ok()
            .flatten()
        };
        if let Some(t) = self.active_tab_mut() {
            t.msg_filter = matcher.map(|m| MsgFilter {
                query,
                matcher: m,
                case_sensitive: menu.cs,
            });
            t.rebuild_view();
        }
        self.close_col_menu();
        cx.notify();
    }
    /// 勾选/取消一个扩展列值(勾选 = 可见;取消即隐藏该值)
    pub(super) fn toggle_col_value(&mut self, key: &str, val: String) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        if !f.hidden.remove(&val) {
            f.hidden.insert(val);
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }
    /// 「全部应用 / 只留这一步」:清单里所有值一次性勾掉或恢复
    pub(super) fn set_col_values_hidden(&mut self, key: &str, hidden: bool) {
        let values: Vec<String> = self
            .col_menu_values
            .as_ref()
            .map(|(v, _)| v.iter().map(|(val, _)| val.clone()).collect())
            .unwrap_or_default();
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        if hidden {
            f.hidden.extend(values);
        } else {
            f.hidden.clear();
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }
    /// 反选:已勾选的取消、未勾选的勾上(按当前清单,即搜索命中的那些)
    pub(super) fn invert_col_values(&mut self, key: &str) {
        let values: Vec<String> = self
            .col_menu_values
            .as_ref()
            .map(|(v, _)| v.iter().map(|(val, _)| val.clone()).collect())
            .unwrap_or_default();
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        for v in values {
            if !f.hidden.remove(&v) {
                f.hidden.insert(v);
            }
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }
    /// 「只看命中」:把当前清单(搜索命中的值)之外的全部值隐藏,命中的保持可见。
    ///
    /// 这是搜索场景下最常用的意图——用户搜到几个值就是想只看这几个,
    /// 此前必须先清空搜索再手动取消其余勾选,顺序完全反了。
    pub(super) fn apply_only_matching_values(&mut self, key: &str) {
        let Some((listed, _)) = self.col_menu_values.clone() else {
            return;
        };
        let keep: std::collections::HashSet<String> = listed.into_iter().map(|(v, _)| v).collect();
        // 清单只是当前可见行聚合的一个子集,可能有值不在其中(被截断/其它来源),
        // 那些也要隐藏——所以需要拿到该列的全量值集合来取差集。
        let all = self.col_all_values(key);
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        f.hidden = all.into_iter().filter(|v| !keep.contains(v)).collect();
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }
    /// 某扩展列在当前标签全量行上的取值集合(用于「只看命中」取差集)
    pub(super) fn col_all_values(&self, key: &str) -> std::collections::HashSet<String> {
        let Some(t) = self.active_tab() else {
            return Default::default();
        };
        let Some(idx) = t.enabled_cols.iter().position(|c| c == key) else {
            return Default::default();
        };
        let idx = idx as u8;
        let mut out = std::collections::HashSet::new();
        for (li, line) in t.store.lines.iter().enumerate() {
            if !t.member_on(line.src) {
                continue;
            }
            if let Some(sp) = t.store.fields.get(li) {
                if let Some((_, s, e)) = sp.iter().find(|(c, _, _)| *c == idx) {
                    let raw = &line.text[*s as usize..*e as usize];
                    let v = t
                        .dictionary
                        .get(&(line.src, key.to_string()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string());
                    out.insert(v);
                }
            }
        }
        out
    }
    /// 勾选/取消「(未匹配)」:控制无提取值的行是否隐藏
    pub(super) fn toggle_col_missing(&mut self, key: &str) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        f.hide_missing = !f.hide_missing;
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }
    /// 过滤项已空(什么都没勾掉)时移除该列状态,避免留下空壳
    pub(super) fn prune_col_filter(t: &mut Tab, key: &str) {
        if t.col_filters.get(key).is_some_and(|f| !f.active()) {
            t.col_filters.remove(key);
        }
    }
    /// 值清单里的筛选框:打开弹层时把输入框聚合成清单,并记录无值行数。
    ///
    /// 语义:**搜索命中 = 要显示**。用户搜索即表达"我想看这些",因此命中项会从
    /// 隐藏集中移除(等同自动勾选),无需先清空搜索再手动取消其它勾选。
    pub(super) fn refresh_col_menu_values(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.col_menu.clone() else {
            return;
        };
        let Some(t) = self.active_tab() else {
            return;
        };
        let key = menu.key.clone();
        let Some(idx) = t.enabled_cols.iter().position(|c| c == &key) else {
            return;
        };
        let idx = idx as u8;
        // 汇总口径:全部行(而非当前可见行)——过滤激活后仍能看到清单里的其它值,
        // 否则一旦勾掉某项就再也勾不回来了。全量扫描较重,由按键触发的刷新承担。
        let needle = self
            .col_menu_values_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut missing = 0u64;
        for (li, line) in t.store.lines.iter().enumerate() {
            if !t.member_on(line.src) {
                continue;
            }
            let val = t.store.fields.get(li).and_then(|sp| {
                sp.iter().find(|(c, _, _)| *c == idx).map(|(_, s, e)| {
                    let raw = &line.text[*s as usize..*e as usize];
                    t.dictionary
                        .get(&(line.src, key.clone()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string())
                })
            });
            match val {
                Some(v) => *counts.entry(v).or_insert(0) += 1,
                None => missing += 1,
            }
        }
        let mut list: Vec<(String, u64)> = counts
            .into_iter()
            .filter(|(v, _)| needle.is_empty() || v.to_lowercase().contains(&needle))
            .collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        // 明细清单截断(筛选框下等价于「按名称过滤」,排序仍按出现次数)
        list.truncate(300);

        // 有搜索文本时,命中项自动置为「可见」(即从隐藏集移除):
        // 搜索就是"我要看这些"的表达,不该让用户再手动反选一遍。
        if !needle.is_empty() {
            let hits: Vec<String> = list.iter().map(|(v, _)| v.clone()).collect();
            if let Some(t) = self.active_tab_mut() {
                if let Some(f) = t.col_filters.get_mut(&key) {
                    for v in &hits {
                        f.hidden.remove(v);
                    }
                }
                Self::prune_col_filter(t, &key);
            }
        }
        self.col_menu_values = Some((list, missing));
    }
}
