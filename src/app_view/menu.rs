// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! macOS 菜单安装与派发

use super::*;

/// 菜单栏动作(macOS):关于 / 设置 / 帮助 / 退出
#[derive(Clone, PartialEq, Default, Debug, gpui_kit::Action)]
#[action(namespace = logview)]
pub struct MenuAbout;
#[derive(Clone, PartialEq, Default, Debug, gpui_kit::Action)]
#[action(namespace = logview)]
pub struct MenuSettings;
#[derive(Clone, PartialEq, Default, Debug, gpui_kit::Action)]
#[action(namespace = logview)]
pub struct MenuHelp;
#[derive(Clone, PartialEq, Default, Debug, gpui_kit::Action)]
#[action(namespace = logview)]
pub struct MenuQuit;
/// 右键菜单「跳转到行」
#[derive(Clone, PartialEq, Default, Debug, gpui_kit::Action)]
#[action(namespace = logview)]
pub struct MenuGotoLine;
/// 菜单动作落到的界面命令(渲染时再执行,需要 Window)
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuCmd {
    About,
    Settings,
    Help,
}
/// 注册系统级「打开文件」处理:macOS Finder「打开方式」/双击关联文件时,
/// LaunchServices 以 `application:openURLs:` 事件送达 `file://` URL;裸路径也兼容
///
/// 回调挂在 `Application` 构建器上(gpui 把它从 `App` 挪到了构建器),
/// 必须在 `.run()` 前注册,否则送达的文件被静默丢弃。
#[cfg(target_os = "macos")]
pub fn install_open_file_handler(app: &gpui_kit::Application) {
    app.on_open_urls(|urls| {
        let paths: Vec<std::path::PathBuf> =
            urls.iter().filter_map(|s| file_url_to_path(s)).collect();
        if paths.is_empty() {
            return;
        }
        if let Ok(mut q) = PENDING_OPENS.lock() {
            q.extend(paths);
        }
        // 渲染帧 drain 时会打开;这里无法拿 App 句柄通知,靠每帧轮询兜底
    });
}
/// `file://` URL(或裸路径)→ 本地文件路径;非 file 协议/目录/不存在返回 None
#[cfg(target_os = "macos")]
pub(super) fn file_url_to_path(s: &str) -> Option<std::path::PathBuf> {
    let rest = match s.strip_prefix("file://") {
        // 去掉主机段(file://localhost/...);其他主机名指向远端,不处理
        Some(rest) => rest.strip_prefix("localhost/").unwrap_or(rest),
        None => s, // 裸路径:平台差异兜底
    };
    if rest.is_empty() || !rest.starts_with('/') {
        return None;
    }
    let decoded = crate::code::percent_decode(rest);
    let p = std::path::PathBuf::from(decoded);
    p.is_file().then_some(p)
}
/// 取走排队的系统打开文件(渲染帧调用)
#[cfg(target_os = "macos")]
pub(super) fn take_pending_opens() -> Vec<std::path::PathBuf> {
    PENDING_OPENS
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}
/// 安装应用菜单栏(macOS 的「关于 / 设置 / 退出 / 帮助」入口)
pub fn install_menus(cx: &mut gpui_kit::App) {
    use gpui_kit::{Menu, MenuItem};

    cx.on_action(|_: &MenuQuit, cx: &mut gpui_kit::App| cx.quit());
    // 主菜单由本应用整体替换，系统默认的「退出 ⌘Q」不再存在，必须自己绑定；
    // 菜单快捷键按 keymap 生成，所以要在 set_menus 之前注册。
    // 注意 ⌘W 是应用内的「关闭标签页」，不要再绑定到关窗口。
    #[cfg(target_os = "macos")]
    cx.bind_keys([gpui_kit::KeyBinding::new("cmd-q", MenuQuit, None)]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([gpui_kit::KeyBinding::new("ctrl-q", MenuQuit, None)]);
    cx.on_action(|_: &MenuAbout, cx: &mut gpui_kit::App| dispatch_menu(MenuCmd::About, cx));
    cx.on_action(|_: &MenuSettings, cx: &mut gpui_kit::App| dispatch_menu(MenuCmd::Settings, cx));
    cx.on_action(|_: &MenuHelp, cx: &mut gpui_kit::App| dispatch_menu(MenuCmd::Help, cx));

    cx.set_menus(vec![
        Menu::new(i18n::t("app.name")).items(vec![
            MenuItem::action(i18n::t("menu.about"), MenuAbout),
            MenuItem::separator(),
            MenuItem::action(i18n::t("menu.settings"), MenuSettings),
            MenuItem::separator(),
            MenuItem::action(i18n::t("menu.quit"), MenuQuit),
        ]),
        Menu::new(i18n::t("menu.help")).items(vec![MenuItem::action(
            i18n::t("menu.help.shortcuts"),
            MenuHelp,
        )]),
    ]);
}
/// 菜单项 → 主视图命令(需要 Window 的动作留到渲染时执行)
pub(super) fn dispatch_menu(cmd: MenuCmd, cx: &mut gpui_kit::App) {
    if let Some(v) = VIEW.get().and_then(|w| w.upgrade()) {
        v.update(cx, |v, cx| {
            v.pending_menu = Some(cmd);
            cx.notify();
        });
    }
}
