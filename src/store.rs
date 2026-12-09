// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 设置持久化:级别配置、颜色、轮询参数、最近打开(与 UI 框架解耦,纯 hex 颜色)

use serde::{Deserialize, Serialize};

use crate::command::{builtin_presets, CommandPreset};
use crate::i18n;
use crate::level::{builtin_configs, LevelConfig};
use crate::source::{SourceParams, SshAuth, SshProxy};
use crate::timestamps::{builtin_configs as builtin_ts_configs, TimestampConfig};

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
pub const SHORTCUT_ACTIONS: [(&str, &str); 7] = [
    ("new_tab", "新建标签页"),
    ("close_tab", "关闭当前标签页"),
    ("find", "聚焦检索框"),
    ("clear", "清屏"),
    ("settings", "打开设置"),
    ("copy_row", "复制选中行"),
    ("save_code", "保存代码视图修改"),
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

impl Settings {
    /// 指定主题的级别颜色(hex,7 个,顺序 TRACE…FATAL/无级别)
    pub fn level_colors_hex(&self, light: bool) -> Vec<String> {
        let defaults: Vec<String> = if light {
            [
                "#8c8c8c", "#595959", "#52c41a", "#d48806", "#cf1322", "#cf1322", "#262626",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        } else {
            [
                "#75757e", "#8c8c8c", "#95de64", "#ffc53d", "#ff7875", "#ff7875", "#d9d9d9",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        };
        let src = if light {
            &self.colors_light
        } else {
            &self.colors
        };
        let mut out = defaults;
        for (i, item) in out.iter_mut().enumerate() {
            if let Some(s) = src.get(i) {
                if !s.is_empty() {
                    *item = s.clone();
                }
            }
        }
        out
    }

    /// 指定主题的搜索高亮底色(hex)
    pub fn highlight_hex(&self, light: bool) -> String {
        if light {
            self.highlight_light.clone()
        } else {
            self.highlight_dark.clone()
        }
    }

    /// 检索命中的文字色(与高亮底色配对,保证对比度)
    pub fn highlight_fg_hex(&self, light: bool) -> &'static str {
        if light {
            "#10233f"
        } else {
            "#ffffff"
        }
    }

    /// 动作当前生效的快捷键规格(用户未改过时取默认)
    pub fn shortcut(&self, action: &str) -> String {
        self.shortcuts
            .get(action)
            .cloned()
            .unwrap_or_else(|| default_shortcut(action).to_string())
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            poll_ms: 1000,
            max_lines: 200_000,
            max_mb: default_max_mb(),
            initial_mb: 4,
            tail_mb: 2,
            show_line_numbers: true,
            show_timestamps: false,
            ui_font_size: default_ui_font_size(),
            log_font_size: default_log_font_size(),
            ui_font_family: String::new(),
            log_font_family: String::new(),
            language: default_language(),
            table_view: true,
            infer_dates: true,
            schema_version: SCHEMA_VERSION,
            wrap: true,
            follow_prev_level: true,
            fold_multiline: true,
            fold_lines: default_fold_lines(),
            colors: [
                "#75757e", "#8c8c8c", "#95de64", "#ffc53d", "#ff7875", "#ff7875", "#d9d9d9",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            colors_light: [
                "#8c8c8c", "#595959", "#52c41a", "#d48806", "#cf1322", "#cf1322", "#262626",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            // 与级别色(灰/绿/玻珀/红)拉开色相:藕蓝底 + 白字加粗,暗色下对比充分
            highlight_dark: "#3b5bdb".to_string(),
            highlight_light: "#9db4ff".to_string(),
            primary_color: String::new(),
            configs: builtin_configs(),
            ts_configs: builtin_ts_configs(),
            recents: Vec::new(),
            ssh_hosts: Vec::new(),
            recents_limit: default_recents_limit(),
            recents_purge_creds: default_true(),
            command_presets: builtin_presets(),
            command_path_dirs: Vec::new(),
            shortcuts: Default::default(),
            table_col_widths: Default::default(),
            column_configs: crate::columns::builtin_configs(),
            csv: CsvSettings::default(),
            cred_notice: None,
        }
    }
}

/// 当前设置结构版本。1:logcat 从全局默认启用改为按来源条件启用
const SCHEMA_VERSION: u32 = 1;

fn config_path() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|d| d.join("logview").join("settings.json"))
}

pub fn load() -> Settings {
    let Some(p) = config_path() else {
        return Settings::default();
    };
    let mut s: Settings = match std::fs::read_to_string(&p) {
        Ok(txt) => serde_json::from_str(&txt).unwrap_or_default(),
        Err(_) => Settings::default(),
    };
    // 命令查找目录:去空白、去重、保持用户顺序(旧配置无此字段时为空)
    let mut seen = std::collections::HashSet::new();
    s.command_path_dirs = s
        .command_path_dirs
        .iter()
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty() && seen.insert(d.clone()))
        .collect();
    // 迁移:新版本新增的内置配置(按 id 判重)追加到已有配置之后
    for b in builtin_configs() {
        if !s.configs.iter().any(|c| c.id == b.id) {
            s.configs.push(b);
        }
    }
    // 时间格式配置同样按 id 补齐
    for b in builtin_ts_configs() {
        if !s.ts_configs.iter().any(|c| c.id == b.id) {
            s.ts_configs.push(b);
        }
    }
    // 扩展列配置同样按 id 补齐(内置列随升级新增)
    crate::columns::restore_builtin(&mut s.column_configs);
    // 命令预设同样按 id 补齐:用户自定义的保留,内置的新增项追加
    for p in builtin_presets() {
        if !s.command_presets.iter().any(|c| c.id == p.id) {
            s.command_presets.push(p);
        }
    }
    backfill_builtin_preset_fields(&mut s);
    migrate_secrets(&mut s);
    migrate_highlight(&mut s);
    if migrate_schema(&mut s) {
        save(&s);
    }
    s
}

