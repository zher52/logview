// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! render_rows 相关

use super::*;

impl AppView {
    pub(super) fn render_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return Vec::new();
        };
        // 是否按表格渲染:与表头/row_sizes/设置项共用同一口径
        let table_on = shows_table(t);
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let mono = self.log_font(cx);
        let hl_bg = theme::hex(&self.settings.highlight_hex(light));
        let hl_fg = theme::hex(self.settings.highlight_fg_hex(light));
        let link_color = theme::hex(pal.primary);
        let lv: Vec<Hsla> = self
            .settings
            .level_colors_hex(light)
            .iter()
            .map(|s| theme::hex(s))
            .collect();
        let show_ln = self.settings.show_line_numbers;
        // 时间戳列:只对真实日志源显示(与 row_sizes 的列宽计算保持一致);
        // 时间线默认显示,合并顺序才看得懂
        let show_ts = shows_time_column(t, self.settings.show_timestamps);
        let show_src = t.timeline.as_ref().is_some_and(|m| !m.is_empty());
        // 折叠图标列与 row_sizes 的列宽计算保持一致
        let show_fold = t.follow_level && t.params.is_some() && t.is_log();
        // 时区偏移每帧取一次,避免逐行查时区
        let ts_offset = if show_ts {
            crate::lines::local_offset_secs()
        } else {
            0
        };
        let row_h = theme::row_h();
        let wrap = t.wrap;
        let code_lang = t.code.as_ref().and_then(|d| d.lang);
        let code_spans = t.code.as_ref().map(|d| &d.spans);
        let sel = t.sel_range();
        let tab_id = t.id;
        let base = t.store.dropped;
        let sizes = self.rows_cache.sizes.clone();
        let entity = cx.entity();
        let mut spans_buf: Vec<(usize, usize)> = Vec::new();
        // 表格视图:所有列宽统一从 table_cols() 取(表头/行严格同源)。
        // 曾分开取默认值,导致动态宽度(时间列按精度、级别列按字号、扩展列按配置)
        // 只在表头生效、行内容按固定值 → 表头与内容错位。
        let (w_time, w_line, w_level) = if table_on {
            self.table_cols()
                .map(|(cols, _)| {
                    let get = |k: &str| cols.iter().find(|c| c.key.as_deref() == Some(k));
                    (
                        get("time").map(|c| c.width).unwrap_or(TS_W),
                        get("line").map(|c| c.width).unwrap_or(LINE_W),
                        get("level").map(|c| c.width).unwrap_or(LEVEL_W),
                    )
                })
                .unwrap_or((TS_W, LINE_W, LEVEL_W))
        } else {
            (TS_W, 52.0, LEVEL_W)
        };
        // 扩展列:(列序号, 列 id, 宽度, 省略方式)。宽度/省略方式从 table_cols()
        // 取,与表头严格同源——否则预设覆盖与动态宽度会让表头与内容错位。
        let ext_cols: Vec<(u8, String, f32, crate::columns::Ellipsis)> = if table_on {
            self.table_cols()
                .map(|(cols, _)| {
                    cols.into_iter()
                        .filter_map(|c| {
                            let key = c.key?;
                            if key == "message" || key == "time" || key == "level" || key == "line"
                            {
                                return None;
                            }
                            let idx = t.enabled_cols.iter().position(|e| *e == key)? as u8;
                            Some((idx, key, c.width, c.ellipsis))
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let dict = if ext_cols.is_empty() {
            BTreeMap::new()
        } else {
            t.dictionary.clone()
        };

        let mut out = Vec::with_capacity(range.end - range.start);
        for pos in range {
            let Some((li, fold_mark)) = t.row_at(pos) else {
                continue;
            };
            let h = sizes.get(pos).map(|s| s.height).unwrap_or(px(row_h));
            let Some(line) = t.store.lines.get(li as usize) else {
                continue;
            };

            // 级别着色:全部级别使用设置中的级别色;WARN/ERROR/FATAL 另加整行底色
            let (bg, fg) = match t.display_level(line) {
                crate::level::WARN => (theme::hex(pal.row_warn), lv[3]),
                crate::level::ERROR => (theme::hex(pal.row_error), lv[4]),
                crate::level::FATAL => (theme::hex(pal.row_fatal), lv[5]),
                SEP => (gpui_kit::transparent_black(), theme::hex(pal.text3)),
                l => (
                    gpui_kit::transparent_black(),
                    lv.get(l as usize)
                        .copied()
                        .unwrap_or_else(|| theme::hex(pal.text1)),
                ),
            };
            let selected = sel.is_some_and(|(a, b)| {
                let li = li as usize;
                li >= a && li <= b
            });
            let bg = if selected {
                theme::hex(pal.bg_selected)
            } else {
                bg
            };
            let bold = t.display_level(line) == crate::level::FATAL;

            let mut row = div()
                .id(SharedString::from(format!("row-{}-{}", tab_id, pos)))
                .h(h)
                .w_full()
                .flex()
                .flex_row()
                .items_start()
                .px(px(12.0))
                .overflow_hidden()
                .bg(bg)
                .text_color(fg)
                .text_size(px(theme::log_scaled(13.0)))
                .line_height(px(row_h))
                .font_family(mono.clone());
            row = if wrap {
                row.whitespace_normal()
            } else {
                row.whitespace_nowrap()
            };
            if bold {
                row = row.font_weight(gpui_kit::FontWeight::BOLD);
            }

            // 折叠图标:固定在「折叠内容前一行」的行首;只有图标可点,整行仍是原来的选中行为
            if show_fold {
                let mut cell = div()
                    .w(px(FOLD_W))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center();
                if let Some(mark) = fold_mark {
                    let (start, hidden, expanded) = (mark.start, mark.hidden, mark.expanded);
                    let tip = if expanded {
                        i18n::tf("fold.collapse", &[("n", hidden.to_string())])
                    } else {
                        i18n::tf("fold.expand", &[("n", hidden.to_string())])
                    };
                    cell = cell.child(
                        div()
                            .id(SharedString::from(format!("fold-{}-{}", tab_id, start)))
                            .cursor(CursorStyle::PointingHand)
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(FOLD_W))
                            .h(px(row_h))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_v, _e, _w, cx| cx.stop_propagation()),
                            )
                            .on_click(cx.listener(move |v, _e, _w, cx| {
                                cx.stop_propagation();
                                v.toggle_fold(start, cx);
                            }))
                            .tooltip(move |window, cx| {
                                let tip = tip.clone();
                                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                    div()
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(SharedString::from(tip.clone()))
                                })
                                .build(window, cx)
                            })
                            .child(
                                svg()
                                    .path(if expanded {
                                        "icons/chevron-down.svg"
                                    } else {
                                        "icons/chevron-right.svg"
                                    })
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .text_color(theme::hex(pal.text3)),
                            ),
                    );
                }
                row = row.child(cell);
            }
            // 行选中:单击选中一行,Shift/⌘ 点击扩选(选区供 ⌘C 与右键菜单使用)
            row = row.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                    v.select_row(li as usize, e.modifiers.shift, e.modifiers.platform, w, cx);
                }),
            );
            // 右键也要有明确的行的目标:命中行不在选区时先选它;
            // 已在多行选区内则保留选区,避免右键破坏用户刚做的选择
            row = row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |v, _e: &MouseDownEvent, w, cx| {
                    v.select_row_for_context(li as usize, w, cx);
                }),
            );
            // 来源色标(仅时间线):同一来源的行用同一颜色,配合来源条辨认
            if show_src && line.level != SEP {
                let idx = line.src as usize;
                let name = t
                    .timeline
                    .as_ref()
                    .and_then(|m| m.get(idx))
                    .map(|m| m.label.as_str())
                    .unwrap_or("");
                // 来源列只有 26px:展示缩写色标(表头同理),全名走 tooltip/来源条
                row = row.child(
                    div()
                        .w(px(SRC_W))
                        .flex_shrink_0()
                        .pr(px(6.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(theme::log_scaled(10.0)))
                        .text_color(tl_color(pal, idx))
                        .child(SharedString::from(tl_badge(name))),
                );
            }
            // 输出时间(本地):行内时间戳优先(历史文件也能看到真实时间),
            // 没有原文时间时退回接收时间;只有推算值且无接收时间时淡显
            if show_ts && line.level != SEP {
                let (ms, dim) = if !line.est {
                    (line.ts_ms().or(line.at_ms()), false)
                } else if line.at == crate::lines::NONE_TS {
                    (line.ts_ms(), true)
                } else {
                    (line.at_ms(), false)
                };
                // 表格视图按原文精度显示(完整年月日 + 原文表达到的层级);
                // 经典视图沿用紧凑的 `HH:MM:SS.mmm`(行首列窄,放不下年月日)。
                // 推算补出的段用淡显标识——让"看起来完整"的时间能区分事实与推断。
                let base_color = if dim {
                    theme::hexa(pal.text3, 0.55)
                } else {
                    theme::hex(pal.text3)
                };
                let (text, inferred) = match ms {
                    Some(v) if table_on => {
                        crate::lines::fmt_time_with_facts(v, ts_offset, line.ts_prec, line.ts_fact)
                    }
                    Some(v) => (crate::lines::fmt_local_time(v, ts_offset), Vec::new()),
                    None => (String::new(), Vec::new()),
                };
                let mut ts_cell = div()
                    .w(px(w_time))
                    .flex_shrink_0()
                    .pr(px(10.0))
                    .text_size(px(theme::log_scaled(11.0)))
                    .text_color(base_color);
                if inferred.is_empty() || text.is_empty() {
                    ts_cell = ts_cell.child(text);
                } else {
                    // 推断段淡显:同一段文本按区间分 run 着色
                    let inferred_color = theme::hexa(pal.text3, 0.45);
                    let hl: Vec<(std::ops::Range<usize>, HighlightStyle)> = inferred
                        .iter()
                        .map(|r| {
                            (
                                r.clone(),
                                HighlightStyle {
                                    color: Some(inferred_color),
                                    ..Default::default()
                                },
                            )
                        })
                        .collect();
                    ts_cell = ts_cell.child(
                        SelectableText::new(
                            SharedString::from(format!("rowts-{}-{}", tab_id, pos)),
                            SharedString::from(text),
                        )
                        .highlights(hl),
                    );
                }
                row = row.child(ts_cell);
            }

            if show_ln && line.level != SEP {
                row = row.child(
                    div()
                        .w(px(w_line))
                        .flex_shrink_0()
                        .pr(px(12.0))
                        .text_right()
                        .text_size(px(theme::log_scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(format!("{}", base + li as u64 + 1)),
                );
            }

            // 级别列:表格模式下无级别行(堆栈续行、JSON 行)也要占位,
            // 否则消息列比表头少一列、整行错位;经典视图保持原有省略行为
            if table_on && line.level != SEP && line.level == crate::level::NONE {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .w(px(w_level))
                        .h(px(row_h))
                        .mr(px(6.0)),
                );
            }

            // 级别徽标:固定宽度着色胶囊,让级别在整行中一眼可辨
            if line.level != SEP && line.level != crate::level::NONE {
                let c = lv[(line.level as usize).min(6)];
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .w(px(w_level))
                        .h(px(row_h))
                        .mr(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .bg(c.opacity(0.16))
                        .text_color(c)
                        .text_size(px(theme::log_scaled(10.0)))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(crate::level::level_name(line.level)),
                );
            }

            // 扩展列:提取值单元格;字典列显示映射值(如 pid→包名),miss 淡显原始值
            if !ext_cols.is_empty() && line.level != SEP {
                let spans = t.store.fields.get(li as usize);
                for (idx, id, w, ell) in &ext_cols {
                    let raw = spans.and_then(|sp| {
                        sp.iter()
                            .find(|(c, _, _)| c == idx)
                            .map(|(_, s, e)| &line.text[*s as usize..*e as usize])
                    });
                    let mapped =
                        raw.and_then(|r| dict.get(&(line.src, id.clone())).and_then(|m| m.get(r)));
                    let (full, dim) = match (raw, mapped) {
                        (_, Some(v)) => (v.as_str(), false),
                        (Some(r), None) => (r, dict.contains_key(&(line.src, id.clone()))),
                        (None, _) => ("—", true),
                    };
                    // 按列宽估算可容纳字符数(12pt 等宽约 7.2px/字符),超出则按
                    // 配置的省略方式裁剪;整段文本放不进时鼠标悬浮显示完整值。
                    // 字符宽随字号缩放:字号调大后同样的列宽能放的字符更少
                    let avail = (*w - theme::log_scaled(12.0)).max(0.0);
                    let max_chars = (avail / Self::log_char_w()).floor().max(1.0) as usize;
                    let (shown, truncated) = crate::columns::ellipsize(full, max_chars, *ell);
                    let cell = div()
                        .w(px(*w))
                        .flex_shrink_0()
                        .pr(px(8.0))
                        .overflow_hidden()
                        .text_size(px(theme::log_scaled(12.0)))
                        .text_color(if dim {
                            theme::hexa(pal.text3, 0.6)
                        } else {
                            theme::hex(pal.text2)
                        });
                    // 被裁剪的才需要 tooltip:能完整显示时挂提示反而干扰
                    let cell = cell.child(SharedString::from(shown));
                    let cell: AnyElement = if truncated {
                        let tip = SharedString::from(full.to_string());
                        cell.id(SharedString::from(format!("extcell-{}-{}", id, pos)))
                            .tooltip(move |window, cx| {
                                let tip = tip.clone();
                                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                    div()
                                        .max_w(px(460.0))
                                        .text_size(px(theme::scaled(11.5)))
                                        .child(tip.clone())
                                })
                                .build(window, cx)
                            })
                            .into_any_element()
                    } else {
                        cell.into_any_element()
                    };
                    row = row.child(cell);
                }
            }

            // 链接识别(URL / 文件路径):下划线 + 主题色;右键可「在新标签页打开」
            let line_links: Vec<links::Link> = if line.level == SEP || code_lang.is_some() {
                Vec::new()
            } else {
                links::detect(&line.text)
            };

            // 检索高亮 + 链接样式合并为互不重叠区间(SelectableText 要求升序无重叠)
            let mut searched: Vec<(usize, usize)> = Vec::new();
            if let Some(m) = &t.matcher {
                if !t.query.is_empty() {
                    m.spans(&line.text, &mut spans_buf);
                    searched.extend(spans_buf.iter().copied());
                }
            }
            let highlights = match (code_spans, searched.is_empty()) {
                // 代码行:预计算的 syntect 着色(不叠加链接)
                (Some(spans), true) => {
                    code_row_highlights(spans, li as usize, line.text.len(), pal)
                }
                (Some(_), false) => {
                    merge_row_highlights(&[], &searched, &[], link_color, hl_bg, hl_fg)
                }
                // 非代码行:ANSI + 检索 + 链接合并;表格视图剥离时间戳后整体平移
                (None, _) => {
                    let ansi = ansi_row_highlights(&line.ansi, pal);
                    let merged = merge_row_highlights(
                        &ansi,
                        &searched,
                        &line_links,
                        link_color,
                        hl_bg,
                        hl_fg,
                    );
                    let off = AppView::message_offset(table_on, show_ts, line);
                    project_ranges(merged, off, line.text.len() - off)
                }
            };

            // JSON 行:{ } 徐标 → 格式化后在新标签页打开
            if line.level != SEP && links::is_json_line(&line.text) {
                row = row.child(
                    div()
                        .id(SharedString::from(format!("json-{}-{}", tab_id, pos)))
                        .cursor(CursorStyle::PointingHand)
                        .flex_shrink_0()
                        .mr(px(6.0))
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .bg(theme::hex(pal.fill))
                        .text_color(theme::hex(pal.text3))
                        .text_size(px(theme::log_scaled(10.0)))
                        .child("{}")
                        .on_click(cx.listener(move |v, _e, w, cx| {
                            v.open_json_tab(li as usize, w, cx);
                        })),
                );
            }

            // 可选中的日志文本(拖选 + Cmd/Ctrl+C 由窗口级选区层处理)
            // 文本容器自身记录窗口边界(prepaint 回填),供右键时定位鼠标下的链接
            let text_bounds = Rc::new(RefCell::new(None::<Bounds<Pixels>>));
            // 收起态在保留前缀末行追加省略号;仅影响展示,链接/检索区间仍按原文计算。
            // 表格视图剥离行首时间戳原文(时间列已展示归一化时间,消息列不再重复)
            let msg_off = AppView::message_offset(table_on, show_ts, line);
            let text = if fold_mark.is_some_and(|m| !m.expanded) {
                SharedString::from(format!("{} …", &line.text[msg_off..]))
            } else {
                SharedString::from(&*line.text[msg_off..].to_owned())
            };
            let text_id = SharedString::from(format!("rowtext-{}-{}", tab_id, pos));
            let text_cell = div().flex_1().min_w(px(0.0)).overflow_hidden().child(
                SelectableText::new(text_id, text)
                    .document_order(pos as u64)
                    .highlights(highlights),
            );
            {
                let cell = text_bounds.clone();
                row = row.child(text_cell.on_prepaint(move |bounds, _window, _cx| {
                    *cell.borrow_mut() = Some(bounds);
                }));
            }

            // 右键菜单:链接动作 / 复制整行 / 复制选中文本 / 跳到末尾。
            // 链接命中与目标提取在显示文本坐标系(表格视图已剥离时间戳前缀);
            // 「复制整行」仍给原文。选区字节与原文一致,无需映射。
            let row_text = line.text.clone();
            let disp_text = line.text[msg_off..].to_string();
            let menu_links = project_links(&line_links, msg_off, line.text.len() - msg_off);
            let menu_mono = mono.clone();
            let this = entity.clone();
            let this_copy = this.clone();
            let row = row.context_menu(move |menu, window, cx| {
                // 打开菜单时就冻结拖选文本:左键按下菜单项会先清空窗口级选区,
                // 等 on_click 再读只能拿到空串。
                let dragged = gpui_kit::base::TextSelection::selected_text(window, cx);
                let mut menu = menu.min_w(px(230.0));

                // 指针在链接上时精确命中;否则回退到本行的链接列表(最多 3 个)
                let hit = text_bounds.borrow().as_ref().and_then(|bounds| {
                    link_at_cursor(window, &disp_text, &menu_links, *bounds, wrap, &menu_mono)
                });
                let precise = hit.is_some();
                let targets: Vec<links::Link> = match hit {
                    Some(link) => vec![link],
                    None => menu_links.iter().take(3).cloned().collect(),
                };
                for link in &targets {
                    let target = disp_text
                        .get(link.start..link.end)
                        .unwrap_or_default()
                        .to_string();
                    let kind = link.kind;
                    let this_open = this.clone();
                    let target_open = target.clone();
                    menu = menu.item(
                        PopupMenuItem::new(i18n::tf(
                            "links.open_in_tab",
                            &[("target", short_link(&target))],
                        ))
                        .on_click(move |_, _, cx| {
                            this_open
                                .update(cx, |v, _| v.open_from_link(kind, target_open.clone()));
                        }),
                    );
                    if !precise {
                        continue;
                    }
                    if kind == LinkKind::Url {
                        let target_browser = target.clone();
                        menu = menu.item(
                            PopupMenuItem::new(i18n::t("links.open_in_browser")).on_click(
                                move |_, _, _| {
                                    let _ = open::that(&target_browser);
                                },
                            ),
                        );
                    } else {
                        let target_local = target.clone();
                        menu = menu.item(
                            PopupMenuItem::new(i18n::t("links.open_local_file")).on_click(
                                move |_, _, _| {
                                    let _ = open::that(&target_local);
                                },
                            ),
                        );
                    }
                    let target_copy = target.clone();
                    menu = menu.item(PopupMenuItem::new(i18n::t("links.copy_link")).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(target_copy.clone()));
                        },
                    ));
                }
                if !targets.is_empty() {
                    menu = menu.separator();
                }

                let copy_row = row_text.clone();
                let this_end = this.clone();
                menu.item(PopupMenuItem::new(i18n::t("links.copy_line")).on_click(
                    move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_row.to_string()));
                    },
                ))
                .item(
                    PopupMenuItem::new(i18n::t("links.copy_selection")).on_click({
                        // 外层菜单 builder 是 Fn,实体句柄要按次克隆后再 move 进点击回调
                        let this_copy = this_copy.clone();
                        move |_, _, cx| {
                            // 优先复制右键时已经拖选的文本;没有拖选时复制行选区
                            let text = if dragged.is_empty() {
                                this_copy.read(cx).selected_text().unwrap_or_default()
                            } else {
                                dragged.clone()
                            };
                            if !text.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        }
                    }),
                )
                .separator()
                .item(
                    PopupMenuItem::new(i18n::t("toolbar.jump_to_end")).on_click(move |_, _, cx| {
                        this_end.update(cx, |v, _| v.jump_to_end());
                    }),
                )
            });
            out.push(row.into_any_element());
        }
        out
    }
}
