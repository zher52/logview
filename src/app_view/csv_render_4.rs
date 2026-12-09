// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! csv_render 相关

use super::*;

impl AppView {
    /// CSV 浮层:分隔符下拉 / 列显隐 / 列过滤
    pub(super) fn render_csv_menus(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let Some((_, tab)) = self.active_csv() else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        // —— 分隔符 ——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.delim_menu) {
            let cur = self.csv_doc_of(tab).map(|d| d.delimiter);
            let mut list = div().flex().flex_col().gap(px(2.0));
            list = list.child(
                csv_menu_item("csv-delim-auto", i18n::t("csv.delimiter.auto"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_auto_delimiter(cx);
                    })),
            );
            for d in csv::Delimiter::ALL {
                let name = match d {
                    csv::Delimiter::Comma => i18n::t("csv.delimiter.comma"),
                    csv::Delimiter::Tab => i18n::t("csv.delimiter.tab"),
                    csv::Delimiter::Semicolon => i18n::t("csv.delimiter.semicolon"),
                    csv::Delimiter::Pipe => i18n::t("csv.delimiter.pipe"),
                };
                let checked = cur == Some(d);
                list = list.child(
                    csv_menu_item(
                        SharedString::from(format!("csv-delim-{}", d.key())),
                        format!("{}  {}", name, d.label()),
                        checked,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_set_delimiter(d, cx);
                    })),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-delim",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        // —— 列显隐(菜单标题「显示列」,逐项列列名)——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.cols_menu) {
            let cols: Vec<(csv::ColumnId, String, bool)> = self
                .csv_doc_of(tab)
                .map(|d| {
                    d.columns
                        .iter()
                        .map(|c| (c.id, c.name.clone(), d.is_hidden(c.id)))
                        .collect()
                })
                .unwrap_or_default();
            let mut list = div().flex().flex_col().gap(px(2.0)).w_full().child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("csv.columns.hint")),
            );
            for (i, (id, name, hidden)) in cols.into_iter().enumerate() {
                let label = if name.is_empty() {
                    i18n::tf("csv.column_unnamed", &[("n", (i + 1).to_string())])
                } else {
                    name
                };
                list = list.child(
                    csv_menu_item(
                        SharedString::from(format!("csv-col-{id}")),
                        label,
                        !hidden,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.csv_toggle_column(id, cx))),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-cols",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        // —— 列过滤 ——
        if let Some((col, x, y)) = self.csv_ui.get(&tab).and_then(|u| u.filter) {
            let (input, regex, cs) = self
                .csv_ui
                .get(&tab)
                .map(|u| (u.filter_input.clone(), u.filter_regex, u.filter_cs))
                .unwrap_or((None, false, false));
            let err = self
                .csv_doc_of(tab)
                .and_then(|d| d.filter_err.clone())
                .filter(|(c, _)| *c == col)
                .map(|(_, m)| m);
            // 过滤目标列名:空名回退「列N」(按模型下标)
            let col_name = self
                .csv_doc_of(tab)
                .and_then(|d| {
                    let named = d
                        .columns
                        .iter()
                        .find(|c| c.id == col)
                        .map(|c| c.name.clone())
                        .filter(|n| !n.is_empty());
                    named.or_else(|| {
                        let ix = d.columns.iter().position(|c| c.id == col)?;
                        Some(i18n::tf(
                            "csv.column_unnamed",
                            &[("n", (ix + 1).to_string())],
                        ))
                    })
                })
                .unwrap_or_else(|| i18n::tf("csv.column_unnamed", &[("n", "?".to_string())]));
            let mut panel = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w_full()
                .child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("csv.filter.title", &[("name", col_name)])),
                )
                .children(input.map(|e| Input::new(&e).small().w_full()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Self::csv_text_btn("csv-filter-regex", ".*", regex, true, pal)
                                .on_click(cx.listener(|v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter_regex = !u.filter_regex;
                                        }
                                    }
                                    v.csv_apply_filter(cx);
                                })),
                        )
                        .child(
                            Self::csv_text_btn("csv-filter-case", "Aa", cs, true, pal).on_click(
                                cx.listener(|v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter_cs = !u.filter_cs;
                                        }
                                    }
                                    v.csv_apply_filter(cx);
                                }),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            Self::csv_text_btn(
                                "csv-filter-clear",
                                i18n::t("csv.filter.clear"),
                                false,
                                true,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter = None;
                                            u.filter_input = None;
                                        }
                                        if let Some(d) = v.csv_doc_of_mut(tab) {
                                            d.set_filter(col, None);
                                        }
                                        v.csv_touch(tab, cx);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if let Some(msg) = err {
                panel = panel.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.error))
                        .child(SharedString::from(msg)),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-filter",
                (x, y),
                pal,
                panel,
                window,
                cx,
            ));
        }
        // —— 单元格 / 行列右键菜单(只读态只保留复制) ——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.ctx) {
            let editable = self.csv_editable(tab);
            let cur = self.csv_cursor_cell(tab);
            let div_line = || {
                div()
                    .h(px(1.0))
                    .w_full()
                    .my(px(2.0))
                    .bg(theme::hexa(pal.split, 0.7))
            };
            let mut list = div().flex().flex_col().gap(px(2.0)).min_w(px(168.0));
            list = list
                .child(
                    csv_menu_item(
                        "csv-ctx-copy-cell",
                        i18n::t("csv.menu.copy_cell"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_copy(None, cx);
                    })),
                )
                .child(
                    csv_menu_item("csv-ctx-copy-row", i18n::t("csv.menu.copy_row"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.csv_close_menus();
                            v.csv_copy_row(None, cx);
                        })),
                )
                .child(
                    csv_menu_item("csv-ctx-copy-col", i18n::t("csv.menu.copy_col"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.csv_close_menus();
                            v.csv_copy_col(None, cx);
                        })),
                );
            if editable {
                if let Some(cur) = cur {
                    let row = cur.row;
                    list = list
                        .child(div_line())
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-above",
                                i18n::t("csv.menu.insert_row_above"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    v.csv_close_menus();
                                    v.csv_insert_row(Some(row), cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-below",
                                i18n::t("csv.menu.insert_row_below"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    v.csv_close_menus();
                                    v.csv_insert_row(Some(row + 1), cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-append",
                                i18n::t("csv.menu.append_row"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_row(None, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-del",
                                i18n::t("csv.menu.delete_rows"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_request_delete_rows(cx);
                            })),
                        )
                        .child(div_line())
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-left",
                                i18n::t("csv.menu.insert_col_left"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_column(true, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-right",
                                i18n::t("csv.menu.insert_col_right"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_column(false, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-rename",
                                i18n::t("csv.menu.rename_col"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, w, cx| {
                                    v.csv_close_menus();
                                    v.csv_begin_rename(w, cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-left",
                                i18n::t("csv.menu.move_col_left"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_move_column(-1, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-right",
                                i18n::t("csv.menu.move_col_right"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_move_column(1, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-del",
                                i18n::t("csv.menu.delete_col"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_request_delete_column(cx);
                            })),
                        );
                }
            }
            out.push(Self::csv_menu_panel(
                "csv-ctx",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        out
    }
    /// CSV 浮层外壳(点击空白关闭,内部点击不透传)
    pub(super) fn csv_menu_panel(
        id: &'static str,
        (x, y): (f32, f32),
        pal: &'static Palette,
        content: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let vp = window.viewport_size();
        div()
            .id(SharedString::from(format!("{id}-overlay")))
            .absolute()
            .inset_0()
            // 关闭走「按下」而非单击:输入框拿焦点发生在按下阶段,
            // 若等释放才判点击,拖选文本/按住不动都会误关弹层。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseDownEvent, _w, cx| {
                    v.csv_close_menus();
                    cx.stop_propagation();
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id(SharedString::from(format!("{id}-panel")))
                    .absolute()
                    .left(px((f32::from(vp.width) - 248.0).max(8.0).min(x.max(8.0))))
                    .top(px((y + 8.0).max(8.0)))
                    .w(px(232.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(6.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_elevated))
                    .shadow_lg()
                    // 按下阶段就拦住,别让点击穿透到下面的单元格(会进入编辑/抢焦点)
                    .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation()
                    })
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(content),
            )
            .into_any_element()
    }
    /// CSV 列宽拖拽覆盖层(与表格视图同款)
    pub(super) fn render_csv_resize_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.csv_resize.as_ref()?;
        Some(
            div()
                .id("csv-resize-overlay")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation()
                })
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _w, cx| {
                    let Some(r) = v.csv_resize.clone() else {
                        return;
                    };
                    let w = (r.start_w + (f32::from(e.position.x) - r.start_x)).clamp(48.0, 800.0);
                    let changed = match v.csv_doc_of_mut(r.tab) {
                        Some(d) => {
                            let diff = d.widths.get(&r.col).copied() != Some(w);
                            if diff {
                                d.set_column_width(r.col, w);
                            }
                            diff
                        }
                        None => false,
                    };
                    if changed {
                        if let Some(u) = v.csv_ui.get_mut(&r.tab) {
                            u.sizes = None;
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _e, _w, _cx| {
                        v.csv_resize = None;
                    }),
                )
                .into_any_element(),
        )
    }
    /// 开始拖拽列宽
    pub(super) fn csv_begin_resize(
        &mut self,
        col: csv::ColumnId,
        start_x: f32,
        start_w: f32,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        self.csv_resize = Some(CsvResize {
            tab,
            col,
            start_x,
            start_w,
        });
        cx.notify();
    }
    /// 打开分隔符下拉
    pub(super) fn csv_open_delim_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = Some((x, y));
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }
    /// 打开列显隐下拉
    pub(super) fn csv_open_cols_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.cols_menu = Some((x, y));
            ui.delim_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }
    /// 关闭全部 CSV 浮层
    pub(super) fn csv_close_menus(&mut self) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = None;
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
            ui.ctx = None;
        }
    }
}
