// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! cols_menu 相关

use super::*;

impl AppView {
    /// 列过滤弹层(级别/时间/来源/消息/扩展列值),各项与既有过滤状态同步
    pub(super) fn render_col_menu(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.col_menu.clone()?;
        let ti = self.tabs.iter().position(|t| t.id == menu.tab)?;
        let key = menu.key.clone();
        let t = &self.tabs[ti];

        // 勾选行:勾选框 + 文案 + 计数;点击回调经 listener 走实体方法
        type ColToggle = Box<dyn Fn(&mut AppView, &mut Context<AppView>) + 'static>;
        fn item_check(
            label: String,
            on: bool,
            id: String,
            pal: &'static Palette,
            count: Option<u64>,
            cx: &mut Context<AppView>,
            toggle: ColToggle,
        ) -> AnyElement {
            let mut row = div()
                .id(SharedString::from(id))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(6.0))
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
                        .child(label),
                );
            if let Some(n) = count {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(format!("{n}")),
                );
            }
            row.on_click(cx.listener(move |v, _e, _w, cx| (toggle)(v, cx)))
                .into_any_element()
        }

        let clear_btn = |id: &'static str, pal: &'static Palette| {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("table.filter_clear"))
        };

        // 列多、值多时弹层要能滚:清除按钮与底部项不再被裁掉
        let mut panel = div()
            .id("col-menu-panel")
            .track_scroll(&self.col_menu_scroll)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .max_h(px(380.0))
            .overflow_y_scroll();
        let mut has_clear = false;

        match key.as_str() {
            "level" => {
                panel = panel.child(self.menu_title(pal, i18n::t("configs.level")));
                let names = crate::level::level_names();
                let counts = t.counts();
                for i in 0..LEVEL_COUNT {
                    let on = !t.hidden[i];
                    panel = panel.child(item_check(
                        names[i].to_string(),
                        on,
                        format!("lv-{i}"),
                        pal,
                        Some(counts[i]),
                        cx,
                        Box::new(move |v, _cx| v.toggle_hidden(i)),
                    ));
                }
                has_clear = true;
                panel = panel.child(clear_btn("lv-clear", pal).on_click(cx.listener(
                    |v, _e, _w, _cx| {
                        if let Some(t) = v.active_tab_mut() {
                            t.hidden = [false; LEVEL_COUNT];
                            t.rebuild_view();
                        }
                        v.close_col_menu();
                    },
                )));
            }
            "time" => {
                panel = panel
                    .child(self.menu_title(pal, i18n::t("table.col.time")))
                    .child(
                        div()
                            .px(px(6.0))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("table.filter_time_hint")),
                    )
                    .child(
                        div()
                            .id("time-open-btn")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.primary))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("table.filter_time_open"))
                            .on_click(cx.listener(|v, _e, w, cx| {
                                v.close_col_menu();
                                v.open_time_dialog(w, cx);
                            })),
                    );
                has_clear = t.time_from.is_some() || t.time_to.is_some();
                if has_clear {
                    panel = panel.child(clear_btn("time-clear", pal).on_click(cx.listener(
                        |v, _e, _w, _cx| {
                            if let Some(t) = v.active_tab_mut() {
                                t.time_from = None;
                                t.time_to = None;
                                t.rebuild_view();
                            }
                            v.close_col_menu();
                        },
                    )));
                }
            }
            "src" => {
                panel = panel.child(self.menu_title(pal, i18n::t("table.col.src")));
                let members: Vec<(usize, bool, String)> = t
                    .timeline
                    .as_ref()
                    .map(|m| {
                        m.iter()
                            .enumerate()
                            .map(|(k, x)| (k, x.enabled, x.label.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                for (k, on, label) in members {
                    panel = panel.child(item_check(
                        i18n::td(&label),
                        on,
                        format!("src-{k}"),
                        pal,
                        None,
                        cx,
                        Box::new(move |v, cx| v.toggle_timeline_member_active(k, cx)),
                    ));
                }
            }
            "message" => {
                let regex = menu.regex;
                let cs = menu.cs;
                let cur = t.msg_filter.is_some();
                panel = panel.child(self.menu_title(pal, i18n::t("table.col.message")));
                if let Some(input) = self.col_menu_input.clone() {
                    panel = panel.child(Input::new(&input).small().w(px(200.0)).cleanable(true));
                }
                panel = panel
                    .child(item_check(
                        i18n::t("search.regex").to_string(),
                        regex,
                        "msg-regex".into(),
                        pal,
                        None,
                        cx,
                        Box::new(|v, _cx| v.flip_col_menu_msg_kind()),
                    ))
                    .child(item_check(
                        i18n::t("search.case").to_string(),
                        cs,
                        "msg-case".into(),
                        pal,
                        None,
                        cx,
                        Box::new(|v, _cx| v.flip_col_menu_msg_case()),
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("msg-apply")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.primary))
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t("common.apply"))
                                    .on_click(cx.listener(|v, _e, _w, cx| {
                                        v.apply_col_msg_filter(cx);
                                    })),
                            )
                            .children(cur.then(|| {
                                div()
                                    .id("msg-clear")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.text3))
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t("table.filter_clear"))
                                    .on_click(cx.listener(|v, _e, _w, _cx| {
                                        if let Some(t) = v.active_tab_mut() {
                                            t.msg_filter = None;
                                            t.rebuild_view();
                                        }
                                        v.close_col_menu();
                                    }))
                            })),
                    );
            }
            id if t.enabled_cols.iter().any(|c| c == id) => {
                let name = self
                    .settings
                    .column_configs
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| i18n::td(&c.name))
                    .unwrap_or_else(|| id.to_string());
                let f = t.col_filters.get(id);
                let hidden = f.map(|f| f.hidden.clone()).unwrap_or_default();
                let hide_missing = f.map(|f| f.hide_missing).unwrap_or(false);
                let active = f.is_some_and(|f| f.active());
                let has_map = t
                    .map_keys(&self.settings.command_presets)
                    .iter()
                    .any(|k| k == id);
                panel = panel.child(self.menu_title(pal, &name)).child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .px(px(6.0))
                        .child(
                            div()
                                .id("val-all")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_all"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.set_col_values_hidden(&id2, false);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("val-invert")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_invert"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.invert_col_values(&id2);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("val-none")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_none"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.set_col_values_hidden(&id2, true);
                                    }
                                })),
                        ),
                );
                if has_map {
                    let id2 = id.to_string();
                    panel = panel.child(
                        div()
                            .id("val-refresh-map")
                            .cursor(CursorStyle::PointingHand)
                            .mx(px(6.0))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("table.refresh_map"))
                            .on_click(cx.listener(move |v, _e, _w, _cx| {
                                v.refresh_col_map(&id2);
                                v.close_col_menu();
                            })),
                    );
                }
                // 清单筛选框(按值名过滤清单内容;命中项自动作为「要显示的值」)
                if let Some(input) = self.col_menu_values_input.clone() {
                    panel = panel.child(Input::new(&input).small().w(px(200.0)).cleanable(true));
                }
                // 搜索命中时提供一键「只看命中」:不必先清空搜索再手动反选
                if self
                    .col_menu_values
                    .as_ref()
                    .is_some_and(|(v, _)| !v.is_empty())
                {
                    let searching = self
                        .col_menu_values_input
                        .as_ref()
                        .is_some_and(|i| !i.read(cx).value().trim().is_empty());
                    if searching {
                        let id2 = id.to_string();
                        panel = panel.child(
                            div()
                                .id("val-only-hits")
                                .cursor(CursorStyle::PointingHand)
                                .mx(px(6.0))
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(theme::hexa(pal.primary, 0.12))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.bg(theme::hexa(pal.primary, 0.2)))
                                .child(i18n::t("table.filter_only_hits"))
                                .on_click(cx.listener(move |v, _e, _w, _cx| {
                                    v.apply_only_matching_values(&id2);
                                })),
                        );
                    }
                }
                if let Some((values, missing)) = self.col_menu_values.clone() {
                    for (val, n) in values {
                        let on = !hidden.contains(&val);
                        let v = val.clone();
                        let id2 = id.to_string();
                        panel = panel.child(item_check(
                            v.clone(),
                            on,
                            format!("val-{}", simple_hash(&v)),
                            pal,
                            Some(n),
                            cx,
                            Box::new(move |x, _cx| x.toggle_col_value(&id2, v.clone())),
                        ));
                    }
                    if missing > 0 {
                        let id2 = id.to_string();
                        panel = panel.child(item_check(
                            i18n::t("table.filter_missing").to_string(),
                            !hide_missing,
                            "val-missing".into(),
                            pal,
                            Some(missing),
                            cx,
                            Box::new(move |x, _cx| x.toggle_col_missing(&id2)),
                        ));
                    }
                }
                has_clear = active;
                if active {
                    let id2 = id.to_string();
                    panel = panel.child(clear_btn("val-clear", pal).on_click(cx.listener(
                        move |v, _e, _w, _cx| {
                            if let Some(t) = v.active_tab_mut() {
                                t.col_filters.remove(&id2);
                                t.rebuild_view();
                            }
                            v.close_col_menu();
                        },
                    )));
                }
            }
            _ => return None,
        }
        let _ = has_clear;

        Some(
            div()
                .id("col-menu-overlay")
                .absolute()
                .inset_0()
                // 关闭走「按下」而非单击:输入框拿焦点发生在按下阶段,
                // 若等释放才判点击,拖选文本/按住不动都会误关弹层。
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, _e: &MouseDownEvent, _w, _cx| v.close_col_menu()),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("col-menu")
                        .absolute()
                        .left(px(menu.x))
                        .top(px(menu.y))
                        .w(px(236.0))
                        .relative()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        // 按下阶段就拦住,别让点击穿透到下面的日志面板(会触发行选中、
                        // 也会把焦点抢走导致输入框无法输入)
                        .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation()
                        })
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(panel)
                        // 面板可滚动但没有滚动条:值多时看不出还能往下翻
                        .child(Scrollbar::vertical(&self.col_menu_scroll)),
                ),
        )
        .map(|d| d.into_any_element())
    }
}