/// 内置预设升级后新增的字段(扩展列引用 / 字典映射)补进老配置。
///
/// 按 id 合并只能处理「新增预设」,已存在的预设不会更新,新能力对老用户永远
/// 用不上。仅在用户尚未自定义过(字段为空)时补默认值,不覆盖用户改动。
fn backfill_builtin_preset_fields(s: &mut Settings) {
    let defaults = builtin_presets();
    for p in s.command_presets.iter_mut().filter(|p| p.builtin) {
        let Some(def) = defaults.iter().find(|d| d.id == p.id) else {
            continue;
        };
        if !p.columns_customized
            && p.column_config_ids.is_empty()
            && !def.column_config_ids.is_empty()
        {
            p.column_config_ids = def.column_config_ids.clone();
        }
        if p.map_specs.is_empty() && !def.map_specs.is_empty() {
            p.map_specs = def.map_specs.clone();
        }
        if p.level_config_id.is_none() {
            p.level_config_id = def.level_config_id.clone();
        }
    }
}

/// 一次性迁移旧设置文件:
/// 旧版把 Android logcat 当作全局默认配置启用,导致普通文件也带 logcat 规则;
/// 现在改为只在命令源确实是 logcat 时由标签页自动启用。
fn migrate_schema(s: &mut Settings) -> bool {
    let mut dirty = false;
    if s.schema_version < 1 {
        if let Some(c) = s
            .configs
            .iter_mut()
            .find(|c| c.id == "builtin-android-logcat")
        {
            c.enabled = false;
        }
        s.schema_version = 1;
        dirty = true;
    }
    dirty
}

/// 旧默认高亮色对比不足(紫罗兰)或与 WARN 级别色过近(琥珀);
/// 仅当两项都还是旧默认值时替换为新默认,避免覆盖用户自选色。
fn migrate_highlight(s: &mut Settings) {
    let old = matches!(
        (s.highlight_dark.as_str(), s.highlight_light.as_str()),
        ("#e8a33d", "#ffd54f") | ("#4a3f7a", "#e6ddff")
    );
    if old {
        let d = Settings::default();
        s.highlight_dark = d.highlight_dark;
        s.highlight_light = d.highlight_light;
    }
}

