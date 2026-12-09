// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 列显隐菜单渲染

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
}
