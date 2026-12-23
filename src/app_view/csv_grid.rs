// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 网格与行渲染

use super::row_flash::{flash_alpha, mix_hsla, FLASH_STRENGTH};
use super::*;

/// 单元格展示文本。
///
/// 不换行时,字段内含换行(`\n`)只显示首行并追加 `⏎` 标记(完整内容走悬停提示);
/// 换行时给回原文,由文本布局按列宽折行、逐行渲染——否则行高已按多行算高,
/// 行内却仍只画首行,第二行就永远看不到(用户报的现象)。
pub(super) fn csv_cell_display_text(raw: &str, wrap: bool) -> String {
    if !wrap && raw.contains('\n') {
        format!("{} ⏎", raw.split('\n').next().unwrap_or(""))
    } else {
        raw.to_string()
    }
}

impl AppView {
    /// CSV 表格网格:吸顶表头 + 行号列 + 列宽拖拽 + 横向滚动 + 纵向虚拟列表
    pub(super) fn render_csv_grid(&mut self, tab: u64, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let wrap = self.settings.csv.wrap;
        let row_numbers = self.settings.csv.show_row_numbers;
        let font = theme::log_scaled(self.settings.csv.font_size);
        let row_h = (font * 1.9).max(theme::row_h());
        let Some((vh, hh)) = self.csv_ui.get(&tab).map(|u| (u.list.clone(), u.h.clone())) else {
            return div().into_any_element();
        };
        // 列几何每帧只算一次(column_width 会采样可见行)
        let layout = match self.csv_doc_of(tab) {
            Some(d) => Rc::new(Self::csv_layout(d, row_numbers, font, row_h)),
            None => return div().into_any_element(),
        };
        let sig = self
            .csv_doc_of(tab)
            .map(|d| Self::csv_sizes_sig(d.visible_row_count(), wrap, font, layout.total_w))
            .unwrap_or(0);
        let sizes = match self
            .csv_ui
            .get(&tab)
            .filter(|u| u.sig == sig)
            .and_then(|u| u.sizes.clone())
        {
            Some(s) => s,
            None => {
                let s = Rc::new(self.csv_compute_sizes(tab, &layout, wrap));
                // 数值列标记与行尺寸同批计算:两者都只随 rows/wrap/font/total_w 变化
                let num_cols = Rc::new(
                    self.csv_doc_of(tab)
                        .map(|d| d.numeric_columns())
                        .unwrap_or_default(),
                );
                let ui = self.csv_ui_mut(tab);
                ui.sig = sig;
                ui.sizes = Some(s.clone());
                ui.numeric = Some(num_cols);
                s
            }
        };
        self.csv_ui_mut(tab).layout = Some(layout.clone());
        // 表头数据(与 layout.cols 一一对应)
        let numeric = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.numeric.clone())
            .unwrap_or_default();
        let header_info: Vec<(String, bool, bool)> = match self.csv_doc_of(tab) {
            Some(d) => layout
                .cols
                .iter()
                .map(|(id, ix, _, _)| {
                    let name = if d.has_header {
                        d.column_name(*ix).to_string()
                    } else {
                        format!("{}", ix + 1)
                    };
                    (
                        name,
                        d.filters.contains_key(id),
                        numeric.get(*ix).copied().unwrap_or(false),
                    )
                })
                .collect(),
            None => Vec::new(),
        };