/// 把旧版设置文件里的明文凭据迁移到系统钥匙串,并立刻把文件改写为不含秘密的形态。
/// 钥匙串不可用时同样移除明文,退回「仅内存 + 手动输入」,避免秘密长期留在磁盘。
fn migrate_secrets(s: &mut Settings) {
    let mut dirty = false;
    for r in &mut s.recents {
        if !r.params.has_secret() {
            continue;
        }
        // 私钥正文无法安全放入钥匙串(Windows 单条 2560 字节上限),保留原样提示用户改用文件
        if matches!(
            &r.params,
            SourceParams::Ssh {
                auth: SshAuth::KeyText { .. },
                ..
            }
        ) {
            s.cred_notice = Some(i18n::t("error.keychain.private_key_text").to_string());
            continue;
        }
        let Some(key) = crate::secrets::key_of(&r.params) else {
            continue;
        };
        let secret = crate::secrets::Secret::from_params(&r.params);
        if secret.is_empty() {
            continue;
        }
        match crate::secrets::save(&key, &secret) {
            Ok(()) => r.remembered = true,
            Err(e) => {
                r.remembered = false;
                s.cred_notice = Some(i18n::tf("error.keychain.migrated", &[("e", e)]));
            }
        }
        r.params = r.params.sanitized();
        dirty = true;
    }
    if dirty {
        save(s);
    }
}

