// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 面板/告警/状态栏渲染

use super::*;

impl AppView {
    /// CSV 内容区:表格网格 / 代码面板
    ///
    /// 代码面板固定用可编辑的 `Editor`(gpui-kit 的输入组件没有只读态);
    /// 「只读 / 编辑」开关管的是表格单元格编辑,代码面板的改动在切回表格时
    /// 经 `csv_set_pane(Table)` 解析提交。
    pub(super) fn render_csv_pane(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, tab) = self.active_csv()?;
        // CSV 的 UI 状态是惰性建立的:不在这里建,首帧 csv_ui 缺失会让网格
        // 直接渲染成空白(连表头都没有),渲染是唯一必经入口,故在此收口。
        self.csv_ui_mut(tab);
        let notice = self.render_csv_notice(tab, cx);
        let body: AnyElement = match self.csv_doc_of(tab).map(|d| d.pane)? {
            crate::csv::CsvPane::Table => self.render_csv_grid(tab, cx),
            crate::csv::CsvPane::Code => {
                let ed = self.csv_doc_of(tab).and_then(|d| d.code_editor.clone())?;
                let mono = theme::mono_family();
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .h_full()
                    .w_full()
                    .relative()
                    .overflow_hidden()
                    .child(
                        div()
                            .size_full()
                            .p(px(10.0))
                            .text_size(px(theme::log_scaled(13.0)))
                            .font_family(mono)
                            .child(Editor::new(&ed)),
                    )
                    .into_any_element()
            }
        };
        let mut root = div().flex().flex_col().size_full();
        if let Some(bar) = notice {
            root = root.child(bar);
        }
        Some(
            root.child(div().flex_1().min_h(px(0.0)).w_full().child(body))
                .into_any_element(),
        )
    }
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
        // 操作反馈:筛选类提示只在筛选仍生效时展示(清除筛选后不应残留「新增行被筛掉」的误导);
        // 「请在代码面板编辑」与筛选无关,始终展示,否则用户点了含换行的单元格会毫无反馈。
        if let Some(h) = self.csv_ui.get(&tab).and_then(|u| u.hint) {
            if h != CsvHint::RowHidden || d.filters_active() {
                segs.push((i18n::td(h.text()), theme::hex(pal.warning)));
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
}
