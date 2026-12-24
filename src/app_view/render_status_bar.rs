// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 状态栏:编码/来源/级别统计/位置信息与提示

use super::*;

impl AppView {
    /// 构建底部状态栏(日志与 CSV 两种形态)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_status_bar(
        &mut self,
        is_csv: bool,
        pal: &'static Palette,
        ui_font: SharedString,
        follow: bool,
        paused: bool,
        pending_new: usize,
        filter_mode: bool,
        matched_n: usize,
        loading: Option<(u64, u64)>,
        no_follow: bool,
        match_err: Option<String>,
        err_text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let cur = self.tabs.get(ti);
        // —— 状态栏 segments ——
        // 位置信息排在状态栏最后(本地 = 路径,SSH = 地址:路径,HTTP = URL;设置/欢迎页没有来源)
        let location: Option<String> = cur.and_then(|t| {
            t.params
                .as_ref()
                .map(|p| p.location())
                .or_else(|| t.code.as_ref().map(|d| d.path.display().to_string()))
        });
        let mut segs: Vec<(String, Hsla)> = Vec::new();
        // 可切换的编码段(单源/代码标签)单独成元素,与普通只读段分开渲染
        let mut enc_el: Option<AnyElement> = None;
        // 折叠汇总段:显示已折叠行数/可见行数,点击全部展开/全部折叠
        let mut fold_el: Option<AnyElement> = None;
        if let Some(t) = cur {
            segs.push((
                i18n::tn(t.view.len() as u64, "status.rows"),
                theme::hex(pal.text2),
            ));
            let (fold_hidden, fold_groups, fold_all_expanded) = t.fold_summary();
            if fold_groups > 0 {
                let label = if fold_hidden > 0 {
                    i18n::tf(
                        "status.folded",
                        &[
                            ("n", fold_hidden.to_string()),
                            ("v", t.view.len().saturating_sub(fold_hidden).to_string()),
                        ],
                    )
                } else {
                    i18n::t("fold.collapse_all").to_string()
                };
                let tip = if fold_all_expanded {
                    i18n::t("fold.collapse_all").to_string()
                } else {
                    i18n::t("fold.expand_all").to_string()
                };
                let target = !fold_all_expanded;
                fold_el = Some(
                    div()
                        .id("status-fold")
                        .flex()
                        .items_center()
                        .cursor(CursorStyle::PointingHand)
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.primary))
                        .hover(|s| s.opacity(0.75))
                        .tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(SharedString::from(tip.clone()))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |v, _e, _w, cx| {
                            v.set_all_folds(target, cx);
                        }))
                        .child(label)
                        .into_any_element(),
                );
            }
            if t.store.dropped > 0 && !t.line_window {
                segs.push((
                    i18n::tf("status.dropped", &[("n", t.store.dropped.to_string())]),
                    theme::hex(pal.text3),
                ));
            }
            if let Some(members) = &t.timeline {
                segs.push((
                    i18n::tf("timeline.sources", &[("n", members.len().to_string())]),
                    theme::hex(pal.text2),
                ));
                let bad = members.iter().filter(|m| m.err.is_some()).count();
                if bad > 0 {
                    segs.push((
                        i18n::tf("timeline.sources_error", &[("n", bad.to_string())]),
                        theme::hex(pal.error),
                    ));
                }
                if t.time_from.is_some() || t.time_to.is_some() {
                    segs.push((
                        i18n::t("timeline.filtered").to_string(),
                        theme::hex(pal.primary),
                    ));
                }
            }
            let (loaded, total) = if let Some(members) = &t.timeline {
                // 合并视图没有单一文件偏移:各来源字节数相加
                (
                    members.iter().map(|m| m.bytes).sum::<u64>(),
                    members.iter().map(|m| m.total).sum::<u64>(),
                )
            } else {
                (t.store.bytes_loaded, t.store.total_size)
            };
            segs.push((
                if t.stream {
                    // 命令源的 size 就是输出缓存(spool)当前长度;跳尾 Replace 后
                    // bytes_loaded 只是尾部起点,不能代表“已接收多少”,所以用 total。
                    i18n::tf("status.received", &[("size", fmt_size(total))])
                } else {
                    format!("{}/{}", fmt_size(loaded), fmt_size(total))
                },
                theme::hex(pal.text3),
            ));
            // 当前编码:代码标签取文件编码,时间线列出各源编码(逐源切换在来源条);
            // 单源与代码标签把「显示 + 切换」合并到状态栏,点击弹出编码菜单
            let enc_display = if let Some(d) = t.code.as_ref() {
                Some(d.encoding.to_string())
            } else if let Some(members) = &t.timeline {
                let names: Vec<&str> = members
                    .iter()
                    .filter_map(|m| m.encoding.as_deref())
                    .collect();
                (!names.is_empty()).then(|| names.join(" · "))
            } else {
                t.encoding.clone()
            };
            if t.is_code() || (t.params.is_some() && t.timeline.is_none()) {
                let label = enc_display.unwrap_or_else(|| i18n::t("encoding.auto").to_string());
                enc_el = Some(
                    div()
                        .id("status-encoding")
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .gap(px(2.0))
                        .px(px(4.0))
                        .rounded(px(4.0))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .text_size(px(theme::scaled(11.0)))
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
                        .child(SharedString::from(label))
                        .child(
                            div()
                                .text_size(px(theme::scaled(9.0)))
                                .text_color(theme::hex(pal.text3))
                                .child("▾"),
                        )
                        .into_any_element(),
                );
            } else if let Some(enc) = enc_display {
                segs.push((enc, theme::hex(pal.text3)));
            }
            if let Some((note, bad)) = &t.exit_note {
                segs.push((
                    note.clone(),
                    theme::hex(if *bad { pal.warning } else { pal.text3 }),
                ));
            }
            if let Some((loaded, total)) = loading {
                let pct = if total > 0 {
                    loaded as f64 / total as f64 * 100.0
                } else {
                    0.0
                };
                segs.push((
                    i18n::tf("status.loading", &[("pct", format!("{pct:.0}"))]),
                    theme::hex(pal.primary),
                ));
            }
            segs.push((
                i18n::tf(
                    "status.polling",
                    &[("ms", self.settings.poll_ms.to_string())],
                ),
                theme::hex(pal.text3),
            ));
            if cur.is_some_and(|t| t.relevel.is_some()) {
                segs.push((
                    i18n::t("status.reanalyzing").into(),
                    theme::hex(pal.warning),
                ));
            }
            if no_follow {
                segs.push((i18n::t("status.no_follow").into(), theme::hex(pal.warning)));
            }
            if paused {
                segs.push((i18n::t("status.paused").into(), theme::hex(pal.warning)));
            } else if follow {
                segs.push((i18n::t("status.following").into(), theme::hex(pal.primary)));
            } else if pending_new > 0 {
                segs.push((
                    i18n::tn(pending_new as u64, "status.new_lines_plus"),
                    theme::hex(pal.primary),
                ));
            }
            if !filter_mode && t.query_active() && match_err.is_none() {
                segs.push((
                    i18n::tn(matched_n as u64, "status.matched"),
                    theme::hex(pal.text2),
                ));
            }
            if let Some(e) = match_err {
                segs.push((i18n::tf("error.regex", &[("e", e)]), theme::hex(pal.error)));
            }
            if let Some(e) = err_text {
                segs.push((e, theme::hex(pal.error)));
            }
        } else {
            segs.push((i18n::t("status.ready").into(), theme::hex(pal.text3)));
        }
        if let Some(n) = &self.cred_notice {
            segs.push((i18n::td(n), theme::hex(pal.warning)));
        }

        // —— 位置信息:贴状态栏最右,占据剩余宽度;悬停显示完整路径,双击复制 ——
        let loc_size = px(theme::scaled(11.0));
        let ts = window.text_system().clone();
        let loc_font = gpui_kit::font(ui_font.clone());
        let mut measure = move |t: &str| -> Pixels {
            if t.is_empty() {
                return px(0.0);
            }
            let run = TextRun {
                len: t.len(),
                font: loc_font.clone(),
                color: gpui_kit::transparent_black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            ts.layout_line(t, loc_size, &[run], None).width
        };
        // 剩余宽度 = 视口 - 左右内边距 - 段间距 - 其他段宽 - 安全余量
        let seg_w = segs.iter().fold(px(0.0), |acc, (t, _)| acc + measure(t));
        let gaps = if location.is_some() {
            segs.len()
        } else {
            segs.len().saturating_sub(1)
        };
        let avail =
            (window.viewport_size().width - px(20.0) - px(12.0) * gaps as f32 - seg_w - px(8.0))
                .max(px(48.0));
        let loc_el: Option<AnyElement> = location.map(|loc| {
            let shown = elide_path(&loc, avail, &mut measure);
            let copy = loc.clone();
            let tip = loc.clone();
            // 外层占满剩余宽度并把文字推到最右;交互只挂在文字上,避免误触
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .justify_end()
                .child(
                    div()
                        .id("status-location")
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .cursor(CursorStyle::PointingHand)
                        .text_size(loc_size)
                        .text_color(theme::hex(pal.text2))
                        .child(shown)
                        .tooltip(move |window, cx| {
                            let full = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(520.0))
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(full.clone())
                                    .child(
                                        div()
                                            .text_size(px(theme::scaled(10.5)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("toolbar.copy_path.hint")),
                                    )
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |v, e: &ClickEvent, _w, cx| {
                            if e.click_count() >= 2 {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                v.show_toast(i18n::t("toast.path_copied"), e.position(), cx);
                            }
                        })),
                )
                .into_any_element()
        });
        let status_bar = div()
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
            .children(segs.into_iter().map(|(txt, color)| {
                div()
                    .text_size(loc_size)
                    .text_color(color)
                    .whitespace_nowrap()
                    .child(txt)
            }))
            .children(fold_el)
            .children(enc_el)
            .children(loc_el);
        // CSV/TSV 标签页:状态栏换成行 / 列计数、选区、分隔符、编码与告警
        let status_bar: AnyElement = if is_csv {
            self.render_csv_status(pal, cx)
        } else {
            status_bar.into_any_element()
        };

        status_bar
    }
}
