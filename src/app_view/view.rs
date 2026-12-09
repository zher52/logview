// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! view 相关

use super::*;

impl AppView {
    // ---- 主渲染 ----

    pub(super) fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.poll();
        self.maybe_show_auth_prompt(window, cx);
        self.maybe_open_auth_retry(window, cx);

        let light = !cx.theme().mode.is_dark();
        let pal: &Palette = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let mono_font = self.log_font(cx);
        let lv: Vec<Hsla> = self
            .settings
            .level_colors_hex(light)
            .iter()
            .map(|s| theme::hex(s))
            .collect();
        let names = level_labels();

        // 标签条数据(先收集成小数据,避免与 listener 借用冲突)
        let tabs_meta: Vec<(u64, String, bool)> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, t.display_title(), i == self.active))
            .collect();
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let cur = self.tabs.get(ti);
        let counts = cur.map(|t| t.counts()).unwrap_or([0u64; LEVEL_COUNT]);
        let hidden = cur.map(|t| t.hidden).unwrap_or([false; LEVEL_COUNT]);
        let follow = cur.map(|t| t.follow).unwrap_or(false);
        let paused = cur.map(|t| t.paused).unwrap_or(false);
        let pending_new = cur.map(|t| t.pending_new).unwrap_or(0);
        let filter_mode = cur.map(|t| t.filter_mode).unwrap_or(false);
        let regex_on = cur.map(|t| t.regex).unwrap_or(false);
        let case_on = cur.map(|t| t.case_sensitive).unwrap_or(false);
        let matched_n = cur.map(|t| t.matched.len()).unwrap_or(0);
        let loading = cur.and_then(|t| t.loading);
        let tail_banner = cur.and_then(|t| t.tail_banner);
        let no_follow = cur.map(|t| t.no_follow).unwrap_or(false);
        let err_text = cur.and_then(|t| t.err.clone()).map(|e| i18n::td(&e));
        let match_err = cur.and_then(|t| t.match_err.clone());
        let has_tabs = !self.tabs.is_empty();
        let is_welcome = cur.is_some_and(|t| t.welcome);
        let is_settings = cur.is_some_and(|t| t.settings);
        let is_timeline = cur.is_some_and(|t| t.timeline.is_some());
        let tl_empty = cur
            .and_then(|t| t.timeline.as_ref())
            .is_some_and(|m| m.is_empty());

        // —— 代码文件视图:语言标记、只读/编辑切换、保存 ——
        let code_doc = cur.and_then(|t| t.code.as_ref());
        let is_code = code_doc.is_some();
        // Markdown:只读态渲染预览,编辑态显示源码(不设单独切换按钮)
        let is_md = code_doc.is_some_and(|d| d.lang == Some(crate::code::Lang::Markdown));
        let is_csv = cur.is_some_and(|t| t.is_csv());
        let code_bar: Option<AnyElement> = code_doc.map(|d| {
            let editing = d.editing;
            let lang = d
                .lang
                .map(|l| l.label())
                .unwrap_or(i18n::t("code.plain_text"));
            let mut bar = div().flex().items_center().gap(px(6.0)).child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.fill))
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(lang),
            );
            bar = bar.child(
                toolbar_icon_btn(
                    "code-edit",
                    "icons/edit.svg",
                    SharedString::from(if editing {
                        i18n::t("code.preview.readonly")
                    } else {
                        i18n::t("code.edit_source")
                    }),
                    editing,
                    pal,
                )
                .on_click(cx.listener(|v, _e, w, cx| v.toggle_code_edit(w, cx))),
            );
            if editing {
                bar = bar.child(
                    div()
                        .id("code-save")
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(26.0))
                        .h(px(26.0))
                        .rounded(px(4.0))
                        .bg(theme::hex(pal.primary))
                        .hover(|s| s.bg(theme::hexa(pal.primary, 0.85)))
                        .child(
                            svg()
                                .path("icons/save.svg")
                                .w(px(14.0))
                                .h(px(14.0))
                                .text_color(theme::hex(pal.on_primary)),
                        )
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(i18n::t("code.save"))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(|v, _e, w, cx| v.save_code(w, cx))),
                );
            }
            if d.lang == Some(crate::code::Lang::Markdown)
                && !d.editing
                && d.text.len() as u64 > crate::code::MAX_PREVIEW_BYTES
            {
                bar = bar.child(
                    div()
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("code.too_large")),
                );
            }
            bar.into_any_element()
        });
        let code_editor: Option<AnyElement> = code_doc.and_then(|d| {
            if !d.editing {
                return None;
            }
            let ed = d.editor.clone()?;
            // 多行输入元素按「父容器 100% 高度 + 绝对定位」布局:
            // 外层必须是确定高度的定位容器,否则只摊开一行
            Some(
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
                            .font_family(mono_font.clone())
                            .child(Editor::new(&ed)),
                    )
                    .into_any_element(),
            )
        });
        // Markdown 只读态:直接渲染预览(编辑态走上面的源码编辑器)
        let md_preview: Option<AnyElement> = code_doc.and_then(|d| {
            if d.editing
                || d.lang != Some(crate::code::Lang::Markdown)
                || d.text.len() as u64 > crate::code::MAX_PREVIEW_BYTES
            {
                return None;
            }
            // 图片按「文档所在目录」解析:markdown 里的相对路径本身不是 URI
            let base_dir = d
                .path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::path::PathBuf::from("."));
            // 代码块着色用的配色跟随当前主题
            crate::code::set_highlight_palette(crate::code::CodePalette::from_theme(pal));
            // 自愈:组件层主题同步(Theme::sync_base → install_text_view_defaults)会
            // 重装全局 TextViewDefaults 并把代码块高亮器清成 None(其安装被
            // tree-sitter/syntect feature 门控,本项目未启用)。检测缺失即补装。
            if !cx
                .try_global::<gpui_kit::base::TextViewDefaults>()
                .is_some_and(|d| d.has_code_block_highlighter())
            {
                crate::code::install_code_block_highlighter(cx);
            }
            Some(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .h_full()
                    .w_full()
                    .relative()
                    .child(
                        div()
                            .size_full()
                            .px(px(22.0))
                            .py(px(14.0))
                            .text_size(px(theme::scaled(14.0)))
                            .font_family(ui_font.clone())
                            .child(
                                TextView::markdown(
                                    ElementId::Name(format!("md-preview-{ti}").into()),
                                    SharedString::from(crate::code::stub_missing_images(
                                        &d.text, &base_dir,
                                    )),
                                )
                                .scrollable(true)
                                .selectable(true)
                                .image_source(
                                    move |uri: &SharedUri| {
                                        let src = uri.to_string();
                                        // 远程与内嵌 data URL 交回默认处理
                                        if src.starts_with("http://")
                                            || src.starts_with("https://")
                                            || src.starts_with("data:")
                                        {
                                            return ImageSource::from(src);
                                        }
                                        let raw = src.strip_prefix("file://").unwrap_or(&src);
                                        let p = std::path::Path::new(raw);
                                        let full = if p.is_absolute() {
                                            p.to_path_buf()
                                        } else {
                                            base_dir.join(p)
                                        };
                                        ImageSource::from(full)
                                    },
                                ),
                            ),
                    )
                    .into_any_element(),
            )
        });
        // —— CSV/TSV 文档视图:独立工具栏(内容区与状态栏在下方分派) ——
        let wrap_on = cur.is_some_and(|t| t.wrap);
        // 与渲染同一判定:代码/JSON 文本标签不显示表格切换
        let table_on = self.is_table_view();
        let cfg_on = cur.map_or(0, |t| t.enabled_count());
        let cfg_total = self.settings.configs.len();
        // 工具栏本体要 &mut self,放在 cur 借用结束之后构建
        let csv_bar: Option<AnyElement> = is_csv.then(|| self.render_csv_toolbar(window, cx));

        // —— 标签条 ——
        let ent_tab = cx.entity();
        let picked_ids = self.tab_pick.clone();
        let mut bar: Vec<AnyElement> = Vec::new();
        for (idx, (id, title, sel)) in tabs_meta.iter().enumerate() {
            let picked = picked_ids.contains(id);
            // listener 要求 'static,先取出标签 id(闭包直接捕获引用会借用 tabs_meta)
            let tab_id = *id;
            bar.push(
                div()
                    .id(SharedString::from(format!("tab-{id}")))
                    .cursor(CursorStyle::PointingHand)
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pl(px(12.0))
                    .pr(px(4.0))
                    .rounded_t(px(6.0))
                    .bg(if *sel {
                        theme::hex(pal.bg_layout)
                    } else if picked {
                        theme::hex(pal.fill)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::hex(pal.fill)))
                    .on_click(cx.listener(move |v, e: &ClickEvent, window, cx| {
                        // ⌘/Ctrl+点击:加入或移出待聚合集合;普通点击照常切换
                        if e.modifiers().secondary(cx) {
                            v.toggle_tab_pick(tab_id, cx);
                        } else {
                            v.switch_tab(idx, window, cx);
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                    .occlude()
                    // 右键:关闭 / 关闭其他(egui 版同)
                    .context_menu({
                        let ent = ent_tab.clone();
                        let can_agg = self.tabs.get(idx).is_some_and(Self::can_aggregate);
                        let can_ungroup = self.tabs.get(idx).is_some_and(|t| !t.agg_src.is_empty());
                        move |menu, _window, _cx| {
                            let mut menu = menu
                                .item(PopupMenuItem::new(i18n::t("common.close")).on_click({
                                    let ent = ent.clone();
                                    move |_, w, cx| {
                                        ent.update(cx, |v, cx| v.close_tab(idx, w, cx));
                                    }
                                }))
                                .item(PopupMenuItem::new(i18n::t("tab.close_others")).on_click({
                                    let ent = ent.clone();
                                    move |_, w, cx| {
                                        ent.update(cx, |v, cx| v.close_other_tabs(idx, w, cx));
                                    }
                                }));
                            if can_agg {
                                menu = menu.item(
                                    PopupMenuItem::new(i18n::t("tab.aggregate")).on_click({
                                        let ent = ent.clone();
                                        move |_, _w, cx| {
                                            ent.update(cx, |v, cx| {
                                                v.open_aggregate_dialog(Some(tab_id), cx)
                                            });
                                        }
                                    }),
                                );
                            }
                            if can_ungroup {
                                menu = menu.item(
                                    PopupMenuItem::new(i18n::t("tab.ungroup")).on_click({
                                        let ent = ent.clone();
                                        move |_, w, cx| {
                                            ent.update(cx, |v, cx| v.ungroup_timeline(idx, w, cx));
                                        }
                                    }),
                                );
                            }
                            menu
                        }
                    })
                    .child(
                        div()
                            .max_w(px(160.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(if *sel {
                                theme::hex(pal.text1)
                            } else if picked {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.text2)
                            })
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tabx-{id}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .w(px(11.0))
                                    .h(px(11.0))
                                    .text_color(theme::hex(pal.text3)),
                            )
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("tab.close.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                            .occlude()
                            .on_click(cx.listener(move |v, _e, window, cx| {
                                cx.stop_propagation();
                                v.close_tab(idx, window, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        // —— 多选聚合:⌘/Ctrl+点击标签后可一键合并 ——
        let pick_n = self.tab_pick.len();
        if pick_n >= 2 {
            bar.push(
                div()
                    .id("btn-aggregate")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .h(px(26.0))
                    .mr(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.fill))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path("icons/git-merge.svg")
                            .w(px(14.0))
                            .h(px(14.0))
                            .text_color(theme::hex(pal.primary)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.primary))
                            .child(i18n::tf(
                                "tab.aggregate.picked",
                                &[("n", pick_n.to_string())],
                            )),
                    )
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .child(i18n::t("tab.aggregate.hint"))
                        })
                        .build(window, cx)
                    })
                    .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                    .occlude()
                    .on_click(cx.listener(|v, _e, window, cx| {
                        let picks = v.tab_pick.clone();
                        v.aggregate_tabs(&picks, window, cx);
                    }))
                    .into_any_element(),
            );
        }
        let ent_new = cx.entity();
        bar.push(
            div()
                .id("btn-new")
                .cursor(CursorStyle::PointingHand)
                .px(px(10.0))
                .h_full()
                .flex()
                .items_center()
                .text_size(px(theme::scaled(15.0)))
                .text_color(theme::hex(pal.text2))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child("+")
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("shortcut.new_tab"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.add_blank_tab(window, cx)))
                // 右键:两种新建入口(当前行为仍是新建标签页)
                .context_menu({
                    let ent = ent_new.clone();
                    move |menu, _window, _cx| {
                        menu.item(PopupMenuItem::new(i18n::t("shortcut.new_tab")).on_click({
                            let ent = ent.clone();
                            move |_, w, cx| {
                                ent.update(cx, |v, cx| v.add_blank_tab(w, cx));
                            }
                        }))
                        .item(
                            PopupMenuItem::new(i18n::t("tab.new_timeline")).on_click({
                                let ent = ent.clone();
                                move |_, w, cx| {
                                    ent.update(cx, |v, cx| v.add_timeline_tab(w, cx));
                                }
                            }),
                        )
                    }
                })
                .into_any_element(),
        );
        bar.push(div().flex_1().into_any_element());
        // —— 检查更新:入口在时间线图标左侧,结果提示贴在入口左侧 ——
        // 只有从标题栏发起的检查才显示提示;「已是最新」3 秒后由 poll 清除,
        // 有更新/失败则保持显示,直到再次点击入口
        if self.bar_update.is_some() {
            let state = self.update_state.clone();
            let (text, color) = match &state {
                UpdateState::Idle | UpdateState::Checking => (
                    i18n::t("title.update.checking").to_string(),
                    theme::hex(pal.text3),
                ),
                UpdateState::Latest(tag) => (
                    i18n::tf("title.update.latest", &[("v", tag.clone())]),
                    theme::hex(pal.success),
                ),
                UpdateState::Available(rel) => (
                    i18n::tf("title.update.available", &[("v", rel.tag.clone())]),
                    theme::hex(pal.success),
                ),
                UpdateState::Failed(_) => (
                    i18n::t("title.update.failed").to_string(),
                    theme::hex(pal.error),
                ),
            };
            let mut hint = div()
                .id("bar-update-hint")
                .max_w(px(260.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(theme::scaled(11.5)))
                .text_color(color)
                .mr(px(6.0))
                .child(SharedString::from(text));
            match state {
                // 有更新:点击直接打开下载页
                UpdateState::Available(rel) => {
                    let url = rel.url.clone();
                    hint = hint
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                        .occlude()
                        .hover(|s| s.underline())
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(i18n::t("about.update.open"))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |_v, _e, _w, _cx| {
                            let _ = open::that(&url);
                        }));
                }
                // 失败:悬停看完整原因(提示行限宽不收长错误)
                UpdateState::Failed(err) => {
                    let reason = i18n::tf("about.update.failed", &[("e", err.clone())]);
                    hint = hint.tooltip(move |window, cx| {
                        let reason = reason.clone();
                        gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                            div()
                                .max_w(px(360.0))
                                .text_size(px(theme::scaled(11.0)))
                                .child(reason.clone())
                        })
                        .build(window, cx)
                    });
                }
                _ => {}
            }
            bar.push(hint.into_any_element());
        }
        bar.push(
            div()
                .id("btn-update")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(2.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child(
                    svg()
                        .path("icons/cloud-download.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(if matches!(self.update_state, UpdateState::Available(_)) {
                            theme::hex(pal.success)
                        } else {
                            theme::hex(pal.text2)
                        }),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("title.update.tip"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, _w, cx| v.check_update_from_bar(cx)))
                .into_any_element(),
        );
        bar.push(
            div()
                .id("btn-timeline")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(2.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill)))
                .child(
                    svg()
                        .path("icons/git-merge.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(theme::hex(pal.text2)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("timeline.new.hint"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.add_timeline_tab(window, cx)))
                .into_any_element(),
        );
        bar.push(
            div()
                .id("btn-settings")
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .mr(px(8.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(
                    svg()
                        .path("icons/settings.svg")
                        .w(px(15.0))
                        .h(px(15.0))
                        .text_color(theme::hex(pal.text2)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("shortcut.open_settings"))
                    })
                    .build(window, cx)
                })
                .on_mouse_down(MouseButton::Left, |_e, w, _cx| keep_titlebar_click(w))
                .occlude()
                .on_click(cx.listener(|v, _e, window, cx| v.open_settings_tab(None, window, cx)))
                .into_any_element(),
        );

        // —— 工具栏:检索 + 级别 chips + 分析配置 + 自动换行 + 动作(图标化) ——
        // 级别芯片三档:完整(INFO · 12)→ 首字母 + 计数(I · 12)→ 仅首字母(I)。
        // 按各级真实字号实测宽度,窗口装不下就降一档,保证工具栏不溢出被裁切
        let chip_style = {
            let ts = window.text_system().clone();
            let font = gpui_kit::font(ui_font.clone());
            // 按指定字号量一段文字(字号必须与渲染处一致,否则宽度会算偏)
            let w_at = move |t: &str, size: f32| -> f32 {
                if t.is_empty() {
                    return 0.0;
                }
                let run = TextRun {
                    len: t.len(),
                    font: font.clone(),
                    color: gpui_kit::transparent_black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(ts.layout_line(t, px(size), &[run], None).width)
            };
            let chip_size = theme::scaled(11.0);
            let btn_size = theme::scaled(12.0);
            // 七个芯片的总宽(文字 + 左右内边距 + 芯片间距):完整档 px(8)、其余档 px(5);
            // 仅首字母档是兜底,不需要再量宽度
            let (mut full_w, mut short_w) = (0.0f32, 0.0f32);
            for i in 0..LEVEL_COUNT {
                let head: String = names[i]
                    .chars()
                    .next()
                    .map(|c| c.to_string())
                    .unwrap_or_default();
                full_w += w_at(&format!("{} · {}", names[i], counts[i]), chip_size) + 16.0 + 4.0;
                short_w += w_at(&format!("{head} · {}", counts[i]), chip_size) + 10.0 + 4.0;
            }
            // 匹配翻页(▲▼)只在「高亮模式且命中非空」时出现
            let nav_w = if !filter_mode && matched_n > 0 {
                w_at("▲", chip_size)
                    + w_at("▼", chip_size)
                    + 2.0 * 12.0
                    + 2.0
                    + if is_timeline {
                        w_at(i18n::t("search.group"), chip_size) + 14.0
                    } else {
                        0.0
                    }
            } else {
                0.0
            };
            // 其余控件:检索框 240 + 正则/大小写 + 高亮|过滤 + 匹配翻页 + 配置(图标/计数/箭头)
            // + 换行 + 四个动作图标 + 工具栏间距 + 左右内边距 + 安全余量
            let others = 240.0
                + w_at(".*", btn_size) + 16.0
                + w_at("Aa", btn_size) + 16.0
                + w_at(i18n::t("search.highlight"), btn_size) + 20.0
                + w_at(i18n::t("search.filter"), btn_size) + 20.0
                + nav_w
                + 5.0 + 14.0 + 3.0
                + w_at(&format!("{cfg_on}/{cfg_total}"), theme::scaled(10.5))
                + 3.0 + 9.0 + 5.0
                + w_at(i18n::t("wrap.label"), chip_size) + 16.0
                + 4.0 * 26.0 + 3.0 * 6.0
                + 7.0 * 6.0 + 20.0
                // 安全余量:估算与实际排版有几十像素出入(组件内边距/边框),留足避免裁字
                + 48.0;
            pick_chip_style(
                f32::from(window.viewport_size().width),
                others,
                full_w,
                short_w,
            )
        };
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

        // 加载/跳尾 banner(egui 版同):告知当前只加载了头部,或已跳到末尾
        let banner_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.primary))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(label)
        };
        let banner: Option<AnyElement> = if let Some((loaded, total)) = loading {
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(4.0))
                    .bg(theme::hex(pal.bg_bar))
                    .border_b_1()
                    .border_color(theme::hex(pal.split))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::tf(
                        "status.head_loaded",
                        &[("loaded", fmt_mb(loaded)), ("total", fmt_mb(total))],
                    ))
                    .child(
                        banner_btn("ban-all", i18n::t("toolbar.load_all"))
                            .on_click(cx.listener(|v, _e, _w, _cx| v.load_all())),
                    )
                    .child(
                        banner_btn("ban-end", i18n::t("toolbar.jump_to_end"))
                            .on_click(cx.listener(|v, _e, _w, _cx| v.jump_to_end())),
                    )
                    .into_any_element(),
            )
        } else if let Some((off, total)) = tail_banner {
            Some(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(4.0))
                    .bg(theme::hex(pal.bg_bar))
                    .border_b_1()
                    .border_color(theme::hex(pal.split))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::tf(
                        "status.jumped_end",
                        &[("off", off.to_string()), ("total", total.to_string())],
                    ))
                    .child(
                        banner_btn("ban-head", i18n::t("toolbar.load_from_start"))
                            .on_click(cx.listener(|v, _e, _w, _cx| v.load_all())),
                    )
                    .child(
                        banner_btn("ban-x", "✕")
                            .on_click(cx.listener(|v, _e, _w, cx| v.dismiss_tail_banner(cx))),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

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
        if let Some(t) = cur {
            segs.push((
                i18n::tn(t.view.len() as u64, "status.rows"),
                theme::hex(pal.text2),
            ));
            if t.store.dropped > 0 {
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
            .children(enc_el)
            .children(loc_el);
        // CSV/TSV 标签页:状态栏换成行 / 列计数、选区、分隔符、编码与告警
        let status_bar: AnyElement = if is_csv {
            self.render_csv_status(pal, cx)
        } else {
            status_bar.into_any_element()
        };

        // —— 日志区(虚拟列表;跟随/解除跟随由 poll 中的贴底判定统一处理) ——
        let entity = cx.entity();
        let sizes = self.row_sizes(window, &mono_font);
        let log_list = v_virtual_list(entity, "log-list", sizes, |this, range, _window, cx| {
            this.render_rows(range, cx)
        })
        .track_scroll(&self.list);
        // 表格视图:表头固定在虚拟列表上方(列宽与行渲染共用同一份)
        let header_el = self.render_table_header(pal, cx);
        let log_area = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .children(header_el)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .relative()
                    .overflow_hidden()
                    .child(log_list)
                    .child(Scrollbar::vertical(&self.list)),
            );
        // 未跟随时的"新行"提示浮标
        let log_area = if has_tabs && !follow && pending_new > 0 {
            log_area.child(
                div()
                    .absolute()
                    .bottom(px(10.0))
                    .right(px(14.0))
                    .id("pending-new")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.primary))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.on_primary))
                    .child(i18n::tn(pending_new as u64, "banner.new_lines"))
                    .on_click(cx.listener(|v, _e, _w, _cx| v.jump_to_end())),
            )
        } else {
            log_area
        };
        // 编辑态用多行编辑器替掉只读列表
        // CSV/TSV 标签页:内容区是表格网格或代码面板(不经日志虚拟列表)
        let content_area: AnyElement = if is_csv {
            self.render_csv_pane(window, cx)
                .unwrap_or_else(|| div().into_any_element())
        } else {
            match md_preview {
                Some(e) => e,
                None => match code_editor {
                    Some(e) => e,
                    None => log_area.into_any_element(),
                },
            }
        };

        // 时间线来源条:放在日志区上方,先于 body 构建(渲染需要 &mut cx)
        let member_bar: Option<AnyElement> = if is_timeline && !tl_empty {
            Some(self.render_timeline_bar(ti, pal, cx))
        } else {
            None
        };

        // —— 主体 ——
        let body = if has_tabs {
            if is_settings {
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(self.render_settings_panel(cx))
            } else if is_welcome {
                // 空白标签页:整块内容为「打开日志源」欢迎页
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .child(self.render_welcome(ti, cx))
            } else if tl_empty {
                // 时间线还没有来源:整块内容为添加引导
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .child(self.render_timeline_empty(ti, cx))
            } else {
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .children(member_bar)
                    .child(toolbar)
                    .children(banner)
                    .child(content_area)
                    .child(status_bar)
            }
        } else {
            // 兜底:正常流程下关闭最后页会自动补空白页,这里不应出现可交互内容
            div().flex_1().min_h(px(0.0))
        };

        // —— 鼠标上方的短提示(已复制等):按文案实测宽度居中在鼠标上方 ——
        let toast_el: Option<AnyElement> = self.toast.as_ref().map(|t| {
            let size = px(theme::scaled(11.5));
            let text_w = {
                let run = TextRun {
                    len: t.text.len(),
                    font: gpui_kit::font(ui_font.clone()),
                    color: gpui_kit::transparent_black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .layout_line(&t.text, size, &[run], None)
                    .width
            };
            let w = text_w + px(20.0);
            let h = px(24.0);
            let vp = window.viewport_size();
            // 居中对齐鼠标,超出窗口时收回边界
            let left = (t.at.x - w * 0.5).clamp(px(4.0), (vp.width - w - px(4.0)).max(px(4.0)));
            let top =
                (t.at.y - h - px(12.0)).clamp(px(4.0), (vp.height - h - px(4.0)).max(px(4.0)));
            // 成功色实底:暗色主题的 success 偏亮,配深色字;亮色主题反之配白字
            let (toast_bg, toast_fg) = if light {
                (theme::hex(pal.success), theme::hex(pal.on_primary))
            } else {
                (theme::hex(pal.success), theme::hex(pal.bg_layout))
            };
            div()
                .absolute()
                .left(left)
                .top(top)
                .w(w)
                .h(h)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(toast_bg)
                .shadow_lg()
                .text_size(size)
                .text_color(toast_fg)
                .child(t.text.clone())
                .into_any_element()
        });

        div()
            .id("root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::hex(pal.bg_layout))
            .text_color(theme::hex(pal.text1))
            .text_size(px(theme::scaled(13.0)))
            .font_family(ui_font)
            // 根节点持有焦点:接收 ⌘T/⌘W/⌘K 等快捷键
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| v.handle_key(e, w, cx)))
            // 系统文件拖入:gpui 把外部拖拽包装为 ExternalPaths 的 drop 事件
            .on_drop(
                cx.listener(|v, paths: &ExternalPaths, _window, _cx| v.handle_file_drop(paths)),
            )
            .child(
                TitleBar::new().bg(theme::hex(pal.bg_bar)).child(
                    div()
                        .w_full()
                        .h_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .children(bar),
                ),
            )
            .child(body)
            .children(self.render_dialog(window, cx))
            .children(self.render_auth_dialog(cx))
            .children(self.render_jump_dialog(cx))
            .children(self.render_config_menu(cx))
            .children(self.render_encoding_menu(window, cx))
            .children(self.render_col_menu(pal, cx))
            .children(self.render_col_vis_menu(pal, cx))
            .children(self.render_col_resize_overlay(pal, cx))
            // CSV:分隔符 / 表头 / 列显隐下拉与列宽拖拽浮层
            .children(self.render_csv_menus(window, cx))
            .children(self.render_csv_resize_overlay(cx))
            // 复制等操作的短提示:贴着鼠标位置上方出现
            .children(toast_el)
            // 选区层放在内容之后,才能在行底色之上画出选中高亮
            .child(gpui_kit::base::TextSelectionLayer)
    }
}
