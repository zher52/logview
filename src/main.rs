// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! 日志查看器入口:解析 CLI 参数,创建主窗口(融合标题栏),交给 AppView 渲染

mod ansi;
mod app_view;
mod assets;
mod code;
mod code_input;
mod columns;
mod command;
mod csv;
mod encoding;
mod i18n;
mod level;
mod lines;
mod links;
mod program;
mod search;
mod secrets;
mod session;
mod source;
mod ssh_config;
mod ssrf;
mod store;
mod tail;
mod theme;
mod timestamps;
#[cfg(target_os = "windows")]
mod win_resize;

use app_view::AppView;
use gpui_kit::{px, size, AppContext as _, WindowBounds, WindowOptions};

/// 全局分配器:突发分配后更快把空闲页还给系统(见 Cargo.toml 依赖说明)
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Linux 窗口图标:X11 通过 `_NET_WM_ICON` 显示任务栏/标题栏图标;
/// Wayland 没有逐窗口图标,由 `app_id` 与桌面条目里的 Icon= 匹配。
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let png = include_bytes!("../assets/linux/logview.png");
    Some(std::sync::Arc::new(
        image::load_from_memory(png).ok()?.to_rgba8(),
    ))
}

/// 初始窗口尺寸(逻辑像素):沿用 gpui 的默认 1536×864,不随需求改动
const DEFAULT_WINDOW_WIDTH: f32 = 1536.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 864.0;
/// 初始窗口宽/高最多占当前显示器宽/高的比例
const MAX_INITIAL_SCREEN_RATIO: f32 = 0.75;

/// 计算初始窗口尺寸:保持默认 1536×864,但不超过屏幕宽/高的 75%。
/// 小屏(如 1280×720)上按比例收缩,避免窗口超出屏幕。
fn initial_window_size(screen: (f32, f32)) -> (f32, f32) {
    (
        DEFAULT_WINDOW_WIDTH.min(screen.0 * MAX_INITIAL_SCREEN_RATIO),
        DEFAULT_WINDOW_HEIGHT.min(screen.1 * MAX_INITIAL_SCREEN_RATIO),
    )
}

/// 应用展示名(Bundle / 菜单栏 / 窗口标题 / 任务栏一致使用)
fn main() {
    let paths: Vec<std::path::PathBuf> = std::env::args()
        .skip(1)
        .filter(|p| std::path::Path::new(p).is_file())
        .map(std::path::PathBuf::from)
        .collect();

    // macOS 上 gpui 默认「关最后一个窗口不退应用」；本应用是单窗口工具，
    // 关闭主窗口即视为退出，否则进程会带着 worker/会话驻留 Dock。
    let app = gpui_kit::application().with_quit_mode(gpui_kit::QuitMode::LastWindowClosed);
    // macOS「打开方式」/双击关联文件:openURLs 事件必须在 .run() 前接管,
    // 否则送达的文件会被静默丢弃(回调在事件循环期才触发,晚于窗口创建)
    #[cfg(target_os = "macos")]
    app_view::install_open_file_handler(&app);
    app.with_assets(assets::AppAssets)
        .run(move |cx: &mut gpui_kit::App| {
            gpui_kit::init(cx);
            // 围栏代码块着色:给 base 的 Text View 注入全局 highlighter
            code::install_code_block_highlighter(cx);
            cx.activate(true);

            let settings = store::load();
            // 清理上次异常退出残留的命令输出缓存(正常退出由 worker 删除)
            tail::cleanup_stale_spools();
            // 界面语言:组件库文案与自绘文案共用同一设置
            i18n::set(i18n::Lang::from_code(&settings.language));
            gpui_kit::component::set_locale(i18n::lang().locale());
            // 窗口标题(任务栏 / Mission Control / 窗口菜单):不设置时为空
            let mut titlebar = gpui_kit::component::TitleBar::title_bar_options();
            titlebar.title = Some(crate::i18n::t("app.name").into());
            // 初始窗口:默认尺寸,但不超过主显示器宽/高的 75%,居中打开
            let display = cx.primary_display();
            let screen = display
                .as_ref()
                .map(|display| {
                    let bounds = display.bounds().size;
                    (f32::from(bounds.width), f32::from(bounds.height))
                })
                .unwrap_or((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT));
            let (width, height) = initial_window_size(screen);
            let options = WindowOptions {
                // 仅限制打开时的初始尺寸;最小尺寸与缩放行为保持不变
                window_bounds: display
                    .map(|_| WindowBounds::centered(None, size(px(width), px(height)), cx)),
                window_min_size: Some(size(px(960.0), px(600.0))),
                titlebar: Some(titlebar),
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                app_id: Some("logview".to_string()),
                #[cfg(any(target_os = "linux", target_os = "freebsd"))]
                icon: window_icon(),
                ..gpui_kit::component::TitleBar::window_options()
            };

            let open = gpui_kit::open_window(options, cx, |window, cx| {
                // Windows 自绘标题栏下 gpui 只补了上边的缩放命中带，
                // 左右/下边需要在这里补回（见 win_resize.rs）。
                #[cfg(target_os = "windows")]
                win_resize::install(window);
                cx.new(|cx| AppView::new(window, cx, paths, settings))
            });
            // 0.13 起窗口异步打开：后台收口结果，失败时打印并退出，
            // 单窗口应用不能留下无窗口的空进程。
            cx.spawn(async move |cx| {
                if let Err(err) = open.await {
                    eprintln!("打开主窗口失败: {err}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();

            // 亮/暗跟随系统
            gpui_kit::component::Theme::sync_system_appearance(None, cx);

            // macOS 菜单栏:关于 / 设置 / 帮助 / 退出
            app_view::install_menus(cx);

            // 可选调试检查器:必须放在其余初始化与渲染器注册之后
            #[cfg(feature = "devtools")]
            gpui_devtools::init(cx);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_default_on_large_screen() {
        assert_eq!(initial_window_size((2560.0, 1440.0)), (1536.0, 864.0));
    }

    #[test]
    fn caps_to_75_percent_on_small_screen() {
        assert_eq!(initial_window_size((1280.0, 720.0)), (960.0, 540.0));
    }

    #[test]
    fn caps_width_and_height_independently() {
        // 宽屏但矮屏:只压缩高度
        assert_eq!(initial_window_size((5120.0, 800.0)), (1536.0, 600.0));
        // 窄屏但高屏:只压缩宽度
        assert_eq!(initial_window_size((1000.0, 2000.0)), (750.0, 864.0));
    }
}
