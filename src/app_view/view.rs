// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! view 相关

use super::*;

impl AppView {
    // ---- 主渲染 ----

    pub(super) fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.poll();
        self.apply_pending_goto(window, cx);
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
        let (code_bar, code_editor, md_preview) =
            code_view_parts(code_doc, ti, pal, ui_font.clone(), mono_font.clone(), cx);
        // —— CSV/TSV 文档视图:独立工具栏(内容区与状态栏在下方分派) ——
        let wrap_on = cur.is_some_and(|t| t.wrap);
        // 与渲染同一判定:代码/JSON 文本标签不显示表格切换
        let table_on = self.is_table_view();
        let cfg_on = cur.map_or(0, |t| t.enabled_count());
        let cfg_total = self.settings.configs.len();
        // 工具栏本体要 &mut self,放在 cur 借用结束之后构建
        let csv_bar: Option<AnyElement> = is_csv.then(|| self.render_csv_toolbar(window, cx));

        // —— 标签条 ——
        let bar = self.render_title_bar(&tabs_meta, pal, cx);
        // —— 工具栏:检索 + 级别 chips + 分析配置 + 自动换行 + 动作(图标化) ——
        let (toolbar, banner) = self.render_toolbar(
            is_csv,
            is_code,
            is_md,
            table_on,
            wrap_on,
            follow,
            filter_mode,
            regex_on,
            case_on,
            matched_n,
            loading,
            tail_banner,
            is_timeline,
            cfg_on,
            cfg_total,
            &names,
            counts,
            hidden,
            &lv,
            pal,
            ui_font.clone(),
            csv_bar,
            code_bar,
            window,
            cx,
        );
        // —— 状态栏 segments ——
        let status_bar = self.render_status_bar(
            is_csv,
            pal,
            ui_font.clone(),
            follow,
            paused,
            pending_new,
            filter_mode,
            matched_n,
            loading,
            no_follow,
            match_err.clone(),
            err_text,
            window,
            cx,
        );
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
            // ⌘C 先于 gpui-kit 基础根处理:日志视图按行语义复制选区,
            // 避免多行拖选拼出「时间碎片在前、一行散成多行」的文本(见 handle_copy_action)
            .on_action(
                cx.listener(|v, _: &gpui_kit::base::input::Copy, w, cx| {
                    v.handle_copy_action(w, cx)
                }),
            )
            .on_action(cx.listener(|v, _: &MenuGotoLine, w, cx| v.open_goto_dialog(w, cx)))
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