pub fn save(s: &Settings) {
    let Some(p) = config_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(txt) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(p, txt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_host_port_defaults_to_22() {
        let h: SavedHost = serde_json::from_str(r#"{"host":"h","user":"u"}"#).unwrap();
        assert_eq!(h.port, 22);
        assert!(h.name.is_empty());
    }

    #[test]
    fn settings_without_command_path_dirs_still_loads() {
        // 旧版设置文件没有 command_path_dirs 字段,必须能反序列化(空列表)
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("command_path_dirs");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.command_path_dirs.is_empty());
    }

    #[test]
    fn settings_without_ssh_hosts_still_loads() {
        // 旧版设置文件没有 ssh_hosts 字段,必须能反序列化(空列表)
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("ssh_hosts");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.ssh_hosts.is_empty());
    }

    #[test]
    fn settings_without_ts_configs_use_builtins() {
        // 旧设置文件没有时间格式配置:补齐内置配置
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("ts_configs");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.ts_configs.len(), builtin_ts_configs().len());
        assert!(s.ts_configs.iter().all(|c| c.built_in));
    }

    #[test]
    fn settings_without_show_timestamps_defaults_off() {
        // 旧设置文件没有该字段:时间戳默认不开启
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("show_timestamps");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(!s.show_timestamps);
        assert!(!Settings::default().show_timestamps);
    }

    #[test]
    fn csv_header_defaults_to_always() {
        // CSV 表头策略默认「总是有表头」,即首行作为表头;旧设置缺字段时同样回退到该默认
        assert_eq!(CsvSettings::default().header, "always");
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut()
            .unwrap()
            .get_mut("csv")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("header");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.csv.header, "always");
    }

    #[test]
    fn multiline_settings_fall_back_to_defaults() {
        // 旧设置文件没有这三个字段:跟随上一条级别与折叠默认开启,折叠行数默认 3
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("follow_prev_level");
        obj.remove("fold_multiline");
        obj.remove("fold_lines");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.follow_prev_level);
        assert!(s.fold_multiline);
        assert_eq!(s.fold_lines, 3);
    }

    #[test]
    fn recents_settings_fall_back_to_defaults() {
        // 旧设置文件没有这两个字段:条数默认 50、删除 URL 记录时清凭据默认开启
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("recents_limit");
        obj.remove("recents_purge_creds");
        let s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.recents_limit, 50);
        assert!(s.recents_purge_creds);
    }

    #[test]
    fn builtin_preset_new_fields_are_backfilled_on_load() {
        // 老配置里的内置预设(升级前写入)字段为空:载入后应补上扩展列与字典映射,
        // 否则 0.8.0 的包名列能力对老用户永远不生效。
        let mut s = Settings::default();
        // 模拟旧版:内置 logcat 预设存在但没有新字段
        for p in s.command_presets.iter_mut().filter(|p| p.builtin) {
            p.column_config_ids.clear();
            p.map_specs.clear();
        }
        // 用户自定义过某项(不该被覆盖)
        if let Some(p) = s
            .command_presets
            .iter_mut()
            .find(|p| p.id == "adb-logcat-all")
        {
            p.map_specs = vec![crate::command::MapSpec {
                key: "user-own".into(),
                argv: vec!["echo".into()],
            }];
        }

        backfill_builtin_preset_fields(&mut s);

        let all = s
            .command_presets
            .iter()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        assert_eq!(
            all.column_config_ids,
            vec![
                "builtin-logcat-pid".to_string(),
                "builtin-logcat-pkg".to_string(),
                "builtin-logcat-tag".to_string()
            ],
            "空字段应补上内置列引用"
        );
        assert_eq!(all.map_specs.len(), 1, "用户已自定义的不覆盖");
        assert_eq!(all.map_specs[0].key, "user-own");
    }

    #[test]
    fn user_cleared_builtin_columns_are_not_backfilled() {
        // 用户在内置预设行内取消勾选全部列后,列表同样为空;若只看「为空就补」,
        // 升级补默认会把用户的选择灌回来。columns_customized 置位即不再干预。
        let mut s = Settings::default();
        let target = s
            .command_presets
            .iter_mut()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        target.column_config_ids.clear();
        target.columns_customized = true;

        backfill_builtin_preset_fields(&mut s);

        let all = s
            .command_presets
            .iter()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        assert!(
            all.column_config_ids.is_empty(),
            "用户清空并标记后不该被回灌默认列"
        );
        assert!(all.columns_customized, "标记应保持置位");
    }

    #[test]
    fn customized_builtin_preset_keeps_user_columns() {
        // 用户在内置预设里只留了一个列:该选择应保留(不因列表非空而补,也不被清空)
        let mut s = Settings::default();
        let target = s
            .command_presets
            .iter_mut()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        target.column_config_ids = vec!["builtin-logcat-pid".into()];
        target.columns_customized = true;

        backfill_builtin_preset_fields(&mut s);

        let all = s
            .command_presets
            .iter()
            .find(|p| p.id == "adb-logcat-all")
            .unwrap();
        assert_eq!(
            all.column_config_ids,
            vec!["builtin-logcat-pid".to_string()]
        );
    }

    #[test]
    fn builtin_column_configs_are_migrated_in() {
        // 旧配置没有 column_configs:载入时补内置列(否则预设引用的列找不到定义)
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("column_configs");
        let mut s: Settings = serde_json::from_value(v).unwrap();
        assert!(s.column_configs.is_empty(), "移除后从空开始");
        crate::columns::restore_builtin(&mut s.column_configs);
        assert!(s
            .column_configs
            .iter()
            .any(|c| c.id == "builtin-logcat-pkg"));
    }

    #[test]
    fn legacy_settings_disable_global_logcat_config() {
        // 旧设置文件把 logcat 当全局默认启用:迁移后关闭,改由 logcat 命令标签自动启用
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v.as_object_mut().unwrap().remove("schema_version");
        let mut s: Settings = serde_json::from_value(v).unwrap();
        assert_eq!(s.schema_version, 0);
        for c in &mut s.configs {
            if c.id == "builtin-android-logcat" {
                c.enabled = true;
            }
        }
        assert!(migrate_schema(&mut s));
        assert_eq!(s.schema_version, 1);
        let logcat = s
            .configs
            .iter()
            .find(|c| c.id == "builtin-android-logcat")
            .unwrap();
        assert!(!logcat.enabled);
        // 再跑一次是幂等的
        assert!(!migrate_schema(&mut s));
    }

    #[test]
    fn legacy_highlight_defaults_are_migrated() {
        // 紫罗兰旧默认对比不足 → 迁移;用户自选色保持不动
        let mut s = Settings {
            highlight_dark: "#4a3f7a".into(),
            highlight_light: "#e6ddff".into(),
            ..Settings::default()
        };
        migrate_highlight(&mut s);
        let d = Settings::default();
        assert_eq!(s.highlight_dark, d.highlight_dark);
        assert_eq!(s.highlight_light, d.highlight_light);

        s.highlight_dark = "#123456".into();
        s.highlight_light = "#fedcba".into();
        migrate_highlight(&mut s);
        assert_eq!(s.highlight_dark, "#123456");
        assert_eq!(s.highlight_light, "#fedcba");
    }

    #[test]
    fn shortcuts_default_override_and_reset() {
        let mut s = Settings::default();
        assert_eq!(s.shortcut("new_tab"), "secondary+t");
        s.shortcuts
            .insert("new_tab".into(), "secondary+alt+t".into());
        assert_eq!(s.shortcut("new_tab"), "secondary+alt+t");
        s.shortcuts.remove("new_tab");
        assert_eq!(s.shortcut("new_tab"), "secondary+t");
    }

    #[test]
    fn default_shortcuts_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (a, _) in SHORTCUT_ACTIONS {
            assert!(seen.insert(default_shortcut(a)), "重复绑定: {a}");
        }
    }
}