        let mono = theme::mono_family();
        // —— 表头 ——
        let mut header = div()
            .id("csv-header")
            .flex()
            .items_center()
            .flex_shrink_0()
            .w(px(layout.total_w))
            .h(px(layout.header_h))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.border));
        if row_numbers {
            header = header.child(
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
                    .child("#"),
            );
        }
        for ((id, ix, w, _), (name, filtered, num)) in
            layout.cols.clone().into_iter().zip(header_info)
        {
            let cell = div()
                .id(SharedString::from(format!("csv-h-{id}")))
                .relative()
                .w(px(w))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .px(px(4.0))
                .border_r_1()
                .border_color(theme::hex(pal.border))
                .bg(if filtered {
                    theme::hexa(pal.primary, 0.10)
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                    let p = e.position();
                    v.csv_open_filter_menu(ix, f32::from(p.x), f32::from(p.y), w, cx);
                }))
                // 漏斗图标:过滤入口与状态,对齐日志表头筛选
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(12.0))
                        .h(px(12.0))
                        .child(
                            svg()
                                .path("icons/funnel.svg")
                                .w(px(10.0))
                                .h(px(10.0))
                                .text_color(if filtered {
                                    theme::hex(pal.primary)
                                } else {
                                    theme::hex(pal.text3)
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(if filtered {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.text2)
                        })
                        // 数值列表头与单元格内容同样右对齐
                        .text_align(if num {
                            TextAlign::Right
                        } else {
                            TextAlign::Left
                        })
                        .child(SharedString::from(name)),
                )
                // 拖拽把手:右缘 6px 热区
                .child(
                    div()
                        .id(SharedString::from(format!("csv-resize-{id}")))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .w(px(6.0))
                        .h_full()
                        .flex_shrink_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                v.csv_begin_resize(id, f32::from(e.position.x), w, cx);
                            }),
                        ),
                );
            header = header.child(cell);
        }

        // —— 行体:虚拟列表 ——
        let entity = cx.entity();
        let rows_layout = layout.clone();
        let rows = v_virtual_list(
            entity,
            SharedString::from(format!("csv-list-{tab}")),
            sizes,
            move |this, range, _w, cx| this.render_csv_rows(tab, rows_layout.clone(), range, cx),
        )
        .track_scroll(&vh);

        let body = div()
            .id("csv-hscroll")
            .size_full()
            .overflow_x_scroll()
            .track_scroll(&hh)
            .child(
                div()
                    .w(px(layout.total_w))
                    .min_w(px(layout.total_w))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(rows.flex_1().min_h(px(0.0))),
            );

        // 外层必须给确定高度:父容器不是 flex 容器,仅 flex_1 会让高度退化为内容高度,
        // 行体虚拟列表拿不到视口高度 → 数据行不渲染(只出表头)
        div()
            .flex_1()
            .min_h(px(0.0))
            .h_full()
            .w_full()
            .relative()
            .overflow_hidden()
            .font_family(mono)
            .text_size(px(font))
            .child(body)
            .child(Scrollbar::vertical(&vh))
            .child(Scrollbar::horizontal(&hh))
            .into_any_element()
    }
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
        let flash = self
            .row_flash
            .as_ref()
            .filter(|f| f.tab == tab)
            .and_then(|f| {
                let a = flash_alpha(f.started.elapsed());
                (a > 0.0).then_some((f.line, a))
            });
        let Some(d) = self.csv_doc_of(tab) else {
            return Vec::new();
        };
        let numeric = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.numeric.clone())
            .unwrap_or_default();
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
            let flash_a = flash
                .filter(|(line, _)| *line == src as u32)
                .map(|(_, a)| a);
            let h = self.csv_edit_row_height(
                tab,
                src,
                &layout,
                Self::csv_row_height(d, src, &layout, wrap),
            );
            let mut row = div()
                .id(SharedString::from(format!("csv-row-{vix}")))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w(px(layout.total_w))
                .h(px(h))
                .border_b_1()
                .border_color(theme::hex(pal.border))
                .bg(flash_a
                    .map(|a| {
                        mix_hsla(
                            gpui_kit::transparent_black(),
                            theme::hex(pal.primary),
                            a * FLASH_STRENGTH,
                        )
                    })
                    .unwrap_or_else(gpui_kit::transparent_black));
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
                        let base = theme::hex(pal.bg_selected);
                        match flash_a {
                            Some(a) => mix_hsla(base, theme::hex(pal.primary), a * FLASH_STRENGTH),
                            None => base,
                        }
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
                        // 含换行 / 制表符的单元格用多行输入框:单行输入会把它们删掉
                        let wpx = px((w - 4.0).max(40.0));
                        cell = cell.child(match ed {
                            CsvEditor::Line(e) => Input::new(e).small().w(wpx).into_any_element(),
                            CsvEditor::Multi(e) => {
                                Textarea::new(e).small().w(wpx).into_any_element()
                            }
                        });
                    }
                } else {
                    let raw = d.cell(src, ix).to_string();
                    // 不换行:字段内含换行只显示首行并加 ⏎ 标记,完整内容走悬停提示;
                    // 换行:整段原文交给文本布局折行(含内嵌换行),行高按同一文本估算
                    let multiline = raw.contains('\n');
                    let text = csv_cell_display_text(&raw, wrap);
                    // 数值列右对齐并用数字配色,与文本列区分
                    let num = numeric.get(ix).copied().unwrap_or(false);
                    let mut txt = div()
                        .id(SharedString::from(format!("csv-t-{src}-{ix}")))
                        .w(px(csv_cell_text_width(w)))
                        .text_size(px(font))
                        .text_color(theme::hex(if num { pal.code_num } else { pal.text1 }))
                        .text_align(if num {
                            TextAlign::Right
                        } else {
                            TextAlign::Left
                        })
                        .child(SharedString::from(text));
                    txt = if wrap {
                        // 与 csv_row_height 共用同一行高:N 行恰好占 N*row_h
                        txt.whitespace_normal().line_height(px(layout.row_h))
                    } else {
                        txt.whitespace_nowrap().text_ellipsis()
                    };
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
