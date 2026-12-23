// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! [0]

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
            pending_goto_jump: None,
            row_flash: None,
            flash_gen: 0,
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
}
