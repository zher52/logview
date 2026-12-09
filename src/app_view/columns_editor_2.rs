// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! columns_editor 相关

use super::*;

impl AppView {
    /// 「分析配置」页底部的扩展列编辑区:列表(点选)+ 名称/正则 + 保存/删除
    pub(super) fn render_columns_editor(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mono = self.log_font(cx);
        let sel = self.settings_panel.as_ref().map(|d| d.col_sel).unwrap_or(0);
        let confirm_id = self
            .settings_panel
            .as_ref()
            .and_then(|d| d.col_del_confirm.clone());
        let cols: Vec<(String, bool, String)> = self
            .settings
            .column_configs
            .iter()
            .map(|c| (i18n::td(&c.name), c.enabled, c.id.clone()))
            .collect();
        let mut rows = Vec::new();
        let editing = self.settings_panel.as_ref().is_some_and(|d| d.col_editing);
        for (i, (name, enabled, id)) in cols.iter().enumerate() {
            // 仅编辑态下高亮选中行;未进入编辑态时列表不高亮任何行
            let on = editing && i == sel;
            let sw = switch_el(SharedString::from(format!("col-on-{id}")), *enabled, pal)
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .max_w(px(280.0))
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("columns.enabled.tip"))
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_column_enabled(i, cx)));
            let used = self
                .settings
                .command_presets
                .iter()
                .filter(|p| p.column_config_ids.contains(id))
                .count();
            let mut row = div()
                .id(SharedString::from(format!("col-item-{i}")))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .bg(if on {
                    theme::hex(pal.fill)
                } else {
                    gpui_kit::transparent_black()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                        .child(name.clone()),
                )
                .children((used > 0).then(|| {
                    div()
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .bg(theme::hex(pal.fill))
                        .text_size(px(theme::scaled(10.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("columns.used_by", &[("n", used.to_string())]))
                }))
                .child(div().w(px(36.0)).child(sw))
                .child(if confirm_id.as_deref() == Some(id.as_str()) {
                    // 有预设引用:行内二次确认,直接列出受影响的预设名,确认后连带清引用
                    let ref_names: Vec<String> = self
                        .settings
                        .command_presets
                        .iter()
                        .filter(|p| p.column_config_ids.iter().any(|x| x == id))
                        .map(|p| i18n::td(&p.name))
                        .collect();
                    let ref_n = ref_names.len();
                    let names = ref_names.join("、");
                    let cancel = div()
                        .id(SharedString::from(format!("col-del-cancel-{id}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(i18n::t("common.cancel"))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|v, _e, _w, cx| v.cancel_del_column(cx)));
                    let confirm = div()
                        .id(SharedString::from(format!("col-del-confirm-{id}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(theme::hex(pal.error))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.on_primary))
                        .hover(|s| s.opacity(0.9))
                        .child(i18n::t("common.delete"))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|v, _e, _w, cx| v.confirm_del_column(cx)));
                    // 显著的后果提示:红字列出会被一并移除引用的预设名(超长省略,悬浮看全)
                    let warn = div()
                        .id(SharedString::from(format!("col-del-warn-{id}")))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.error))
                        .max_w(px(240.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(i18n::tf(
                            "columns.del_confirm.warn",
                            &[("n", ref_n.to_string()), ("names", names.clone())],
                        ))
                        .tooltip(move |window, cx| {
                            let names = names.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(360.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(names.clone())
                            })
                            .build(window, cx)
                        });
                    div()
                        .id(SharedString::from(format!("col-del-btns-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(warn)
                        .child(cancel)
                        .child(confirm)
                        .into_any_element()
                } else {
                    let del_id = id.clone();
                    panel_icon_btn(
                        SharedString::from(format!("col-del-{id}")),
                        "icons/delete.svg",
                        SharedString::from(i18n::t("columns.del.tip")),
                        pal,
                    )
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        // 先选中该列,再按 id 请求删除(不依赖旧的 col_sel)
                        if let Some(sel) = v
                            .settings
                            .column_configs
                            .iter()
                            .position(|c| c.id == del_id)
                        {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.col_sel = sel;
                            }
                        }
                        v.del_column(&del_id, cx);
                    }))
                    .into_any_element()
                })
                .on_click(cx.listener(move |v, _e, w, cx| v.select_column(i, w, cx)));
            let _ = &mut row;
            rows.push(row.into_any_element());
        }
        let add_btn = panel_icon_btn(
            "col-add",
            "icons/config-new.svg",
            SharedString::from(i18n::t("columns.add.tip")),
            pal,
        )
        .on_click(cx.listener(|v, _e, w, cx| v.add_column(w, cx)));
        // 恢复内置列:误删内置列后一键补回(当前会话即时生效,无需重启)
        let restore_btn = panel_icon_btn(
            "col-restore",
            "icons/config-restore.svg",
            SharedString::from(i18n::t("columns.restore_builtin.tip")),
            pal,
        )
        .on_click(cx.listener(|v, _e, _w, cx| v.reset_builtin_columns(cx)));
        let col_actions = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(restore_btn)
            .child(add_btn)
            .into_any_element();

        // 编辑表单仅在编辑态(点选某列或新建)且目标列存在时显示;
        // 未进入编辑态时不渲染表单,避免默认展示上一列的内容。
        let has = editing && self.settings.column_configs.get(sel).is_some();
        let mut editor = div().flex().flex_col().gap(px(8.0));
        if has {
            let d = self.settings_panel.as_ref().unwrap();
            editor = editor
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.name")),
                        )
                        .child(Input::new(&d.col_name).small().w(px(220.0))),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .pt(px(5.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.regex")),
                        )
                        .child(
                            Textarea::new(&d.col_regex)
                                .small()
                                .w(px(420.0))
                                .font_family(mono)
                                .text_size(px(theme::scaled(12.0))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.width")),
                        )
                        .child(Input::new(&d.col_width).small().w(px(90.0)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.width_unit")),
                        )
                        .child(div().w(px(16.0)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.ellipsis")),
                        )
                        .children(
                            [
                                (crate::columns::Ellipsis::Left, "columns.ell_left"),
                                (crate::columns::Ellipsis::Middle, "columns.ell_middle"),
                                (crate::columns::Ellipsis::Right, "columns.ell_right"),
                            ]
                            .into_iter()
                            .map(|(mode, id)| {
                                let on = d.col_ellipsis == mode;
                                div()
                                    .id(SharedString::from(format!("col-ell-{}", id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(if on {
                                        theme::hexa(pal.primary, 0.12)
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .text_size(px(theme::scaled(11.0)))
                                    .text_color(if on {
                                        theme::hex(pal.primary)
                                    } else {
                                        theme::hex(pal.text3)
                                    })
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t(id))
                                    .on_click(cx.listener(move |v, _e, _w, cx| {
                                        if let Some(d) = v.settings_panel.as_mut() {
                                            d.col_ellipsis = mode;
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("col-save")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(theme::hex(pal.primary))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.on_primary))
                                .hover(|s| s.opacity(0.9))
                                .child(i18n::t("common.save"))
                                .on_click(cx.listener(|v, _e, _w, cx| v.save_column(cx))),
                        )
                        .child(
                            div()
                                .text_size(px(theme::scaled(10.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.hint")),
                        ),
                );
            if let Some(e) = &self.settings_panel.as_ref().unwrap().col_err {
                editor = editor.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(e.clone()),
                );
            }
            if let Some(n) = &self.settings_panel.as_ref().unwrap().col_notice {
                editor = editor.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text2))
                        .child(n.clone()),
                );
            }
        } else if self.settings.column_configs.is_empty() {
            // 列表为空:提示新建(留一个可作为引导的空态)
            editor = editor.child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("columns.empty")),
            );
        }

        let mut block = div().flex().flex_col().gap(px(14.0)).child(settings_group(
            "columns-editor",
            i18n::t("columns.title"),
            Some(col_actions),
            rows,
            pal,
        ));
        // 编辑区仅在「有编辑目标」(点选某列 / 新建)或「列表为空需引导」时出现;
        // 其余情况(浏览列表但未选中)不占位,看似列表直接结束。
        if has || self.settings.column_configs.is_empty() {
            block = block.child(
                div()
                    .px(px(16.0))
                    .pb(px(14.0))
                    .bg(theme::hex(pal.bg_bar))
                    .border_1()
                    .border_color(theme::hex(pal.split))
                    .rounded(px(8.0))
                    .child(editor),
            );
        }
        block.into_any_element()
    }
}
