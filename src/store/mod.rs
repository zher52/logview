// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 设置持久化:级别配置、颜色、轮询参数、最近打开(与 UI 框架解耦,纯 hex 颜色)

use crate::command::{builtin_presets, CommandPreset};
use crate::i18n;
use crate::level::{builtin_configs, LevelConfig};
use crate::source::{SourceParams, SshAuth, SshProxy};
use crate::timestamps::{builtin_configs as builtin_ts_configs, TimestampConfig};
use serde::{Deserialize, Serialize};
#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    pub poll_ms: u64,
    pub max_lines: usize,
    /// 单标签字节预算(MB):纯文本累计超过后从头丢弃最旧行,宽行日志的内存上限
    #[serde(default = "default_max_mb")]
    pub max_mb: u64,
    pub initial_mb: u64,
    pub tail_mb: u64,
    pub show_line_numbers: bool,
    /// 日志行左侧显示时间戳(默认关闭);开启不影响采集,只影响展示
    #[serde(default)]
    pub show_timestamps: bool,
    /// 界面字号(pt);历史设置文件缺少该字段时取默认 13
    #[serde(default = "default_ui_font_size")]
    pub ui_font_size: f32,
    /// 日志字号(pt);日志行高按此换算
    #[serde(default = "default_log_font_size")]
    pub log_font_size: f32,
    /// 界面字体族(空 = 跟随系统 UI 字体)
    #[serde(default)]
    pub ui_font_family: String,
    /// 日志字体族(空 = 跟随系统等宽字体)
    #[serde(default)]
    pub log_font_family: String,
    /// 界面语言:"zh" / "en" / "ru"(默认中文)
    #[serde(default = "default_language")]
    pub language: String,
    /// 新标签页默认使用表格视图(工具栏可按标签切换回经典行式)
    #[serde(default = "default_true")]
    pub table_view: bool,
    /// 允许按锚点推算缺年/缺日期的时间戳(默认开启)。
    ///
    /// 开启:syslog 这类无年份的(`Aug 17 13:29:31`)按文件 mtime 或打开时刻补当年;
    /// 只有时刻的(`13:29:31`)按锚点补日期——否则这些日志在时间线上无从排序。
    /// 关闭:原文没有的就当没有,这些行时间列留空(避免把推算值误当真实时间)。
    /// 注意不含「无时间戳行继承上一条」(那是续行跟随,与本项无关)。
    #[serde(default = "default_true")]
    pub infer_dates: bool,
    /// 设置文件结构版本:用于一次性迁移(0 = 旧版文件)
    #[serde(default)]
    pub schema_version: u32,
    /// 日志行默认自动换行(新标签页的初始值;标签页内可单独切换)
    #[serde(default = "default_wrap")]
    pub wrap: bool,
    /// 无级别行跟随上一条已知级别(多行异常堆栈等);默认开启
    #[serde(default = "default_true")]
    pub follow_prev_level: bool,
    /// 多行记录初始折叠状态(仅在 `follow_prev_level` 开启时展示折叠图标);默认收起
    #[serde(default = "default_true")]
    pub fold_multiline: bool,
    /// 多行记录折叠前保留的行数(默认 3:>3 行时收起后续内容)
    #[serde(default = "default_fold_lines")]
    pub fold_lines: usize,
    #[serde(default)]
    pub colors: Vec<String>,
    #[serde(default)]
    pub colors_light: Vec<String>,
    #[serde(default)]
    pub highlight_dark: String,
    #[serde(default)]
    pub highlight_light: String,
    #[serde(default)]
    pub primary_color: String,
    #[serde(default = "builtin_configs")]
    pub configs: Vec<LevelConfig>,
    /// 时间格式配置(内置 + 自定义;合并视图的排序键来自这里)
    #[serde(default = "builtin_ts_configs")]
    pub ts_configs: Vec<TimestampConfig>,
    #[serde(default)]
    pub recents: Vec<Recent>,
    /// 设置页可增删改的 SSH 主机列表(主机输入框下拉的来源之一)
    #[serde(default)]
    pub ssh_hosts: Vec<SavedHost>,
    /// 最近打开最多保留条数(默认 50)
    #[serde(default = "default_recents_limit")]
    pub recents_limit: usize,
    /// 删除 URL 最近打开记录时是否同时清除系统钥匙串里的对应凭据(默认开启)
    #[serde(default = "default_true")]
    pub recents_purge_creds: bool,
    /// 命令预设(内置 + 用户自定义;升级时按 id 补齐缺失的内置项)
    #[serde(default = "builtin_presets")]
    pub command_presets: Vec<CommandPreset>,
    /// 本机命令的附加查找目录:按顺序先于进程 PATH 与登录 shell PATH
    #[serde(default)]
    pub command_path_dirs: Vec<String>,
    /// 自定义快捷键:动作 id → 规格(如 "secondary+shift+k");缺省 = 默认绑定
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// 表格视图列宽持久化:列 id → 宽度 px(内置列固定 id,扩展列用配置 id)
    #[serde(default)]
    pub table_col_widths: std::collections::BTreeMap<String, f32>,
    /// 全局扩展列配置库(标签页/命令预设按 id 引用)
    #[serde(default)]
    pub column_configs: Vec<crate::columns::ColumnConfig>,
    /// CSV/TSV 文档视图设置(分隔符/表头判定/字号/上限)
    #[serde(default)]
    pub csv: CsvSettings,
    /// 启动期凭据迁移提示(仅内存,不写入设置文件)
    #[serde(skip)]
    pub cred_notice: Option<String>,
}
/// CSV/TSV 文档视图设置
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct CsvSettings {
    /// 默认分隔符:`"auto"` 或 `comma`/`tab`/`semicolon`/`pipe`
    #[serde(default = "default_csv_delimiter")]
    pub delimiter: String,
    /// 表头策略:`"auto"` / `"always"` / `"never"`
    #[serde(default = "default_csv_header")]
    pub header: String,
    /// 表格字号(pt)
    #[serde(default = "default_log_font_size")]
    pub font_size: f32,
    /// 单元格自动换行(默认关闭:一行一记录,便于对照行号)
    #[serde(default)]
    pub wrap: bool,
    /// 显示行号列(默认开启)
    #[serde(default = "default_true")]
    pub show_row_numbers: bool,
    /// 自动加载的行数上限(超出后截断并转为只读)
    #[serde(default = "default_csv_max_rows")]
    pub max_rows: usize,
    /// 自动加载的字节上限(MB;超出后截断并转为只读)
    #[serde(default = "default_csv_max_mb")]
    pub max_mb: u64,
}
impl Default for CsvSettings {
    fn default() -> Self {
        CsvSettings {
            delimiter: default_csv_delimiter(),
            header: default_csv_header(),
            font_size: default_log_font_size(),
            wrap: false,
            show_row_numbers: true,
            max_rows: default_csv_max_rows(),
            max_mb: default_csv_max_mb(),
        }
    }
}
fn default_csv_delimiter() -> String {
    "auto".into()
}
fn default_csv_header() -> String {
    // 默认把首行当表头(与 Excel 打开 CSV 的直觉一致),可在设置里改为自动判断或不使用表头
    "always".into()
}
fn default_csv_max_rows() -> usize {
    crate::csv::DEFAULT_MAX_ROWS
}
fn default_csv_max_mb() -> u64 {
    64
}
fn default_recents_limit() -> usize {
    50
}
fn default_true() -> bool {
    true
}
fn default_wrap() -> bool {
    true
}
fn default_max_mb() -> u64 {
    128
}
fn default_fold_lines() -> usize {
    3
}
fn default_ui_font_size() -> f32 {
    13.0
}
fn default_language() -> String {
    "zh".into()
}
fn default_log_font_size() -> f32 {
    13.0
}
/// 可重绑定的快捷键动作:动作 id 与设置页展示文案(顺序即展示顺序)
pub const SHORTCUT_ACTIONS: [(&str, &str); 8] = [
    ("new_tab", "新建标签页"),
    ("close_tab", "关闭当前标签页"),
    ("find", "聚焦检索框"),
    ("clear", "清屏"),
    ("settings", "打开设置"),
    ("copy_row", "复制选中行"),
    ("save_code", "保存代码视图修改"),
    ("goto_line", "跳转到行"),
];
/// 动作的出厂快捷键规格;secondary = macOS 上 ⌘、其他平台 Ctrl
pub fn default_shortcut(action: &str) -> &'static str {
    match action {
        "new_tab" => "secondary+t",
        "close_tab" => "secondary+w",
        "find" => "secondary+f",
        "clear" => "secondary+k",
        "settings" => "secondary+,",
        "copy_row" => "secondary+c",
        "save_code" => "secondary+s",
        "goto_line" => "secondary+g",
        _ => "",
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Recent {
    pub label: String,
    pub params: SourceParams,
    /// 凭据是否已保存到系统钥匙串(旧设置文件缺省 false)
    #[serde(default)]
    pub remembered: bool,
}
/// 设置页「已保存的 SSH 主机」条目:只保存连接目标,不保存任何凭据
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedHost {
    /// 备注名(可空,用于区分同一主机的不同用途)
    #[serde(default)]
    pub name: String,
    pub host: String,
    #[serde(default = "default_ssh_port")]
    pub port: u16,
    pub user: String,
    /// 连接代理(从 ~/.ssh/config 的 ProxyJump/ProxyCommand 导入,或在设置页填写)
    #[serde(default)]
    pub proxy: SshProxy,
    /// 默认私钥路径(从 IdentityFile 导入);空 = 不指定
    #[serde(default)]
    pub identity_file: String,
}
fn default_ssh_port() -> u16 {
    22
}

mod persistence;
mod settings_impl;
#[cfg(test)]
mod tests;
pub(crate) use persistence::*;
