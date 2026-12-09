// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

// 设置面板片段:preset_editor

{
if preset_edit_sel.is_some() {
            // 外层 d 即 settings_panel,不再重复借用
            {
                for (fi, f) in d.p_fields.iter().enumerate() {
                    field_rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(text_input(&f.key, 72.0))
                                    .child(text_input(&f.label, 100.0))
                                    .child(text_input(&f.default, 100.0))
                                    .child(text_input(&f.placeholder, 100.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-opt-{fi}")),
                                            f.optional,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_optional(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        panel_icon_btn(
                                            SharedString::from(format!("pf-del-{fi}")),
                                            "icons/delete.svg",
                                            SharedString::from(i18n::t("common.delete")),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_remove(fi, cx)
                                            }),
                                        ),
                                    ),
                            )
                            // 候选命令:打开字段时执行它列出可选值(一行一个参数);前缀用来剥掉工具自带的行首标记
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .w(px(52.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.suggest")),
                                    )
                                    .child(
                                        div()
                                            .w(px(220.0))
                                            .child(Textarea::new(&f.suggest_argv).small().w_full()),
                                    )
                                    .child(
                                        div()
                                            .w(px(28.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.prefix")),
                                    )
                                    .child(text_input(&f.strip_prefix, 56.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-multi-{fi}")),
                                            f.multi,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_multi(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.multi")),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                for (ri, r) in d.p_resolve.iter().enumerate() {
                    resolve_rows.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(text_input(&r.key, 72.0))
                            .child(
                                div()
                                    .w(px(300.0))
                                    .child(Textarea::new(&r.argv).small().w_full())
                                    .into_any_element(),
                            )
                            .child(
                                panel_icon_btn(
                                    SharedString::from(format!("prm-del-{ri}")),
                                    "icons/delete.svg",
                                    SharedString::from(i18n::t("common.delete")),
                                    pal,
                                )
                                .on_click(
                                    cx.listener(move |v, _e, _w, cx| {
                                        v.preset_resolve_remove(ri, cx)
                                    }),
                                ),
                            )
                            .into_any_element(),
                    );
                }
            }
            let sel = d.p_level_cfg.clone();
            let mut items: Vec<(Option<String>, String)> =
                vec![(None, i18n::t("presets.level_cfg.none").to_string())];
            for c in &self.settings.configs {
                items.push((Some(c.id.clone()), c.name.clone()));
            }
            for (ci, (id, name)) in items.into_iter().enumerate() {
                let on = sel == id;
                let pick = id.clone();
                cfg_chips.push(
                    div()
                        .id(SharedString::from(format!("pcfg-{ci}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(if on {
                            theme::hexa(pal.primary, 0.12)
                        } else {
                            theme::hex(pal.fill)
                        })
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(if on { pal.primary } else { pal.text2 }))
                        .child(SharedString::from(name))
                        .on_click(cx.listener(move |v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_level_cfg = pick.clone();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        // 编辑卡与列表块分开渲染:两块各自限高、各自滚动
        let preset_editor: Option<AnyElement> = None;
        preset_editor

}