// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 日志/代码/CSV 工具栏:检索、级别芯片、分析配置、换行、表格与动作按钮

use super::*;

impl AppView {
    /// 构建工具栏(CSV 走独立工具栏,代码仅保留搜索与编辑,日志为完整工具栏)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_toolbar(
        &self,
        is_csv: bool,
        is_code: bool,
        is_md: bool,
        table_on: bool,
        wrap_on: bool,
        follow: bool,
        filter_mode: bool,
        regex_on: bool,
        case_on: bool,
        matched_n: usize,
        loading: Option<(u64, u64)>,
        tail_banner: Option<(u64, u64)>,
        is_timeline: bool,
        cfg_on: usize,
        cfg_total: usize,
        names: &[String],
        counts: [u64; LEVEL_COUNT],
        hidden: [bool; LEVEL_COUNT],
        lv: &[Hsla],
        pal: &'static Palette,
        ui_font: SharedString,
        csv_bar: Option<AnyElement>,
        code_bar: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, Option<AnyElement>) {
        let chip_style = pick_toolbar_chip_style(
            window,
            ui_font,
            names,
            counts,
            filter_mode,
            matched_n,
            is_timeline,
            cfg_on,
            cfg_total,
        );
        let mut chips: Vec<AnyElement> = Vec::new();
        for idx in 0..LEVEL_COUNT {
            let color = lv[idx];
            let on = !hidden[idx];
            // 级别 tag:文字用级别配置色、底色用主题背景色;选中时底部画级别色指示线
            let lname = names[idx].clone();
            let head: String = lname
                .chars()
                .next()
                .map(|c| c.to_string())
                .unwrap_or_default();
            let label = match chip_style {
                ChipStyle::Full => format!("{} · {}", lname, counts[idx]),
                ChipStyle::Short => format!("{head} · {}", counts[idx]),
                ChipStyle::Letter => head,
            };
            let tip = SharedString::from(i18n::tnf(
                counts[idx],
                "tab.title_rows",
                &[
                    ("name", lname.to_string()),
                    ("n", counts[idx].to_string()),
                    (
                        "action",
                        if on {
                            i18n::t("search.hide").to_string()
                        } else {
                            i18n::t("search.show").to_string()
                        },
                    ),
                ],
            ));
            let mut chip = div()
                .id(SharedString::from(format!("chip-{idx}")))
                .cursor(CursorStyle::PointingHand)
                .relative()
                .h(px(26.0))
                .flex()
                .items_center()
                .px(px(if chip_style == ChipStyle::Full {
                    8.0
                } else {
                    5.0
                }))
                .rounded(px(4.0))
                .bg(theme::hex(pal.bg_bar))
                .text_size(px(theme::scaled(11.0)))
                .text_color(color)
                .font_weight(if on {
                    gpui_kit::FontWeight::MEDIUM
                } else {
                    gpui_kit::FontWeight::NORMAL
                })
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child(label)
                .tooltip(move |window, cx| {
                    let tip = tip.clone();
                    gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                        div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |v, _e, _w, _cx| v.toggle_hidden(idx)));
            if on {
                chip = chip.child(
                    div()
                        .absolute()
                        .left(px(4.0))
                        .right(px(4.0))
                        .bottom(px(0.0))
                        .h(px(2.0))
                        .rounded_full()
                        .bg(color),
                );
            }
            chips.push(chip.into_any_element());
        }

        // 分析配置多选下拉框(当前标签页):图标 + 启用数/总数,完整信息走 tooltip
        let cfg_btn = div()
            .id("btn-configs")
            .cursor(CursorStyle::PointingHand)
            .h(px(26.0))
            .flex()
            .items_center()
            .gap(px(3.0))
            .px(px(5.0))
            .rounded(px(4.0))
            .bg(if self.config_menu.is_some() {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            })
            .text_size(px(theme::scaled(10.5)))
            .text_color(theme::hex(pal.primary))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                svg()
                    .path("icons/configs.svg")
                    .w(px(14.0))
                    .h(px(14.0))
                    .text_color(theme::hex(pal.primary)),
            )
            .child(format!("{cfg_on}/{cfg_total}"))
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .w(px(9.0))
                    .h(px(9.0))
                    .text_color(theme::hex(pal.text3)),
            )
            .tooltip(move |window, cx| {
                let tip = SharedString::from(i18n::tf(
                    "analysis.summary",
                    &[("on", cfg_on.to_string()), ("total", cfg_total.to_string())],
                ));
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                let pos = e.position();
                v.open_config_menu(f32::from(pos.x), f32::from(pos.y) + 6.0);
            }));

        // 自动换行开关(当前标签页;设置里的默认值只影响新标签页):文字按钮,开启态用主题色
        let wrap_btn = div()
            .id("btn-wrap")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(if wrap_on {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            })
            .text_size(px(theme::scaled(11.0)))
            .text_color(if wrap_on {
                theme::hex(pal.primary)
            } else {
                theme::hex(pal.text2)
            })
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(i18n::t("wrap.label"))
            .tooltip(move |window, cx| {
                let tip = SharedString::from(if wrap_on {
                    i18n::t("wrap.on")
                } else {
                    i18n::t("wrap.off")
                });
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, _e, _w, _cx| v.toggle_tab_wrap()));

        // 表格/经典视图切换(代码/JSON 标签强制经典,按钮隐藏)
        let table_btn = div()
            .id("btn-table")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(if table_on {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            })
            .text_size(px(theme::scaled(11.0)))
            .text_color(if table_on {
                theme::hex(pal.primary)
            } else {
                theme::hex(pal.text2)
            })
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                svg()
                    .path(if table_on {
                        "icons/table.svg"
                    } else {
                        "icons/list.svg"
                    })
                    .w(px(12.0))
                    .h(px(12.0))
                    .text_color(if table_on {
                        theme::hex(pal.primary)
                    } else {
                        theme::hex(pal.text2)
                    }),
            )
            .child(if table_on {
                i18n::t("table.view")
            } else {
                i18n::t("classic.view")
            })
            .tooltip(move |window, cx| {
                let tip = SharedString::from(if table_on {
                    i18n::t("table.view.hint")
                } else {
                    i18n::t("classic.view.hint")
                });
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, _e, _w, cx| v.toggle_table_view(cx)));

        // 「列」按钮:仅表格视图显示,点开列显隐下拉(含基础列;消息列不可隐藏)
        let colvis_open = self.col_vis_menu.is_some();
        let colvis_btn = div()
            .id("btn-colvis")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(if colvis_open {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            })
            .text_size(px(theme::scaled(11.0)))
            .text_color(if colvis_open {
                theme::hex(pal.primary)
            } else {
                theme::hex(pal.text2)
            })
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                svg()
                    .path("icons/table.svg")
                    .w(px(12.0))
                    .h(px(12.0))
                    .text_color(if colvis_open {
                        theme::hex(pal.primary)
                    } else {
                        theme::hex(pal.text2)
                    }),
            )
            .child(i18n::t("table.colvis"))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                    div()
                        .max_w(px(300.0))
                        .text_size(px(theme::scaled(11.0)))
                        .child(i18n::t("table.colvis.hint"))
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, e: &ClickEvent, w, cx| {
                if v.col_vis_menu.is_some() {
                    v.close_col_vis_menu(cx);
                    return;
                }
                let pos = e.position();
                let (x, y) = (f32::from(pos.x), f32::from(pos.y) + 4.0);
                v.open_col_vis_menu(x, y, w, cx);
            }));

        // 检索结果导航:仅高亮模式且存在命中时显示(过滤模式行已筛好,无需跳转)
        let match_nav: Option<AnyElement> = if !filter_mode && matched_n > 0 {
            let nav_btn = |id: &'static str, label: &'static str| {
                div()
                    .id(id)
                    .cursor(CursorStyle::PointingHand)
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text2))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(label)
            };
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        nav_btn("btn-prev-match", "▲")
                            .on_click(cx.listener(|v, _e, _w, cx| v.jump_match(false, cx))),
                    )
                    .child(
                        nav_btn("btn-next-match", "▼")
                            .on_click(cx.listener(|v, _e, _w, cx| v.jump_match(true, cx))),
                    )
                    .children(if is_timeline {
                        Some(
                            nav_btn("btn-group-match", i18n::t("search.group"))
                                .on_click(cx.listener(|v, _e, _w, cx| v.open_search_groups(cx))),
                        )
                    } else {
                        None
                    })
                    .into_any_element(),
            )
        } else {
            None
        };

        let banner = render_toolbar_banner(pal, loading, tail_banner, cx);
        let search_group = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                Input::new(&self.search_input)
                    .small()
                    .w(px(240.0))
                    .cleanable(true),
            )
            // 正则 / 大小写开关
            .child(
                div()
                    .id("btn-regex")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(if regex_on {
                        theme::hex(pal.primary)
                    } else {
                        theme::hex(pal.text2)
                    })
                    .bg(if regex_on {
                        theme::hexa(pal.primary, 0.12)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(".*")
                    .on_click(cx.listener(|v, _e, _w, _cx| v.toggle_regex())),
            )
            .child(
                div()
                    .id("btn-case")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(8.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(if case_on {
                        theme::hex(pal.primary)
                    } else {
                        theme::hex(pal.text2)
                    })
                    .bg(if case_on {
                        theme::hexa(pal.primary, 0.12)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("Aa")
                    .on_click(cx.listener(|v, _e, _w, _cx| v.toggle_case())),
            );

        let base = div()
            .w_full()
            .h(px(42.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .children(if is_md { None } else { Some(search_group) });

        // 代码标签页:仅保留「搜索 + 语言信息 + 编辑/只读 + 保存」(编码切换在状态栏)
        let toolbar = if is_csv {
            // CSV/TSV 标签页:整条工具栏由 CSV 视图自己渲染(不用日志检索组)
            div()
                .w_full()
                .h(px(42.0))
                .flex()
                .flex_row()
                .items_center()
                .px(px(10.0))
                .bg(theme::hex(pal.bg_bar))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .children(csv_bar)
        } else if is_code {
            base.children(code_bar)
        } else {
            base
                // 模式:高亮 / 过滤
                .child(
                    div()
                        .flex()
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .overflow_hidden()
                        .child(
                            div()
                                .id("mode-highlight")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(10.0))
                                .py(px(3.0))
                                .text_size(px(theme::scaled(12.0)))
                                .bg(if !filter_mode {
                                    theme::hex(pal.bg_selected)
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .text_color(if !filter_mode {
                                    theme::hex(pal.text1)
                                } else {
                                    theme::hex(pal.text2)
                                })
                                .child(i18n::t("search.highlight"))
                                .on_click(cx.listener(|v, _e, _w, _cx| v.set_filter_mode(false))),
                        )
                        .child(
                            div()
                                .id("mode-filter")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(10.0))
                                .py(px(3.0))
                                .text_size(px(theme::scaled(12.0)))
                                .bg(if filter_mode {
                                    theme::hex(pal.bg_selected)
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .text_color(if filter_mode {
                                    theme::hex(pal.text1)
                                } else {
                                    theme::hex(pal.text2)
                                })
                                .child(i18n::t("search.filter"))
                                .on_click(cx.listener(|v, _e, _w, _cx| v.set_filter_mode(true))),
                        ),
                )
                .children(match_nav)
                .child(div().flex().gap(px(4.0)).overflow_hidden().children(chips))
                .child(cfg_btn)
                .child(wrap_btn)
                .children((!is_code).then_some(table_btn))
                .children((!is_code && table_on).then_some(colvis_btn))
                .children(code_bar)
                .child(div().flex_1())
                .child(
                    toolbar_icon_btn(
                        "btn-follow",
                        if follow {
                            "icons/tail-on.svg"
                        } else {
                            "icons/tail-off.svg"
                        },
                        SharedString::from(if follow {
                            i18n::t("status.following_hint")
                        } else {
                            i18n::t("status.paused_hint")
                        }),
                        follow,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, _cx| v.toggle_follow())),
                )
                .child(
                    toolbar_icon_btn(
                        "btn-end",
                        "icons/jump-end.svg",
                        SharedString::from(i18n::t("toolbar.jump_to_end.hint")),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, _cx| v.jump_to_end())),
                )
                .child(
                    toolbar_icon_btn(
                        "btn-clear",
                        "icons/clear.svg",
                        SharedString::from(i18n::t("toolbar.clear.hint")),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.clear_screen(cx))),
                )
                .child(
                    toolbar_icon_btn(
                        "btn-all",
                        "icons/load-all.svg",
                        SharedString::from(i18n::t("toolbar.load_all.confirm")),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, _cx| v.load_all())),
                )
        };

        (toolbar, banner)
    }
}
