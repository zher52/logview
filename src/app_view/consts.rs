// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 布局/配置常量与静态变量

use super::*;

/// 设置页分类数(外观 / 日志 / 分析配置 / 连接 / 快捷键 / 关于)
/// 新增分类时:同步更新 page_titles、page_descs、侧栏导航与 groups_all 的页码
pub(super) const SETTINGS_PAGE_COUNT: usize = 8;
/// 设置页「命令预设」页码(选择器底部的「管理预设」入口跳这里)
pub(super) const SETTINGS_PRESET_PAGE: usize = 4;
/// 预设选择器列表高度上限:超出后在列表内滚动,对话框不被撑高
pub(super) const PRESET_PICKER_MAX_H: f32 = 300.0;
/// 项目坐标:发布仓库、「关于」页链接与检查更新的唯一来源
pub(super) const REPO_URL: &str = "https://github.com/zher52/logview";
pub(super) const RELEASES_API: &str = "https://api.github.com/repos/zher52/logview/releases/latest";
/// 主视图句柄:菜单在应用层派发,通过它把命令转交给窗口
pub(super) static VIEW: std::sync::OnceLock<gpui_kit::WeakEntity<AppView>> =
    std::sync::OnceLock::new();
/// 系统送达的待打开文件(macOS openURLs 事件先入队,渲染帧取出打开)
///
/// gpui 的 `on_open_urls` 回调不带 App 句柄,不能直接更新视图;
/// 冷启动时事件可能先于窗口创建到达,排队等首帧消费正好兜住这个时序。
#[cfg(target_os = "macos")]
pub(super) static PENDING_OPENS: std::sync::Mutex<Vec<std::path::PathBuf>> =
    std::sync::Mutex::new(Vec::new());
/// 候选值面板最多一次选多少个来源(再多就要求用户缩小通配范围)
pub(super) const SUGGEST_MAX: usize = 8;
/// 配置变更后每帧重判定的行数
pub(super) const RELEVEL_CHUNK: usize = 100_000;
/// 每帧最多测量多少行自动换行高度
pub(super) const MEASURE_CHUNK: usize = 800;
/// 「显示时间戳」列宽(px):13pt 等宽下 "HH:MM:SS.mmm" 留足余量
pub(super) const TS_W: f32 = 100.0;
/// 时间线:行首来源色标列宽
pub(super) const SRC_W: f32 = 26.0;
/// 折叠图标列宽(px):开启「跟随上一条级别」时所有行统一预留,避免文本左右跳
pub(super) const FOLD_W: f32 = 16.0;
/// 表格视图:行号列默认宽
pub(super) const LINE_W: f32 = 52.0;
/// 表格视图:级别徽标列默认宽
pub(super) const LEVEL_W: f32 = 46.0;
/// 表格视图:扩展列默认宽
pub(super) const EXT_W: f32 = 120.0;
/// 设置页命令预设表:第一列(预设命令)宽度(px),各行左对齐成列
pub(super) const PRESET_COL1_W: f32 = 260.0;
/// 设置页命令预设表:第三列(操作)宽度(px),容纳收藏/禁用/复制或编辑/删除
pub(super) const PRESET_ACT_W: f32 = 120.0;
/// 修饰键键名(单独按下时不应生成组合)
pub(super) const MODIFIER_KEYS: [&str; 9] = [
    "shift", "control", "ctrl", "alt", "option", "platform", "cmd", "meta", "fn",
];
