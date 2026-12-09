// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! menu_config 相关

use super::*;

impl AppView {
    /// 分析配置多选下拉框(当前标签页;设置里的是新标签页的默认值)
    pub(super) fn render_config_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (x, y) = self.config_menu?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let on_ids = self
            .tabs
            .get(ti)
            .map(|t| t.enabled_ids.clone())
            .unwrap_or_default();
        let configs: Vec<(usize, String, String, bool, bool)> = self
            .settings
            .configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    i,
                    c.id.clone(),
                    i18n::td(&c.name),
                    c.built_in,
                    on_ids.iter().any(|id| id == &c.id),
                )
            })
            .collect();

        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, _id, name, built_in, on) in configs {
            let mut label = name;
            if built_in {
                label.push_str(i18n::t("configs.builtin_marker_alt"));
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("cfg-menu-item-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .on_click(cx.listener(move |v, _e, _w, _cx| v.toggle_tab_config(i)))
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
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if on {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(label),
                    ),
            );
        }

        Some(
            div()
                .id("cfg-overlay")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|v, _e, _w, _cx| v.close_config_menu()))
                .child(
                    div()
                        .id("cfg-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(290.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("analysis.for_tab")),
                        )
                        .child(list)
                        .child(div().h(px(1.0)).my(px(2.0)).bg(theme::hex(pal.split)))
                        .child(
                            div()
                                .id("cfg-manage")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .text_size(px(theme::scaled(12.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                .child(i18n::t("settings.manage_link"))
                                .on_click(cx.listener(|v, _e, window, cx| {
                                    v.config_menu = None;
                                    v.open_settings_tab(None, window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }
    /// 状态栏编码菜单:锚定点击位置向上展开;单源与代码标签切换编码,时间线走来源条
    pub(super) fn render_encoding_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (x, y) = self.encoding_menu?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        // 勾选态对齐「用户显式选择」;未选择时只有「自动检测」打勾
        // (代码标签切换时同步维护 t.encoding_choice,直接读标签级字段即可)
        let current_choice = self.tabs.get(ti).and_then(|t| t.encoding_choice.clone());
        let mut items: Vec<(Option<String>, String)> =
            vec![(None, i18n::t("encoding.auto").to_string())];
        items.push((Some("utf-8".into()), "UTF-8".into()));
        for e in crate::encoding::Encoding::ALL {
            items.push((Some(e.name().to_string()), e.name().to_string()));
        }

        let mut list = div().flex().flex_col().gap(px(2.0));
        for (k, (choice, name)) in items.into_iter().enumerate() {
            let checked = current_choice.as_ref() == choice.as_ref();
            list = list.child(
                div()
                    .id(SharedString::from(format!("enc-menu-item-{k}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.encoding_menu = None;
                        let kind = v
                            .tabs
                            .get(v.active)
                            .map(|t| t.view())
                            .unwrap_or(DocView::Log);
                        match kind {
                            DocView::Csv => v.switch_csv_encoding(v.active, choice.clone(), cx),
                            DocView::Code => v.switch_code_encoding(v.active, choice.clone(), cx),
                            DocView::Log => v.switch_source_encoding(v.active, choice.clone(), cx),
                        }
                    }))
                    .child(
                        div()
                            .w(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .child(if checked { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if checked {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text2)
                            })
                            .child(name),
                    ),
            );
        }

        // 状态栏贴近窗口底部:菜单以点击点为锚向上展开;左边界防溢出
        let viewport = window.viewport_size();
        let left = x.min(f32::from(viewport.width) - 232.0).max(8.0);
        let bottom = px((f32::from(viewport.height) - y + 6.0).max(8.0));

        Some(
            div()
                .id("enc-overlay")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|v, _e, _w, _cx| v.close_encoding_menu()))
                .child(
                    div()
                        .id("enc-menu")
                        .absolute()
                        .left(px(left))
                        .bottom(bottom)
                        .w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .p(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(list),
                )
                .into_any_element(),
        )
    }
}
