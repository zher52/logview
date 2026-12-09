// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! csv_render 相关

use super::*;

impl AppView {
    /// CSV 行体:每行 = 行号格 + 各列单元格(就地编辑 / 选区高亮)
    pub(super) fn render_csv_rows(
        &mut self,
        tab: u64,
        layout: Rc<CsvLayout>,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let wrap = self.settings.csv.wrap;
        let Some(d) = self.csv_doc_of(tab) else {
            return Vec::new();
        };
        let rect = self.csv_ui.get(&tab).and_then(|u| Self::csv_rect(d, u));
        let editing = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, e)| (*c, e.clone())));
        let font = layout.font;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for vix in range {
            let Some(src) = d.source_row(vix) else {
                continue;
            };
            let h = Self::csv_row_height(d, src, &layout, wrap);
            let mut row = div()
                .id(SharedString::from(format!("csv-row-{vix}")))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w(px(layout.total_w))
                .h(px(h))
                .border_b_1()
                .border_color(theme::hex(pal.border));
            if layout.row_num_w > 0.0 {
                // 行号从数据行首行开始计;表头是独立吸顶行,不占数据行号
                let no = src + 1;
                row = row.child(
                    div()
                        .w(px(layout.row_num_w))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .pr(px(6.0))
                        .border_r_1()
                        .border_color(theme::hex(pal.border))
                        .text_size(px((font - 1.5).max(9.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(SharedString::from(no.to_string())),
                );
            }
            for (_, ix, w, _) in layout.cols.iter() {
                let (ix, w) = (*ix, *w);
                let selected = rect
                    .is_some_and(|(r0, r1, c0, c1)| src >= r0 && src <= r1 && ix >= c0 && ix <= c1);
                let is_editing = editing
                    .as_ref()
                    .is_some_and(|(c, _)| c.row == src && c.col == ix);
                let mut cell = div()
                    .id(SharedString::from(format!("csv-c-{src}-{ix}")))
                    .w(px(w))
                    .h_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .border_r_1()
                    .border_color(theme::hex(pal.border))
                    .bg(if selected {
                        theme::hex(pal.bg_selected)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                            let p = e.position;
                            if let Some((_, tab)) = v.active_csv() {
                                v.csv_ui_mut(tab).last = Some((f32::from(p.x), f32::from(p.y)));
                            }
                            // 编辑模式下单击即进入编辑并聚焦输入框(参考 Excel)
                            v.csv_click_cell(
                                CsvCell { row: src, col: ix },
                                e.modifiers.shift,
                                true,
                                w,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                        // 双击进入就地编辑(只读态无效)
                        if e.click_count() >= 2 {
                            v.csv_begin_edit(CsvCell { row: src, col: ix }, w, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                            let p = e.position;
                            let pos = (f32::from(p.x), f32::from(p.y));
                            // 右键命中选区外时先落选区,后续操作以该格为准;
                            // 无选区时同样要落(用 is_some_and,不能用 is_none_or,否则
                            // 菜单会退化成只读的三项复制)
                            let inside = v
                                .active_csv()
                                .and_then(|(_, tab)| {
                                    let d = v.csv_doc_of(tab)?;
                                    let u = v.csv_ui.get(&tab)?;
                                    Self::csv_rect(d, u)
                                })
                                .is_some_and(|(r0, r1, c0, c1)| {
                                    src >= r0 && src <= r1 && ix >= c0 && ix <= c1
                                });
                            if !inside {
                                v.csv_click_cell(
                                    CsvCell { row: src, col: ix },
                                    false,
                                    false,
                                    w,
                                    cx,
                                );
                            }
                            if let Some((_, tab)) = v.active_csv() {
                                let ui = v.csv_ui_mut(tab);
                                ui.ctx = Some(pos);
                                ui.last = Some(pos);
                                ui.delim_menu = None;
                                ui.cols_menu = None;
                                ui.filter = None;
                                ui.filter_input = None;
                            }
                            cx.notify();
                        }),
                    );
                if is_editing {
                    if let Some((_, ed)) = editing.as_ref() {
                        cell = cell.child(Input::new(ed).small().w(px((w - 4.0).max(40.0))));
                    }
                } else {
                    let raw = d.cell(src, ix).to_string();
                    // 字段内含换行时行内只显示首行并加 ⏎ 标记,完整内容走悬停提示
                    let multiline = raw.contains('\n');
                    let text = if multiline {
                        format!("{} ⏎", raw.split('\n').next().unwrap_or(""))
                    } else {
                        raw.clone()
                    };
                    let mut txt = div()
                        .id(SharedString::from(format!("csv-t-{src}-{ix}")))
                        .w(px((w - 12.0).max(8.0)))
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(font))
                        .text_color(theme::hex(pal.text1))
                        .child(SharedString::from(text));
                    if multiline || raw.chars().count() > 24 {
                        let tip = raw.clone();
                        txt = txt.tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(420.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(SharedString::from(tip.clone()))
                            })
                            .build(window, cx)
                        });
                    }
                    cell = cell.child(txt);
                }
                row = row.child(cell);
            }
            out.push(row.into_any_element());
        }
        out
    }
}
