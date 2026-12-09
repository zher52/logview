// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! lifecycle 相关

use super::*;

impl AppView {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        paths: Vec<std::path::PathBuf>,
        settings: Settings,
    ) -> Self {
        let _ = VIEW.set(cx.entity().downgrade());
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("search.placeholder")));

        // 字号来自设置:必须在首帧渲染前写入主题运行时值
        theme::set_font_sizes(settings.ui_font_size, settings.log_font_size);
        // 本机命令的附加查找目录:worker 首次解析命令前生效
        crate::program::set_extra_dirs(&settings.command_path_dirs);
        // 启动期凭据迁移的提示(设置文件不持久化该字段)
        let cred_notice = settings.cred_notice.clone();
        let engines = SharedEngines::new(&settings);

        let mut view = Self {
            tabs: Vec::new(),
            active: 0,
            tab_pick: Vec::new(),
            settings,
            next_tab_id: 1,
            search_input: search_input.clone(),
            list: VirtualListScrollHandle::new(),
            rows_cache: RowsCache::new(),
            suppress_follow_until: None,
            off_bottom_frames: 0,
            dialog: Dialog::None,
            settings_panel: None,
            pending_menu: None,
            config_menu: None,
            encoding_menu: None,
            col_menu: None,
            col_vis_menu: None,
            col_resize: None,
            csv_resize: None,
            csv_ui: HashMap::new(),
            col_menu_input: None,
            col_menu_values: None,
            col_menu_values_input: None,
            col_menu_scroll: ScrollHandle::new(),
            settings_rev: 0,
            engines,
            cred_notice,
            recents_confirm: false,
            confirm_overwrite: false,
            csv_close_ask: None,
            save_scheduled: false,
            debounce_gen: 0,
            pending_commits: Vec::new(),
            auth_retry: None,
            host_key_queue: Vec::new(),
            auth_queue: Vec::new(),
            auth_dialog: None,
            focus_handle: cx.focus_handle(),
            csv_tab_interceptor: None,
            toast: None,
            update_state: UpdateState::Idle,
            update_rx: None,
            bar_update: None,
        };

        for p in paths {
            if let Some(s) = p.to_str() {
                view.open_local(s.to_string());
            }
        }

        // 无 CLI 参数时默认打开一个空白标签页(VS Code 式欢迎页)
        if view.tabs.is_empty() {
            view.add_blank_tab(window, cx);
        }

        // 卡顿诊断(可选):LOGVIEW_DIAG=1 时把主线程超过 200ms 的停顿追加到 stall.log
        if std::env::var("LOGVIEW_DIAG").is_ok() {
            let path = dirs::config_dir().map(|d| d.join("logview").join("stall.log"));
            cx.spawn(async move |_this, cx| {
                let mut last = Instant::now();
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    let now = Instant::now();
                    let gap = now.duration_since(last);
                    if gap > Duration::from_millis(200) {
                        if let Some(path) = path.as_ref() {
                            use std::io::Write;
                            let stamp = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_millis())
                                .unwrap_or(0);
                            if let Ok(mut f) = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(path)
                            {
                                let _ = writeln!(f, "t={stamp} stall_ms={}", gap.as_millis());
                            }
                        }
                    }
                    last = now;
                }
            })
            .detach();
        }

        // 测试便利：LOGVIEW_PREVIEW_SETTINGS=1 启动即展开设置页
        if std::env::var("LOGVIEW_PREVIEW_SETTINGS").is_ok() {
            view.open_settings_tab(None, window, cx);
        }

        // 检索输入 → 当前标签查询(增量重编译 + 全量重建匹配集);Enter = 下一处
        cx.subscribe(
            &search_input,
            |view, _input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => view.apply_search(cx),
                InputEvent::PressEnter { .. } => view.jump_match(true, cx),
                _ => {}
            },
        )
        .detach();

        // 轮询 worker 消息:gpui 不会因 channel 有消息而出帧,定时唤起 update
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                this.update(cx, |v, cx| {
                    v.poll();
                    // 有消息或测量进度时需要重绘(gpui 不会因 channel 自动出帧)
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();

        // 根节点默认拿焦点,否则无输入框聚焦时快捷键收不到事件
        window.focus(&view.focus_handle, cx);

        // CSV 编辑态的 Tab/Shift+Tab:单元格输入框自身的 IndentInline 绑定会在
        // action 分发阶段吞掉 Tab(故 on_key_down 收不到),只能在窗口级 keystroke
        // 拦截器里、于 action 分发之前接管:提交当前格并横向移动到相邻单元格。
        view.csv_tab_interceptor = Some(cx.intercept_keystrokes(|ev, window, cx| {
            if ev.keystroke.key != "tab" {
                return;
            }
            let shift = ev.keystroke.modifiers.shift;
            let Some(view) = VIEW.get().and_then(|w| w.upgrade()) else {
                return;
            };
            if view.update(cx, |v, vcx| v.csv_intercept_tab(shift, window, vcx)) {
                cx.stop_propagation();
            }
        }));

        view
    }
    // ---- 标签管理 ----

    pub(super) fn open_local(&mut self, path: String) {
        self.open_source(SourceParams::Local { path }, false);
    }
    /// 新建空白标签页:内嵌「打开日志源」表单,不启动 worker
    ///
    /// 每次点击都新建:旧实现遇到已存在的空白页会静默切过去,而当前就在空白页时
    /// `switch_tab` 因 `i == active` 直接返回,表现为「点 + 没有反应」
    /// (Windows 上从开始菜单启动即空白页,最容易碰到)。
    pub(super) fn add_blank_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 欢迎页只保留一个:已有欢迎页时切过去,不再重复创建
        if let Some(i) = self.tabs.iter().position(|t| t.welcome) {
            self.dialog = Dialog::None;
            if i == self.active {
                // 已在欢迎页:切换没有视觉变化,给一次轻提示,避免被当成点击失效
                self.show_toast(i18n::t("tab.blank.exists"), window.mouse_position(), cx);
            } else {
                self.switch_tab(i, window, cx);
            }
            return;
        }
        let mut t = Tab::blank(&self.settings, self.settings_rev, &mut self.engines);
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.dialog = Dialog::None;
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }
    /// 把空白标签页 ti 替换为已加载的日志标签页(保留 tab id)
    pub(super) fn open_in_tab(&mut self, ti: usize, params: SourceParams, remember: bool) {
        if ti >= self.tabs.len() {
            return;
        }
        // 时间线标签:打开动作变成「追加一个来源」;代码/CSV 文件不适合按时间合并,退回新标签页
        if self.tabs[ti].timeline.is_some() {
            let is_code = matches!(&params, SourceParams::Local { path }
                if kind_for_path(path) != DocKind::Log);
            if is_code {
                self.open_source(params, remember);
            } else {
                let mut params = params;
                if let Some(msg) = self.fill_from_keyring(&mut params) {
                    self.cred_notice = Some(msg);
                }
                self.add_timeline_member(ti, params.clone(), None);
                self.record_recent_opt(params, remember);
                self.dialog = Dialog::None;
            }
            return;
        }
        let id = self.tabs[ti].id;
        // CSV/TSV 与代码/配置文件:直接用对应的文档视图替换空白标签
        if let SourceParams::Local { path } = &params {
            if let Some(mut t) =
                document_tab_for_path(&self.settings, path, self.settings_rev, &mut self.engines)
            {
                t.id = id;
                self.tabs[ti] = t;
                self.active = ti;
                // 复用同一标签承载新文档:旧文档的 CSV 渲染态(选区/滚动/列宽缓存)作废
                self.csv_ui.remove(&id);
                self.rows_cache.invalidate();
                self.dialog = Dialog::None;
                self.record_recent_opt(params, remember);
                return;
            }
        }
        let mut t = Tab::open(
            &self.settings,
            params.clone(),
            self.settings_rev,
            &mut self.engines,
        );
        t.id = id;
        self.tabs[ti] = t;
        self.active = ti;
        self.rows_cache.invalidate();
        self.record_recent_opt(params, remember);
    }
    pub(super) fn switch_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.active = i;
        // 普通点击切换标签时收起多选,避免残留选择造成误解
        self.tab_pick.clear();
        self.rows_cache.invalidate(); // 强制重建行尺寸
        let q = self.tabs[i].query.clone();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
    }
    pub(super) fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        // CSV 文档有未保存修改时先征求「保存 / 放弃 / 取消」,避免直接丢改动
        if let Some(id) = self.tabs.get(i).map(|t| t.id) {
            let dirty = self
                .tabs
                .get(i)
                .is_some_and(|t| t.is_csv() && t.csv_doc().is_some_and(|d| d.dirty));
            if dirty && self.csv_close_ask != Some(id) {
                self.active = i;
                self.csv_close_ask = Some(id);
                cx.notify();
                return;
            }
        }
        self.csv_close_ask = None;
        let was_settings = self.tabs.get(i).is_some_and(|t| t.settings);
        let closed_id = self.tabs.get(i).map(|t| t.id);
        if let Some(t) = self.tabs.get(i) {
            let _ = t.cmd_tx.send(Cmd::Stop);
        }
        self.tabs.remove(i);
        if let Some(id) = closed_id {
            // 关闭标签页时丢弃它的待确认主机,并关闭对应弹窗
            self.host_key_queue.retain(|(t, _)| *t != id);
            // CSV 渲染态按标签 id 挂在 AppView 上,标签关闭后一并释放
            self.csv_ui.remove(&id);
            self.tab_pick.retain(|t| *t != id);
            if let Dialog::HostKey(f) = &self.dialog {
                if f.tab == id {
                    self.dialog = Dialog::None;
                    self.show_next_host_key();
                }
            }
        }
        if was_settings {
            // 关闭设置页:面板状态释放(改动已实时写入设置)
            self.settings_panel = None;
        }
        // 关闭最后一个标签页后自动补一个空白标签页,不再显示空状态页
        if self.tabs.is_empty() {
            self.active = 0;
            self.add_blank_tab(window, cx);
            return;
        }
        if i < self.active {
            self.active -= 1;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len().saturating_sub(1);
        }
        let q = self
            .tabs
            .get(self.active)
            .map(|t| t.query.clone())
            .unwrap_or_default();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
    }
    /// 关闭其他标签页(保留第 keep 个)
    pub(super) fn close_other_tabs(
        &mut self,
        keep: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(keep_id) = self.tabs.get(keep).map(|t| t.id) else {
            return;
        };
        let mut i = self.tabs.len();
        while i > 0 {
            i -= 1;
            if self.tabs.get(i).map(|t| t.id) != Some(keep_id) {
                self.close_tab(i, window, cx);
            }
        }
    }
    pub(super) fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub(super) fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }
    /// 界面字体族:设置为空时跟随主题内置 UI 字体
    pub(super) fn ui_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.ui_font_family.trim();
        if f.is_empty() {
            cx.theme().font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }
    /// 日志字体族:设置为空时跟随主题内置等宽字体
    pub(super) fn log_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.log_font_family.trim();
        if f.is_empty() {
            cx.theme().mono_font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }
    // ---- 打开文件 ----

    /// 空白标签页的「浏览…」:选一个本地文件后直接在该标签页打开
    pub(super) fn welcome_browse(&mut self, ti: usize, cx: &mut Context<Self>) {
        let id = self.tabs.get(ti).map(|t| t.id);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let path = paths
                    .into_iter()
                    .find(|p| p.is_file())
                    .and_then(|p| p.to_str().map(str::to_string));
                if let Some(path) = path {
                    this.update(cx, |v, _cx| {
                        // 标签页可能已被关闭:按 id 找回,找不到就新开一个
                        let target =
                            id.and_then(|id| v.tabs.iter().position(|t| t.id == id && t.welcome));
                        let params = SourceParams::Local { path };
                        if let Some(ti) = target {
                            v.open_in_tab(ti, params, false);
                        } else {
                            v.open_source(params, false);
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();
    }
    // ---- 对话框管理 ----

    pub(super) fn close_dialog(&mut self) {
        self.dialog = Dialog::None;
    }
}
