// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! csv_render 相关

use super::*;

impl AppView {
    /// CSV 视图顶部的内联提示条:覆盖保存确认 / 删除确认 / 列重命名输入
    pub(super) fn render_csv_notice(
        &mut self,
        tab: u64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let pending = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.confirm.as_ref())
            .map(|c| match c {
                CsvConfirm::DeleteRows(ids) => {
                    i18n::tf("csv.confirm.delete_rows", &[("n", ids.len().to_string())])
                }
                CsvConfirm::DeleteColumn(_) => i18n::t("csv.confirm.delete_col").to_string(),
            });
        let rename = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.rename.as_ref().map(|(_, ed)| ed.clone()));
        let overwrite = self.confirm_overwrite;
        // 打开阶段的告警(编码回退/疑似二进制):只在 CSV 视图里提示,可关闭
        let open_note = self
            .csv_doc_of(tab)
            .and_then(|d| {
                d.issues.iter().find_map(|i| match &i.kind {
                    crate::csv::CsvIssueKind::Open(m) => Some(m.clone()),
                    _ => None,
                })
            })
            .filter(|_| !self.csv_ui.get(&tab).is_some_and(|u| u.note_dismissed));
        // 关闭确认只对「当前活动的那个 CSV 标签」生效;切走即失效
        let mut close_id = self.csv_close_ask;
        if let Some(id) = close_id {
            let still_active = self.tabs.get(self.active).map(|t| t.id) == Some(id);
            if !still_active {
                self.csv_close_ask = None;
                close_id = None;
            }
        }
        if pending.is_none()
            && rename.is_none()
            && !overwrite
            && close_id.is_none()
            && open_note.is_none()
        {
            return None;
        }
        let mut bar = div()
            .w_full()
            .h(px(30.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .bg(theme::hexa(pal.warning, 0.12))
            .border_b_1()
            .border_color(theme::hexa(pal.split, 0.6))
            .text_size(px(theme::scaled(11.5)))
            .text_color(theme::hex(pal.text1));
        if overwrite {
            bar = bar
                .child(SharedString::from(i18n::t("csv.overwrite_confirm")))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn("csv-ow-yes", i18n::t("csv.overwrite_yes"), true, true, pal)
                        .on_click(cx.listener(|v, _e, w, cx| v.csv_save_confirmed(w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-ow-reload",
                        i18n::t("csv.overwrite_reload"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_reload_tab(tab, w, cx))),
                )
                .child(
                    Self::csv_text_btn("csv-ow-no", i18n::t("common.cancel"), false, true, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.confirm_overwrite = false;
                            cx.notify();
                        })),
                );
        } else if let Some(id) = close_id {
            bar = bar
                .child(SharedString::from(i18n::t("csv.close_confirm")))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-close-save",
                        i18n::t("csv.close_save"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_save_then_close(id, w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-close-discard",
                        i18n::t("csv.close_discard"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_close_discard(id, w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-close-cancel",
                        i18n::t("common.cancel"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_ask = None;
                        cx.notify();
                    })),
                );
        } else if let Some(text) = pending {
            bar = bar
                .child(SharedString::from(text))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-confirm-yes",
                        i18n::t("common.confirm"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.csv_confirm_apply(cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-confirm-no",
                        i18n::t("common.cancel"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if let Some(u) = v.csv_ui.get_mut(&tab) {
                                u.confirm = None;
                            }
                        }
                        cx.notify();
                    })),
                );
        } else if let (Some(ed), Some(ix)) = (
            rename,
            self.csv_ui
                .get(&tab)
                .and_then(|u| u.rename.as_ref().map(|(ix, _)| *ix)),
        ) {
            let hint = i18n::tf("csv.rename.title", &[("n", (ix + 1).to_string())]);
            bar = bar
                .child(SharedString::from(hint))
                .child(Input::new(&ed).small().w(px(200.0)))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-rename-yes",
                        i18n::t("common.confirm"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.csv_commit_rename(w, cx))),
                )
                .child(
                    Self::csv_text_btn("csv-rename-no", i18n::t("common.cancel"), false, true, pal)
                        .on_click(cx.listener(|v, _e, w, cx| v.csv_cancel_rename(w, cx))),
                );
        } else if let Some(note) = open_note {
            // 打开告警(编码回退 / 疑似二进制):内容可能不完整,给出原因而不是静默降级
            bar = bar
                .child(SharedString::from(note))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-note-ok",
                        i18n::t("csv.open.dismiss"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.csv_ui_mut(tab).note_dismissed = true;
                        cx.notify();
                    })),
                );
        }
        Some(bar.into_any_element())
    }
    /// CSV 状态栏:行 / 列计数、选区、分隔符、编码菜单、解析告警与截断 / 未保存提示
    pub(super) fn render_csv_status(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((_, tab)) = self.active_csv() else {
            return div().into_any_element();
        };
        let Some(d) = self.csv_doc_of(tab) else {
            return div().into_any_element();
        };
        let size = px(theme::scaled(11.0));
        let mut segs: Vec<(String, Hsla)> = Vec::new();
        segs.push((
            i18n::tf(
                "csv.status.rows",
                &[
                    ("total", d.row_count().to_string()),
                    ("visible", d.visible_row_count().to_string()),
                ],
            ),
            theme::hex(pal.text2),
        ));
        segs.push((
            i18n::tf("csv.status.columns", &[("n", d.column_count().to_string())]),
            theme::hex(pal.text3),
        ));
        if let Some((r0, r1, c0, c1)) = self.csv_ui.get(&tab).and_then(|u| Self::csv_rect(d, u)) {
            segs.push((
                i18n::tf(
                    "csv.status.selection",
                    &[
                        ("rows", (r1 - r0 + 1).to_string()),
                        ("cols", (c1 - c0 + 1).to_string()),
                    ],
                ),
                theme::hex(pal.primary),
            ));
        }
        segs.push((
            i18n::tf(
                "csv.status.delimiter",
                &[("d", d.delimiter.label().to_string())],
            ),
            theme::hex(pal.text3),
        ));
        if !d.issues.is_empty() {
            segs.push((
                i18n::tn(d.issues.len() as u64, "csv.status.issues"),
                theme::hex(pal.warning),
            ));
        }
        // 操作反馈只在筛选仍生效时展示:清除筛选后不应残留「新增行被筛掉」的误导
        if d.filters_active() {
            if let Some(h) = self.csv_ui.get(&tab).and_then(|u| u.hint.clone()) {
                segs.push((i18n::td(&h), theme::hex(pal.warning)));
            }
        }
        if d.dirty {
            segs.push((i18n::t("csv.dirty").to_string(), theme::hex(pal.primary)));
        }
        if d.truncated {
            segs.push((
                i18n::t("csv.truncated_hint").to_string(),
                theme::hex(pal.warning),
            ));
        }
        if !d.editing {
            segs.push((i18n::t("csv.readonly").to_string(), theme::hex(pal.text3)));
        }
        // 解析 / 保存错误(日志视图的 err 段在 CSV 分支不渲染,这里补上)
        if let Some(e) = self
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .and_then(|t| t.err.clone())
        {
            segs.push((i18n::td(&e), theme::hex(pal.error)));
        }
        // 编码:显示判定结果,点击切换(CSV 标签的菜单项走重读文件分支)
        let enc_label = d.encoding.to_string();
        let enc_el = div()
            .id("csv-status-encoding")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(4.0))
            .rounded(px(4.0))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .text_size(size)
            .text_color(theme::hex(pal.text2))
            .tooltip(|window, cx| {
                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .child(i18n::t("status.encoding_hint"))
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                let p = e.position();
                v.open_encoding_menu(f32::from(p.x), f32::from(p.y));
            }))
            .child(SharedString::from(enc_label))
            .child(
                div()
                    .text_size(px(theme::scaled(9.0)))
                    .text_color(theme::hex(pal.text3))
                    .child("▾"),
            );
        let path = d.path.display().to_string();
        let path_tip = path.clone();
        let path_el = div()
            .id("csv-status-path")
            .min_w(px(0.0))
            .flex_shrink(1.0)
            .text_size(size)
            .text_color(theme::hex(pal.text3))
            .text_ellipsis()
            .tooltip(move |window, cx| {
                let tip = path_tip.clone();
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .child(SharedString::from(tip.clone()))
                })
                .build(window, cx)
            })
            .child(SharedString::from(path));
        div()
            .w_full()
            .h(px(24.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(10.0))
            .bg(theme::hex(pal.bg_bar))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .overflow_hidden()
            .children(
                segs.into_iter()
                    .map(|(txt, color)| {
                        div()
                            .flex_shrink_0()
                            .text_size(size)
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(SharedString::from(txt))
                    })
                    .collect::<Vec<_>>(),
            )
            .child(enc_el)
            .child(div().flex_1())
            .child(path_el)
            .into_any_element()
    }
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
                let ui = self.csv_ui_mut(tab);
                ui.sig = sig;
                ui.sizes = Some(s.clone());
                s
            }
        };
        self.csv_ui_mut(tab).layout = Some(layout.clone());
        // 表头数据(与 layout.cols 一一对应)
        let header_info: Vec<(String, bool)> = match self.csv_doc_of(tab) {
            Some(d) => layout
                .cols
                .iter()
                .map(|(id, ix, _, _)| {
                    let name = if d.has_header {
                        d.column_name(*ix).to_string()
                    } else {
                        format!("{}", ix + 1)
                    };
                    (name, d.filters.contains_key(id))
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
        for ((id, ix, w, _), (name, filtered)) in layout.cols.clone().into_iter().zip(header_info) {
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
}
