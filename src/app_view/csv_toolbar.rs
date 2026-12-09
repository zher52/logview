// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 工具栏渲染

use super::*;

impl AppView {
    // ---------- CSV/TSV 文档视图:渲染 ----------

    /// CSV 工具栏文字按钮(与日志工具栏图标按钮同高)
    pub(super) fn csv_text_btn(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        enabled: bool,
        pal: &'static Palette,
    ) -> Stateful<Div> {
        let color = if !enabled {
            theme::hexa(pal.text3, 0.45)
        } else if active {
            theme::hex(pal.primary)
        } else {
            theme::hex(pal.text1)
        };
        let mut d = div()
            .id(id)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(11.5)))
            .text_color(color)
            .bg(if active {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            });
        if enabled {
            d = d
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme::hex(pal.fill_hover)));
        }
        d.child(label.into())
    }
    /// CSV 工具栏:类型徽标、表格|代码、只读/编辑、分隔符、表头、列显隐、撤销/重做/保存
    pub(super) fn render_csv_toolbar(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let Some((_, tab)) = self.active_csv() else {
            return div().into_any_element();
        };
        // 先取完渲染数据(不可变借用),再挂监听
        let info = self.csv_doc_of(tab).map(|d| {
            (
                d.delimiter,
                d.has_header,
                d.editing,
                d.pane,
                d.truncated,
                d.dirty,
                d.can_undo(),
                d.can_redo(),
                d.filters_active(),
                d.columns
                    .iter()
                    .map(|c| (c.id, c.name.clone(), d.is_hidden(c.id)))
                    .collect::<Vec<_>>(),
            )
        });
        let Some((
            delimiter,
            header_on,
            editing,
            pane,
            truncated,
            dirty,
            can_undo,
            can_redo,
            filters_on,
            columns,
        )) = info
        else {
            return div().into_any_element();
        };
        let (delim_open, cols_open) = self
            .csv_ui
            .get(&tab)
            .map(|u| (u.delim_menu.is_some(), u.cols_menu.is_some()))
            .unwrap_or((false, false));
        let wrap = self.settings.csv.wrap;
        let row_numbers = self.settings.csv.show_row_numbers;
        let editable = editing && !truncated;
        let is_tsv = delimiter == csv::Delimiter::Tab;
        // 隐藏列只在按钮提示里计数,清单本身在浮层内渲染
        let hidden_n = columns.iter().filter(|(_, _, h)| *h).count();

        let mut seg = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            // 类型徽标
            .child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.fill))
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(if is_tsv { "TSV" } else { "CSV" }),
            )
            // 表格 | 代码
            .child(
                div()
                    .flex()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .overflow_hidden()
                    .child(
                        Self::csv_text_btn(
                            "csv-pane-table",
                            i18n::t("csv.pane.table"),
                            pane == csv::CsvPane::Table,
                            true,
                            pal,
                        )
                        .rounded(px(0.0))
                        .on_click(
                            cx.listener(|v, _e, w, cx| v.csv_set_pane(csv::CsvPane::Table, w, cx)),
                        ),
                    )
                    .child(
                        Self::csv_text_btn(
                            "csv-pane-code",
                            i18n::t("csv.pane.code"),
                            pane == csv::CsvPane::Code,
                            true,
                            pal,
                        )
                        .rounded(px(0.0))
                        .on_click(
                            cx.listener(|v, _e, w, cx| v.csv_set_pane(csv::CsvPane::Code, w, cx)),
                        ),
                    ),
            )
            // 只读 / 编辑
            .child(
                toolbar_icon_btn(
                    "csv-edit",
                    "icons/edit.svg",
                    SharedString::from(if truncated {
                        i18n::t("csv.truncated_hint")
                    } else if editing {
                        i18n::t("csv.edit_hint")
                    } else {
                        i18n::t("csv.readonly_hint")
                    }),
                    editing,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_edit(cx))),
            )
            .child(
                toolbar_icon_btn(
                    "csv-save",
                    "icons/save.svg",
                    SharedString::from(i18n::t("common.save")),
                    dirty,
                    pal,
                )
                .on_click(cx.listener(|v, _e, w, cx| v.csv_save(w, cx))),
            )
            .child(div().w(px(6.0)))
            // 分隔符
            .child(
                Self::csv_text_btn(
                    "csv-delim",
                    format!("{} {}", i18n::t("csv.delimiter"), delimiter.label()),
                    delim_open,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                    let p = e.position();
                    v.csv_open_delim_menu(f32::from(p.x), f32::from(p.y));
                })),
            )
            // 表头开关
            .child(
                Self::csv_text_btn(
                    "csv-header-toggle",
                    i18n::t("csv.header.toggle"),
                    header_on,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_header(cx))),
            )
            // 列显隐
            .child(
                toolbar_icon_btn(
                    "csv-cols",
                    "icons/list.svg",
                    SharedString::from(if hidden_n > 0 {
                        format!("{} ({})", i18n::t("csv.columns.hint"), hidden_n)
                    } else {
                        i18n::t("csv.columns.hint").to_string()
                    }),
                    cols_open,
                    pal,
                )
                .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                    let p = e.position();
                    v.csv_open_cols_menu(f32::from(p.x), f32::from(p.y));
                })),
            )
            // 换行
            .child(
                toolbar_icon_btn(
                    "csv-wrap",
                    "icons/wrap.svg",
                    SharedString::from(i18n::t("csv.wrap.hint")),
                    wrap,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_wrap(cx))),
            )
            // 行号
            .child(
                Self::csv_text_btn(
                    "csv-rownum",
                    i18n::t("csv.col.numbers"),
                    row_numbers,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_row_numbers(cx))),
            )
            .child(div().w(px(6.0)))
            // 撤销 / 重做
            .child(
                Self::csv_text_btn("csv-undo", "↺", false, can_undo, pal).on_click(cx.listener(
                    |v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if v.csv_editable(tab) {
                                v.csv_undo(cx);
                            }
                        }
                    },
                )),
            )
            .child(
                Self::csv_text_btn("csv-redo", "↻", false, can_redo, pal).on_click(cx.listener(
                    |v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if v.csv_editable(tab) {
                                v.csv_redo(cx);
                            }
                        }
                    },
                )),
            )
            .child(div().flex_1());
        // 清除过滤
        seg = seg.child(
            Self::csv_text_btn(
                "csv-clear-filters",
                i18n::t("csv.clear_filters"),
                filters_on,
                filters_on,
                pal,
            )
            .on_click(cx.listener(|v, _e, _w, cx| {
                if let Some((_, tab)) = v.active_csv() {
                    if v.csv_editable(tab) || v.csv_doc_of(tab).is_some() {
                        v.csv_clear_filters(cx);
                    }
                }
            })),
        );
        let _ = editable;
        seg.into_any_element()
    }
}
