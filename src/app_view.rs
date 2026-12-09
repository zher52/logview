// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! GPUI 版主视图:标签栏 + 工具栏 + 日志区(虚拟滚动)+ 状态栏
//!
//! 视图管线:隐藏级别/过滤检索 → `Tab.view`(可见行索引);检索高亮 → 按行计算区间。
//! 追加时增量维护 view/matched;检索与级别变化时全量重建。

use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

use gpui_kit::base::input::{Editor, EditorState, InputHighlighter, InputHighlighterFactory};
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::SelectableText;
use gpui_kit::component::button::Button;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{
    Input, InputContentType, InputEvent, InputState, NumberInput, Textarea, TextareaState,
};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::text::TextView;
use gpui_kit::component::Colorize;
use gpui_kit::component::{
    v_virtual_list, ActiveTheme as _, Disableable as _, Sizable as _, TitleBar,
    VirtualListScrollHandle,
};
use gpui_kit::{
    div, point, px, svg, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, Div, ElementId,
    Entity, ExternalPaths, FocusHandle, Focusable as _, HighlightStyle, Hsla, ImageSource,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Render, ScrollHandle, ScrollStrategy, SharedString,
    SharedUri, Size, Stateful, StatefulInteractiveElement as _, Styled as _, TextRun,
    UnderlineStyle, Window,
};
use gpui_kit::{AnyElement, ClipboardItem, PathPromptOptions};

use crate::ansi::{AnsiColor, AnsiSpan};
use crate::command::{self, CommandPlan, CommandPreset, PresetField};
// 注意:外部 `csv` crate 只在本仓库的 `crate::csv` 模块内使用,这里以本地模块为准
use crate::csv;
use crate::i18n;
use crate::level::{level_names, Engine, LevelConfig, LEVEL_COUNT, SEP};
use crate::lines::{LineSplitter, LineStore};
use crate::links::{self, LinkKind};
use crate::search::{self, Matcher, SearchState};
use crate::secrets::{self, Secret};
use crate::session::{AuthPromptInfo, RemoteEntry};
use crate::source::{ExecTarget, JumpHost, SourceParams, SshAuth, SshProxy};
use crate::store::{self, Recent, Settings};
use crate::tail;
use crate::tail::{Cmd, Msg};
use crate::theme::{self, Palette};
use crate::timestamps::{Engine as TsEngine, Stamper, TimestampConfig};

/// 设置页分类数(外观 / 日志 / 分析配置 / 连接 / 快捷键 / 关于)
/// 新增分类时:同步更新 page_titles、page_descs、侧栏导航与 groups_all 的页码
const SETTINGS_PAGE_COUNT: usize = 8;

/// 设置页「命令预设」页码(选择器底部的「管理预设」入口跳这里)
const SETTINGS_PRESET_PAGE: usize = 4;

/// 预设选择器列表高度上限:超出后在列表内滚动,对话框不被撑高
const PRESET_PICKER_MAX_H: f32 = 300.0;

/// 项目坐标:发布仓库、「关于」页链接与检查更新的唯一来源
const REPO_URL: &str = "https://github.com/zher52/logview";
const RELEASES_API: &str = "https://api.github.com/repos/zher52/logview/releases/latest";

/// 远端最新发布(检查更新的结果)
#[derive(Clone)]
struct Release {
    tag: String,
    url: String,
}

/// 「关于」页的更新检查状态
#[derive(Clone)]
enum UpdateState {
    /// 尚未检查
    Idle,
    /// 请求进行中:结果由 poll 从通道取回
    Checking,
    /// 已是最新(附远端标签,便于排查)
    Latest(String),
    /// 有更新
    Available(Release),
    /// 检查失败(网络、限流、仓库未公开等)
    Failed(String),
}

/// 虚拟列表中的一行:日志行 + 可选的折叠图标
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Row {
    /// 日志行在 `LineStore.lines` 中的下标
    line: u32,
    /// 折叠标记只挂在「折叠内容前一行」,图标点按切换,行本身保持原有点击行为
    fold: Option<FoldMark>,
}

/// 一条多行记录的折叠状态(图标显示在折叠内容前一行)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct FoldMark {
    /// 折叠组首行(用于记忆展开状态)
    start: u32,
    /// 折叠时隐藏的续行数
    hidden: u32,
    expanded: bool,
}

/// 时间线里的一个日志源
///
/// 每个来源保留自己的 worker、残行缓冲、时间戳/级别继承链:合并只发生在行存储,
/// 切分与标注互不干扰(否则别的源的续行会打断本源的堆栈继承)。
struct TlSrc {
    id: u64,
    label: String,
    params: SourceParams,
    /// 是否参与合并视图(关闭后该来源暂不显示,仍继续接收)
    enabled: bool,
    cmd_tx: crossbeam_channel::Sender<Cmd>,
    msg_rx: crossbeam_channel::Receiver<Msg>,
    stamp: Stamper,
    /// 本源上一条已知级别
    prev_level: u8,
    splitter: LineSplitter,
    /// 时间锚点(本地文件取 mtime,其余取打开时刻),历史重载时重新定位
    anchor_ms: i64,
    bytes: u64,
    total: u64,
    loading: Option<(u64, u64)>,
    err: Option<String>,
    /// 命令退出/自动重试等提示(文案, 是否异常)
    note: Option<(String, bool)>,
    /// 源不支持跟随(HTTP 无 Range / 静态文件末尾)
    no_follow: bool,
    /// 历史加载已完成(有 Follow 能力的源保持 false)
    done: bool,
    /// 该源已判定的编码名("UTF-8"/"GB18030"/…);None = 尚未判定
    encoding: Option<String>,
    /// 用户显式选择的编码(None = 自动识别;切换后重建 worker)
    encoding_choice: Option<String>,
}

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

/// 菜单动作落到的界面命令(渲染时再执行,需要 Window)
#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuCmd {
    About,
    Settings,
    Help,
}

/// 主视图句柄:菜单在应用层派发,通过它把命令转交给窗口
static VIEW: std::sync::OnceLock<gpui_kit::WeakEntity<AppView>> = std::sync::OnceLock::new();

/// 系统送达的待打开文件(macOS openURLs 事件先入队,渲染帧取出打开)
///
/// gpui 的 `on_open_urls` 回调不带 App 句柄,不能直接更新视图;
/// 冷启动时事件可能先于窗口创建到达,排队等首帧消费正好兜住这个时序。
#[cfg(target_os = "macos")]
static PENDING_OPENS: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());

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
fn file_url_to_path(s: &str) -> Option<std::path::PathBuf> {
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
fn take_pending_opens() -> Vec<std::path::PathBuf> {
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
fn dispatch_menu(cmd: MenuCmd, cx: &mut gpui_kit::App) {
    if let Some(v) = VIEW.get().and_then(|w| w.upgrade()) {
        v.update(cx, |v, cx| {
            v.pending_menu = Some(cmd);
            cx.notify();
        });
    }
}

/// 聚合前的来源快照:用于「取消聚合」把时间线拆回原标签
struct AggSrc {
    title: String,
    title_id: Option<&'static str>,
    params: SourceParams,
    enabled_ids: Vec<String>,
    anchor_ms: i64,
}

/// 跨标签共享的编译产物:时间戳引擎单例 + 按启用集共享的级别引擎缓存
///
/// 每个标签独立编译同一套正则约 2MB/标签,共享后多标签场景显著省内存,开标签也更快。
/// `set_rev` 在 settings_rev 变化后整体失效缓存,不会跨配置代次串用。
struct SharedEngines {
    /// 当前配置代次(与 AppView.settings_rev 同步)
    rev: u64,
    ts: Arc<TsEngine>,
    /// 排序后的启用集 + prefer 前缀 → 编译好的级别引擎
    level: std::collections::HashMap<String, Arc<Engine>>,
}

impl SharedEngines {
    fn new(settings: &Settings) -> Self {
        Self {
            rev: 0,
            ts: Arc::new(TsEngine::compile(&settings.ts_configs)),
            level: std::collections::HashMap::new(),
        }
    }

    /// 配置代次变化后丢弃上一代次的全部编译产物
    fn set_rev(&mut self, rev: u64) {
        if self.rev != rev {
            self.rev = rev;
            self.level.clear();
        }
    }

    /// 取(或编译)某启用集对应的级别引擎;`prefer` 决定规则优先级(logcat 等)
    fn level_engine(
        &mut self,
        configs: &[LevelConfig],
        ids: &[String],
        prefer: &[String],
    ) -> Arc<Engine> {
        let mut sorted: Vec<&str> = ids.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        let key = format!("{}\u{1}{}", prefer.join(","), sorted.join(","));
        if let Some(e) = self.level.get(&key) {
            return e.clone();
        }
        let first: Vec<&str> = prefer.iter().map(String::as_str).collect();
        let e = Arc::new(Engine::compile_ids_preferring(configs, ids, &first));
        self.level.insert(key, e.clone());
        e
    }
}

/// 启用集对应的优先规则:logcat 规则行首锚定,必须优先于「通用单词」
fn prefer_for(ids: &[String]) -> Vec<String> {
    if ids.iter().any(|x| x == "builtin-android-logcat") {
        vec!["builtin-android-logcat".to_string()]
    } else {
        Vec::new()
    }
}

/// 单个日志标签:worker 通道 + 行存储 + 检索/过滤状态 + 视图管线
pub struct Tab {
    id: u64,
    /// 日志源/文件标签的显示名
    title: String,
    /// 固定语义标题（新标签页、设置页）；None 表示使用 `title`
    title_id: Option<&'static str>,
    /// 日志源参数;空白标签页(尚未选择来源)为 None
    params: Option<SourceParams>,
    cmd_tx: crossbeam_channel::Sender<Cmd>,
    msg_rx: crossbeam_channel::Receiver<Msg>,
    /// worker 所有权已转交给时间线成员(聚合时):Drop 不能再发 Stop
    worker_handed_off: bool,
    store: LineStore,
    engine: Arc<Engine>,
    // 检索
    query: String,
    regex: bool,
    case_sensitive: bool,
    filter_mode: bool,
    matcher: Option<Matcher>,
    match_err: Option<String>,
    matched: Vec<u32>,
    /// 检索结果跳转游标(▲/▼ 循环定位)
    match_cursor: usize,
    /// 行选中:锚点与焦点(真实行号,None = 未选中)
    sel_anchor: Option<usize>,
    sel_focus: Option<usize>,
    // 分析配置:本标签页启用的配置 id(设置里的 enabled 只是新标签页的默认值)
    enabled_ids: Vec<String>,
    /// 已经见过的配置 id(用于设置里新增配置时补默认值)
    known_ids: Vec<String>,
    /// 自动换行(标签页独立,初始值来自设置)
    wrap: bool,
    /// 无级别行跟随上一条已知级别(显示/筛选/计数改用 `Line.inherit`)
    follow_level: bool,
    /// 多行记录默认折叠(仅决定折叠组初始状态;跟随开启时始终显示折叠图标)
    fold_default: bool,
    /// 折叠前保留的行数
    fold_lines: usize,
    /// 虚拟列表行;`rows_dirty` 时在消息处理末尾重建
    rows: Vec<Row>,
    rows_dirty: bool,
    /// 用户手动切换过的折叠组:组首行 → 是否展开(缺省取 `fold_default` 的反值)
    fold_state: HashMap<u32, bool>,
    /// 自动换行时的行高缓存(与 store.lines 一一对应)
    heights: Vec<f32>,
    /// heights 对应的可用文本宽度
    heights_w: f32,
    // 级别筛选与视图
    hidden: [bool; LEVEL_COUNT],
    view: Vec<u32>,
    /// 视图重建计数(行高缓存失效用)
    view_gen: u64,
    // 跟随/加载状态
    follow: bool,
    paused: bool,
    pending_new: usize,
    loading: Option<(u64, u64)>,
    no_follow: bool,
    err: Option<String>,
    /// 跳尾 banner:(起始字节, 文件大小);Some = 显示「已跳至末尾」
    tail_banner: Option<(u64, u64)>,
    /// SeekEnd 已发出,等 Replace 回来后再显示 banner
    pending_tail_banner: bool,
    /// 配置变更后的分帧重判定起点(Some = 进行中)
    relevel: Option<usize>,
    /// 空白标签页:内容为「打开日志源」欢迎页
    welcome: bool,
    /// 设置标签页:内容为设置面板
    settings: bool,
    /// 代码文件标签页(Some = 只读语法高亮视图,可切换编辑)
    code: Option<CodeDoc>,
    /// 命令源(单向流):大小/历史来自输出缓存(spool),状态栏显示已接收字节
    stream: bool,
    /// 已加载全部后待滚到顶部(等 Replace 回来再滚,避免被旧视图高度夹住)
    pending_scroll_top: bool,
    /// 命令退出提示(文案, 是否异常);有新输出时清除
    exit_note: Option<(String, bool)>,
    /// 日志源已判定的编码名("UTF-8"/"GB18030"/…);None = 尚未判定
    encoding: Option<String>,
    /// 用户显式选择的编码(None = 自动识别;切换后重建 worker)
    encoding_choice: Option<String>,
    /// 时间线合并:多个来源共用一个行存储(Some = 时间线标签,空表示还没有来源)
    timeline: Option<Vec<TlSrc>>,
    /// 由聚合生成的时间线所保留的原标签快照(非空才提供「取消聚合」)
    agg_src: Vec<AggSrc>,
    /// 单源标签的时间戳推导状态(时间线由每个来源各自持有)
    stamp: Stamper,
    /// 时间过滤(Unix 毫秒,闭区间;None = 不限)
    time_from: Option<i64>,
    time_to: Option<i64>,
    /// 时间格式解析引擎(设置里的时间格式配置编译结果)
    ts: Arc<TsEngine>,
    /// 本标签时间戳的锚点(本地文件 mtime;其余为打开时刻)
    anchor_ms: i64,
    /// 表格视图(新标签默认取设置 `table_view`;代码/JSON 标签强制经典)
    table: bool,
    /// 是否允许日期推算(快照自设置;变更走 settings_apply 重建 Stamper)
    infer_dates: bool,
    /// 命令预设对本标签扩展列的显示覆盖(宽度/省略方式)
    preset_column_overrides: Vec<crate::command::ColumnOverride>,
    /// 本标签启用的扩展列 id(有序;提取结果的列序号即此列表下标)
    enabled_cols: Vec<String>,
    /// 已见过的扩展列配置 id(新增配置按设置默认值补齐,已见过的保持标签页选择)
    known_col_ids: Vec<String>,
    /// 扩展列提取引擎(设置/启用集变更时重编译)
    col_engine: crate::columns::Engine,
    /// 消息列过滤(表格表头入口;隐藏不匹配的行,与检索高亮互不影响)
    msg_filter: Option<MsgFilter>,
    /// 扩展列值过滤:列 id → 条件;过滤激活时无提取值的行默认隐藏
    col_filters: BTreeMap<String, ColFilter>,
    /// 本标签页手动隐藏的列 id(含基础列 "src"/"time"/"line"/"follow";消息列不可隐藏)。
    /// 仅内存态、不落盘:表格视图的列显隐是随用随调的临时偏好,与持久化的列宽不同。
    hidden_cols: Vec<String>,
    /// 字典映射(pid→包名 等):(来源号, 列 id)→ 键值表;
    /// worker 每次打开/重连命令时执行映射命令并上报
    dictionary: BTreeMap<(u8, String), BTreeMap<String, String>>,
    /// CSV/TSV 文档标签页(Some = 独立文档视图;与 `code` 互斥,由 `kind_for_path` 决定)
    csv: Option<Box<crate::csv::CsvDoc>>,
}

/// 文档视图类型:由标签页持有的字段推导(日志 / 代码 / CSV)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DocView {
    Log,
    Code,
    Csv,
}

/// 打开文件时按路径判定的文档类型(所有打开入口共用同一判定)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DocKind {
    Log,
    Code(crate::code::Lang),
    Csv,
}

/// 路径 → 文档类型:`.csv`/`.tsv` 优先于代码语言判定
/// 按扩展名构造文档标签页:CSV/TSV 优先,其次代码/配置;都识别不了返回 None(调用方按日志打开)
///
/// 所有打开入口(CLI argv、拖入窗口、macOS「打开方式」、链接、最近打开、对话框)
/// 都必须走这里,避免某条入口漏掉某类文档而按日志打开。
fn document_tab_for_path(
    settings: &Settings,
    path: &str,
    settings_rev: u64,
    engines: &mut SharedEngines,
) -> Option<Tab> {
    Tab::try_csv_tab(settings, path, settings_rev, engines)
        .or_else(|| Tab::try_code_tab(settings, path, settings_rev, engines))
}

pub fn kind_for_path(path: &str) -> DocKind {
    if crate::csv::is_csv_path(path) {
        return DocKind::Csv;
    }
    match crate::code::lang_for_path(path) {
        Some(lang) => DocKind::Code(lang),
        None => DocKind::Log,
    }
}

/// 消息列过滤状态(表格视图)
struct MsgFilter {
    /// 原始输入(popover 回显)
    query: String,
    /// 编译后的匹配器(文本/正则 × 大小写,与检索同一套语义)
    matcher: Matcher,
    /// 大小写开关回显
    case_sensitive: bool,
}

/// 扩展列值过滤状态(表格视图)
///
/// 「勾选 = 可见」:`hidden` 存的是被勾掉(隐藏)的显示值。用排除而非白名单,
/// 是因为过滤生效后清单里的值会变少,白名单模式下用户无法再扩大选择。
#[derive(Default)]
struct ColFilter {
    /// 被勾掉(隐藏)的显示值;空且 `hide_missing` 为假 = 该列不过滤
    hidden: std::collections::HashSet<String>,
    /// 无提取值的行是否勾掉(默认 false:保持可见,与「勾选 = 可见」一致)
    hide_missing: bool,
}

impl ColFilter {
    /// 该列是否处于过滤态
    fn active(&self) -> bool {
        !self.hidden.is_empty() || self.hide_missing
    }
}

/// 代码文件标签页的状态
pub struct CodeDoc {
    /// 磁盘路径(保存写回此处)
    path: std::path::PathBuf,
    /// 识别出的语言(None = 纯文本)
    lang: Option<crate::code::Lang>,
    /// 当前文本(进入编辑的初始值,保存后同步)
    text: String,
    /// 整份文本的行级着色缓存(syntect 跨行状态;与 store 行一一对应)
    spans: crate::code::DocSpans,
    /// 打开/切换时解析出的编码名("UTF-8"/"GB18030"/…;保存按此回写)
    encoding: &'static str,
    /// 原文件带 UTF-8 BOM(保存时保留)
    bom: bool,
    /// 用户显式选择的编码(None = 自动识别)
    encoding_choice: Option<String>,
    /// 代码编辑器(首次进入编辑时创建,带行号与语法着色)
    editor: Option<Entity<EditorState>>,
    /// 当前是否处于编辑态
    editing: bool,
}

/// 标签被移除(关标签 / 关窗口 / 退出)时兜底停掉 worker。
///
/// 聚合到时间线时 worker 已由成员共享，此时 `worker_handed_off` 为 true，
/// 不能在这里发 Stop，否则会误停新时间线的来源。
impl Drop for Tab {
    fn drop(&mut self) {
        if !self.worker_handed_off {
            let _ = self.cmd_tx.send(Cmd::Stop);
        }
    }
}

/// 命令源预设声明的字典映射列 id(不含预设/命令源时为空)
fn command_map_keys(presets: &[CommandPreset], params: &SourceParams) -> Vec<String> {
    let SourceParams::Command {
        preset: Some(id), ..
    } = params
    else {
        return Vec::new();
    };
    command::find(presets, id)
        .map(|p| p.map_specs.iter().map(|m| m.key.clone()).collect())
        .unwrap_or_default()
}

impl Tab {
    /// 新建标签页时的配置启用集合(快照设置里的全局默认值)
    fn default_enabled(settings: &Settings) -> Vec<String> {
        settings
            .configs
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.id.clone())
            .collect()
    }

    fn all_config_ids(settings: &Settings) -> Vec<String> {
        settings.configs.iter().map(|c| c.id.clone()).collect()
    }

    /// 空的扩展列引擎(代码/JSON 标签与测试用;提取恒为空)
    fn no_cols() -> crate::columns::Engine {
        crate::columns::Engine::compile(&[], &[])
    }

    /// 新建标签页时的扩展列启用集合(快照设置里的全局默认值)
    fn default_enabled_cols(settings: &Settings) -> Vec<String> {
        settings
            .column_configs
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.id.clone())
            .collect()
    }

    /// 命令源预设声明的列显示覆盖(宽度/省略方式)
    fn command_column_overrides(
        settings: &Settings,
        params: &SourceParams,
    ) -> Vec<crate::command::ColumnOverride> {
        let SourceParams::Command { preset, .. } = params else {
            return Vec::new();
        };
        preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .map(|p| p.column_overrides.clone())
            .unwrap_or_default()
    }

    /// 命令源按预设声明需要启用的扩展列 id
    fn command_column_configs(settings: &Settings, params: &SourceParams) -> Vec<String> {
        let SourceParams::Command { preset, .. } = params else {
            return Vec::new();
        };
        preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .map(|p| p.column_config_ids.clone())
            .unwrap_or_default()
    }

    /// 本标签所有来源声明的字典映射列 id
    fn map_keys(&self, presets: &[CommandPreset]) -> Vec<String> {
        let mut keys = self
            .params
            .as_ref()
            .map(|p| command_map_keys(presets, p))
            .unwrap_or_default();
        if let Some(members) = &self.timeline {
            for m in members {
                keys.extend(command_map_keys(presets, &m.params));
            }
        }
        keys.sort();
        keys.dedup();
        keys
    }

    /// 用最新设置重建扩展列引擎(设置里的列被删除时同步收敛启用集)
    fn recompile_cols(&mut self, configs: &[crate::columns::ColumnConfig]) {
        self.enabled_cols
            .retain(|id| configs.iter().any(|c| &c.id == id));
        self.col_engine = crate::columns::Engine::compile(configs, &self.enabled_cols);
    }

    /// 命令源按条件需要启用的级别配置 id(预设声明 + argv 含 logcat 的启发式)
    fn command_level_configs(settings: &Settings, params: &SourceParams) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let SourceParams::Command { argv, preset, .. } = params else {
            return out;
        };
        // 本机自定义命令已按引号拆成 argv;SSH 自定义命令是整条原文,再按空白拆一层
        let is_logcat = argv
            .iter()
            .any(|a| a == "logcat" || a.split_whitespace().any(|w| w == "logcat"))
            || preset
                .as_deref()
                .is_some_and(|id| id.starts_with("adb-logcat"));
        if is_logcat {
            out.push("builtin-android-logcat".to_string());
        }
        if let Some(id) = preset
            .as_deref()
            .and_then(|id| command::find(&settings.command_presets, id))
            .and_then(|p| p.level_config_id.clone())
        {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// 标签条显示名:固定语义标题每次取词,文件/日志源标题原样显示
    fn display_title(&self) -> String {
        self.title_id
            .map(|id| i18n::t(id).to_string())
            .unwrap_or_else(|| self.title.clone())
    }

    fn open(
        settings: &Settings,
        params: SourceParams,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let plan = command_plan(settings, &params);
        let (tx, rx) = tail::spawn(
            params.clone(),
            plan,
            settings.poll_ms,
            settings.initial_mb << 20,
            settings.tail_mb << 20,
            None, // 编码自动识别
        );
        let title = params.label();
        let mut enabled_ids = Self::default_enabled(settings);
        // 命令源按条件启用对应级别配置:
        //  1) 预设声明的格式(如 Android logcat);
        //  2) 自定义/重开命令的 argv 含 logcat 时也启用,避免必须选预设才能正确解析。
        for id in Self::command_level_configs(settings, &params) {
            if !enabled_ids.iter().any(|x| x == &id) {
                enabled_ids.push(id);
            }
        }
        shared.set_rev(rev);
        let prefer = prefer_for(&enabled_ids);
        let engine = shared.level_engine(&settings.configs, &enabled_ids, &prefer);
        let stream = matches!(&params, SourceParams::Command { .. });
        let ts = shared.ts.clone();
        let mut store = LineStore::new(settings.max_lines);
        store.max_bytes = settings.max_mb << 20;
        let anchor_ms = source_anchor_ms(&params);
        let stamp = apply_infer_dates(
            Stamper::new(
                ts.clone(),
                Some(anchor_ms),
                crate::timestamps::local_offset_secs(),
            ),
            settings.infer_dates,
        );
        // 扩展列:全局默认启用集 + 预设声明的列(与级别配置的启用逻辑一致)
        let mut enabled_cols = Self::default_enabled_cols(settings);
        for id in Self::command_column_configs(settings, &params) {
            if !enabled_cols.contains(&id) {
                enabled_cols.push(id);
            }
        }
        let preset_column_overrides = Self::command_column_overrides(settings, &params);
        let col_engine = crate::columns::Engine::compile(&settings.column_configs, &enabled_cols);
        Tab {
            id: 0,
            title,
            title_id: None,
            params: Some(params),
            cmd_tx: tx,
            msg_rx: rx,
            worker_handed_off: false,
            store,
            engine,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            filter_mode: false,
            matcher: None,
            match_err: None,
            matched: Vec::new(),
            match_cursor: 0,
            sel_anchor: None,
            sel_focus: None,
            enabled_ids,
            known_ids: Self::all_config_ids(settings),
            wrap: settings.wrap,
            follow_level: settings.follow_prev_level,
            fold_default: settings.fold_multiline,
            fold_lines: settings.fold_lines,
            rows: Vec::new(),
            rows_dirty: false,
            fold_state: HashMap::new(),
            heights: Vec::new(),
            heights_w: 0.0,
            hidden: [false; LEVEL_COUNT],
            view: Vec::new(),
            view_gen: 0,
            follow: true,
            paused: false,
            pending_new: 0,
            loading: None,
            no_follow: false,
            err: None,
            tail_banner: None,
            pending_tail_banner: false,
            relevel: None,
            welcome: false,
            settings: false,
            code: None,
            stream,
            pending_scroll_top: false,
            exit_note: None,
            encoding: None,
            encoding_choice: None,
            timeline: None,
            agg_src: Vec::new(),
            stamp,
            time_from: None,
            time_to: None,
            ts,
            anchor_ms,
            table: settings.table_view,
            infer_dates: settings.infer_dates,
            preset_column_overrides,
            enabled_cols,
            known_col_ids: settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect(),
            col_engine,
            msg_filter: None,
            col_filters: BTreeMap::new(),
            hidden_cols: Vec::new(),
            dictionary: BTreeMap::new(),
            csv: None,
        }
    }

    /// 空白标签页:不启动 worker,内容为内嵌的「打开日志源」欢迎页
    fn blank(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let (tx, _cmd_rx) = crossbeam_channel::unbounded::<Cmd>();
        let (_msg_tx, rx) = crossbeam_channel::unbounded::<Msg>();
        let enabled_ids = Self::default_enabled(settings);
        shared.set_rev(rev);
        let ts = shared.ts.clone();
        let engine = shared.level_engine(&settings.configs, &enabled_ids, &[]);
        let mut store = LineStore::new(settings.max_lines);
        store.max_bytes = settings.max_mb << 20;
        Tab {
            id: 0,
            title: String::new(),
            title_id: Some("tab.new"),
            params: None,
            cmd_tx: tx,
            msg_rx: rx,
            worker_handed_off: false,
            store,
            engine,
            query: String::new(),
            regex: false,
            case_sensitive: false,
            filter_mode: false,
            matcher: None,
            match_err: None,
            matched: Vec::new(),
            match_cursor: 0,
            sel_anchor: None,
            sel_focus: None,
            enabled_ids,
            known_ids: Self::all_config_ids(settings),
            wrap: settings.wrap,
            follow_level: settings.follow_prev_level,
            fold_default: settings.fold_multiline,
            fold_lines: settings.fold_lines,
            rows: Vec::new(),
            rows_dirty: false,
            fold_state: HashMap::new(),
            heights: Vec::new(),
            heights_w: 0.0,
            hidden: [false; LEVEL_COUNT],
            view: Vec::new(),
            view_gen: 0,
            follow: true,
            paused: false,
            pending_new: 0,
            loading: None,
            no_follow: false,
            err: None,
            tail_banner: None,
            pending_tail_banner: false,
            relevel: None,
            welcome: true,
            settings: false,
            code: None,
            stream: false,
            pending_scroll_top: false,
            exit_note: None,
            encoding: None,
            encoding_choice: None,
            timeline: None,
            agg_src: Vec::new(),
            stamp: apply_infer_dates(
                Stamper::new(ts.clone(), None, crate::timestamps::local_offset_secs()),
                settings.infer_dates,
            ),
            time_from: None,
            time_to: None,
            ts,
            anchor_ms: crate::timestamps::now_ms(),
            table: settings.table_view,
            infer_dates: settings.infer_dates,
            preset_column_overrides: Vec::new(),
            enabled_cols: Self::default_enabled_cols(settings),
            known_col_ids: settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect(),
            col_engine: crate::columns::Engine::compile(
                &settings.column_configs,
                &Self::default_enabled_cols(settings),
            ),
            msg_filter: None,
            col_filters: BTreeMap::new(),
            hidden_cols: Vec::new(),
            dictionary: BTreeMap::new(),
            csv: None,
        }
    }

    /// 时间线标签页:把多个日志源按时间合并到同一视图;没有来源时显示添加引导
    fn timeline(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = Some("tab.timeline");
        t.title = String::new();
        t.timeline = Some(Vec::new());
        t.follow = true;
        t
    }

    /// 设置标签页:与空白页相同的占位结构,内容由 AppView.settings_panel 渲染
    fn settings(settings: &Settings, rev: u64, shared: &mut SharedEngines) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.title_id = Some("settings.title");
        t.welcome = false;
        t.settings = true;
        t
    }

    /// 纯文本标签页(JSON prettify 等):无 worker,内容一次性灌入行存储
    fn text(
        settings: &Settings,
        title: String,
        text: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title = title;
        t.title_id = None;
        t.follow = false;
        t.no_follow = true;
        t.store
            .push_bytes(text.as_bytes(), &t.engine, &t.col_engine, None, None, 0);
        t.rebuild_view();
        t.rebuild_matched();
        t
    }

    /// 代码/文本文件标签页:不启动 worker,按语言逐行高亮(只读;可按需切换编辑)
    #[allow(clippy::too_many_arguments)]
    fn code_file(
        settings: &Settings,
        path: &str,
        lang: crate::code::Lang,
        text: &str,
        encoding: &'static str,
        bom: bool,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = None;
        t.title = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        t.follow = false;
        t.no_follow = true;
        // 代码文件不做级别分析,否则会被行内单词误染色
        t.store.push_bytes(
            text.as_bytes(),
            &crate::code::no_level_engine(),
            &Tab::no_cols(),
            None,
            None,
            0,
        );
        t.rebuild_view();
        t.rebuild_matched();
        t.code = Some(CodeDoc {
            path: std::path::PathBuf::from(path),
            lang: Some(lang),
            text: text.to_string(),
            spans: crate::code::doc_spans(lang, text),
            encoding,
            bom,
            encoding_choice: None,
            editor: None,
            editing: false,
        });
        t
    }

    /// 解码后的文本是否像二进制(控制字符占比过高),是则按日志文件打开
    fn looks_binary(s: &str) -> bool {
        let mut ctrl = 0usize;
        for &b in s.as_bytes() {
            if b == 0 || (b < 0x20 && b != b'\t' && b != b'\n' && b != b'\r') {
                ctrl += 1;
            }
        }
        ctrl * 20 > s.len().max(1)
    }

    /// 可识别为代码/配置文件时构造代码标签;二进制/无权限返回 None
    ///
    /// 编码自动识别:BOM → 严格 UTF-8 → chardetng;失效后可在工具栏手动切换。
    fn try_code_tab(
        settings: &Settings,
        path: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Option<Tab> {
        let lang = crate::code::lang_for_path(path)?;
        let bytes = std::fs::read(path).ok()?;
        // 大文件按日志文件加载:编辑器和整份文本着色不适合超大文件
        if bytes.len() as u64 > crate::code::MAX_CODE_BYTES {
            return None;
        }
        let mut dec = crate::encoding::StreamDecoder::new(None);
        let decoded = dec.push(&bytes, true);
        let encoding = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let text = String::from_utf8(decoded).ok()?;
        if Self::looks_binary(&text) {
            return None;
        }
        Some(Tab::code_file(
            settings, path, lang, &text, encoding, bom, rev, shared,
        ))
    }

    /// 本标签页的文档视图类型(日志 / 代码 / CSV)
    fn view(&self) -> DocView {
        if self.csv.is_some() {
            DocView::Csv
        } else if self.code.is_some() {
            DocView::Code
        } else {
            DocView::Log
        }
    }

    /// 日志标签页(既不是代码也不是 CSV 文档)
    fn is_log(&self) -> bool {
        self.csv.is_none() && self.code.is_none()
    }

    /// 代码/配置文件标签页
    fn is_code(&self) -> bool {
        self.code.is_some()
    }

    /// CSV/TSV 文档标签页
    fn is_csv(&self) -> bool {
        self.csv.is_some()
    }

    pub fn csv_doc(&self) -> Option<&crate::csv::CsvDoc> {
        self.csv.as_deref()
    }

    pub fn csv_doc_mut(&mut self) -> Option<&mut crate::csv::CsvDoc> {
        self.csv.as_deref_mut()
    }

    /// CSV/TSV 文档标签页:表格 + 代码双面板,不启动 worker
    #[allow(clippy::too_many_arguments)]
    fn csv_file(
        settings: &Settings,
        path: &str,
        text: String,
        bytes: Option<Vec<u8>>,
        encoding: &'static str,
        bom: bool,
        truncated: bool,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = None;
        t.title = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        t.follow = false;
        t.no_follow = true;
        // CSV 有独立的表格渲染,不走日志的表格视图开关
        t.table = false;
        let prefer_tab = crate::csv::Delimiter::for_path(path) == Some(crate::csv::Delimiter::Tab);
        let doc = crate::csv::CsvDoc::load(
            std::path::PathBuf::from(path),
            crate::csv::CsvLoad {
                text,
                bytes,
                encoding,
                bom,
                delimiter: crate::csv::Delimiter::parse(&settings.csv.delimiter),
                header: crate::csv::HeaderMode::parse(&settings.csv.header),
                max_rows: settings.csv.max_rows.max(1),
                prefer_tab,
                truncated,
            },
        );
        t.csv = Some(Box::new(doc));
        // 记录磁盘指纹,用于保存前的外部修改检测
        if let Some(d) = t.csv_doc_mut() {
            let (mtime, len) = crate::csv::disk_state(&d.path);
            d.disk = crate::csv::DiskState { mtime, len };
        }
        t
    }

    /// 可识别为 CSV/TSV 文档时构造文档标签;否则返回 None(交给日志路径)
    ///
    /// 字节上限(设置 `csv.max_mb`)超出后截断读取并转为只读。
    fn try_csv_tab(
        settings: &Settings,
        path: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Option<Tab> {
        if !crate::csv::is_csv_path(path) {
            return None;
        }
        let meta = std::fs::metadata(path).ok()?;
        let max_bytes = settings.csv.max_mb.max(1) << 20;
        let (bytes, truncated) = if meta.len() > max_bytes {
            use std::io::Read as _;
            let f = std::fs::File::open(path).ok()?;
            let mut buf = Vec::with_capacity(max_bytes as usize);
            f.take(max_bytes).read_to_end(&mut buf).ok()?;
            (buf, true)
        } else {
            (std::fs::read(path).ok()?, false)
        };
        let mut dec = crate::encoding::StreamDecoder::new(None);
        let decoded = dec.push(&bytes, true);
        let encoding = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        // 解码/二进制守卫失败也**不能**掉回日志视图(用户报过的 bug):
        // 按 UTF-8 lossy 打开,并把原因作为打开告警显示在 CSV 视图里。
        // 只有文件根本读不出来(metadata/read 失败)才返回 None,由日志路径报打开错误。
        let (text, mut note) = match String::from_utf8(decoded) {
            Ok(t) => (t, None),
            Err(e) => (
                String::from_utf8_lossy(e.as_bytes()).into_owned(),
                Some(i18n::tf(
                    "csv.open.decode_failed",
                    &[("enc", encoding.to_string())],
                )),
            ),
        };
        if Self::looks_binary(&text) {
            note = Some(i18n::t("csv.open.binary_like").to_string());
        }
        let mut t = Tab::csv_file(
            settings,
            path,
            text,
            Some(bytes),
            encoding,
            bom,
            truncated,
            rev,
            shared,
        );
        if let Some(msg) = note {
            if let Some(d) = t.csv_doc_mut() {
                d.issues.push(crate::csv::CsvIssue {
                    line: 0,
                    kind: crate::csv::CsvIssueKind::Open(msg),
                });
            }
        }
        Some(t)
    }

    fn compile_search(&mut self) {
        let st = SearchState {
            query: self.query.clone(),
            regex: self.regex,
            case_sensitive: self.case_sensitive,
        };
        match search::compile(&st) {
            Ok(m) => {
                self.matcher = m;
                self.match_err = None;
            }
            Err(e) => {
                self.matcher = None;
                self.match_err = Some(e);
            }
        }
        self.rebuild_matched();
        self.rebuild_view();
    }

    fn rebuild_matched(&mut self) {
        self.matched.clear();
        let Some(m) = &self.matcher else { return };
        for (i, line) in self.store.lines.iter().enumerate() {
            if m.matches(&line.text) && self.member_on(line.src) {
                self.matched.push(i as u32);
            }
        }
    }

    fn rebuild_view(&mut self) {
        self.view.clear();
        self.view.reserve(self.store.lines.len());
        for i in 0..self.store.lines.len() {
            if self.passes(i) {
                self.view.push(i as u32);
            }
        }
        self.rebuild_rows();
        self.view_gen = self.view_gen.wrapping_add(1);
    }

    /// 尾部新增行的增量维护(匹配集 / 可见行 / 虚拟行)
    ///
    /// 只在「新行追加在末尾」时可用:时间线合并把迟到行插到中间、
    /// 环形丢弃让下标整体前移,这两种情况必须走全量重建。
    fn incremental_grow(&mut self, from: usize) {
        let n = self.store.len();
        let folding = self.folding();
        for i in from..n {
            let (hit, visible) = {
                let line = &self.store.lines[i];
                (
                    // 关掉的来源既不出现在视图里,也不进入检索命中集
                    self.matcher.as_ref().is_some_and(|m| m.matches(&line.text))
                        && self.member_on(line.src),
                    self.passes(i),
                )
            };
            if hit {
                self.matched.push(i as u32);
            }
            if visible {
                self.view.push(i as u32);
                if folding {
                    // 末组可能被延长,消息处理完后统一重建
                    self.rows_dirty = true;
                }
            }
        }
    }

    /// 行在界面上的级别:开启跟随时无级别行沿用上一条已知级别
    fn display_level(&self, line: &crate::lines::Line) -> u8 {
        if self.follow_level {
            line.inherit
        } else {
            line.level
        }
    }

    /// 级别 chips 的计数口径与显示一致
    fn counts(&self) -> [u64; 7] {
        // 时间线里关掉的来源不参与计数
        if let Some(members) = &self.timeline {
            if members.iter().any(|m| !m.enabled) {
                let on: Vec<bool> = members.iter().map(|m| m.enabled).collect();
                return self.store.counts_of(&on, self.follow_level);
            }
        }
        if self.follow_level {
            self.store.follow_counts
        } else {
            self.store.counts
        }
    }

    /// 多行记录折叠只依赖「跟随上一条已知级别」;默认状态由设置决定
    fn folding(&self) -> bool {
        self.follow_level
    }

    /// 虚拟列表行数:折叠关闭时不物化 rows,行数即视图长度
    fn row_count(&self) -> usize {
        if self.rows.is_empty() {
            self.view.len()
        } else {
            self.rows.len()
        }
    }

    /// 虚拟列表第 pos 行对应的(真实行号, 折叠标记);折叠关闭时直接取视图
    fn row_at(&self, pos: usize) -> Option<(u32, Option<FoldMark>)> {
        if self.rows.is_empty() {
            self.view.get(pos).map(|&line| (line, None))
        } else {
            self.rows.get(pos).map(|r| (r.line, r.fold))
        }
    }

    /// 第 pos 行对应的真实行号
    fn row_line(&self, pos: usize) -> Option<u32> {
        if self.rows.is_empty() {
            self.view.get(pos).copied()
        } else {
            self.rows.get(pos).map(|r| r.line)
        }
    }

    fn group_expanded(&self, start: u32) -> bool {
        self.fold_state
            .get(&start)
            .copied()
            .unwrap_or(!self.fold_default)
    }

    /// 由可见行构造虚拟列表行;多行记录(两条有级别行之间的连续无级别行)
    /// 超过保留行数时,把折叠图标挂在其前一行的行首
    fn rebuild_rows(&mut self) {
        if !self.folding() {
            // 折叠关闭:行序与视图一致,不再重复物化一份 rows
            self.rows.clear();
            self.rows.shrink_to_fit();
            self.rows_dirty = false;
            return;
        }
        let levels = &self.store.lines;
        let rows = build_rows(
            &self.view,
            |i| levels[i as usize].level,
            |i| levels[i as usize].inherit,
            self.folding(),
            self.fold_default,
            self.fold_lines,
            &self.fold_state,
        );
        self.rows = rows;
        self.rows_dirty = false;
    }

    /// 设置变更后同步展示参数;跟随时会改变级别口径,需要重建可见行
    fn apply_display_settings(&mut self, follow: bool, fold_default: bool, fold_lines: usize) {
        if self.follow_level == follow
            && self.fold_default == fold_default
            && self.fold_lines == fold_lines
        {
            return;
        }
        let level_changed = self.follow_level != follow;
        self.follow_level = follow;
        self.fold_default = fold_default;
        self.fold_lines = fold_lines;
        // 默认状态/保留行数变化后,让所有折叠组回到新的默认值
        self.fold_state.clear();
        self.heights.clear();
        self.heights_w = 0.0;
        if level_changed {
            self.rebuild_view();
        } else {
            self.rebuild_rows();
            self.view_gen = self.view_gen.wrapping_add(1);
        }
    }

    /// 某日志行在虚拟列表中的位置;被折叠隐藏时先展开所在组再定位
    fn row_index(&mut self, real: u32) -> Option<usize> {
        let direct = if self.rows.is_empty() {
            self.view.iter().position(|&l| l == real)
        } else {
            self.rows.iter().position(|r| r.line == real)
        };
        if let Some(p) = direct {
            return Some(p);
        }
        if !self.folding() || self.store.lines.get(real as usize)?.level != crate::level::NONE {
            return None;
        }
        let vi = self.view.iter().position(|&l| l == real)?;
        let mut first = vi;
        while first > 0
            && self.store.lines[self.view[first - 1] as usize].level == crate::level::NONE
        {
            first -= 1;
        }
        if first == vi {
            return None;
        }
        let start = self.view[first];
        if self.group_expanded(start) {
            return None;
        }
        self.fold_state.insert(start, true);
        self.rebuild_rows();
        self.rows.iter().position(|r| r.line == real)
    }

    /// 时间线来源是否参与合并视图(非时间线标签恒为 true)
    fn member_on(&self, src: u8) -> bool {
        match &self.timeline {
            Some(m) => m.get(src as usize).is_none_or(|s| s.enabled),
            None => true,
        }
    }

    /// 行是否可见:分隔行恒显;隐藏级别、时间区间、检索过滤与表格列过滤叠加
    fn passes(&self, i: usize) -> bool {
        let line = &self.store.lines[i];
        // 时间线来源开关:关闭的来源暂不参与合并视图(数据仍在)
        if !self.member_on(line.src) {
            return false;
        }
        if line.level == SEP {
            return true;
        }
        let level = self.display_level(line);
        let l = level as usize;
        if l < LEVEL_COUNT && self.hidden[l] {
            return false;
        }
        // 时间过滤:行内时间与继承时间都参与,口径与合并排序一致
        if self.time_from.is_some() || self.time_to.is_some() {
            let Some(ts) = line.ts_ms() else { return false };
            if self.time_from.is_some_and(|lo| ts < lo) {
                return false;
            }
            if self.time_to.is_some_and(|hi| ts > hi) {
                return false;
            }
        }
        if self.filter_mode && !self.matcher.as_ref().is_none_or(|m| m.matches(&line.text)) {
            return false;
        }
        // 消息列过滤:表格视图按剥离时间戳后的显示文本判定(所见即所滤),
        // 经典视图按完整原文;两种视图下均生效,切换视图不会让过滤悄悄失效
        if let Some(f) = &self.msg_filter {
            let off = if line.ts_end != crate::timestamps::TS_END_NONE {
                line.ts_end as usize
            } else {
                0
            };
            // passes 定义在 Tab 上,口径与 AppView::is_table_view 一致
            let table = shows_table(self);
            let target = if table {
                &line.text[off..]
            } else {
                line.text.as_ref()
            };
            if !f.matcher.matches(target) {
                return false;
            }
        }
        // 扩展列值过滤(排除语义:勾掉的值与可选的无值行被隐藏)
        for (id, f) in &self.col_filters {
            if !f.active() {
                continue;
            }
            let idx = match self.enabled_cols.iter().position(|c| c == id) {
                Some(i) => i as u8,
                None => return !f.hide_missing,
            };
            let shown = self.store.fields.get(i).and_then(|spans| {
                spans.iter().find(|(c, _, _)| *c == idx).map(|(_, s, e)| {
                    let raw = &line.text[*s as usize..*e as usize];
                    // 字典列:映射后的显示值参与过滤(如按包名筛)
                    self.dictionary
                        .get(&(line.src, id.clone()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string())
                })
            });
            match shown {
                Some(v) => {
                    if f.hidden.contains(&v) {
                        return false;
                    }
                }
                None => {
                    if f.hide_missing {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// 本标签页启用的配置数量
    /// 切换本标签页的一项分析配置(不影响设置里的全局默认值)
    fn toggle_config(
        &mut self,
        configs: &[LevelConfig],
        id: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) {
        if let Some(pos) = self.enabled_ids.iter().position(|x| x == id) {
            self.enabled_ids.remove(pos);
        } else {
            self.enabled_ids.push(id.to_string());
        }
        self.recompile_with(rev, configs, shared);
        self.heights.clear();
        self.heights_w = 0.0;
        self.relevel = Some(0);
    }

    /// 用共享缓存重建本标签的级别引擎(设置变更/开关配置后调用)
    fn recompile_with(&mut self, rev: u64, configs: &[LevelConfig], shared: &mut SharedEngines) {
        shared.set_rev(rev);
        let prefer = self.prefer_ids();
        self.engine = shared.level_engine(configs, &self.enabled_ids, &prefer);
    }

    fn prefer_ids(&self) -> Vec<String> {
        prefer_for(&self.enabled_ids)
    }

    /// 时间格式配置变更后重建引擎,并按各来源的继承链重算所有行的 `ts`
    ///
    /// 继承链逐源推进(合并视图里各源仍保持自身顺序),重算后的状态写回
    /// 标签/成员,后续实时行继续沿用最后一条已知时间。
    fn restamp(&mut self, ts: Arc<TsEngine>) {
        self.ts = ts;
        let offset = crate::timestamps::local_offset_secs();
        let mut chains: Vec<Stamper> = match &self.timeline {
            Some(members) => members
                .iter()
                .map(|m| {
                    apply_infer_dates(
                        Stamper::new(self.ts.clone(), Some(m.anchor_ms), offset),
                        self.infer_dates,
                    )
                })
                .collect(),
            None => vec![apply_infer_dates(
                Stamper::new(self.ts.clone(), Some(self.anchor_ms), offset),
                self.infer_dates,
            )],
        };
        for line in &mut self.store.lines {
            if line.level == SEP {
                continue;
            }
            let Some(st) = chains.get_mut(line.src as usize) else {
                continue;
            };
            let stamp = st.stamp_end(&line.text);
            line.ts = stamp.ms;
            line.est = stamp.est;
            line.ts_end = stamp.end;
            line.ts_prec = stamp.precision;
        }
        if let Some(members) = &mut self.timeline {
            for (k, m) in members.iter_mut().enumerate() {
                if let Some(st) = chains.get(k) {
                    m.stamp = st.clone();
                }
            }
        } else if let Some(st) = chains.into_iter().next() {
            self.stamp = st;
        }
        self.heights.clear();
        self.heights_w = 0.0;
        self.rebuild_view();
    }

    fn enabled_count(&self) -> usize {
        self.enabled_ids.len()
    }

    /// 设置里的配置列表变化后,按 id 对齐本标签页的启用集合
    /// 扩展列配置变更后收敛启用集并重编译(同 reconcile_configs 语义)
    fn reconcile_cols(&mut self, configs: &[crate::columns::ColumnConfig]) {
        let ids: Vec<&str> = configs.iter().map(|c| c.id.as_str()).collect();
        self.enabled_cols.retain(|id| ids.contains(&id.as_str()));
        // 新增的配置使用设置里的默认启用值(已见过的配置保持标签页自己的选择)
        for c in configs {
            if !self.known_col_ids.iter().any(|k| k == &c.id) && c.enabled {
                self.enabled_cols.push(c.id.clone());
            }
        }
        self.known_col_ids = configs.iter().map(|c| c.id.clone()).collect();
        self.recompile_cols(configs);
        self.relevel = Some(0);
    }

    fn reconcile_configs(&mut self, configs: &[LevelConfig], rev: u64, shared: &mut SharedEngines) {
        let ids: Vec<&str> = configs.iter().map(|c| c.id.as_str()).collect();
        self.enabled_ids.retain(|id| ids.contains(&id.as_str()));
        // 新增的配置使用设置里的默认启用值(已见过的配置保持标签页自己的选择)
        for c in configs {
            if !self.known_ids.iter().any(|k| k == &c.id) && c.enabled {
                self.enabled_ids.push(c.id.clone());
            }
        }
        self.known_ids = configs.iter().map(|c| c.id.clone()).collect();
        self.recompile_with(rev, configs, shared);
        self.relevel = Some(0);
    }

    fn set_wrap(&mut self, on: bool) {
        if self.wrap != on {
            self.wrap = on;
            self.heights.clear();
            self.heights_w = 0.0;
            self.view_gen = self.view_gen.wrapping_add(1);
        }
    }
}

/// 由可见行构造虚拟列表行。
///
/// 连续的无级别行视为一条多行记录(异常堆栈等),其范围天然被有级别的行或分隔行截断;
/// 超过 `limit` 行时,只保留前 `limit` 行,并把折叠图标挂到第 `limit` 行的行首。
/// 展开态继续输出剩余行,图标仍停在同一行(改为展开箭头),点击可再次收起。
/// 没有前序级别的无级别行不折叠。
fn build_rows(
    view: &[u32],
    raw_level: impl Fn(u32) -> u8,
    inherit_level: impl Fn(u32) -> u8,
    fold: bool,
    fold_default: bool,
    limit: usize,
    state: &HashMap<u32, bool>,
) -> Vec<Row> {
    let mut out = Vec::with_capacity(view.len());
    let mut push = |line: u32, fold: Option<FoldMark>| out.push(Row { line, fold });
    if !fold {
        for &line in view {
            push(line, None);
        }
        return out;
    }
    let limit = limit.max(1);
    let mut i = 0usize;
    while i < view.len() {
        let li = view[i];
        if raw_level(li) != crate::level::NONE {
            push(li, None);
            i += 1;
            continue;
        }
        let start = i;
        while i < view.len() && raw_level(view[i]) == crate::level::NONE {
            i += 1;
        }
        let count = i - start;
        // 没有上一条已知级别可跟随(文件开头)时不折叠
        if count <= limit || inherit_level(view[start]) == crate::level::NONE {
            for &line in &view[start..i] {
                push(line, None);
            }
            continue;
        }
        let expanded = state.get(&view[start]).copied().unwrap_or(!fold_default);
        let mark = FoldMark {
            start: view[start],
            hidden: (count - limit) as u32,
            expanded,
        };
        for (n, &line) in view[start..start + limit].iter().enumerate() {
            // 图标显示在折叠内容前一行(保留前缀的最后一行)
            push(line, if n + 1 == limit { Some(mark) } else { None });
        }
        if expanded {
            for &line in &view[start + limit..i] {
                push(line, None);
            }
        }
    }
    out
}

// ---- 对话框状态 ----

/// 顶部弹层种类(手绘模态,不依赖组件弹窗)
/// 表格视图列过滤弹层的目标(标签 id 定位,弹层期间切标签不受影响)
#[derive(Clone)]
struct ColMenu {
    tab: u64,
    key: String,
    x: f32,
    y: f32,
    /// 消息列弹层的匹配开关(应用时生效)
    regex: bool,
    cs: bool,
}

/// 列宽拖拽状态:起点横坐标与拖拽前列宽
#[derive(Clone)]
struct ColResize {
    key: String,
    start_x: f32,
    start_w: f32,
}

/// CSV 单元格坐标(源行下标, 源列下标)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct CsvCell {
    row: usize,
    col: usize,
}

/// CSV 列宽拖拽状态(按列 id 记宽度,不落盘)
#[derive(Clone)]
struct CsvResize {
    tab: u64,
    col: crate::csv::ColumnId,
    start_x: f32,
    start_w: f32,
}

/// CSV 表格的列几何:每帧只算一次,行渲染与列宽拖拽共用
struct CsvLayout {
    /// (列 id, 源列下标, 宽度, 起始 x)
    cols: Vec<(crate::csv::ColumnId, usize, f32, f32)>,
    /// 行号列宽度(未显示为 0)
    row_num_w: f32,
    /// 内容总宽(行号列 + 全部可见列)
    total_w: f32,
    /// 单行高(不换行时)
    row_h: f32,
    /// 表头高
    header_h: f32,
    /// 单元格字号
    font: f32,
}

/// CSV 文档视图的每标签临时界面状态(选区/就地编辑/列过滤弹层,均不落盘)
struct CsvUi {
    /// 矩形选区起点(与 `cursor` 合成矩形范围)
    anchor: Option<CsvCell>,
    /// 当前单元格(键盘导航与粘贴锚点)
    cursor: Option<CsvCell>,
    /// 就地编辑中的单元格与输入框
    editing: Option<(CsvCell, Entity<InputState>)>,
    /// 打开的列过滤弹层(列 id, 弹出位置)
    filter: Option<(crate::csv::ColumnId, f32, f32)>,
    /// 列显隐下拉的弹出位置
    cols_menu: Option<(f32, f32)>,
    /// 分隔符下拉的弹出位置
    delim_menu: Option<(f32, f32)>,
    /// 过滤弹层里的输入框(关闭即丢弃)
    filter_input: Option<Entity<InputState>>,
    /// 过滤弹层里的匹配开关(正则 / 区分大小写)
    filter_regex: bool,
    filter_cs: bool,
    /// 纵向虚拟列表滚动句柄
    list: VirtualListScrollHandle,
    /// 横向滚动句柄(表头与网格共用,保证左右同步)
    h: ScrollHandle,
    /// 行尺寸缓存签名(可见行数/换行/字号/列宽总和/模型代数)
    sig: u64,
    /// 缓存的虚拟列表行尺寸
    sizes: Option<std::rc::Rc<Vec<Size<Pixels>>>>,
    /// 本帧的列几何(行渲染与列宽拖拽共用,每帧只算一次)
    layout: Option<std::rc::Rc<CsvLayout>>,
    /// 右键菜单弹出位置
    ctx: Option<(f32, f32)>,
    /// 最近一次单元格点击位置(⌘F 打开列过滤时用)
    last: Option<(f32, f32)>,
    /// 移动前的单元格(判断新输入框光标该放行首还是行尾)
    prev_cell: Option<CsvCell>,
    /// 待确认的破坏性操作(删除多行 / 删除有数据的列)
    confirm: Option<CsvConfirm>,
    /// 列重命名:目标列下标与输入框
    rename: Option<(usize, Entity<InputState>)>,
    /// 操作反馈(如新增行被当前筛选隐藏),显示在状态栏
    hint: Option<String>,
    /// 已关闭打开告警条(编码/二进制)
    note_dismissed: bool,
}

/// CSV 表格里需要二次确认的操作
enum CsvConfirm {
    /// 删除若干行(按 id)
    DeleteRows(Vec<crate::csv::RowId>),
    /// 删除某列(模型下标)
    DeleteColumn(usize),
}

impl Default for CsvUi {
    fn default() -> Self {
        CsvUi {
            anchor: None,
            cursor: None,
            prev_cell: None,
            editing: None,
            filter: None,
            cols_menu: None,
            delim_menu: None,
            filter_input: None,
            filter_regex: false,
            filter_cs: false,
            list: VirtualListScrollHandle::new(),
            h: ScrollHandle::new(),
            sig: 0,
            sizes: None,
            layout: None,
            ctx: None,
            last: None,
            confirm: None,
            rename: None,
            hint: None,
            note_dismissed: false,
        }
    }
}

enum Dialog {
    None,
    Ssh(SshForm),
    Url(UrlForm),
    Cmd(CmdForm),
    /// 未知 SSH 主机:首次连接时核对指纹(TOFU)
    HostKey(HostKeyForm),
    /// 时间线:给已有时间线追加来源
    AddSrc,
    /// 时间过滤(起始/结束)
    Time(TimeForm),
    /// 聚合已打开的标签到一个新时间线
    Aggregate(AggForm),
    /// 时间线检索结果:按来源分组
    SearchGroups(Vec<SearchGroup>),
}

/// 时间线检索结果中的一组(同一来源的命中行)
struct SearchGroup {
    src: u8,
    label: String,
    /// 命中行(store 下标),每组最多保留 200 条用于展示
    rows: Vec<u32>,
    /// 超出展示上限的命中数
    more: usize,
}

/// 聚合弹窗状态:勾选的标签 id(用 id 而非下标,弹窗期间关闭标签也不会错位)
struct AggForm {
    picks: Vec<u64>,
    err: Option<String>,
}

/// 时间过滤弹窗状态
struct TimeForm {
    /// 目标标签页 id(弹窗期间标签页可能被切换/关闭)
    tab: u64,
    from: Entity<InputState>,
    to: Entity<InputState>,
    err: Option<String>,
}

/// SSH 连接配置弹窗状态
struct SshForm {
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    /// 密码 / 键盘交互口令
    password: Entity<InputState>,
    path: Entity<InputState>,
    /// 认证方式:0=密码 1=键盘交互 2=私钥文件 3=Agent 4=自动
    auth: usize,
    /// 私钥文件路径(私钥文件认证时生效)
    key_path: Entity<InputState>,
    /// 私钥口令(可空)
    passphrase: Entity<InputState>,
    /// 连接代理:0=直连 1=跳板机 2=代理命令
    proxy: usize,
    /// 代理命令(shell 片段,多行)
    proxy_cmd: Entity<TextareaState>,
    /// 跳板机列表(逐跳设置)
    jump_hosts: Vec<JumpHost>,
    /// 正在编辑的跳板机(覆盖在连接表单之上)
    jump_form: Option<JumpForm>,
    /// 「记住连接」:凭据写入系统钥匙串,设置文件始终不存凭据
    remember: bool,
    /// 认证失败后重试的目标标签页 id(Some = 重新提交时替换该标签页内容)
    retry: Option<u64>,
    err: Option<String>,
    /// 0 = 打开文件,1 = 执行命令
    mode: usize,
    /// 命令模式的预设/字段
    cmd: CmdFields,
    /// 远程路径浏览器(Some = 正在浏览服务器文件,表单内容保持不动)
    browse: Option<SshBrowse>,
}

/// 跳板机编辑弹窗:字段与主连接表单一致
struct JumpForm {
    /// Some = 编辑列表中的该项,None = 新增
    edit: Option<usize>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    key_path: Entity<InputState>,
    passphrase: Entity<InputState>,
    auth: usize,
    remember: bool,
    /// 已记住的服务器(主机, 端口, 用户名)
    servers: Vec<(String, u16, String)>,
    err: Option<String>,
}

/// 表单里的认证方式 → 凭据
fn form_auth(f: &SshForm, cx: &Context<AppView>) -> SshAuth {
    let get = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
    match f.auth {
        // 键盘交互在连接时由服务器逐项提示,不预先保存口令(OTP 不能复用)
        1 => SshAuth::KeyboardInteractive(String::new()),
        2 => SshAuth::KeyFile {
            path: get(&f.key_path),
            passphrase: non_empty(get(&f.passphrase)),
        },
        3 => SshAuth::Agent,
        4 => SshAuth::Auto,
        _ => SshAuth::Password(get(&f.password)),
    }
}

/// 表单里的代理设置
fn form_proxy(f: &SshForm, cx: &Context<AppView>) -> SshProxy {
    match f.proxy {
        0 => SshProxy::None,
        1 => {
            let hosts: Vec<JumpHost> = f
                .jump_hosts
                .iter()
                .filter(|h| !h.host.trim().is_empty())
                .cloned()
                .collect();
            if hosts.is_empty() {
                SshProxy::None
            } else {
                let spec = hosts
                    .iter()
                    .map(JumpHost::addr)
                    .collect::<Vec<_>>()
                    .join(",");
                SshProxy::Jump { spec, hosts }
            }
        }
        _ => {
            let command = f.proxy_cmd.read(cx).value().trim().to_string();
            if command.is_empty() {
                SshProxy::None
            } else {
                SshProxy::Command { command }
            }
        }
    }
}

fn auth_label(auth: &SshAuth) -> String {
    match auth {
        SshAuth::Password(_) => i18n::t("ssh.auth.password").to_string(),
        SshAuth::KeyboardInteractive(_) => i18n::t("ssh.auth.keyboard").to_string(),
        SshAuth::KeyText { .. } | SshAuth::KeyFile { .. } => i18n::t("ssh.auth.key").to_string(),
        SshAuth::Agent => "Agent".to_string(),
        SshAuth::Auto => i18n::t("ssh.auth.auto").to_string(),
    }
}

fn auth_index(auth: &SshAuth) -> usize {
    match auth {
        SshAuth::Password(_) => 0,
        SshAuth::KeyboardInteractive(_) => 1,
        SshAuth::KeyFile { .. } | SshAuth::KeyText { .. } => 2,
        SshAuth::Agent => 3,
        SshAuth::Auto => 4,
    }
}

fn proxy_index(proxy: &SshProxy) -> usize {
    match proxy {
        SshProxy::None => 0,
        SshProxy::Jump { .. } => 1,
        SshProxy::Command { .. } => 2,
    }
}

fn non_empty(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// 认证失败重试时把原参数回填到表单(凭据只存在内存参数里)
fn fill_form_auth(f: &mut SshForm, auth: &SshAuth, window: &mut Window, cx: &mut Context<AppView>) {
    f.auth = auth_index(auth);
    match auth {
        SshAuth::Password(p) if !p.is_empty() => {
            f.password
                .update(cx, |s, cx| s.set_value(p.clone(), window, cx));
        }
        SshAuth::KeyFile { path, passphrase } => {
            if !path.is_empty() {
                f.key_path
                    .update(cx, |s, cx| s.set_value(path.clone(), window, cx));
            }
            if let Some(p) = passphrase {
                f.passphrase
                    .update(cx, |s, cx| s.set_value(p.clone(), window, cx));
            }
        }
        _ => {}
    }
}

/// 认证失败重试时回填代理设置
fn fill_form_proxy(
    f: &mut SshForm,
    proxy: &SshProxy,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    f.proxy = proxy_index(proxy);
    match proxy {
        SshProxy::None => {}
        SshProxy::Command { command } => {
            let light = !cx.theme().mode.is_dark();
            f.proxy_cmd.update(cx, |s, cx| {
                s.set_value(command.clone(), window, cx);
                s.set_decorations(crate::code_input::shell_decorations(command, light), cx);
            });
        }
        SshProxy::Jump { .. } => {
            let mut list = proxy.jump_list();
            let default_user = f.user.read(cx).value().trim().to_string();
            // 勾选「记住」的跳板机:从钥匙串补回凭据
            for h in &mut list {
                if h.remember {
                    let user = if h.user.trim().is_empty() {
                        default_user.as_str()
                    } else {
                        h.user.as_str()
                    };
                    if let Ok(Some(sec)) = secrets::load(&secrets::ssh_key(user, &h.host, h.port)) {
                        sec.apply_auth(&mut h.auth);
                    }
                }
            }
            f.jump_hosts = list;
        }
    }
}

/// 远程路径浏览:后台线程列举目录,结果经通道回传 UI
struct SshBrowse {
    /// 连接目标:打开浏览器时从表单取值,之后不随表单变化
    host: String,
    port: u16,
    user: String,
    auth: SshAuth,
    proxy: SshProxy,
    /// 当前目录(绝对路径)
    dir: String,
    entries: Vec<RemoteEntry>,
    /// 在途请求(Some = 正在读取目录)
    rx: Option<crossbeam_channel::Receiver<BrowseMsg>>,
    /// 等待用户核对的主机密钥与回传通道
    prompt: Option<(
        crate::session::HostKeyInfo,
        crossbeam_channel::Sender<crate::session::HostKeyDecision>,
    )>,
    err: Option<String>,
}

impl SshBrowse {
    fn loading(&self) -> bool {
        self.rx.is_some()
    }
}

/// 浏览线程回传的消息
enum BrowseMsg {
    /// 未知主机:交给面板内确认(带回落决定的通道)
    Prompt(
        crate::session::HostKeyInfo,
        crossbeam_channel::Sender<crate::session::HostKeyDecision>,
    ),
    /// 键盘交互:由顶层询问弹层实时应答(不写入配置)
    Auth(
        AuthPromptInfo,
        crossbeam_channel::Sender<Option<Vec<String>>>,
    ),
    /// 目录读取成功:解析后的绝对目录 + 条目
    Listed(String, Vec<RemoteEntry>),
    Failed(String),
}

impl SshForm {
    fn new(window: &mut Window, cx: &mut Context<AppView>) -> SshForm {
        let light = !cx.theme().mode.is_dark();
        // 密码默认掩码显示,由输入框右侧的眼睛按钮临时切换明文
        let mut mk = |ph: &'static str, masked: bool| {
            cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked))
        };
        let host = mk(i18n::t("ssh.host.placeholder"), false);
        let port = mk("22", false);
        let user = mk(i18n::t("ssh.username"), false);
        let password = mk(i18n::t("ssh.password.agent_placeholder"), true);
        let path = mk("/var/log/app.log", false);
        let key_path = mk(i18n::t("ssh.key.path_placeholder"), false);
        let passphrase = mk(i18n::t("ssh.key.passphrase_placeholder"), true);
        let proxy_cmd = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .soft_wrap(false)
                .placeholder(i18n::t("ssh.proxy.command_placeholder"))
        });
        // 代理命令框按 shell 片段着色:命令名/选项/变量/引号/注释分层显示
        proxy_cmd.update(cx, |s, cx| {
            s.set_decorations(crate::code_input::shell_decorations("", light), cx)
        });
        cx.subscribe(&proxy_cmd, |_v, e, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                let light = !cx.theme().mode.is_dark();
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    s.set_decorations(crate::code_input::shell_decorations(&text, light), cx);
                });
            }
        })
        .detach();
        port.update(cx, |s, cx| s.set_value("22", window, cx));
        SshForm {
            host,
            port,
            user,
            password,
            path,
            auth: 0,
            key_path,
            passphrase,
            proxy: 0,
            proxy_cmd,
            jump_hosts: Vec::new(),
            jump_form: None,
            remember: false,
            retry: None,
            err: None,
            mode: 0,
            cmd: CmdFields::new(window, cx),
            browse: None,
        }
    }
}

/// 候选值面板最多一次选多少个来源(再多就要求用户缩小通配范围)
const SUGGEST_MAX: usize = 8;

/// 候选值面板:字段旁就地展开的列表(不叠第二层弹窗)
#[derive(Clone)]
struct SuggestPanel {
    /// 归属字段的 key
    key: String,
    /// 过滤/通配输入,变化即过滤
    query: Entity<InputState>,
    /// 已取回的候选(剥前缀、去重、排序)
    options: Vec<String>,
    /// 已勾选的候选(多选)
    picked: Vec<String>,
    /// 是否允许多选并按通配展开
    multi: bool,
    loading: bool,
    err: Option<String>,
    rx: Option<crossbeam_channel::Receiver<Result<Vec<String>, String>>>,
}

/// 命令表单的字段部分(本机命令弹窗与 SSH 命令模式共用)
#[derive(Clone)]
struct CmdFields {
    /// None = 自定义;Some(id) = 预设 id(列表随收藏/热度重排,不能记下标)
    preset: Option<String>,
    /// 当前预设的字段输入框
    inputs: Vec<(PresetField, Entity<InputState>)>,
    /// 自定义命令行
    text: Entity<InputState>,
    /// 退出后自动重试
    restart: bool,
    /// 候选值面板(临时 UI)
    suggest: Option<SuggestPanel>,
    /// 已应用的多选:(字段 key, 值);提交时展开为多个来源
    picked: (String, Vec<String>),
    /// 选择器的过滤输入框(随表单一起保留,关闭弹窗即丢弃)
    filter: Entity<InputState>,
    /// 选择器列表滚动位置
    picker_scroll: ScrollHandle,
}

impl CmdFields {
    fn new(window: &mut Window, cx: &mut Context<AppView>) -> CmdFields {
        CmdFields {
            preset: None,
            inputs: Vec::new(),
            text: cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("command.example"))),
            restart: false,
            suggest: None,
            picked: (String::new(), Vec::new()),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("presets.filter"))),
            picker_scroll: ScrollHandle::new(),
        }
    }

    /// 切换预设/关闭面板时清掉候选状态
    fn reset_suggest(&mut self) {
        self.suggest = None;
        self.picked = (String::new(), Vec::new());
    }
}

/// 本机命令弹窗
struct CmdForm {
    fields: CmdFields,
    err: Option<String>,
}

/// 未知 SSH 主机:首次连接时核对指纹(TOFU)
struct HostKeyForm {
    tab: u64,
    info: crate::session::HostKeyInfo,
}

/// 服务器下发的键盘交互询问:连接时实时输入,不落盘
struct AuthDialog {
    host: String,
    user: String,
    title: String,
    instructions: String,
    /// (服务器提示, 是否回显, 输入框)
    fields: Vec<(String, bool, Entity<InputState>)>,
    responder: crossbeam_channel::Sender<Option<Vec<String>>>,
}

/// 待展示的键盘交互询问
struct PendingAuth {
    tab: Option<u64>,
    info: AuthPromptInfo,
    responder: crossbeam_channel::Sender<Option<Vec<String>>>,
}

/// 按预设重建字段输入框(填默认值);`preset` 传 None 表示自定义命令
fn build_preset_inputs(
    presets: &[CommandPreset],
    local: bool,
    preset: Option<&str>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Vec<(PresetField, Entity<InputState>)> {
    let Some(p) = preset.and_then(|id| command::find_for(presets, local, id)) else {
        return Vec::new();
    };
    p.fields
        .iter()
        .map(|f| {
            let ph = f.placeholder.clone();
            let e = cx.new(|cx| {
                let s = InputState::new(window, cx);
                if ph.is_empty() {
                    s
                } else {
                    s.placeholder(SharedString::from(i18n::td(&ph)))
                }
            });
            let d = f.default.clone();
            e.update(cx, |s, cx| s.set_value(d, window, cx));
            (f.clone(), e)
        })
        .collect()
}

/// 从参数回填命令表单(认证失败重试、凭据提示时用)
#[allow(clippy::too_many_arguments)]
fn fill_command_fields(
    presets: &[CommandPreset],
    local: bool,
    preset_id: &Option<String>,
    values: &BTreeMap<String, String>,
    argv: &[String],
    raw: bool,
    fields: &mut CmdFields,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    // 预设 id 查得到(含已禁用)才走预设表单,否则回退自定义命令
    let found = preset_id
        .as_deref()
        .and_then(|id| command::find_for(presets, local, id))
        .is_some();
    fields.preset = if found { preset_id.clone() } else { None };
    fields.inputs = build_preset_inputs(presets, local, fields.preset.as_deref(), window, cx);
    if found {
        for (f, e) in &fields.inputs {
            if let Some(v) = values.get(&f.key) {
                let v = v.clone();
                e.update(cx, |s, cx| s.set_value(v, window, cx));
            }
        }
    } else {
        let text = if raw {
            argv.join(" ")
        } else {
            command::display(argv)
        };
        fields
            .text
            .update(cx, |s, cx| s.set_value(text, window, cx));
    }
}

/// URL(HTTP)打开弹窗状态:网址 + 可选 Basic 认证
struct UrlForm {
    url: Entity<InputState>,
    /// 0 无 / 1 Basic / 2 Bearer / 3 API Key / 4 自定义头
    auth: usize,
    user: Entity<InputState>,
    password: Entity<InputState>,
    token: Entity<InputState>,
    header_name: Entity<InputState>,
    header_value: Entity<InputState>,
    /// 「记住凭据」:凭据写入系统钥匙串
    remember: bool,
    /// 认证失败后重试的目标标签页 id(Some = 重新提交时替换该标签页内容)
    retry: Option<u64>,
    err: Option<String>,
}

impl UrlForm {
    fn new(window: &mut Window, cx: &mut Context<AppView>) -> UrlForm {
        // 凭据类字段默认掩码显示(可点输入框右侧的眼睛按钮临时切换明文)
        let mut mk = |ph: &'static str, masked: bool| {
            cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked))
        };
        UrlForm {
            url: mk("https://example.com/app.log", false),
            auth: 0,
            user: mk(i18n::t("ssh.username"), false),
            password: mk(i18n::t("ssh.password"), true),
            token: mk("Bearer token", true),
            header_name: mk("X-API-Key", false),
            header_value: mk(i18n::t("http.header.value"), true),
            remember: false,
            retry: None,
            err: None,
        }
    }
}

/// 设置面板状态:改动直接写入 `AppView.settings` 并立即生效(VS Code 式,无保存按钮)
struct SettingsDialog {
    /// 当前分类:0 外观与显示 1 日志与性能 2 分析配置 3 连接
    tab: usize,
    /// 设置搜索框:跨分类过滤;为空时按分类浏览
    search: Entity<InputState>,
    sel_config: usize,
    /// 规则编辑输入框:(正则代码框, 标志),与选中配置的 rules 对齐
    rule_inputs: Vec<(Entity<TextareaState>, Entity<InputState>)>,
    /// 时间格式配置页:选中的配置下标
    ts_sel: usize,
    /// 时间格式配置编辑:名称 + 每条格式一个输入框
    ts_name: Entity<InputState>,
    ts_inputs: Vec<Entity<TextareaState>>,
    /// 内置时间格式配置是否已解锁编辑(默认只读)
    ts_unlock: bool,
    /// 每条格式输入框是否有语法错误(逐行红框提示)
    ts_bad: Vec<bool>,
    /// 格式校验失败的说明
    ts_err: Option<String>,
    // —— 扩展列配置编辑 ——
    /// 选中的扩展列下标
    col_sel: usize,
    /// 是否处于列编辑态:仅在用户点选某列或点「新建」后为真。为假时右侧编辑
    /// 表单与列表高亮都不显示(默认不留选中,避免凭空展示上一列的表单)。
    col_editing: bool,
    /// 选中列的名称与提取正则输入框
    col_name: Entity<InputState>,
    col_regex: Entity<TextareaState>,
    /// 选中列的建议宽度(px,空 = 默认)
    col_width: Entity<InputState>,
    /// 选中列的省略方式
    col_ellipsis: crate::columns::Ellipsis,
    /// 正则校验失败说明
    col_err: Option<String>,
    /// 待确认删除的扩展列 id(有预设引用时先二次确认;None = 无确认在途)
    col_del_confirm: Option<String>,
    /// 扩展列操作提示(如恢复内置列后的反馈)
    col_notice: Option<String>,
    /// 保存/恢复等操作的提示
    ts_notice: Option<String>,
    /// 正则着色装饰基于哪个主题生成(None = 尚未生成,主题切换后据此重算)
    deco_light: Option<bool>,
    // 数值参数(文本输入,停止输入后防抖生效)
    poll_ms: Entity<InputState>,
    max_lines: Entity<InputState>,
    max_mb: Entity<InputState>,
    initial_mb: Entity<InputState>,
    tail_mb: Entity<InputState>,
    /// 最近打开保存条数
    recents_limit: Entity<InputState>,
    /// 多行记录折叠行数
    fold_lines: Entity<InputState>,
    // —— CSV/TSV 文档视图默认值(分隔符/表头用按钮组,无需输入框)——
    /// 表格字号(pt)
    csv_font_size: Entity<InputState>,
    /// 自动加载的行数上限
    csv_max_rows: Entity<InputState>,
    /// 自动加载的字节上限(MB)
    csv_max_mb: Entity<InputState>,
    // 字形:界面/日志字号 + 字体族(空 = 系统默认)
    ui_font_size: Entity<InputState>,
    log_font_size: Entity<InputState>,
    ui_font_family: Entity<InputState>,
    log_font_family: Entity<InputState>,
    // 级别颜色(暗/亮各 7 个 hex 输入)
    color_dark: Vec<Entity<InputState>>,
    color_light: Vec<Entity<InputState>>,
    hl_dark: Entity<InputState>,
    hl_light: Entity<InputState>,
    // 取色器状态:与上面的 hex 输入一一对应,点击色块打开取色器
    pick_dark: Vec<Entity<ColorPickerState>>,
    pick_light: Vec<Entity<ColorPickerState>>,
    pick_hl_dark: Entity<ColorPickerState>,
    pick_hl_light: Entity<ColorPickerState>,
    /// 最近一次自动保存时间(页头「已自动保存」提示)
    saved_at: Option<Instant>,
    // —— 已保存的 SSH 主机管理 ——
    /// 正在编辑的条目(None = 只浏览)
    host_edit: Option<HostEdit>,
    h_name: Entity<InputState>,
    h_host: Entity<InputState>,
    h_port: Entity<InputState>,
    h_user: Entity<InputState>,
    /// 默认私钥文件(可空)
    h_key: Entity<InputState>,
    /// 代理:空 = 直连;`command:`/`!` 前缀 = 代理命令;其余 = 跳板机
    h_proxy: Entity<InputState>,
    host_err: Option<String>,
    /// 导入等操作的提示(成功/失败)
    host_notice: Option<String>,
    /// URL 凭据删除等操作的提示
    url_cred_notice: Option<String>,
    /// 配置导入/导出的提示
    cfg_notice: Option<String>,
    /// 内置配置是否已解锁编辑(默认只读;切换配置或重开面板时回到只读)
    cfg_unlock: bool,
    /// 正在录制快捷键的动作 id(None = 未录制)
    capture: Option<String>,
    /// 快捷键相关提示
    sc_notice: Option<String>,
    // —— 命令预设管理 ——
    /// 正在编辑的预设(None = 只浏览)
    preset_edit: Option<PresetEdit>,
    p_name: Entity<InputState>,
    p_argv: Entity<TextareaState>,
    p_local: bool,
    p_ssh: bool,
    /// 字段定义(打开命令时填写的输入框)
    p_fields: Vec<PresetFieldEdit>,
    /// 取值命令(打开前执行,取 stdout 第一个词)
    p_resolve: Vec<PresetResolveEdit>,
    /// 打开后自动启用的级别配置 id(None = 不指定)
    p_level_cfg: Option<String>,
    /// 扩展列引用勾选(保存时写回 preset.column_config_ids)
    p_cols: Vec<String>,
    /// 字典映射命令编辑行(保存时写回 preset.map_specs)
    p_maps: Vec<PresetMapEdit>,
    p_err: Option<String>,
    p_notice: Option<String>,
    // —— 设置页滚动句柄:新增条目后把新项滚进可视区域 ——
    /// 页面级滚动句柄:单页瀑布流(8 个分类顺序堆叠在这一个滚动区里)
    page: ScrollHandle,
    /// 各分类在该页里的顶层子项下标(用于滚动位置 ↔ 分类互查)
    section_ix: Vec<usize>,
    /// 当前视野所在的分类(由滚动位置算出,驱动左侧导航高亮)
    active_section: usize,
    /// 待执行的分类跳转(点击导航后置位,渲染帧消费并滚动)
    pending_jump: Option<usize>,
    /// 跳转刚发出时屏蔽一次滚动高亮判定(跳转仍未生效,避免高亮被旧偏移覆盖)
    jump_guard: bool,
}

/// 已保存主机的编辑目标
#[derive(Clone, Copy, PartialEq, Eq)]
enum HostEdit {
    /// 新增(未落盘)
    New,
    /// 编辑第 i 条
    Existing(usize),
}

/// 命令预设的编辑目标
#[derive(Clone, Copy, PartialEq, Eq)]
enum PresetEdit {
    New,
    Existing(usize),
}

/// 预设「字段」的一行编辑控件
struct PresetFieldEdit {
    key: Entity<InputState>,
    label: Entity<InputState>,
    default: Entity<InputState>,
    placeholder: Entity<InputState>,
    optional: bool,
    /// 候选值命令(一行一个参数;空 = 不提供候选列表)
    suggest_argv: Entity<TextareaState>,
    /// 候选值的每行前缀(如 `package:`)
    strip_prefix: Entity<InputState>,
    /// 是否允许多选并按通配展开
    multi: bool,
}

/// 预设「取值命令」的一行编辑控件
struct PresetResolveEdit {
    key: Entity<InputState>,
    argv: Entity<TextareaState>,
}

/// 字典映射命令编辑行:目标列 id + argv(每行一个参数)
#[derive(Clone)]
struct PresetMapEdit {
    /// 选中的扩展列配置 id
    key: String,
    argv: Entity<TextareaState>,
}

/// 取色器的写回目标
#[derive(Clone, Copy)]
enum PickTarget {
    LevelDark(usize),
    LevelLight(usize),
    HighlightDark,
    HighlightLight,
}

/// 需要防抖生效的设置项(文本输入停止后才写入设置,避免打字中间值生效)
#[derive(Clone, Copy, PartialEq, Eq)]
enum SetField {
    PollMs,
    MaxLines,
    /// 单标签字节预算(MB)
    MaxMb,
    InitialMb,
    TailMb,
    UiFontSize,
    LogFontSize,
    FontFamily,
    RuleText,
    /// 时间格式配置:格式串
    TsFormat,
    /// 最近打开保存条数
    RecentsLimit,
    /// 多行记录折叠行数
    FoldLines,
    /// CSV 表格字号(pt)
    CsvFontSize,
    /// CSV 自动加载行数上限
    CsvMaxRows,
    /// CSV 自动加载字节上限(MB)
    CsvMaxMb,
}

/// 虚拟列表行尺寸缓存
struct RowsCache {
    /// (tab_id, 可见行数, 视图代次, 换行, 可用宽度, 表格视图)
    key: (u64, usize, u64, bool, f32, bool),
    /// 构建 sizes 时已测量的高度数:自动换行测量推进时只补算新增区间,不整帧重建
    measured: usize,
    sizes: Rc<Vec<Size<Pixels>>>,
}

impl RowsCache {
    fn new() -> Self {
        Self {
            key: (0, usize::MAX, 0, false, 0.0, false),
            measured: 0,
            sizes: Rc::new(Vec::new()),
        }
    }

    fn invalidate(&mut self) {
        self.key = (0, usize::MAX, 0, false, 0.0, false);
        self.measured = 0;
    }
}

/// 当前进程最大常驻内存(RSS)。extern 直连 `getrusage`,避免只为读一个数引入 libc 依赖;
/// macOS 返回字节、Linux 返回 KB,这里统一换算成字节;失败返回 0。
#[cfg(not(windows))]
fn rss_bytes() -> u64 {
    // 只用前 3 个字段,但结构体必须预留出完整 rusage 的大小(macOS/glibc 均为 144B)
    #[repr(C)]
    struct RUsage {
        ru_utime: [i64; 2],
        ru_stime: [i64; 2],
        ru_maxrss: i64,
        _rest: [i64; 20],
    }
    extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }
    let mut ru = RUsage {
        ru_utime: [0; 2],
        ru_stime: [0; 2],
        ru_maxrss: 0,
        _rest: [0; 20],
    };
    // SAFETY:结构体按平台 rusage 布局预留了完整空间,系统写入不会越界
    if unsafe { getrusage(0, &mut ru) } != 0 || ru.ru_maxrss <= 0 {
        return 0;
    }
    if cfg!(target_os = "macos") {
        ru.ru_maxrss as u64
    } else {
        ru.ru_maxrss as u64 * 1024
    }
}

/// Windows 无 `getrusage`,读不出 RSS(返回 0,关于页只显示日志数据占用)
#[cfg(windows)]
fn rss_bytes() -> u64 {
    0
}

/// 字节数 → 人类可读(MB / KB)
fn format_memory(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.0} MB", bytes as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", bytes / 1024)
    }
}

/// 配置变更后每帧重判定的行数
const RELEVEL_CHUNK: usize = 100_000;

/// 每帧最多测量多少行自动换行高度
const MEASURE_CHUNK: usize = 800;

/// 「显示时间戳」列宽(px):13pt 等宽下 "HH:MM:SS.mmm" 留足余量
const TS_W: f32 = 100.0;
/// 时间线:行首来源色标列宽
const SRC_W: f32 = 26.0;

/// 折叠图标列宽(px):开启「跟随上一条级别」时所有行统一预留,避免文本左右跳
const FOLD_W: f32 = 16.0;

/// 表格视图:行号列默认宽
const LINE_W: f32 = 52.0;
/// 表格视图:级别徽标列默认宽
const LEVEL_W: f32 = 46.0;
/// 表格视图:扩展列默认宽
const EXT_W: f32 = 120.0;

/// 设置页命令预设表:第一列(预设命令)宽度(px),各行左对齐成列
const PRESET_COL1_W: f32 = 260.0;
/// 设置页命令预设表:第三列(操作)宽度(px),容纳收藏/禁用/复制或编辑/删除
const PRESET_ACT_W: f32 = 120.0;
/// 表格视图:表头高度(随日志字号缩放,字号调大时表头要跟着高)
fn header_h() -> f32 {
    theme::log_scaled(26.0).max(22.0)
}

/// 表格视图的一列:渲染、表头与列宽计算共用同一份
struct ColumnSpec {
    /// 列宽(0 = flex 占满剩余空间,仅消息列)
    width: f32,
    /// 持久化用的列 id(None = 不持久化,如折叠列)
    key: Option<String>,
    /// 表头文案(折叠列/经典模式无表头)
    title: Option<SharedString>,
    /// 表头是否提供过滤入口
    filter: bool,
    /// 内容超出宽度时的省略方式(仅扩展列按配置生效;其它列用默认中间省略)
    ellipsis: crate::columns::Ellipsis,
}

impl AppView {
    /// 是否按日志表格渲染(表头 + 时间戳剥离 + 列过滤)。判定见 `shows_table`。
    fn is_table_view(&self) -> bool {
        self.tabs
            .get(self.active.min(self.tabs.len().saturating_sub(1)))
            .is_some_and(shows_table)
    }

    /// 当前标签页的列清单(表格视图)。经典模式返回 None(沿用既有常量布局)。
    ///
    /// 与 row_sizes 的 gutter 计算、表头渲染共用,列宽取设置里的持久化值。
    fn table_cols(&self) -> Option<(Vec<ColumnSpec>, f32)> {
        if !self.is_table_view() {
            return None;
        }
        let t = self
            .tabs
            .get(self.active.min(self.tabs.len().saturating_sub(1)))?;
        let is_timeline = t.timeline.as_ref().is_some_and(|m| !m.is_empty());
        let show_ts = shows_time_column(t, self.settings.show_timestamps);
        let mut cols = Vec::new();
        // 左右内边距 + 已累计的列宽(消息列 flex 不计)
        let mut gutter = 24.0f32;
        let hidden = &t.hidden_cols;
        let mut push = |spec: ColumnSpec, w: f32, gutter: &mut f32| {
            // 标签页手动隐藏的列直接略过(消息列不可隐藏,见 col_hidden)
            if col_hidden(spec.key.as_deref(), hidden) {
                return;
            }
            if spec.width > 0.0 {
                *gutter += w;
            }
            cols.push(spec);
        };
        let def_el = crate::columns::Ellipsis::default();
        if t.follow_level && t.params.is_some() && t.is_log() {
            push(
                ColumnSpec {
                    width: FOLD_W,
                    // 折叠列是行内功能图标,不可隐藏,故无 key(不参与列显隐过滤)
                    key: None,
                    title: None,
                    filter: false,
                    ellipsis: def_el,
                },
                FOLD_W,
                &mut gutter,
            );
        }
        if is_timeline {
            push(
                ColumnSpec {
                    width: SRC_W,
                    key: Some("src".into()),
                    title: Some(SharedString::from(i18n::t("table.col.src"))),
                    filter: true,
                    ellipsis: def_el,
                },
                SRC_W,
                &mut gutter,
            );
        }
        if show_ts {
            // 日期列宽度按"该日志实际显示的时间格式长度"动态计算,不用固定值:
            // 到毫秒的 logcat 与只有日期的 syslog 所需宽度差一倍。
            let w = self
                .col_width_setting("time")
                .unwrap_or_else(|| self.time_col_width(t));
            push(
                ColumnSpec {
                    width: w,
                    key: Some("time".into()),
                    title: Some(SharedString::from(i18n::t("table.col.time"))),
                    filter: true,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        if self.settings.show_line_numbers {
            let w = self.col_width("line", LINE_W);
            push(
                ColumnSpec {
                    width: w,
                    key: Some("line".into()),
                    title: Some(SharedString::from(i18n::t("table.col.line"))),
                    filter: false,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        {
            // 级别列宽度按当前设置(级别名 + 徽标内边距)算,不写死 46
            let w = self
                .col_width_setting("level")
                .unwrap_or_else(|| self.level_col_width());
            push(
                ColumnSpec {
                    width: w,
                    key: Some("level".into()),
                    title: Some(SharedString::from(i18n::t("configs.level"))),
                    filter: true,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        // 扩展列:列序号即启用列表下标;被删除/关闭的配置自然不出现
        for (idx, id) in t.enabled_cols.iter().enumerate() {
            if !t.col_engine.has_col(idx as u8) {
                continue;
            }
            let name = self
                .settings
                .column_configs
                .iter()
                .find(|c| &c.id == id)
                .map(|c| i18n::td(&c.name))
                .unwrap_or_else(|| id.clone());
            // 宽度优先级:命令预设覆盖 > 列配置值 > 内置默认
            let cfg = self.settings.column_configs.iter().find(|c| &c.id == id);
            let ov = t.preset_column_overrides.iter().find(|o| &o.key == id);
            let w = ov
                .map(|o| o.width)
                .filter(|v| *v > 0.0)
                .or_else(|| self.col_width_setting(id))
                .or_else(|| cfg.map(|c| c.width).filter(|v| *v > 0.0))
                .unwrap_or(EXT_W);
            let ellipsis = ov
                .and_then(|o| o.ellipsis)
                .or_else(|| cfg.map(|c| c.ellipsis))
                .unwrap_or(def_el);
            push(
                ColumnSpec {
                    width: w.clamp(Self::col_min_w(), 800.0),
                    key: Some(id.clone()),
                    title: Some(SharedString::from(name)),
                    filter: true,
                    ellipsis,
                },
                w.clamp(Self::col_min_w(), 800.0),
                &mut gutter,
            );
        }
        // 消息列占据剩余全部区域;是否换行由系统设置(自动换行开关)决定
        push(
            ColumnSpec {
                width: 0.0,
                key: Some("message".into()),
                title: Some(SharedString::from(i18n::t("table.col.message"))),
                filter: true,
                ellipsis: def_el,
            },
            0.0,
            &mut gutter,
        );
        Some((cols, gutter))
    }

    /// 列宽:设置持久化值优先,缺省回落内置默认
    fn col_width(&self, key: &str, default: f32) -> f32 {
        self.col_width_setting(key).unwrap_or(default)
    }

    /// 列宽下限(随字号缩放):字号调大后列太窄会连一个字符都放不下
    fn col_min_w() -> f32 {
        theme::log_scaled(32.0).max(24.0)
    }

    /// 用户手动拖拽过的列宽(没拖过则为 None,交给动态计算)
    fn col_width_setting(&self, key: &str) -> Option<f32> {
        self.settings
            .table_col_widths
            .get(key)
            .copied()
            .filter(|w| *w >= Self::col_min_w())
            .map(|w| w.min(800.0))
    }

    /// 日志区等宽字体的单字符宽度(px),随日志字号缩放。
    ///
    /// 基准:13pt 等宽数字/字母约 7.2px。所有按字符数估算列宽的地方都必须
    /// 用它,否则用户改字号后列宽估算全错(窄了截断、宽了浪费)。
    fn log_char_w() -> f32 {
        theme::log_scaled(7.2)
    }

    /// 时间列宽度:按该标签实际会出现的时间文本长度估算。
    ///
    /// 表格视图显示 `YYYY-MM-DD HH:MM:SS.mmm` 共 23 字符;若日志精度不到毫秒
    /// (如 syslog 只有 `HH:MM:SS`),实际文本更短,宽度也可相应收窄。
    fn time_col_width(&self, t: &Tab) -> f32 {
        use crate::timestamps::Precision;
        // 取该标签见到的最高精度(推算值按 Fraction,保守按毫秒算)
        let prec = t
            .store
            .lines
            .iter()
            .find(|l| l.level != SEP && l.ts_end != crate::timestamps::TS_END_NONE)
            .map(|l| l.ts_prec)
            .unwrap_or(Precision::Fraction);
        if !shows_table(t) {
            // 经典视图是紧凑的 `HH:MM:SS.mmm`,沿用原宽度
            return TS_W;
        }
        let chars = match prec {
            Precision::Date => 10,     // YYYY-MM-DD
            Precision::Minute => 16,   // YYYY-MM-DD HH:MM
            Precision::Second => 19,   // YYYY-MM-DD HH:MM:SS
            Precision::Fraction => 23, // + .mmm
        };
        // 按当前日志字号算字符宽,再留少量内边距
        (chars as f32 * Self::log_char_w() + theme::log_scaled(14.0))
            .clamp(theme::log_scaled(70.0), theme::log_scaled(240.0))
    }

    /// 级别列宽度:按当前级别名里最长的一个(含徽标内边距)计算
    fn level_col_width(&self) -> f32 {
        let names = crate::level::level_names();
        let max_chars = names
            .iter()
            .map(|n| n.chars().filter(|c| c.is_ascii()).count())
            .max()
            .unwrap_or(5);
        // 徽标字号略小于正文(log_scaled(10.0)),按比例折算字符宽
        let badge_cw = theme::log_scaled(7.2) * (10.0 / 13.0);
        (max_chars as f32 * badge_cw + theme::log_scaled(24.0))
            .clamp(theme::log_scaled(38.0), theme::log_scaled(130.0))
    }

    /// 消息列的显示投影起点(剥离行首时间戳原文的字节偏移;不剥离时为 0)
    ///
    /// **必须同时满足「表格视图」与「时间列正在显示」**:只剥离不显示会让
    /// 时间戳从界面上彻底消失(消息列裁掉、时间列又不存在),等于丢数据。
    fn message_offset(table: bool, show_ts: bool, line: &crate::lines::Line) -> usize {
        if table && show_ts && line.ts_end != crate::timestamps::TS_END_NONE {
            line.ts_end as usize
        } else {
            0
        }
    }
}

/// 把按原文计算的高亮区间平移并裁剪进显示坐标系(表格视图剥离时间戳前缀后)
fn project_ranges(
    ranges: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    off: usize,
    len: usize,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    if off == 0 {
        return ranges;
    }
    ranges
        .into_iter()
        .filter_map(|(r, st)| {
            let end = r.end.min(len + off);
            if end <= off {
                return None;
            }
            Some(((r.start.saturating_sub(off))..(end - off), st))
        })
        .collect()
}

/// 链接区间同样平移;完全落在前缀里的链接(如时间戳内的路径)被丢弃
fn project_links(links: &[links::Link], off: usize, len: usize) -> Vec<links::Link> {
    if off == 0 {
        return links.to_vec();
    }
    links
        .iter()
        .filter_map(|l| {
            let end = l.end.min(len + off);
            if end <= off {
                return None;
            }
            let mut l = l.clone();
            l.start = l.start.saturating_sub(off);
            l.end = end - off;
            Some(l)
        })
        .collect()
}

/// 按设置决定是否允许日期推算(缺年/缺日期时用锚点补齐)。
///
/// 关闭后 syslog 类(无年份)与只有时刻的日志不再编造日期,这些行时间为空。
fn apply_infer_dates(st: Stamper, allow: bool) -> Stamper {
    if allow {
        st
    } else {
        st.without_date_inference()
    }
}

/// 时间列是否显示。经典视图里「显示时间戳」是可选的行首列(默认关,因为消息里
/// 本就带时间);表格视图里时间列是核心列——不显示就只能把时间挤在消息里,表格
/// 失去意义,所以默认开。用户仍可在设置里关掉(关掉时消息列也不再剥离,时间不丢)。
fn shows_time_column(t: &Tab, setting_on: bool) -> bool {
    // 时间线必须显示时间,否则合并顺序看不懂
    if t.timeline.as_ref().is_some_and(|m| !m.is_empty()) {
        return true;
    }
    // 代码/JSON 文本标签与欢迎页/设置页没有「输出时间」的概念。
    // 注意代码标签是有 params 的(Local 文件),所以判 code 而不是 params。
    if t.is_code() || t.params.is_none() {
        return false;
    }
    shows_table(t) || setting_on
}

/// 标签是否按日志表格渲染:表格标志 + 有真实日志源 + 不是代码视图。
///
/// 三个条件缺一不可——`table` 会从 `blank()` 携带默认值进入代码/JSON 文本标签,
/// 只靠标志会让代码视图套上日志表头(且工具栏切换对它隐藏,用户无法自救)。
fn shows_table(t: &Tab) -> bool {
    t.table && t.params.is_some() && t.is_log()
}

/// 某列 key 是否被本标签页手动隐藏。
///
/// 消息列(`"message"`)不可隐藏:它是每行的正文,隐藏后整表只剩时间与级别,
/// 表格失去意义。`key` 为 `None`(无 key 的列)按不隐藏处理。
fn col_hidden(key: Option<&str>, hidden: &[String]) -> bool {
    match key {
        Some(k) if k != "message" => hidden.iter().any(|h| h == k),
        _ => false,
    }
}

/// 把 `csv::CsvDoc` 的解析错误文本拆成(行号, 说明)。约定格式为 `"行号|说明"`,
/// 无分隔符时整串作为说明(`csv.rs` 只在解析失败时产生该格式)。
fn split_parse_error(e: &str) -> (String, String) {
    match e.split_once('|') {
        Some((line, msg)) => (line.to_string(), msg.to_string()),
        None => (String::new(), e.to_string()),
    }
}

fn is_hex_color(s: &str) -> bool {
    let t = s.trim().trim_start_matches('#');
    t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit())
}

/// 值过滤勾选行的元素 id(FNV-1a 足够;只要求同一弹层内稳定且互异)
fn simple_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 为选中配置重建规则输入框(切换配置/增删规则后调用);文本改动防抖重判级别
/// 正则一侧是「代码框」:多行输入框 + 语法着色装饰,Enter 提交而不换行
fn dlg_rebuild_rules(
    d: &mut SettingsDialog,
    rules: &[crate::level::Rule],
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    d.rule_inputs.clear();
    let light = !cx.theme().mode.is_dark();
    for r in rules {
        let re = {
            let text = r.regex.clone();
            let e = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(1)
                    .soft_wrap(false) // 正则不折行:超长时在框内横向滚动
                    .submit_on_enter(true) // Enter 提交而不插入换行
            });
            e.update(cx, |s, cx| {
                s.set_value(text.clone(), window, cx);
                s.set_decorations(crate::code_input::decorations(&text, light), cx);
            });
            e
        };
        let fl = {
            let e = cx.new(|cx| InputState::new(window, cx));
            e.update(cx, |s, cx| s.set_value(r.flags.clone(), window, cx));
            e
        };
        // 正则框:每次改动重算着色 + 防抖写回设置;Enter/失焦立即提交
        cx.subscribe(&re, |v, e, ev: &InputEvent, cx| match ev {
            InputEvent::Change => {
                let light = !cx.theme().mode.is_dark();
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
                v.schedule_set_field(SetField::RuleText, cx);
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => {
                v.commit_set_field(SetField::RuleText, cx)
            }
            _ => {}
        })
        .detach();
        cx.subscribe(&fl, |v, _e, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                v.schedule_set_field(SetField::RuleText, cx);
            }
        })
        .detach();
        d.rule_inputs.push((re, fl));
    }
    d.deco_light = Some(light);
}

/// 取色器颜色 → 六位 hex(忽略透明度,与设置文件里的 #rrggbb 对齐)
fn color_hex6(color: Hsla) -> String {
    let s = color.to_hex();
    let t = s.trim_start_matches('#');
    format!("#{}", &t[..t.len().min(6)])
}

/// 按 hex 创建取色器状态(供色块使用)
fn new_color_picker(
    hex: &str,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<ColorPickerState> {
    let color = theme::hex(hex);
    cx.new(|cx| ColorPickerState::new(window, cx).default_value(color))
}

/// 字号显示:去掉多余小数(13 → "13",12.5 → "12.5")
fn format_size(v: f32) -> String {
    format!("{:.2}", v)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

/// 字节量可读化(小文件显示 KB)
fn fmt_size(bytes: u64) -> String {
    if bytes < (1 << 20) {
        format!("{:.1} KB", bytes as f64 / (1 << 10) as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / (1 << 20) as f64)
    }
}

/// 远端文件修改时间(Unix 秒 → 本地 `MM-DD HH:MM`,未知时返回空)
fn fmt_mtime(secs: i64) -> String {
    if secs <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

/// 估算自动换行后的行高(按字符宽度比例折行)
fn estimate_row_height(text: &str, wrap_w: f32, char_w: f32, row_h: f32) -> f32 {
    if wrap_w <= 1.0 || char_w <= 0.0 {
        return row_h;
    }
    let cols = (wrap_w / char_w).max(1.0) as usize;
    let mut lines = 1usize;
    let mut cur = 0usize;
    for ch in text.chars() {
        let w = if (ch as u32) >= 0x2E80 { 2 } else { 1 };
        if cur + w > cols {
            lines += 1;
            cur = 0;
        }
        cur += w;
    }
    row_h * lines as f32
}

/// 测量单行高度(保留 window/font 形参以便后续精确测量)
fn measure_row_height(
    _window: &mut Window,
    text: &str,
    _font: &gpui_kit::Font,
    font_size: f32,
    row_h: f32,
    wrap_w: f32,
) -> f32 {
    estimate_row_height(text, wrap_w, font_size * 0.6, row_h)
}

/// 合并检索高亮与链接样式:按边界切分,输出升序、互不重叠的区间
/// (SelectableText::highlights 要求区间有序且不重叠)
/// 代码视图一行的高亮:取整份文本预计算的行级着色(syntect 跨行状态),映射主题色
///
/// 区间为行内字节偏移,可能延伸到换行符位置,裁剪到行内容长度内。
fn code_row_highlights(
    spans: &crate::code::DocSpans,
    row: usize,
    row_len: usize,
    pal: &'static Palette,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    use crate::code::Class;
    spans
        .row(row)
        .iter()
        .filter_map(|(s, e, class)| {
            let color = match class {
                Class::Comment => pal.code_comment,
                Class::Str => pal.code_str,
                Class::Number => pal.code_num,
                Class::Keyword => pal.code_kw,
                Class::Key => pal.code_key,
            };
            let s = *s as usize;
            let e = (*e as usize).min(row_len);
            (e > s).then(|| {
                (
                    s..e,
                    HighlightStyle {
                        color: Some(theme::hex(color)),
                        ..Default::default()
                    },
                )
            })
        })
        .collect()
}

/// 将行内 ANSI 样式解析成当前主题下的文本高亮区间。
fn ansi_row_highlights(
    spans: &[AnsiSpan],
    pal: &'static Palette,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    spans
        .iter()
        .filter_map(|span| {
            let mut fg = span.style.fg().map(|c| ansi_color(c, pal));
            let mut bg = span.style.bg().map(|c| ansi_color(c, pal));
            if span.style.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            let mut style = HighlightStyle {
                color: fg,
                background_color: bg,
                ..Default::default()
            };
            if span.style.bold() {
                style.font_weight = Some(gpui_kit::FontWeight::BOLD);
            }
            if span.style.italic() {
                style.font_style = Some(gpui_kit::FontStyle::Italic);
            }
            if span.style.dim() {
                style.fade_out = Some(0.6);
            }
            if span.style.underline() {
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: fg,
                    wavy: false,
                });
            }
            if span.style.strikethrough() {
                style.strikethrough = Some(gpui_kit::StrikethroughStyle {
                    thickness: px(1.0),
                    color: fg,
                });
            }
            (style != HighlightStyle::default())
                .then_some((span.start as usize..span.end as usize, style))
        })
        .collect()
}

/// ANSI 索引色 → 当前主题色;16–231 为 6×6×6 色立方,232–255 为灰阶。
fn ansi_color(color: AnsiColor, pal: &Palette) -> Hsla {
    match color {
        AnsiColor::Indexed(n) if n < 16 => theme::hex(pal.ansi[n as usize]),
        AnsiColor::Indexed(n) if n >= 232 => {
            let v = 8 + 10 * (n - 232);
            theme::rgb(v, v, v)
        }
        AnsiColor::Indexed(n) => {
            const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
            let n = n - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            theme::rgb(LEVELS[r as usize], LEVELS[g as usize], LEVELS[b as usize])
        }
        AnsiColor::Rgb(r, g, b) => theme::rgb(r, g, b),
    }
}

fn merge_row_highlights(
    ansi: &[(std::ops::Range<usize>, HighlightStyle)],
    searched: &[(usize, usize)],
    links: &[links::Link],
    link_color: Hsla,
    hl_bg: Hsla,
    hl_fg: Hsla,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut cuts: Vec<usize> =
        Vec::with_capacity(ansi.len() * 2 + searched.len() * 2 + links.len() * 2);
    for (range, _) in ansi {
        cuts.push(range.start);
        cuts.push(range.end);
    }
    for &(s, e) in searched {
        cuts.push(s);
        cuts.push(e);
    }
    for l in links {
        cuts.push(l.start);
        cuts.push(l.end);
    }
    if cuts.is_empty() {
        return Vec::new();
    }
    cuts.sort_unstable();
    cuts.dedup();

    let underline = UnderlineStyle {
        thickness: px(1.0),
        color: Some(link_color),
        wavy: false,
    };
    let mut out: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    for w in cuts.windows(2) {
        let (s, e) = (w[0], w[1]);
        if s >= e {
            continue;
        }
        let in_link = links.iter().any(|l| l.start <= s && e <= l.end);
        let in_search = searched.iter().any(|&(a, b)| a <= s && e <= b);
        let ansi_style = ansi
            .iter()
            .find(|(range, _)| range.start <= s && e <= range.end)
            .map(|(_, style)| *style);
        if ansi_style.is_none() && !in_link && !in_search {
            continue;
        }
        let mut style = ansi_style.unwrap_or_default();
        if in_link {
            // 链接优先保留主题色;ANSI 背景/字重仍保留
            style.color = Some(link_color);
            style.underline = Some(underline);
        }
        if in_search {
            // 检索命中用高对比文字色 + 加粗,保证在多种底色上都能看清
            if !in_link {
                style.color = Some(hl_fg);
            }
            style.background_color = Some(hl_bg);
            style.font_weight = Some(gpui_kit::FontWeight::BOLD);
            style.fade_out = None;
        }
        // 与上一段样式相同且首尾相接时合并
        if let Some((range, prev)) = out.last_mut() {
            if *prev == style && range.end == s {
                range.end = e;
                continue;
            }
        }
        out.push((s..e, style));
    }
    out
}

/// 菜单里的链接标签过长时截断(按字符边界,避免撑宽菜单)
fn short_link(text: &str) -> String {
    const MAX: usize = 48;
    if text.chars().count() <= MAX {
        return text.to_string();
    }
    let mut s: String = text.chars().take(MAX - 1).collect();
    s.push('…');
    s
}

/// 把窗口坐标映射为行内字节位置,返回鼠标下的链接(无命中返回 None)
fn link_at_cursor(
    window: &Window,
    text: &str,
    links: &[links::Link],
    bounds: Bounds<Pixels>,
    wrap: bool,
    mono: &SharedString,
) -> Option<links::Link> {
    if links.is_empty() {
        return None;
    }
    let pointer = window.mouse_position();
    if !bounds.contains(&pointer) {
        return None;
    }
    // bounds 为文本容器边界,文字从容器左上角开始
    let local_x = pointer.x - bounds.left();
    if local_x < px(0.0) {
        return None;
    }
    let font_size = px(theme::log_scaled(13.0));
    let line_height = px(theme::row_h());
    let font = gpui_kit::font(mono.clone());
    let run = TextRun {
        len: text.len(),
        font: font.clone(),
        color: gpui_kit::transparent_black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };

    let index = if wrap {
        // 换行模式:按文本区宽度重新排版,再用行内坐标定位(支持多视觉行)
        let text_w = bounds.size.width;
        if text_w <= px(1.0) {
            return None;
        }
        let lines = window
            .text_system()
            .shape_text(
                SharedString::from(text.to_string()),
                font_size,
                &[run],
                Some(text_w),
                None,
            )
            .ok()?;
        let line = lines.first()?;
        let local_y = pointer.y - bounds.top();
        line.index_for_position(point(local_x, local_y), line_height)
            .ok()?
    } else {
        let layout = window
            .text_system()
            .layout_line(text, font_size, &[run], None);
        layout.index_for_x(local_x)?
    };

    links
        .iter()
        .find(|l| index >= l.start && index < l.end)
        .cloned()
}

/// 主视图:持有全部标签与全局 UI 状态
pub struct AppView {
    /// 菜单栏命令(渲染时消费,需要 Window)
    pending_menu: Option<MenuCmd>,
    tabs: Vec<Tab>,
    active: usize,
    /// 多选待聚合的标签 id(⌘/Ctrl+点击标签加入;聚合后清空)
    tab_pick: Vec<u64>,
    settings: Settings,
    next_tab_id: u64,
    search_input: Entity<InputState>,
    /// 日志区滚动句柄(粘底/跳转)
    list: VirtualListScrollHandle,
    /// 虚拟列表行尺寸缓存
    rows_cache: RowsCache,
    /// 强制贴底后的宽限窗口:期间不解除跟随(吸收触板惯性产生的残余滚动事件)
    suppress_follow_until: Option<Instant>,
    /// 离开底部的连续轮询次数(去抖:连续 2 次才解除跟随)
    off_bottom_frames: u32,
    /// 当前弹层(SSH / URL)
    dialog: Dialog,
    /// 设置面板状态(仅在设置标签页存在时有效)
    settings_panel: Option<SettingsDialog>,
    /// 配置多选下拉框的弹出位置(窗口坐标)
    config_menu: Option<(f32, f32)>,
    /// 状态栏编码切换菜单的弹出位置(窗口坐标)
    encoding_menu: Option<(f32, f32)>,
    /// 表格视图列过滤弹层:(标签 id, 列 key, 弹出位置)
    col_menu: Option<ColMenu>,
    /// 列显隐下拉(工具栏「列」按钮):当前标签页 id + 锚点坐标
    col_vis_menu: Option<(u64, f32, f32)>,
    /// 表格视图列宽拖拽中的状态(拖拽期间渲染全窗覆盖层接鼠标移动)
    col_resize: Option<ColResize>,
    /// CSV 列宽拖拽中的状态
    csv_resize: Option<CsvResize>,
    /// CSV 文档视图的临时界面状态(按标签 id;关标签时清理)
    csv_ui: HashMap<u64, CsvUi>,
    /// 列过滤弹层里消息列的输入框状态(弹层关闭即丢弃)
    col_menu_input: Option<Entity<InputState>>,
    /// 打开弹层时聚合的扩展列值清单(值, 行数) + 无值行数
    col_menu_values: Option<(Vec<(String, u64)>, u64)>,
    /// 值清单上方的筛选框(按名称过滤清单内容;弹层关闭即丢弃)
    col_menu_values_input: Option<Entity<InputState>>,
    /// 列过滤弹层的滚动句柄(跨帧保持位置;换列时归零)
    col_menu_scroll: ScrollHandle,
    /// 设置版本号:变更后驱动各标签重编译引擎
    settings_rev: u64,
    /// 跨标签共享的编译产物(时间戳引擎 + 级别引擎缓存)
    engines: SharedEngines,
    /// 凭据相关的一次性提示(状态栏展示,成功后清空)
    cred_notice: Option<String>,
    /// 欢迎页「清除最近打开」的二次确认状态
    recents_confirm: bool,
    /// CSV 保存前发现磁盘被外部改动时的覆盖确认状态
    confirm_overwrite: bool,
    /// 关闭前待确认未保存修改的 CSV 标签 id(保存 / 放弃 / 取消)
    csv_close_ask: Option<u64>,
    /// 是否已有一次防抖落盘在排队(避免每次改动都写文件)
    save_scheduled: bool,
    /// 文本输入防抖的代数:同一设置项只有最后一次定时器生效
    debounce_gen: u64,
    /// 已排队的(设置项, 代数),用于丢弃过期提交
    pending_commits: Vec<(SetField, u64)>,
    /// 子线程报告认证失败后的待处理重试(标签页 id, 参数, 错误);下一帧弹出连接表单
    auth_retry: Option<(u64, SourceParams, String)>,
    /// 等待确认的未知主机(标签页 id, 主机密钥);按到达顺序逐个弹窗
    host_key_queue: Vec<(u64, crate::session::HostKeyInfo)>,
    /// 待展示的键盘交互询问(连接时由服务器下发)
    auth_queue: Vec<PendingAuth>,
    /// 正在展示的键盘交互询问
    auth_dialog: Option<AuthDialog>,
    /// 根节点焦点:快捷键(⌘T/⌘K… )的接收者
    focus_handle: FocusHandle,
    /// CSV 编辑期的 Tab 键拦截器:单元格输入框会在 action 分发阶段吞掉 Tab,
    /// 只能在此(keystroke 拦截器,先于 action)提前接管。常驻订阅需持有以防被丢弃。
    csv_tab_interceptor: Option<gpui_kit::Subscription>,
    /// 鼠标上方的短提示(如「已复制」),到期由 poll 清理
    toast: Option<Toast>,
    /// 「关于」页的更新检查状态
    update_state: UpdateState,
    /// 更新检查的结果通道(None = 没有在途请求)
    update_rx: Option<crossbeam_channel::Receiver<Result<Option<Release>, String>>>,
    /// 标题栏「检查更新」的结果提示(仅由标题栏图标发起时出现)
    bar_update: Option<BarUpdate>,
}

/// 标题栏「检查更新」的结果提示
struct BarUpdate {
    /// 到期时间;None = 保持显示,直到再次检查
    until: Option<Instant>,
}

/// 轻量 toast:在鼠标位置上方短暂提示一条消息
struct Toast {
    text: String,
    /// 触发时的鼠标位置(窗口坐标)
    at: gpui_kit::Point<Pixels>,
    /// 过期时间
    until: Instant,
}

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

    fn open_local(&mut self, path: String) {
        self.open_source(SourceParams::Local { path }, false);
    }

    /// 新建空白标签页:内嵌「打开日志源」表单,不启动 worker
    ///
    /// 每次点击都新建:旧实现遇到已存在的空白页会静默切过去,而当前就在空白页时
    /// `switch_tab` 因 `i == active` 直接返回,表现为「点 + 没有反应」
    /// (Windows 上从开始菜单启动即空白页,最容易碰到)。
    fn add_blank_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    fn open_in_tab(&mut self, ti: usize, params: SourceParams, remember: bool) {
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

    /// 新建时间线标签页;已存在空时间线时直接切过去,避免堆空页
    fn add_timeline_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.timeline.as_ref().is_some_and(|m| m.is_empty()))
        {
            self.dialog = Dialog::None;
            self.switch_tab(i, window, cx);
            return;
        }
        let mut t = Tab::timeline(&self.settings, self.settings_rev, &mut self.engines);
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.dialog = Dialog::None;
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }

    /// 给时间线标签追加一个来源(同一来源可以加多次:例如两台机器上的同名日志)
    ///
    /// `label` 覆盖来源条上的名称(多包 logcat 用「预设名 · 包名」区分,其余为 `None`)。
    fn add_timeline_member(&mut self, ti: usize, params: SourceParams, label: Option<String>) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        if tab.timeline.is_none() {
            return;
        }
        let plan = command_plan(&self.settings, &params);
        let (cmd_tx, msg_rx) = tail::spawn(
            params.clone(),
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            None, // 编码自动识别
        );
        let anchor_ms = source_anchor_ms(&params);
        let offset = crate::timestamps::local_offset_secs();
        let member = TlSrc {
            id: self.next_tab_id,
            label: label.unwrap_or_else(|| params.label()),
            params: params.clone(),
            enabled: true,
            cmd_tx,
            msg_rx,
            stamp: apply_infer_dates(
                Stamper::new(tab.ts.clone(), Some(anchor_ms), offset),
                tab.infer_dates,
            ),
            prev_level: crate::level::NONE,
            splitter: LineSplitter::new(),
            anchor_ms,
            bytes: 0,
            total: 0,
            loading: None,
            err: None,
            note: None,
            no_follow: false,
            done: false,
            encoding: None,
            encoding_choice: None,
        };
        self.next_tab_id += 1;
        if let Some(members) = tab.timeline.as_mut() {
            members.push(member);
        }
        // 命令源(如 logcat)可能需要额外的级别配置:补进本标签页并重判定
        let extra = Tab::command_level_configs(&self.settings, &params);
        let configs = &self.settings.configs;
        let mut changed = false;
        for id in extra {
            if !tab.enabled_ids.contains(&id) {
                tab.enabled_ids.push(id);
                changed = true;
            }
        }
        if changed {
            tab.recompile_with(self.settings_rev, configs, &mut self.engines);
            tab.relevel = Some(0);
        }
    }

    /// 能否被聚合:已打开具体来源的普通标签(时间线/欢迎页/设置页/代码页除外)
    fn can_aggregate(t: &Tab) -> bool {
        t.timeline.is_none() && t.params.is_some() && !t.welcome && !t.settings && t.is_log()
    }

    /// 把若干已打开的标签聚合成一个新的时间线标签
    ///
    /// 接管各自的「行数据 + worker 通道 + 时间/级别继承链」,不重新读取来源
    /// (命令源因此不会二次执行);聚合后原标签关闭。
    fn aggregate_tabs(
        &mut self,
        picks: &[u64],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut idxs: Vec<usize> = Vec::new();
        let mut ids: Vec<u64> = Vec::new();
        for id in picks {
            let Some(i) = self.tabs.iter().position(|t| t.id == *id) else {
                continue;
            };
            if Self::can_aggregate(&self.tabs[i]) && !idxs.contains(&i) {
                idxs.push(i);
                ids.push(*id);
            }
        }
        idxs.sort_unstable();
        if idxs.len() < 2 {
            return false;
        }
        // 先取出(留空占位)再倒序删除,避免下标漂移
        let mut taken: Vec<Tab> = Vec::new();
        for &i in &idxs {
            let t = std::mem::replace(
                &mut self.tabs[i],
                Tab::blank(&self.settings, self.settings_rev, &mut self.engines),
            );
            taken.push(t);
        }
        for &i in idxs.iter().rev() {
            self.tabs.remove(i);
        }
        // 原标签的待确认主机等附属状态一并清理(worker 不 Stop:它已交给成员)
        self.host_key_queue.retain(|(t, _)| !ids.contains(t));
        self.tab_pick.retain(|t| !ids.contains(t));
        if let Dialog::Time(f) = &self.dialog {
            if ids.contains(&f.tab) {
                self.dialog = Dialog::None;
            }
        }

        let mut tl = Tab::timeline(&self.settings, self.settings_rev, &mut self.engines);
        tl.id = self.next_tab_id;
        self.next_tab_id += 1;
        tl.follow = true;
        let mut members: Vec<TlSrc> = Vec::new();
        let mut agg_src: Vec<AggSrc> = Vec::new();
        // 级别配置取并集:命令源带自己的配置(如 logcat),否则后续实时行判级会变
        let mut enabled = tl.enabled_ids.clone();
        for mut t in taken {
            let Some(params) = t.params.clone() else {
                continue;
            };
            // 取消聚合时按这份快照重新打开原标签
            agg_src.push(AggSrc {
                title: t.display_title(),
                title_id: t.title_id,
                params: params.clone(),
                enabled_ids: t.enabled_ids.clone(),
                anchor_ms: t.anchor_ms,
            });
            let src = members.len() as u8;
            // 级别继承链从原标签最后一条已知级别接上(时间继承链直接沿用 Stamper)
            let prev_level = t.store.last_level();
            let lines = std::mem::take(&mut t.store.lines);
            let fields = std::mem::take(&mut t.store.fields);
            // 未成行的残行交给成员自己的切行器,避免尾部半行丢失
            let mut splitter = LineSplitter::new();
            splitter.adopt(t.store.take_partial());
            let done = t.loading.is_none();
            members.push(TlSrc {
                id: t.id,
                label: t.display_title(),
                params,
                enabled: true,
                cmd_tx: t.cmd_tx.clone(),
                msg_rx: t.msg_rx.clone(),
                stamp: t.stamp.clone(),
                prev_level,
                splitter,
                anchor_ms: t.anchor_ms,
                bytes: t.store.bytes_loaded,
                total: t.store.total_size,
                loading: t.loading,
                err: t.err.clone(),
                note: t.exit_note.clone(),
                no_follow: t.no_follow,
                done,
                encoding: t.encoding.clone(),
                encoding_choice: t.encoding_choice.clone(),
            });
            // worker 已交给时间线成员，原标签 Drop 时不要 Stop
            t.worker_handed_off = true;
            tl.store.adopt_block(lines, fields, src);
            for id in &t.enabled_ids {
                if !enabled.contains(id) {
                    enabled.push(id.clone());
                }
            }
        }
        // can_aggregate 保证每个被取出的标签都有 params,这里只是防御性断言
        debug_assert!(members.len() >= 2);
        tl.timeline = Some(members);
        tl.agg_src = agg_src;
        tl.enabled_ids = enabled;
        self.engines.set_rev(self.settings_rev);
        let tl_configs = self.settings.configs.clone();
        let tl_prefer = tl.prefer_ids();
        tl.engine = self
            .engines
            .level_engine(&tl_configs, &tl.enabled_ids, &tl_prefer);
        tl.rebuild_view();
        self.tabs.push(tl);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        let q = self.tabs[self.active].query.clone();
        self.search_input
            .update(cx, |s, cx| s.set_value(q, window, cx));
        cx.notify();
        true
    }

    /// 把设置面板切到指定页(0 外观 / 6 快捷键 / 7 关于)
    fn settings_goto(&mut self, page: usize) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = page.min(SETTINGS_PAGE_COUNT.saturating_sub(1));
        }
    }

    /// 取消聚合:关闭时间线,按快照把原标签重新打开(来源会重新读取)
    fn ungroup_timeline(&mut self, ti: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ti >= self.tabs.len() || self.tabs[ti].agg_src.is_empty() {
            return;
        }
        let srcs = std::mem::take(&mut self.tabs[ti].agg_src);
        self.close_tab(ti, window, cx);
        let start = self.tabs.len();
        for s in srcs {
            let mut t = Tab::open(
                &self.settings,
                s.params,
                self.settings_rev,
                &mut self.engines,
            );
            t.id = self.next_tab_id;
            self.next_tab_id += 1;
            t.title = s.title;
            t.title_id = s.title_id;
            t.enabled_ids = s.enabled_ids;
            t.anchor_ms = s.anchor_ms;
            self.tabs.push(t);
        }
        self.active = start.min(self.tabs.len().saturating_sub(1));
        self.rows_cache.invalidate();
        cx.notify();
    }

    /// ⌘/Ctrl+点击标签:加入或移出待聚合集合
    fn toggle_tab_pick(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(pos) = self.tab_pick.iter().position(|x| *x == id) {
            self.tab_pick.remove(pos);
        } else if self
            .tabs
            .iter()
            .any(|t| t.id == id && Self::can_aggregate(t))
        {
            self.tab_pick.push(id);
        }
        cx.notify();
    }

    /// 打开聚合弹窗:默认勾选全部可聚合的标签,`seed` 指定的那个一定在列表里
    fn open_aggregate_dialog(&mut self, seed: Option<u64>, cx: &mut Context<Self>) {
        let mut picks: Vec<u64> = Vec::new();
        for t in &self.tabs {
            if Self::can_aggregate(t) {
                picks.push(t.id);
            }
        }
        if let Some(id) = seed {
            if self
                .tabs
                .iter()
                .any(|t| t.id == id && Self::can_aggregate(t))
                && !picks.contains(&id)
            {
                picks.push(id);
            }
        }
        self.dialog = Dialog::Aggregate(AggForm { picks, err: None });
        cx.notify();
    }

    fn toggle_agg_pick(&mut self, id: u64, cx: &mut Context<Self>) {
        let Dialog::Aggregate(f) = &mut self.dialog else {
            return;
        };
        if let Some(pos) = f.picks.iter().position(|x| *x == id) {
            f.picks.remove(pos);
        } else {
            f.picks.push(id);
        }
        f.err = None;
        cx.notify();
    }

    fn agg_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Aggregate(f) = &self.dialog else {
            return;
        };
        let picks = f.picks.clone();
        if !self.aggregate_tabs(&picks, window, cx) {
            if let Dialog::Aggregate(f) = &mut self.dialog {
                f.err = Some(i18n::t("agg.need_two").into());
            }
            cx.notify();
            return;
        }
        self.dialog = Dialog::None;
        cx.notify();
    }

    /// 切换某个来源是否参与合并视图
    fn toggle_timeline_member(&mut self, ti: usize, k: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = tab.timeline.as_mut() else {
            return;
        };
        let Some(m) = members.get_mut(k) else {
            return;
        };
        m.enabled = !m.enabled;
        tab.rebuild_matched();
        tab.rebuild_view();
        if tab.match_cursor >= tab.matched.len() {
            tab.match_cursor = 0;
        }
        cx.notify();
    }

    /// 从时间线里移除一个来源:停掉 worker 并抽掉它的行(其余来源序号顺延)
    fn remove_timeline_member(&mut self, ti: usize, k: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = tab.timeline.as_mut() else {
            return;
        };
        if k >= members.len() {
            return;
        }
        let m = members.remove(k);
        let _ = m.cmd_tx.send(Cmd::Stop);
        tab.store.remove_source(k as u8);
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.rebuild_matched();
        tab.rebuild_view();
        cx.notify();
    }

    /// 时间线里挑本地文件(与欢迎页同一套系统文件选择器)
    fn timeline_browse(&mut self, ti: usize, cx: &mut Context<Self>) {
        let id = self.tabs.get(ti).map(|t| t.id);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let files: Vec<String> = paths
                    .into_iter()
                    .filter(|p| p.is_file())
                    .filter_map(|p| p.to_str().map(str::to_string))
                    .collect();
                if !files.is_empty() {
                    this.update(cx, |v, _cx| {
                        for path in files {
                            let params = SourceParams::Local { path };
                            match id.and_then(|id| {
                                v.tabs
                                    .iter()
                                    .position(|t| t.id == id && t.timeline.is_some())
                            }) {
                                Some(ti) => v.add_timeline_member(ti, params, None),
                                None => v.open_source(params, false),
                            }
                        }
                    })
                    .ok();
                }
            }
        })
        .detach();
    }

    /// 打开时间过滤弹窗(回填当前区间)
    fn open_time_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tabs.get(self.active) else {
            return;
        };
        let (tab_id, from, to) = (t.id, t.time_from, t.time_to);
        let off = crate::timestamps::local_offset_secs();
        let fmt = |ms: Option<i64>| {
            ms.map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_default()
        };
        let (from_txt, to_txt) = (fmt(from), fmt(to));
        let ph = SharedString::from(i18n::t("timeline.time.placeholder"));
        let mut mk = |text: String| {
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph.clone());
                st.set_value(text, window, cx);
                st
            })
        };
        let from_e = mk(from_txt);
        let to_e = mk(to_txt);
        self.dialog = Dialog::Time(TimeForm {
            tab: tab_id,
            from: from_e,
            to: to_e,
            err: None,
        });
    }

    /// 应用时间过滤:空输入表示该侧不限
    fn time_apply(&mut self, cx: &mut Context<Self>) {
        let Dialog::Time(f) = &self.dialog else {
            return;
        };
        let (tab_id, from_txt, to_txt) = (
            f.tab,
            f.from.read(cx).value().to_string(),
            f.to.read(cx).value().to_string(),
        );
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab_id) else {
            self.dialog = Dialog::None;
            return;
        };
        let off = crate::timestamps::local_offset_secs();
        // 只有时刻时按「当前视图里最后一行的时间」补齐日期,符合用户看到的内容
        let ref_ms = self.tabs[ti]
            .store
            .lines
            .iter()
            .rev()
            .find_map(|l| l.ts_ms())
            .unwrap_or_else(crate::timestamps::now_ms);
        let ts_engine = std::sync::Arc::new(TsEngine::compile(&self.settings.ts_configs));
        let mut bad = false;
        let from = match crate::timestamps::parse_bound(
            &from_txt,
            ts_engine.clone(),
            ref_ms,
            off,
            false,
        ) {
            Ok(v) => v,
            Err(_) => {
                bad = true;
                None
            }
        };
        let to = match crate::timestamps::parse_bound(&to_txt, ts_engine, ref_ms, off, true) {
            Ok(v) => v,
            Err(_) => {
                bad = true;
                None
            }
        };
        if bad {
            if let Dialog::Time(f) = &mut self.dialog {
                f.err = Some(i18n::t("timeline.time.invalid").to_string());
            }
            return;
        }
        if from.zip(to).is_some_and(|(a, b)| a > b) {
            if let Dialog::Time(f) = &mut self.dialog {
                f.err = Some(i18n::t("timeline.time.order").to_string());
            }
            return;
        }
        let tab = &mut self.tabs[ti];
        tab.time_from = from;
        tab.time_to = to;
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.match_cursor = 0;
        tab.sel_anchor = None;
        tab.sel_focus = None;
        tab.rebuild_matched();
        tab.rebuild_view();
        self.dialog = Dialog::None;
        self.rows_cache.invalidate();
        if self.tabs.get(ti).is_some_and(|t| t.row_count() > 0) {
            self.list.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(600));
    }

    /// 清除时间过滤
    fn time_clear(&mut self, cx: &mut Context<Self>) {
        if self.active >= self.tabs.len() {
            return;
        }
        let ti = self.active;
        let tab = &mut self.tabs[ti];
        tab.time_from = None;
        tab.time_to = None;
        tab.fold_state.clear();
        tab.heights.clear();
        tab.heights_w = 0.0;
        tab.rebuild_matched();
        tab.rebuild_view();
        self.dialog = Dialog::None;
        self.rows_cache.invalidate();
        cx.notify();
    }

    /// 从系统拖入本地文件:每个文件单独在新标签页打开(目录与非法路径忽略)
    fn handle_file_drop(&mut self, paths: &ExternalPaths) {
        self.open_system_paths(paths.paths().to_vec());
    }

    /// 打开一批本地文件(拖入与系统「打开方式」共用):时间线标签里的
    /// 非代码文件追加为来源,其余每份日志新开一页
    fn open_system_paths(&mut self, paths: Vec<std::path::PathBuf>) {
        // 拖到时间线标签里 = 追加来源;拖到普通标签照旧每份日志新开一页
        let tl = self
            .tabs
            .get(self.active)
            .filter(|t| t.timeline.is_some())
            .map(|t| t.id);
        for p in paths {
            if p.is_dir() {
                continue;
            }
            let Some(s) = p.to_str().map(str::to_string) else {
                continue;
            };
            match tl.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
                Some(ti) if kind_for_path(&s) == DocKind::Log => {
                    self.add_timeline_member(ti, SourceParams::Local { path: s }, None);
                }
                _ => self.open_local(s),
            }
        }
    }

    /// 日志内链接:URL 以 HTTP 日志源在新标签页打开;路径按当前源解析后在新标签页打开
    fn open_from_link(&mut self, kind: LinkKind, text: String) {
        match kind {
            LinkKind::Url => {
                // 非 http/https 无法作为日志源,交给系统默认程序处理
                if !text.starts_with("http://") && !text.starts_with("https://") {
                    let _ = open::that(&text);
                    return;
                }
                self.open_source(
                    SourceParams::Http {
                        url: text,
                        auth: crate::source::HttpAuthKind::None,
                        user: None,
                        password: None,
                        token: None,
                        header_name: None,
                        header_value: None,
                    },
                    false,
                );
            }
            LinkKind::Path => {
                let params = match self.tabs.get(self.active).and_then(|t| t.params.clone()) {
                    Some(SourceParams::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                        path,
                    }) => {
                        // 相对路径按当前远端日志所在目录解析
                        let is_abs = text.starts_with('/')
                            || (text.len() >= 2 && text.as_bytes()[1] == b':');
                        let p = if is_abs {
                            text.clone()
                        } else {
                            let dir = std::path::Path::new(&path)
                                .parent()
                                .map(|d| d.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            format!("{dir}/{text}")
                        };
                        SourceParams::Ssh {
                            host,
                            port,
                            user,
                            auth,
                            proxy,
                            path: p,
                        }
                    }
                    _ => SourceParams::Local { path: text },
                };
                self.open_source(params, false);
            }
        }
    }

    /// 打开任意源:新标签 + 记录最近打开。
    /// 参数缺凭据时先尝试从系统钥匙串回填;取不到则继续打开,由 worker 报错(欢迎页路径会弹表单补录)。
    fn open_source(&mut self, mut params: SourceParams, remember: bool) {
        if let Some(msg) = self.fill_from_keyring(&mut params) {
            self.cred_notice = Some(msg);
        }
        // 本地 CSV/TSV 与代码/配置文件:用对应的文档视图打开,不启动 tail worker
        if let SourceParams::Local { path } = &params {
            if let Some(mut t) =
                document_tab_for_path(&self.settings, path, self.settings_rev, &mut self.engines)
            {
                t.id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
                self.dialog = Dialog::None;
                self.rows_cache.invalidate();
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
        t.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(t);
        self.active = self.tabs.len() - 1;
        self.dialog = Dialog::None;
        self.record_recent_opt(params, remember);
    }

    /// 用钥匙串补齐参数中缺失的凭据;返回 None 表示无需凭据或已补齐
    fn fill_from_keyring(&mut self, params: &mut SourceParams) -> Option<String> {
        if !params.needs_secret() {
            return None;
        }
        let key = key_of_params(params)?;
        match secrets::load(&key) {
            Ok(Some(sec)) if sec.apply(params) => None,
            Ok(_) => Some(i18n::t("ssh.creds.missing").into()),
            Err(e) => Some(i18n::tf("ssh.creds.reenter", &[("e", e)])),
        }
    }

    /// 跳板机勾选「记住」时,凭据同样只进钥匙串(以跳自己的 user@host:port 为键)
    fn remember_jump_secrets(params: &SourceParams) {
        let (proxy, default_user) = match params {
            SourceParams::Ssh { proxy, user, .. } => (proxy, user.as_str()),
            SourceParams::Command {
                target: ExecTarget::Ssh { proxy, user, .. },
                ..
            } => (proxy, user.as_str()),
            _ => return,
        };
        let SshProxy::Jump { hosts, .. } = proxy else {
            return;
        };
        for h in hosts {
            if !h.remember {
                continue;
            }
            let sec = Secret::from_auth(&h.auth);
            if sec.is_empty() {
                continue;
            }
            let user = if h.user.trim().is_empty() {
                default_user
            } else {
                h.user.as_str()
            };
            let _ = secrets::save(&secrets::ssh_key(user, &h.host, h.port), &sec);
        }
    }

    /// 记录最近打开:设置文件里永远只存脱敏参数;勾选「记住连接」时把凭据写入系统钥匙串
    fn record_recent_opt(&mut self, params: SourceParams, remember: bool) {
        if remember {
            Self::remember_jump_secrets(&params);
        }
        let secret = Secret::from_params(&params);
        let key = key_of_params(&params);
        let mut remembered = false;
        if remember {
            if let Some(k) = key.as_deref() {
                if !secret.is_empty() {
                    match secrets::save(k, &secret) {
                        Ok(()) => {
                            remembered = true;
                            self.cred_notice = None;
                        }
                        Err(e) => {
                            self.cred_notice =
                                Some(i18n::tf("ssh.creds.session_only", &[("e", e)]));
                        }
                    }
                }
            }
        }
        // 未新写入时,以钥匙串中是否已有条目为准(决定欢迎页是否提供「清除凭据」)
        if !remembered && !params.has_secret() {
            if let Some(k) = key.as_deref() {
                remembered = matches!(secrets::load(k), Ok(Some(_)));
            }
        }
        let stored = params.sanitized();
        let label = stored.label();
        let recents = &mut self.settings.recents;
        recents.retain(|r| r.label != label);
        recents.insert(
            0,
            Recent {
                label,
                params: stored,
                remembered,
            },
        );
        recents.truncate(self.settings.recents_limit.max(1));
        store::save(&self.settings);
    }

    fn switch_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn close_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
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
    fn close_other_tabs(&mut self, keep: usize, window: &mut Window, cx: &mut Context<Self>) {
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

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    /// 界面字体族:设置为空时跟随主题内置 UI 字体
    fn ui_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.ui_font_family.trim();
        if f.is_empty() {
            cx.theme().font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }

    /// 日志字体族:设置为空时跟随主题内置等宽字体
    fn log_font(&self, cx: &gpui_kit::App) -> SharedString {
        let f = self.settings.log_font_family.trim();
        if f.is_empty() {
            cx.theme().mono_font_family.clone()
        } else {
            SharedString::from(f.to_string())
        }
    }

    // ---- 打开文件 ----

    /// 空白标签页的「浏览…」:选一个本地文件后直接在该标签页打开
    fn welcome_browse(&mut self, ti: usize, cx: &mut Context<Self>) {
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

    fn close_dialog(&mut self) {
        self.dialog = Dialog::None;
    }

    /// 构建设置面板:输入框直接绑定 live 设置,改动即时(或防抖)生效
    fn make_settings_dialog(&self, window: &mut Window, cx: &mut Context<Self>) -> SettingsDialog {
        let mk = |v: String, window: &mut Window, cx: &mut Context<Self>| {
            let e = cx.new(|cx| InputState::new(window, cx));
            e.update(cx, |s, cx| s.set_value(v, window, cx));
            e
        };
        // 数字输入:步进/上下键按 step 增减,失焦时按 min/max 收敛(与提交逻辑一致)
        let mkn = |v: String,
                   step: f64,
                   min: Option<f64>,
                   max: Option<f64>,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            let e = cx.new(|cx| {
                let s = InputState::new(window, cx).step(step);
                let s = match min {
                    Some(min) => s.min(min),
                    None => s,
                };
                match max {
                    Some(max) => s.max(max),
                    None => s,
                }
            });
            e.update(cx, |s, cx| s.set_value(v, window, cx));
            e
        };
        let s = &self.settings;
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::t("settings.search.placeholder"))
        });
        let color_dark: Vec<Entity<InputState>> = s
            .level_colors_hex(false)
            .into_iter()
            .map(|c| mk(c, window, cx))
            .collect();
        let color_light: Vec<Entity<InputState>> = s
            .level_colors_hex(true)
            .into_iter()
            .map(|c| mk(c, window, cx))
            .collect();
        let pick_dark: Vec<Entity<ColorPickerState>> = s
            .level_colors_hex(false)
            .iter()
            .map(|c| new_color_picker(c, window, cx))
            .collect();
        let pick_light: Vec<Entity<ColorPickerState>> = s
            .level_colors_hex(true)
            .iter()
            .map(|c| new_color_picker(c, window, cx))
            .collect();
        let mut dlg = SettingsDialog {
            tab: 0,
            search: search.clone(),
            sel_config: 0,
            rule_inputs: Vec::new(),
            ts_sel: 0,
            ts_name: mk(
                s.ts_configs
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                window,
                cx,
            ),
            ts_inputs: Vec::new(),
            ts_bad: Vec::new(),
            ts_unlock: false,
            ts_err: None,
            col_sel: 0,
            col_editing: false,
            col_name: mk(String::new(), window, cx),
            col_regex: cx.new(|cx| {
                let mut st = TextareaState::new(window, cx)
                    .rows(1)
                    .soft_wrap(false)
                    .submit_on_enter(true);
                st.set_value(String::new(), window, cx);
                st
            }),
            col_width: mk(String::new(), window, cx),
            col_ellipsis: crate::columns::Ellipsis::default(),
            col_err: None,
            col_del_confirm: None,
            col_notice: None,
            ts_notice: None,
            deco_light: None,
            poll_ms: mkn(s.poll_ms.to_string(), 100.0, Some(200.0), None, window, cx),
            max_lines: mkn(
                s.max_lines.to_string(),
                1000.0,
                Some(1000.0),
                None,
                window,
                cx,
            ),
            max_mb: mkn(
                s.max_mb.to_string(),
                16.0,
                Some(16.0),
                Some(4096.0),
                window,
                cx,
            ),
            initial_mb: mkn(
                s.initial_mb.to_string(),
                1.0,
                Some(1.0),
                Some(512.0),
                window,
                cx,
            ),
            tail_mb: mkn(
                s.tail_mb.to_string(),
                1.0,
                Some(1.0),
                Some(512.0),
                window,
                cx,
            ),
            recents_limit: mkn(
                s.recents_limit.to_string(),
                1.0,
                Some(1.0),
                Some(500.0),
                window,
                cx,
            ),
            fold_lines: mkn(
                s.fold_lines.to_string(),
                1.0,
                Some(1.0),
                Some(99.0),
                window,
                cx,
            ),
            csv_font_size: mkn(
                format_size(s.csv.font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            csv_max_rows: mkn(
                s.csv.max_rows.to_string(),
                1000.0,
                Some(1000.0),
                None,
                window,
                cx,
            ),
            csv_max_mb: mkn(
                s.csv.max_mb.to_string(),
                1.0,
                Some(1.0),
                Some(4096.0),
                window,
                cx,
            ),
            ui_font_size: mkn(
                format_size(s.ui_font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            log_font_size: mkn(
                format_size(s.log_font_size),
                0.5,
                Some(theme::FONT_SIZE_MIN as f64),
                Some(theme::FONT_SIZE_MAX as f64),
                window,
                cx,
            ),
            ui_font_family: mk(s.ui_font_family.clone(), window, cx),
            log_font_family: mk(s.log_font_family.clone(), window, cx),
            color_dark,
            color_light,
            hl_dark: mk(s.highlight_dark.clone(), window, cx),
            hl_light: mk(s.highlight_light.clone(), window, cx),
            pick_dark,
            pick_light,
            pick_hl_dark: new_color_picker(&s.highlight_dark, window, cx),
            pick_hl_light: new_color_picker(&s.highlight_light, window, cx),
            saved_at: None,
            host_edit: None,
            h_name: mk(String::new(), window, cx),
            h_host: mk(String::new(), window, cx),
            h_port: mkn("22".to_string(), 1.0, Some(1.0), Some(65535.0), window, cx),
            h_user: mk(String::new(), window, cx),
            h_key: mk(String::new(), window, cx),
            h_proxy: mk(String::new(), window, cx),
            host_err: None,
            host_notice: None,
            url_cred_notice: None,
            cfg_notice: None,
            cfg_unlock: false,
            capture: None,
            sc_notice: None,
            preset_edit: None,
            p_name: mk(String::new(), window, cx),
            p_argv: cx.new(|cx| TextareaState::new(window, cx).rows(6).soft_wrap(false)),
            p_local: true,
            p_ssh: true,
            p_fields: Vec::new(),
            p_resolve: Vec::new(),
            p_level_cfg: None,
            p_cols: Vec::new(),
            p_maps: Vec::new(),
            p_err: None,
            p_notice: None,
            page: ScrollHandle::new(),
            section_ix: Vec::new(),
            active_section: 0,
            pending_jump: None,
            jump_guard: false,
        };
        for (i, p) in dlg.pick_dark.clone().iter().enumerate() {
            self.watch_picker(p, PickTarget::LevelDark(i), window, cx);
        }
        for (i, p) in dlg.pick_light.clone().iter().enumerate() {
            self.watch_picker(p, PickTarget::LevelLight(i), window, cx);
        }
        self.watch_picker(
            &dlg.pick_hl_dark.clone(),
            PickTarget::HighlightDark,
            window,
            cx,
        );
        self.watch_picker(
            &dlg.pick_hl_light.clone(),
            PickTarget::HighlightLight,
            window,
            cx,
        );
        // 文本类输入:防抖 450ms 生效;颜色输入:合法值随输入即时生效
        self.watch_set_field(&dlg.poll_ms, SetField::PollMs, cx);
        self.watch_set_field(&dlg.max_lines, SetField::MaxLines, cx);
        self.watch_set_field(&dlg.max_mb, SetField::MaxMb, cx);
        self.watch_set_field(&dlg.initial_mb, SetField::InitialMb, cx);
        self.watch_set_field(&dlg.tail_mb, SetField::TailMb, cx);
        self.watch_set_field(&dlg.recents_limit, SetField::RecentsLimit, cx);
        self.watch_set_field(&dlg.fold_lines, SetField::FoldLines, cx);
        self.watch_set_field(&dlg.csv_font_size, SetField::CsvFontSize, cx);
        self.watch_set_field(&dlg.csv_max_rows, SetField::CsvMaxRows, cx);
        self.watch_set_field(&dlg.csv_max_mb, SetField::CsvMaxMb, cx);
        self.watch_set_field(&dlg.ui_font_size, SetField::UiFontSize, cx);
        self.watch_set_field(&dlg.log_font_size, SetField::LogFontSize, cx);
        self.watch_set_field(&dlg.ui_font_family, SetField::FontFamily, cx);
        self.watch_set_field(&dlg.log_font_family, SetField::FontFamily, cx);
        for e in &dlg.color_dark {
            self.watch_color(e, false, window, cx);
        }
        for e in &dlg.color_light {
            self.watch_color(e, true, window, cx);
        }
        self.watch_highlight(&dlg.hl_dark, window, cx);
        self.watch_highlight(&dlg.hl_light, window, cx);
        // 搜索框:输入即重绘(过滤在渲染时完成)
        cx.subscribe(&search, |_v, _e, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let rules = s
            .configs
            .first()
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        dlg_rebuild_rules(&mut dlg, &rules, window, cx);
        dlg
    }

    /// 打开设置标签页:convert = Some(ti) 把该空白页替换为设置页;None 新建
    fn open_settings_tab(
        &mut self,
        convert: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 只保留一个设置标签页,再次打开时直接切换过去
        if let Some(pos) = self.tabs.iter().position(|t| t.settings) {
            self.active = pos;
            self.rows_cache.invalidate();
            let q = self.tabs[pos].query.clone();
            self.search_input
                .update(cx, |s, cx| s.set_value(q, window, cx));
            return;
        }
        self.settings_panel = Some(self.make_settings_dialog(window, cx));
        self.load_ts_inputs(window, cx);
        self.dialog = Dialog::None;
        match convert.filter(|ti| *ti < self.tabs.len()) {
            Some(ti) => {
                let id = self.tabs[ti].id;
                let mut t = Tab::settings(&self.settings, self.settings_rev, &mut self.engines);
                t.id = id;
                self.tabs[ti] = t;
                self.active = ti;
            }
            None => {
                let mut t = Tab::settings(&self.settings, self.settings_rev, &mut self.engines);
                t.id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(t);
                self.active = self.tabs.len() - 1;
            }
        }
        self.rows_cache.invalidate();
        self.search_input
            .update(cx, |s, cx| s.set_value(String::new(), window, cx));
    }

    /// 把规则输入框内容写回设置(切换配置/增删规则/文本改动时调用)
    /// 把规则输入框内容写回设置（切换配置/增删规则/文本改动时调用）；返回是否有实际改动
    fn sync_rule_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        let Some(cfg) = self.settings.configs.get_mut(d.sel_config) else {
            return false;
        };
        let mut changed = false;
        for (i, (re, fl)) in d.rule_inputs.iter().enumerate() {
            let Some(rule) = cfg.rules.get_mut(i) else {
                break;
            };
            let regex = re.read(cx).value().to_string();
            let flags = fl.read(cx).value().to_string();
            if rule.regex != regex || rule.flags != flags {
                rule.regex = regex;
                rule.flags = flags;
                changed = true;
            }
        }
        changed
    }

    fn rebuild_rule_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        let rules = self
            .settings
            .configs
            .get(d.sel_config)
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        dlg_rebuild_rules(d, &rules, window, cx);
    }

    /// 设置改动统一落地:参数夹取 → 主题字号 → 落盘 → 各标签重新对齐 → 自动保存提示
    fn settings_apply(&mut self, configs_changed: bool, cx: &mut Context<Self>) {
        self.settings.poll_ms = self.settings.poll_ms.max(200);
        self.settings.max_lines = self.settings.max_lines.max(1000);
        self.settings.max_mb = self.settings.max_mb.clamp(16, 4096);
        self.settings.initial_mb = self.settings.initial_mb.clamp(1, 512);
        self.settings.tail_mb = self.settings.tail_mb.clamp(1, 512);
        self.settings.recents_limit = self.settings.recents_limit.clamp(1, 500);
        self.settings.fold_lines = self.settings.fold_lines.clamp(1, 99);
        self.settings.csv.font_size = self
            .settings
            .csv
            .font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        self.settings.csv.max_rows = self.settings.csv.max_rows.max(1000);
        self.settings.csv.max_mb = self.settings.csv.max_mb.clamp(1, 4096);
        self.settings.ui_font_size = self
            .settings
            .ui_font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        self.settings.log_font_size = self
            .settings
            .log_font_size
            .clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
        // 命令查找目录变更后,后续命令解析立即使用新列表
        crate::program::set_extra_dirs(&self.settings.command_path_dirs);
        self.settings_rev += 1;
        // 字号变化影响所有行高(含换行测量),必须清空各标签的行高缓存
        let size_changed =
            theme::set_font_sizes(self.settings.ui_font_size, self.settings.log_font_size);
        if size_changed {
            for tab in &mut self.tabs {
                tab.heights.clear();
                tab.heights_w = 0.0;
            }
        }
        self.schedule_save(cx);
        let (follow, fold_default, fold_lines) = (
            self.settings.follow_prev_level,
            self.settings.fold_multiline,
            self.settings.fold_lines,
        );
        for tab in &mut self.tabs {
            tab.store.max_lines = self.settings.max_lines;
            tab.store.max_bytes = self.settings.max_mb << 20;
            tab.apply_display_settings(follow, fold_default, fold_lines);
            if configs_changed {
                tab.reconcile_configs(&self.settings.configs, self.settings_rev, &mut self.engines);
                tab.reconcile_cols(&self.settings.column_configs);
            }
        }
        self.rows_cache.invalidate();
        if let Some(d) = self.settings_panel.as_mut() {
            d.saved_at = Some(Instant::now());
        }
        cx.notify();
    }

    /// 文本输入防抖：停止输入 450ms 后落到设置（避免打字过程中的中间值生效）
    /// 同一设置项的后一次输入会作废前一次的定时器，避免连打时反复提交
    fn schedule_set_field(&mut self, field: SetField, cx: &mut Context<Self>) {
        self.debounce_gen = self.debounce_gen.wrapping_add(1);
        let generation = self.debounce_gen;
        self.pending_commits.retain(|(f, _)| *f != field);
        self.pending_commits.push((field, generation));
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(450))
                .await;
            this.update(cx, |v, cx| {
                let Some(pos) = v
                    .pending_commits
                    .iter()
                    .position(|(f, g)| *f == field && *g == generation)
                else {
                    return; // 已有更新的输入，本次作废
                };
                v.pending_commits.remove(pos);
                v.commit_set_field(field, cx);
            })
            .ok();
        })
        .detach();
    }

    /// 设置落盘：500ms 内多次改动合并为一次，并在后台线程写文件（不阻塞 UI）
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_scheduled {
            return;
        }
        self.save_scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let snapshot = this
                .update(cx, |v, _| {
                    v.save_scheduled = false;
                    v.settings.clone()
                })
                .ok();
            if let Some(snapshot) = snapshot {
                cx.background_executor()
                    .spawn(async move { store::save(&snapshot) })
                    .detach();
            }
        })
        .detach();
    }

    /// 提交单个设置项：非法输入保留原值，字体族留空 = 跟随系统
    fn commit_set_field(&mut self, field: SetField, cx: &mut Context<Self>) {
        if field == SetField::TsFormat {
            // 时间格式:合法才写回并重算所有标签的行时间(非法则保留原配置并提示)
            if self.sync_ts_inputs(cx) {
                self.restamp_all();
                self.schedule_save(cx);
            }
            cx.notify();
            return;
        }
        if field == SetField::RuleText {
            // 仅内容真的变了才重分析：切换配置/点到其他控件引起的失焦不再触发全量重判
            if self.sync_rule_inputs(cx) {
                self.settings_apply(true, cx);
            }
            return;
        }
        let vals = {
            let Some(d) = self.settings_panel.as_ref() else {
                return;
            };
            let read = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
            (
                read(&d.poll_ms),
                read(&d.max_lines),
                read(&d.max_mb),
                read(&d.initial_mb),
                read(&d.tail_mb),
                read(&d.ui_font_size),
                read(&d.log_font_size),
                read(&d.ui_font_family),
                read(&d.log_font_family),
                read(&d.recents_limit),
                read(&d.fold_lines),
                read(&d.csv_font_size),
                read(&d.csv_max_rows),
                read(&d.csv_max_mb),
            )
        };
        let (
            poll,
            max,
            maxmb,
            initial,
            tail,
            ui_size,
            log_size,
            ui_fam,
            log_fam,
            recents_n,
            fold_n,
            csv_size,
            csv_rows,
            csv_mb,
        ) = vals;
        match field {
            SetField::TsFormat => {}
            SetField::PollMs => {
                if let Ok(v) = poll.parse::<u64>() {
                    self.settings.poll_ms = v.max(200);
                }
            }
            SetField::MaxLines => {
                if let Ok(v) = max.parse::<usize>() {
                    self.settings.max_lines = v.max(1000);
                }
            }
            SetField::MaxMb => {
                if let Ok(v) = maxmb.parse::<u64>() {
                    self.settings.max_mb = v.clamp(16, 4096);
                }
            }
            SetField::InitialMb => {
                if let Ok(v) = initial.parse::<u64>() {
                    self.settings.initial_mb = v.clamp(1, 512);
                }
            }
            SetField::TailMb => {
                if let Ok(v) = tail.parse::<u64>() {
                    self.settings.tail_mb = v.clamp(1, 512);
                }
            }
            SetField::UiFontSize => {
                if let Ok(v) = ui_size.parse::<f32>() {
                    self.settings.ui_font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::LogFontSize => {
                if let Ok(v) = log_size.parse::<f32>() {
                    self.settings.log_font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::CsvFontSize => {
                if let Ok(v) = csv_size.parse::<f32>() {
                    self.settings.csv.font_size =
                        v.clamp(theme::FONT_SIZE_MIN, theme::FONT_SIZE_MAX);
                }
            }
            SetField::CsvMaxRows => {
                if let Ok(v) = csv_rows.parse::<usize>() {
                    self.settings.csv.max_rows = v.max(1000);
                }
            }
            SetField::CsvMaxMb => {
                if let Ok(v) = csv_mb.parse::<u64>() {
                    self.settings.csv.max_mb = v.clamp(1, 4096);
                }
            }
            SetField::FontFamily => {
                let changed = ui_fam != self.settings.ui_font_family
                    || log_fam != self.settings.log_font_family;
                self.settings.ui_font_family = ui_fam;
                self.settings.log_font_family = log_fam;
                if changed {
                    for tab in &mut self.tabs {
                        tab.heights.clear();
                        tab.heights_w = 0.0;
                        tab.view_gen = tab.view_gen.wrapping_add(1);
                    }
                }
            }
            SetField::RuleText => {}
            SetField::RecentsLimit => {
                if let Ok(v) = recents_n.parse::<usize>() {
                    self.settings.recents_limit = v.clamp(1, 500);
                    // 调小时立即生效:丢掉超出条数的旧记录(不清凭据)
                    let limit = self.settings.recents_limit;
                    self.settings.recents.truncate(limit);
                }
            }
            SetField::FoldLines => {
                if let Ok(v) = fold_n.parse::<usize>() {
                    self.settings.fold_lines = v.clamp(1, 99);
                }
            }
        }
        self.settings_apply(false, cx);
    }

    /// 级别配色:合法 hex 立即写入(非法/清空保留原值),并同步色块
    fn commit_level_colors(
        &mut self,
        light_theme: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let inputs = if light_theme {
            &d.color_light
        } else {
            &d.color_dark
        };
        let vals: Vec<String> = inputs
            .iter()
            .map(|e| e.read(cx).value().to_string())
            .collect();
        {
            let target = if light_theme {
                &mut self.settings.colors_light
            } else {
                &mut self.settings.colors
            };
            for (i, v) in vals.iter().enumerate() {
                if is_hex_color(v) {
                    while target.len() <= i {
                        target.push(String::new());
                    }
                    target[i] = v.clone();
                }
            }
        }
        // 输入框 → 色块
        let picks = if light_theme {
            &d.pick_light
        } else {
            &d.pick_dark
        };
        for (i, v) in vals.iter().enumerate() {
            if is_hex_color(v) {
                if let Some(p) = picks.get(i) {
                    let c = theme::hex(v);
                    p.update(cx, |s, cx| s.set_value(c, window, cx));
                }
            }
        }
        self.settings_apply(false, cx);
    }

    /// 检索高亮底色:合法 hex 立即写入,并同步色块
    fn commit_highlight_colors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let hd = d.hl_dark.read(cx).value().to_string();
        let hl = d.hl_light.read(cx).value().to_string();
        if is_hex_color(&hd) {
            self.settings.highlight_dark = hd.clone();
            let c = theme::hex(&hd);
            d.pick_hl_dark
                .update(cx, |s, cx| s.set_value(c, window, cx));
        }
        if is_hex_color(&hl) {
            self.settings.highlight_light = hl.clone();
            let c = theme::hex(&hl);
            d.pick_hl_light
                .update(cx, |s, cx| s.set_value(c, window, cx));
        }
        self.settings_apply(false, cx);
    }

    /// 订阅取色器:选色后写回设置并同步 hex 输入框
    fn watch_picker(
        &self,
        p: &Entity<ColorPickerState>,
        target: PickTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            p,
            window,
            move |v, _p, ev: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = ev {
                    v.apply_picked_color(target, color_hex6(*color), window, cx);
                }
            },
        )
        .detach();
    }

    /// 取色器选色 → 设置 + hex 输入框
    fn apply_picked_color(
        &mut self,
        target: PickTarget,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let put = |v: &mut Vec<String>, i: usize, hex: &str| {
            while v.len() <= i {
                v.push(String::new());
            }
            v[i] = hex.to_string();
        };
        let input = match target {
            PickTarget::LevelDark(i) => {
                put(&mut self.settings.colors, i, &hex);
                d.color_dark.get(i).cloned()
            }
            PickTarget::LevelLight(i) => {
                put(&mut self.settings.colors_light, i, &hex);
                d.color_light.get(i).cloned()
            }
            PickTarget::HighlightDark => {
                self.settings.highlight_dark = hex.clone();
                Some(d.hl_dark.clone())
            }
            PickTarget::HighlightLight => {
                self.settings.highlight_light = hex.clone();
                Some(d.hl_light.clone())
            }
        };
        if let Some(e) = input {
            let v = hex.clone();
            e.update(cx, |s, cx| s.set_value(v, window, cx));
        }
        self.settings_apply(false, cx);
    }

    /// 订阅数值/字体输入:Change 防抖、失焦或回车立即提交
    fn watch_set_field(&self, e: &Entity<InputState>, field: SetField, cx: &mut Context<Self>) {
        cx.subscribe(e, move |v, _e, ev: &InputEvent, cx| match ev {
            InputEvent::Change => v.schedule_set_field(field, cx),
            InputEvent::Blur | InputEvent::PressEnter { .. } => v.commit_set_field(field, cx),
            _ => {}
        })
        .detach();
    }

    /// 订阅颜色输入:合法值随输入即时生效
    fn watch_color(
        &self,
        e: &Entity<InputState>,
        light_theme: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(e, window, move |v, _e, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::Blur) {
                v.commit_level_colors(light_theme, window, cx);
            }
        })
        .detach();
    }

    fn watch_highlight(&self, e: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        cx.subscribe_in(e, window, |v, _e, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::Blur) {
                v.commit_highlight_colors(window, cx);
            }
        })
        .detach();
    }

    /// 选中配置当前是否只读(内置配置未解锁时只读)
    fn config_readonly(&self) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        !d.cfg_unlock
            && self
                .settings
                .configs
                .get(d.sel_config)
                .is_some_and(|c| c.built_in)
    }

    /// 内置配置的只读 / 编辑切换:回到只读前先把输入框内容落回设置,避免丢改动
    fn toggle_config_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(unlocked) = self.settings_panel.as_ref().map(|d| d.cfg_unlock) else {
            return;
        };
        if unlocked {
            // 走正常提交路径:写回规则并触发重分析,然后按落盘内容刷新输入框
            self.commit_set_field(SetField::RuleText, cx);
            self.load_rule_inputs(window, cx);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.cfg_unlock = !unlocked;
        }
        cx.notify();
    }

    fn select_config(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        if i < self.settings.configs.len() {
            if let Some(d) = self.settings_panel.as_mut() {
                d.sel_config = i;
                // 内置配置默认只读:每切换一次都重新上锁
                d.cfg_unlock = false;
            }
        }
        self.load_rule_inputs(window, cx);
    }

    /// 把选中配置的规则装进输入框：条数相同则原地换内容（不重建实体、不触发失焦提交），
    /// 条数变了才重建。反复切换配置页签因此只剩一次赋值 + 着色重算。
    fn load_rule_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.sel_config) else {
            return;
        };
        let rules = self
            .settings
            .configs
            .get(sel)
            .map(|c| c.rules.clone())
            .unwrap_or_default();
        let same_len = self
            .settings_panel
            .as_ref()
            .is_some_and(|d| d.rule_inputs.len() == rules.len());
        if !same_len {
            self.rebuild_rule_inputs(window, cx);
            return;
        }
        let light = !cx.theme().mode.is_dark();
        let inputs = self
            .settings_panel
            .as_ref()
            .map(|d| d.rule_inputs.clone())
            .unwrap_or_default();
        for (i, (re, fl)) in inputs.into_iter().enumerate() {
            let Some(rule) = rules.get(i) else { break };
            let regex = rule.regex.clone();
            let flags = rule.flags.clone();
            re.update(cx, |s, cx| {
                if s.value() != regex {
                    s.set_value(regex.clone(), window, cx);
                }
                s.set_decorations(crate::code_input::decorations(&regex, light), cx);
            });
            fl.update(cx, |s, cx| {
                if s.value() != flags {
                    s.set_value(flags.clone(), window, cx);
                }
            });
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.deco_light = Some(light);
        }
    }

    /// 从搜索结果跳转到「分析配置」页并选中该配置
    fn open_config_page(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.settings_panel.as_ref().map(|d| d.search.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = 2;
            if i < self.settings.configs.len() {
                d.sel_config = i;
                d.cfg_unlock = false;
            }
        }
        if let Some(s) = search {
            s.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        self.rebuild_rule_inputs(window, cx);
    }

    fn add_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        self.settings.configs.push(crate::level::LevelConfig {
            id: format!(
                "custom-{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|t| t.as_millis())
                    .unwrap_or(0)
            ),
            name: i18n::t("configs.new_short").into(),
            enabled: true,
            built_in: false,
            rules: vec![crate::level::Rule {
                auto: true,
                level: crate::level::INFO,
                regex: String::new(),
                flags: "i".into(),
            }],
        });
        let idx = self.settings.configs.len() - 1;
        if let Some(d) = self.settings_panel.as_mut() {
            d.sel_config = idx;
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(2);
        }
    }

    fn del_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        let idx = self.settings_panel.as_ref().map(|d| d.sel_config);
        let Some(idx) = idx else { return };
        let del_ok = self.settings.configs.get(idx).is_some_and(|c| !c.built_in);
        if del_ok {
            self.settings.configs.remove(idx);
            if let Some(d) = self.settings_panel.as_mut() {
                if d.sel_config >= self.settings.configs.len() {
                    d.sel_config = self.settings.configs.len().saturating_sub(1);
                }
            }
        }
        self.rebuild_rule_inputs(window, cx);
        if del_ok {
            self.settings_apply(true, cx);
        }
    }

    fn toggle_config_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.configs.get_mut(i) {
            c.enabled = !c.enabled;
        }
        self.settings_apply(true, cx);
    }

    /// 把选中的时间格式配置装进右侧编辑框(格式条数变了才重建输入实体)
    fn load_ts_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let sel = d.ts_sel;
        let same_len = self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| d.ts_inputs.len() == c.formats.len());
        if !same_len {
            self.rebuild_ts_inputs(window, cx);
            return;
        }
        let name_e = d.ts_name.clone();
        let inputs = d.ts_inputs.clone();
        let (name, formats) = self
            .settings
            .ts_configs
            .get(sel)
            .map(|c| (c.name.clone(), c.formats.clone()))
            .unwrap_or_default();
        name_e.update(cx, |s, cx| {
            if s.value() != name {
                s.set_value(name.clone(), window, cx);
            }
        });
        let light = !cx.theme().mode.is_dark();
        for (e, f) in inputs.iter().zip(formats.iter()) {
            let f = f.clone();
            e.update(cx, |s, cx| {
                if s.value() != f {
                    s.set_value(f.clone(), window, cx);
                }
                s.set_decorations(crate::code_input::chrono_decorations(&f, light), cx);
            });
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_bad = formats
                .iter()
                .map(|f| !f.trim().is_empty() && crate::timestamps::validate_format(f).is_err())
                .collect();
            d.ts_err = None;
        }
    }

    /// 按选中配置的格式数重建输入框,并订阅「防抖写回 / 回车与失焦立即生效」
    fn rebuild_ts_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some((name, formats)) = self
            .settings
            .ts_configs
            .get(sel)
            .map(|c| (c.name.clone(), c.formats.clone()))
        else {
            return;
        };
        let name_e = self.settings_panel.as_ref().map(|d| d.ts_name.clone());
        if let Some(e) = name_e {
            e.update(cx, |s, cx| s.set_value(name.clone(), window, cx));
        }
        let light = !cx.theme().mode.is_dark();
        let mut inputs: Vec<Entity<TextareaState>> = Vec::new();
        let mut bad_flags: Vec<bool> = Vec::new();
        for (idx, f) in formats.iter().enumerate() {
            let text = f.clone();
            let bad = !text.trim().is_empty() && crate::timestamps::validate_format(&text).is_err();
            bad_flags.push(bad);
            let e = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(1)
                    .soft_wrap(false) // 格式串不折行:超长时在框内横向滚动
                    .submit_on_enter(true) // Enter 提交而不插入换行
            });
            e.update(cx, |s, cx| {
                s.set_value(text.clone(), window, cx);
                s.set_decorations(crate::code_input::chrono_decorations(&text, light), cx);
            });
            // 每次改动重算着色 + 防抖写回;Enter/失焦立即提交
            cx.subscribe(&e, move |v, e, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let light = !cx.theme().mode.is_dark();
                    e.update(cx, |s, cx| {
                        let text = s.value().to_string();
                        s.set_decorations(crate::code_input::chrono_decorations(&text, light), cx);
                    });
                    // 行内红框:输入时就判断这条格式能否被解析
                    let bad = {
                        let text = e.read(cx).value().trim().to_string();
                        !text.is_empty() && crate::timestamps::validate_format(&text).is_err()
                    };
                    if let Some(d) = v.settings_panel.as_mut() {
                        if let Some(b) = d.ts_bad.get_mut(idx) {
                            *b = bad;
                        }
                    }
                    cx.notify();
                    v.schedule_set_field(SetField::TsFormat, cx);
                }
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    v.commit_set_field(SetField::TsFormat, cx)
                }
                _ => {}
            })
            .detach();
            inputs.push(e);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_inputs = inputs;
            d.ts_bad = bad_flags;
            d.ts_err = None;
        }
    }

    /// 把输入框内容写回选中配置(逐行校验;有非法格式时保留原配置并提示)
    fn sync_ts_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(d) = self.settings_panel.as_ref() else {
            return false;
        };
        let (sel, unlocked) = (d.ts_sel, d.ts_unlock);
        let editable = self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| !c.built_in || unlocked);
        if !editable {
            return false;
        }
        let name = d.ts_name.read(cx).value().trim().to_string();
        let rows: Vec<String> = d
            .ts_inputs
            .iter()
            .map(|e| e.read(cx).value().trim().to_string())
            .collect();
        let bad_flags: Vec<bool> = rows
            .iter()
            .map(|f| !f.is_empty() && crate::timestamps::validate_format(f).is_err())
            .collect();
        let mut formats: Vec<String> = Vec::new();
        let mut bad: Option<String> = None;
        for (f, bad_flag) in rows.iter().zip(bad_flags.iter()) {
            if f.is_empty() {
                continue;
            }
            if *bad_flag {
                bad = Some(f.clone());
                break;
            }
            formats.push(f.clone());
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_bad = bad_flags;
        }
        let err = if let Some(f) = bad {
            Some(i18n::tf("ts.formats.invalid", &[("fmt", f)]))
        } else if formats.is_empty() {
            Some(i18n::t("ts.formats.empty").to_string())
        } else {
            None
        };
        if let Some(e) = err {
            if let Some(d) = self.settings_panel.as_mut() {
                d.ts_err = Some(e);
            }
            return false;
        }
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return false;
        };
        let mut changed = false;
        if !name.is_empty() && cfg.name != name {
            cfg.name = name;
            changed = true;
        }
        if cfg.formats != formats {
            cfg.formats = formats;
            changed = true;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_err = None;
        }
        changed
    }

    fn select_ts_config(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = i;
            // 内置配置默认只读:每切换一次都重新上锁
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        cx.notify();
    }

    /// 内置时间格式配置:解锁编辑 / 重新上锁
    fn toggle_ts_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = !d.ts_unlock;
            d.ts_err = None;
        }
        cx.notify();
    }

    /// 新增一套自定义时间格式配置(`%Y-%m-%d %H:%M:%S` 作起点)
    fn add_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let id = format!(
            "custom-ts-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|t| t.as_millis())
                .unwrap_or(0)
        );
        self.settings.ts_configs.push(TimestampConfig {
            id,
            name: i18n::t("ts.new_short").into(),
            enabled: true,
            built_in: false,
            formats: vec!["%Y-%m-%d %H:%M:%S".into()],
        });
        let idx = self.settings.ts_configs.len() - 1;
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = idx;
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(3);
        }
        cx.notify();
    }

    fn del_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        if !self
            .settings
            .ts_configs
            .get(sel)
            .is_some_and(|c| !c.built_in)
        {
            return;
        }
        self.settings.ts_configs.remove(sel);
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_sel = sel.min(self.settings.ts_configs.len().saturating_sub(1));
            d.ts_unlock = false;
            d.ts_notice = None;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }

    /// 内置时间格式恢复为出厂配置
    fn reset_ts_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(id) = self.settings.ts_configs.get(sel).map(|c| c.id.clone()) else {
            return;
        };
        let Some(def) = crate::timestamps::builtin_configs()
            .into_iter()
            .find(|c| c.id == id)
        else {
            return;
        };
        if let Some(c) = self.settings.ts_configs.get_mut(sel) {
            *c = def;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = false;
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }

    /// 所有内置时间格式恢复出厂(自定义配置不动)
    fn reset_all_ts_builtins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let defaults = crate::timestamps::builtin_configs();
        for c in &mut self.settings.ts_configs {
            if !c.built_in {
                continue;
            }
            if let Some(def) = defaults.iter().find(|b| b.id == c.id) {
                *c = def.clone();
            }
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.ts_unlock = false;
            d.ts_notice = Some(i18n::t("ts.restored").into());
        }
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }

    fn toggle_ts_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.ts_configs.get_mut(i) {
            c.enabled = !c.enabled;
        }
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }

    /// 追加一条格式串(给一个常用模板,避免出现空行)
    fn add_ts_format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return;
        };
        cfg.formats.push("%Y-%m-%d %H:%M:%S".into());
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(3);
        }
        cx.notify();
    }

    fn del_ts_format(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_ts_inputs(cx);
        let Some(sel) = self.settings_panel.as_ref().map(|d| d.ts_sel) else {
            return;
        };
        let Some(cfg) = self.settings.ts_configs.get_mut(sel) else {
            return;
        };
        // 至少保留一条格式,否则这套配置就没有意义
        if cfg.formats.len() <= 1 || i >= cfg.formats.len() {
            return;
        }
        cfg.formats.remove(i);
        self.rebuild_ts_inputs(window, cx);
        self.restamp_all();
        self.schedule_save(cx);
        cx.notify();
    }

    /// 时间格式配置变化后:所有已打开的标签重算行时间(过滤结果随之更新)
    fn restamp_all(&mut self) {
        // 引擎只编译一次,所有标签共享同一实例
        let configs = self.settings.ts_configs.clone();
        let ts = Arc::new(TsEngine::compile(&configs));
        self.engines.ts = ts.clone();
        for t in self.tabs.iter_mut() {
            // 只重算真正有日志来源的标签:纯文本/代码/欢迎页没有时间语义
            if t.params.is_some() || t.timeline.is_some() {
                t.restamp(ts.clone());
            } else {
                t.ts = ts.clone();
            }
        }
        self.rows_cache.invalidate();
    }

    /// 把某个内置配置恢复为出厂规则(规则被改坏时的一键修复)
    fn reset_builtin_config(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        let Some(id) = self.settings.configs.get(i).map(|c| c.id.clone()) else {
            return;
        };
        let Some(def) = crate::level::builtin_configs()
            .into_iter()
            .find(|c| c.id == id)
        else {
            return;
        };
        if let Some(c) = self.settings.configs.get_mut(i) {
            *c = def;
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            // 恢复出厂规则后重新上锁,回到只读浏览
            d.cfg_unlock = false;
            d.cfg_notice = Some(i18n::t("configs.restored_one").into());
        }
        cx.notify();
    }

    /// 把所有内置配置恢复为出厂规则(自定义配置不动)
    fn reset_all_builtins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_rule_inputs(cx);
        let defaults = crate::level::builtin_configs();
        for c in self.settings.configs.iter_mut() {
            if let Some(def) = defaults.iter().find(|d| d.id == c.id) {
                *c = def.clone();
            }
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.cfg_notice = Some(i18n::t("configs.builtin_restored_all").into());
        }
        cx.notify();
    }

    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(c) = self.settings.configs.get_mut(idx) {
            c.rules.push(crate::level::Rule {
                auto: true,
                level: crate::level::INFO,
                regex: String::new(),
                flags: "i".into(),
            });
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.pending_jump = Some(2);
        }
    }

    fn del_rule(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(c) = self.settings.configs.get_mut(idx) {
            if c.rules.len() > 1 {
                c.rules.remove(i);
            }
        }
        self.rebuild_rule_inputs(window, cx);
        self.settings_apply(true, cx);
    }

    fn toggle_rule_auto(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(r) = self
            .settings
            .configs
            .get_mut(idx)
            .and_then(|c| c.rules.get_mut(i))
        {
            r.auto = !r.auto;
        }
        self.settings_apply(true, cx);
    }

    fn cycle_rule_level(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.config_readonly() {
            return;
        }
        self.sync_rule_inputs(cx);
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let idx = d.sel_config;
        if let Some(r) = self
            .settings
            .configs
            .get_mut(idx)
            .and_then(|c| c.rules.get_mut(i))
        {
            r.auto = false;
            r.level = (r.level + 1) % LEVEL_COUNT as u8;
        }
        self.settings_apply(true, cx);
    }

    /// 最近打开:先尝试钥匙串回填;凭据缺失则弹表单预填,避免直接认证失败
    fn welcome_open_recent(
        &mut self,
        ti: usize,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 打开记录属于其他操作,顺手退出清除确认态
        self.recents_confirm = false;
        let Some(r) = self.settings.recents.get(idx).cloned() else {
            return;
        };
        let mut params = r.params;
        if let Some(msg) = self.fill_from_keyring(&mut params) {
            self.prompt_credentials(params, msg, window, cx);
            return;
        }
        if self
            .tabs
            .get(ti)
            .is_some_and(|t| t.welcome || t.timeline.is_some())
        {
            self.open_in_tab(ti, params, false);
        } else {
            self.open_source(params, false);
        }
    }

    /// 凭据缺失/钥匙串不可用:打开对应表单并预填非敏感字段
    fn prompt_credentials(
        &mut self,
        params: SourceParams,
        msg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match params {
            SourceParams::Ssh {
                host,
                port,
                user,
                auth,
                proxy,
                path,
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                form.path.update(cx, |s, cx| s.set_value(path, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Http {
                url,
                auth,
                user,
                header_name,
                ..
            } => {
                let mut form = UrlForm::new(window, cx);
                form.url.update(cx, |s, cx| s.set_value(url, window, cx));
                form.auth = match auth {
                    crate::source::HttpAuthKind::None => 0,
                    crate::source::HttpAuthKind::Basic => 1,
                    crate::source::HttpAuthKind::Bearer => 2,
                    crate::source::HttpAuthKind::ApiKey => 3,
                    crate::source::HttpAuthKind::Header => 4,
                };
                if let Some(u) = user {
                    form.user.update(cx, |s, cx| s.set_value(u, window, cx));
                }
                if let Some(n) = header_name {
                    form.header_name
                        .update(cx, |s, cx| s.set_value(n, window, cx));
                }
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Url(form);
            }
            SourceParams::Command {
                target:
                    ExecTarget::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                    },
                argv,
                preset,
                values,
                raw,
                ..
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.mode = 1;
                fill_command_fields(
                    &self.settings.command_presets,
                    false,
                    &preset,
                    &values,
                    &argv,
                    raw,
                    &mut form.cmd,
                    window,
                    cx,
                );
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Command { .. } | SourceParams::Local { .. } => return,
        }
        self.cred_notice = None;
    }

    /// 打开 SSH 连接配置弹窗
    fn open_ssh_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = SshForm::new(window, cx);
        self.dialog = Dialog::Ssh(form);
    }

    /// 打开 URL 输入弹窗
    fn open_url_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = UrlForm::new(window, cx);
        self.dialog = Dialog::Url(form);
    }

    /// 打开本机命令弹窗
    fn open_cmd_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = Dialog::Cmd(CmdForm {
            fields: CmdFields::new(window, cx),
            err: None,
        });
    }

    fn cmd_set_preset(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let presets = self.settings.command_presets.clone();
        if let Dialog::Cmd(f) = &mut self.dialog {
            f.fields.preset = id;
            f.fields.inputs =
                build_preset_inputs(&presets, true, f.fields.preset.as_deref(), window, cx);
            f.fields.reset_suggest();
            f.err = None;
        }
    }

    fn cmd_toggle_restart(&mut self) {
        if let Dialog::Cmd(f) = &mut self.dialog {
            f.fields.restart = !f.fields.restart;
        }
    }

    /// 收藏/取消收藏预设(选择器右键菜单与设置页共用;随设置防抖落盘)
    fn preset_toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.favorite = !p.favorite;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// 禁用/启用预设:禁用后从选择器隐藏,设置页可恢复(最近打开引用不受影响)
    fn preset_toggle_disabled(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.disabled = !p.disabled;
            self.schedule_save(cx);
            cx.notify();
        }
    }

    /// 成功提交一次预设命令:热度 +1(随设置防抖落盘,驱动选择器排序)
    fn preset_bump_heat(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.cmd_fields_state().and_then(|f| f.preset.clone()) else {
            return;
        };
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.use_count = p.use_count.saturating_add(1);
            self.schedule_save(cx);
        }
    }

    /// 当前命令表单(本机弹窗或 SSH 命令模式)的字段状态
    fn cmd_fields_state(&self) -> Option<&CmdFields> {
        match &self.dialog {
            Dialog::Cmd(f) => Some(&f.fields),
            Dialog::Ssh(f) => Some(&f.cmd),
            _ => None,
        }
    }

    fn cmd_fields_state_mut(&mut self) -> Option<&mut CmdFields> {
        match &mut self.dialog {
            Dialog::Cmd(f) => Some(&mut f.fields),
            Dialog::Ssh(f) => Some(&mut f.cmd),
            _ => None,
        }
    }

    fn cmd_set_err(&mut self, e: String) {
        match &mut self.dialog {
            Dialog::Cmd(f) => f.err = Some(e),
            Dialog::Ssh(f) => f.err = Some(e),
            _ => {}
        }
    }

    /// 打开候选值面板:候选命令在后台执行,结果经 channel 回到 `drain_suggest`
    fn suggest_open(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        // 候选命令固定在本机执行(如 adb),SSH 命令模式不提供入口
        if !matches!(self.dialog, Dialog::Cmd(_)) {
            return;
        }
        let presets = self.settings.command_presets.clone();
        let Some(fields) = self.cmd_fields_state() else {
            return;
        };
        let mut values = BTreeMap::new();
        for (f, e) in &fields.inputs {
            values.insert(f.key.clone(), e.read(cx).value().to_string());
        }
        let Some(p) = fields
            .preset
            .as_deref()
            .and_then(|id| command::find_for(&presets, true, id))
        else {
            return;
        };
        let Some(spec) = p
            .fields
            .iter()
            .find(|f| f.key == key)
            .and_then(|f| f.suggest.clone())
        else {
            return;
        };
        let argv = match command::suggest_argv(&spec, &values) {
            Ok(a) => a,
            Err(e) => {
                self.cmd_set_err(e);
                return;
            }
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let strip = spec.strip_prefix.clone();
        let spawned = std::thread::Builder::new()
            .name("logview-suggest".into())
            .spawn(move || {
                let out = crate::source::capture_local(&argv);
                let _ = tx.send(out.map(|s| command::parse_candidates(&s, &strip)));
            });
        let (rx, err) = match spawned {
            Ok(_) => (Some(rx), None),
            Err(_) => (None, Some(i18n::t("error.thread_spawn").to_string())),
        };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("suggest.filter")));
        query.update(cx, |s, cx| s.focus(window, cx));
        let panel = SuggestPanel {
            key,
            query,
            options: Vec::new(),
            picked: Vec::new(),
            multi: spec.multi,
            loading: err.is_none(),
            err,
            rx,
        };
        if let Some(fields) = self.cmd_fields_state_mut() {
            fields.suggest = Some(panel);
        }
        cx.notify();
    }

    /// 取回候选命令结果(poll 里无阻塞读取)
    fn drain_suggest(&mut self) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_mut() else {
            return;
        };
        let Some(rx) = panel.rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(options)) => {
                panel.options = options;
                panel.err = None;
                panel.loading = false;
            }
            Ok(Err(e)) => {
                panel.err = Some(e);
                panel.loading = false;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                panel.rx = Some(rx);
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                panel.err = Some(i18n::t("suggest.error").to_string());
                panel.loading = false;
            }
        }
    }

    /// 点选候选:多选切换勾选,单选直接回填并收起面板
    fn suggest_pick(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let (multi, key) = match fields.suggest.as_ref() {
            Some(p) => (p.multi, p.key.clone()),
            None => return,
        };
        if multi {
            if let Some(panel) = fields.suggest.as_mut() {
                if let Some(i) = panel.picked.iter().position(|s| s == &name) {
                    panel.picked.remove(i);
                } else {
                    panel.picked.push(name);
                }
            }
            return;
        }
        if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == key) {
            e.update(cx, |s, cx| s.set_value(name, window, cx));
        }
        fields.picked = (String::new(), Vec::new());
        fields.suggest = None;
    }

    /// 用过滤框里的通配一次性选中所有匹配(超过上限则要求缩小范围)
    fn suggest_match(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_mut() else {
            return;
        };
        let q = panel.query.read(cx).value().to_string();
        if !command::has_glob(&q) {
            return;
        }
        let hits: Vec<String> = command::filter_candidates(&panel.options, &q)
            .into_iter()
            .cloned()
            .collect();
        if hits.is_empty() {
            panel.err = Some(i18n::t("suggest.empty").to_string());
            return;
        }
        if hits.len() > SUGGEST_MAX {
            panel.err = Some(i18n::tf(
                "suggest.too_many",
                &[
                    ("n", hits.len().to_string()),
                    ("max", SUGGEST_MAX.to_string()),
                ],
            ));
            return;
        }
        panel.err = None;
        panel.picked = hits;
        cx.notify();
    }

    /// 应用多选:回填字段文本,并记下提交时展开用的值
    fn suggest_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_ref() else {
            return;
        };
        if panel.picked.is_empty() {
            return;
        }
        let key = panel.key.clone();
        let picked = panel.picked.clone();
        let text = if picked.len() == 1 {
            picked[0].clone()
        } else {
            picked.join(command::MULTI_SEP)
        };
        if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == key) {
            e.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        fields.picked = (key, picked);
        fields.suggest = None;
        cx.notify();
    }

    fn suggest_close(&mut self) {
        if let Some(fields) = self.cmd_fields_state_mut() {
            fields.suggest = None;
        }
    }

    /// 命令表单 → 一个或多个来源:多选候选(每个值一个来源)时展开
    fn cmd_items(
        &self,
        fields: &CmdFields,
        local: bool,
        target: ExecTarget,
        cx: &Context<Self>,
    ) -> Result<Vec<(SourceParams, String)>, String> {
        let presets = &self.settings.command_presets;
        // 已应用的多选:字段文本仍是当时的拼接结果才认(用户改过就按单值处理)
        let (key, names) = &fields.picked;
        if names.len() >= 2 && !key.is_empty() {
            if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == *key) {
                let text = e.read(cx).value().to_string();
                if text.trim() == names.join(command::MULTI_SEP) {
                    let id = fields
                        .preset
                        .clone()
                        .ok_or_else(|| i18n::t("error.command.preset_missing").to_string())?;
                    let p = command::find_for(presets, local, &id)
                        .ok_or_else(|| i18n::t("error.command.preset_missing").to_string())?;
                    let mut out = Vec::with_capacity(names.len());
                    for name in names {
                        let mut values = BTreeMap::new();
                        for (f, e) in &fields.inputs {
                            values.insert(f.key.clone(), e.read(cx).value().to_string());
                        }
                        values.insert(key.clone(), name.clone());
                        let plan = command::plan(p, &values)?;
                        out.push((
                            SourceParams::Command {
                                target: target.clone(),
                                argv: plan.argv,
                                preset: Some(p.id.clone()),
                                values,
                                restart: fields.restart,
                                raw: false,
                            },
                            format!("{} · {}", i18n::td(&p.name), name),
                        ));
                    }
                    return Ok(out);
                }
            }
        }
        // 含通配但还没在面板里「匹配」过:不猜,让用户先选
        if let Some((_, e)) = fields
            .inputs
            .iter()
            .find(|(f, _)| f.suggest.as_ref().is_some_and(|s| s.multi))
        {
            if command::has_glob(&e.read(cx).value()) {
                return Err(i18n::t("suggest.need_match").to_string());
            }
        }
        Ok(vec![(
            command_params(fields, presets, local, target, cx)?,
            String::new(),
        )])
    }

    /// 打开一组来源:单个走原有路径;多个(如多包 logcat)合并到一个时间线
    fn open_sources(
        &mut self,
        mut items: Vec<(SourceParams, String)>,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            let (params, _) = items.remove(0);
            self.open_or_append(params, remember);
            return;
        }
        let ti = if self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.timeline.is_some())
        {
            self.active
        } else {
            self.add_timeline_tab(window, cx);
            self.active
        };
        for (params, label) in items {
            self.add_timeline_member(ti, params, Some(label));
        }
        self.dialog = Dialog::None;
        cx.notify();
    }

    /// 提交本机命令:与打开文件一致,优先占用当前空白标签页
    ///
    /// 包名多选(每个值一个来源)时合并成一个时间线,而不是各自新开标签。
    fn cmd_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = {
            let Dialog::Cmd(f) = &self.dialog else {
                return;
            };
            match self.cmd_items(&f.fields, true, ExecTarget::Local, cx) {
                Ok(v) => v,
                Err(e) => {
                    if let Dialog::Cmd(f) = &mut self.dialog {
                        f.err = Some(e);
                    }
                    return;
                }
            }
        };
        // 选中预设才算一次有效使用,热度 +1 驱动选择器排序
        self.preset_bump_heat(cx);
        self.open_sources(items, false, window, cx);
    }

    /// 打开一个源:欢迎页与时间线页把源放到当前标签里,其余情况新开标签
    fn open_or_append(&mut self, params: SourceParams, remember: bool) {
        let target = self.active;
        if self
            .tabs
            .get(target)
            .is_some_and(|t| t.welcome || t.timeline.is_some())
        {
            self.open_in_tab(target, params, remember);
            self.dialog = Dialog::None;
        } else {
            self.open_source(params, remember);
        }
    }

    fn ssh_set_mode(&mut self, i: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.mode = i;
            f.err = None;
        }
    }

    fn ssh_cmd_set_preset(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presets = self.settings.command_presets.clone();
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.cmd.preset = id;
            f.cmd.inputs =
                build_preset_inputs(&presets, false, f.cmd.preset.as_deref(), window, cx);
            f.cmd.reset_suggest();
            f.err = None;
        }
    }

    fn ssh_cmd_toggle_restart(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.cmd.restart = !f.cmd.restart;
        }
    }

    /// 认证失败:弹出对应的连接表单,预填目标与错误提示(凭据留空待重填),
    /// 重新提交后在原标签页打开(不再新开标签)
    fn open_retry_dialog(
        &mut self,
        tab_id: u64,
        params: &SourceParams,
        msg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let err = i18n::tf("error.reenter_retry", &[("msg", msg)]);
        match params {
            SourceParams::Ssh {
                host,
                port,
                user,
                auth,
                proxy,
                path,
            } => {
                let mut f = SshForm::new(window, cx);
                f.retry = Some(tab_id);
                f.host
                    .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
                f.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                f.user
                    .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
                f.path
                    .update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                fill_form_auth(&mut f, auth, window, cx);
                fill_form_proxy(&mut f, proxy, window, cx);
                f.err = Some(err);
                self.dialog = Dialog::Ssh(f);
            }
            SourceParams::Http {
                url,
                auth,
                user,
                header_name,
                ..
            } => {
                let mut f = UrlForm::new(window, cx);
                f.retry = Some(tab_id);
                f.url
                    .update(cx, |s, cx| s.set_value(url.clone(), window, cx));
                f.auth = match auth {
                    crate::source::HttpAuthKind::None => 0,
                    crate::source::HttpAuthKind::Basic => 1,
                    crate::source::HttpAuthKind::Bearer => 2,
                    crate::source::HttpAuthKind::ApiKey => 3,
                    crate::source::HttpAuthKind::Header => 4,
                };
                if let Some(u) = user.as_deref().filter(|u| !u.is_empty()) {
                    f.user
                        .update(cx, |s, cx| s.set_value(u.to_string(), window, cx));
                }
                if let Some(h) = header_name.as_deref().filter(|h| !h.is_empty()) {
                    f.header_name
                        .update(cx, |s, cx| s.set_value(h.to_string(), window, cx));
                }
                f.err = Some(err);
                self.dialog = Dialog::Url(f);
            }
            SourceParams::Command {
                target:
                    ExecTarget::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                    },
                argv,
                preset,
                values,
                raw,
                ..
            } => {
                let mut f = SshForm::new(window, cx);
                f.retry = Some(tab_id);
                f.host
                    .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
                f.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                f.user
                    .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
                fill_form_auth(&mut f, auth, window, cx);
                fill_form_proxy(&mut f, proxy, window, cx);
                f.mode = 1;
                fill_command_fields(
                    &self.settings.command_presets,
                    false,
                    preset,
                    values,
                    argv,
                    *raw,
                    &mut f.cmd,
                    window,
                    cx,
                );
                f.err = Some(err);
                self.dialog = Dialog::Ssh(f);
            }
            SourceParams::Command { .. } | SourceParams::Local { .. } => {}
        }
    }

    /// 处理子线程上报的认证失败:无人正在填表单时自动弹出连接界面
    fn maybe_open_auth_retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth_dialog.is_some() {
            return;
        }
        let Some((tab_id, params, msg)) = self.auth_retry.take() else {
            return;
        };
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        self.open_retry_dialog(tab_id, &params, msg, window, cx);
        cx.notify();
    }

    /// 已保存的 SSH 服务器(来自最近打开,按 用户@主机:端口 去重;只关心服务器本身,不带路径)
    /// 可选的 SSH 服务器:设置页保存的主机在前,最近打开里未保存的补在后面
    /// (按 主机+端口+用户名 去重;不包含远程路径)
    fn saved_ssh_servers(&self) -> Vec<(String, String, u16, String)> {
        let mut out: Vec<(String, String, u16, String)> = Vec::new();
        for h in &self.settings.ssh_hosts {
            if out
                .iter()
                .any(|(_, host, port, user)| host == &h.host && *port == h.port && user == &h.user)
            {
                continue;
            }
            let addr = format!("{}@{}:{}", h.user, h.host, h.port);
            let name = h.name.trim();
            let label = if name.is_empty() {
                addr
            } else {
                format!("{name} · {addr}")
            };
            out.push((label, h.host.clone(), h.port, h.user.clone()));
        }
        for r in &self.settings.recents {
            if let SourceParams::Ssh {
                host, port, user, ..
            } = &r.params
            {
                if out
                    .iter()
                    .any(|(_, h, p, u)| h == host && p == port && u == user)
                {
                    continue;
                }
                out.push((
                    format!("{user}@{host}:{port}"),
                    host.clone(),
                    *port,
                    user.clone(),
                ));
                if out.len() >= 12 {
                    break;
                }
            }
        }
        out
    }

    // ---- 设置页:已保存 SSH 主机管理 ----

    fn host_begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = Some(HostEdit::New);
            d.host_err = None;
            d.host_notice = None;
            d.h_name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_host
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_port.update(cx, |s, cx| s.set_value("22", window, cx));
            d.h_user
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_key
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.h_proxy
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
    }

    fn host_begin_edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(h) = self.settings.ssh_hosts.get(i).cloned() else {
            return;
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = Some(HostEdit::Existing(i));
            d.host_err = None;
            d.host_notice = None;
            d.h_name.update(cx, |s, cx| s.set_value(h.name, window, cx));
            d.h_host.update(cx, |s, cx| s.set_value(h.host, window, cx));
            d.h_port
                .update(cx, |s, cx| s.set_value(h.port.to_string(), window, cx));
            d.h_user.update(cx, |s, cx| s.set_value(h.user, window, cx));
            d.h_key
                .update(cx, |s, cx| s.set_value(h.identity_file, window, cx));
            let ptext = h.proxy.as_text();
            d.h_proxy.update(cx, |s, cx| s.set_value(ptext, window, cx));
        }
    }

    fn host_edit_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = None;
            d.host_err = None;
        }
        cx.notify();
    }

    /// 保存当前编辑项:新增则追加,编辑则覆盖原位置;只保存连接目标,不含凭据
    fn host_save(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let name = d.h_name.read(cx).value().trim().to_string();
        let host = d.h_host.read(cx).value().trim().to_string();
        let user = d.h_user.read(cx).value().trim().to_string();
        let port_txt = d.h_port.read(cx).value().trim().to_string();
        let identity_file = d.h_key.read(cx).value().trim().to_string();
        let proxy_text = d.h_proxy.read(cx).value().trim().to_string();
        let edit = d.host_edit;
        let port = port_txt.parse::<u16>().ok().filter(|p| *p > 0);
        let err = if host.is_empty() {
            Some(i18n::t("validation.host_required").to_string())
        } else if user.is_empty() {
            Some(i18n::t("validation.username_required").to_string())
        } else if port.is_none() {
            Some(i18n::t("validation.port_range").to_string())
        } else {
            None
        };
        if let Some(e) = err {
            if let Some(d) = self.settings_panel.as_mut() {
                d.host_err = Some(e);
            }
            return;
        }
        let entry = crate::store::SavedHost {
            name,
            host,
            port: port.unwrap_or(22),
            user,
            proxy: SshProxy::parse_text(&proxy_text),
            identity_file,
        };
        let mut added = false;
        match edit {
            Some(HostEdit::Existing(i)) if i < self.settings.ssh_hosts.len() => {
                self.settings.ssh_hosts[i] = entry;
            }
            _ => {
                self.settings.ssh_hosts.push(entry);
                added = true;
            }
        }
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = None;
            d.host_err = None;
            if added {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }

    fn host_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.settings.ssh_hosts.len() {
            return;
        }
        let gone = self.settings.ssh_hosts.remove(i);
        // 同时清理最近打开里的同一主机,否则下拉列表会因「最近打开」再次出现该服务器
        self.settings.recents.retain(|r| match &r.params {
            SourceParams::Ssh {
                host, port, user, ..
            } => !(host == &gone.host && *port == gone.port && user == &gone.user),
            _ => true,
        });
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_edit = match d.host_edit {
                Some(HostEdit::Existing(j)) if j == i => None,
                Some(HostEdit::Existing(j)) if j > i => Some(HostEdit::Existing(j - 1)),
                other => other,
            };
        }
        cx.notify();
    }

    // ---- 设置页:本机命令查找目录 ----

    /// 选择若干目录加入命令查找列表(优先于进程 PATH 与登录 shell PATH)
    fn command_path_add(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            this.update(cx, |v, cx| {
                let mut changed = false;
                for p in paths {
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(s) = p.to_str() else { continue };
                    let s = s.trim();
                    if s.is_empty() || v.settings.command_path_dirs.iter().any(|d| d == s) {
                        continue;
                    }
                    v.settings.command_path_dirs.push(s.to_string());
                    changed = true;
                }
                if changed {
                    crate::program::set_extra_dirs(&v.settings.command_path_dirs);
                    v.schedule_save(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn command_path_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.settings.command_path_dirs.len() {
            return;
        }
        self.settings.command_path_dirs.remove(i);
        crate::program::set_extra_dirs(&self.settings.command_path_dirs);
        self.schedule_save(cx);
        cx.notify();
    }

    // ---- 设置页:命令预设管理 ----

    fn preset_begin_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::New);
            d.p_err = None;
            d.p_notice = None;
            d.p_name
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_argv
                .update(cx, |s, cx| s.set_value(String::new(), window, cx));
            d.p_local = true;
            d.p_ssh = false;
            d.p_fields.clear();
            d.p_resolve.clear();
            d.p_level_cfg = None;
            d.p_cols.clear();
            d.p_maps.clear();
            // 编辑卡在列表下方:滚到页底让新卡进入可视区,内容从顶部开始
            d.pending_jump = Some(4);
            // 编辑卡随页面滚动,无需单独复位
        }
        cx.notify();
    }

    fn preset_begin_edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.settings.command_presets.get(i).cloned() else {
            return;
        };
        // 内置预设只读,先「复制为自定义」再编辑
        if p.builtin {
            return;
        }
        let fields: Vec<PresetFieldEdit> = p
            .fields
            .iter()
            .map(|f| {
                let sug = f.suggest.as_ref();
                PresetFieldEdit {
                    key: new_input(&f.key, window, cx),
                    label: new_input(&f.label, window, cx),
                    default: new_input(&f.default, window, cx),
                    placeholder: new_input(&f.placeholder, window, cx),
                    optional: f.optional,
                    suggest_argv: new_argv(
                        sug.map(|s| s.argv.as_slice()).unwrap_or(&[]),
                        window,
                        cx,
                    ),
                    strip_prefix: new_input(
                        sug.map(|s| s.strip_prefix.as_str()).unwrap_or(""),
                        window,
                        cx,
                    ),
                    multi: sug.is_some_and(|s| s.multi),
                }
            })
            .collect();
        let resolve: Vec<PresetResolveEdit> = p
            .resolve
            .iter()
            .map(|r| PresetResolveEdit {
                key: new_input(&r.key, window, cx),
                argv: new_argv(&r.argv, window, cx),
            })
            .collect();
        let maps: Vec<PresetMapEdit> = p
            .map_specs
            .iter()
            .map(|m| PresetMapEdit {
                key: m.key.clone(),
                argv: new_argv(&m.argv, window, cx),
            })
            .collect();
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = Some(PresetEdit::Existing(i));
            d.p_err = None;
            d.p_notice = None;
            d.p_name.update(cx, |s, cx| s.set_value(p.name, window, cx));
            d.p_argv.update(cx, |s, cx| {
                s.set_value(crate::command::argv_to_text(&p.argv), window, cx)
            });
            d.p_local = p.local;
            d.p_ssh = p.ssh;
            d.p_fields = fields;
            d.p_resolve = resolve;
            d.p_level_cfg = p.level_config_id.clone();
            d.p_cols = p.column_config_ids.clone();
            d.p_maps = maps;
        }
        cx.notify();
    }

    /// 新增一个空白字段行
    fn preset_field_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetFieldEdit {
            key: new_input("", window, cx),
            label: new_input("", window, cx),
            default: new_input("", window, cx),
            placeholder: new_input("", window, cx),
            optional: false,
            suggest_argv: new_argv(&[], window, cx),
            strip_prefix: new_input("", window, cx),
            multi: false,
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_fields.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }

    fn preset_field_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_fields.len() {
                d.p_fields.remove(i);
            }
        }
        cx.notify();
    }

    fn preset_field_toggle_optional(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.optional = !f.optional;
            }
        }
        cx.notify();
    }

    fn preset_field_toggle_multi(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(f) = d.p_fields.get_mut(i) {
                f.multi = !f.multi;
            }
        }
        cx.notify();
    }

    /// 新增一条取值命令行
    fn preset_resolve_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = PresetResolveEdit {
            key: new_input("", window, cx),
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_resolve.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }

    fn preset_resolve_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_resolve.len() {
                d.p_resolve.remove(i);
            }
        }
        cx.notify();
    }

    /// 预设编辑:新增一条字典映射命令(默认目标列取第一个扩展列)
    fn preset_map_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self
            .settings
            .column_configs
            .first()
            .map(|c| c.id.clone())
            .unwrap_or_default();
        let row = PresetMapEdit {
            key,
            argv: new_argv(&[], window, cx),
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_maps.push(row);
            d.pending_jump = Some(4);
        }
        cx.notify();
    }

    fn preset_map_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if i < d.p_maps.len() {
                d.p_maps.remove(i);
            }
        }
        cx.notify();
    }

    /// 切换预设对扩展列的引用勾选
    fn preset_toggle_column(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            if let Some(pos) = d.p_cols.iter().position(|x| x == id) {
                d.p_cols.remove(pos);
            } else {
                d.p_cols.push(id.to_string());
            }
        }
        cx.notify();
    }

    /// 内置预设行内直接勾选/取消某个扩展列(即时写回并标记已自定义)
    ///
    /// 不同于编辑卡里的 `p_cols` 暂存态:这里改的是已落盘的实际预设,因此顺手把
    /// `columns_customized` 置位,避免下次启动 backfill 又把默认列灌回来。
    fn preset_builtin_toggle_column(
        &mut self,
        preset_id: &str,
        col_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == preset_id)
        else {
            return;
        };
        if let Some(pos) = p.column_config_ids.iter().position(|x| x == col_id) {
            p.column_config_ids.remove(pos);
        } else {
            p.column_config_ids.push(col_id.to_string());
        }
        p.columns_customized = true;
        self.schedule_save(cx);
        cx.notify();
    }

    fn preset_edit_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = None;
            d.p_err = None;
        }
        cx.notify();
    }

    /// 保存当前编辑项:只改名称/argv/执行方式,字段与取值命令等高级项保持不变
    fn preset_save(&mut self, cx: &mut Context<Self>) {
        let Some((name, argv, local, ssh, edit, fields, resolve, level_cfg, cols, maps)) =
            self.settings_panel.as_ref().map(|d| {
                let mut fields: Vec<crate::command::PresetField> = Vec::new();
                for f in &d.p_fields {
                    let key = f.key.read(cx).value().trim().to_string();
                    if key.is_empty() {
                        continue; // 整行没填 key 视为未使用
                    }
                    let label = f.label.read(cx).value().trim().to_string();
                    fields.push(crate::command::PresetField {
                        key: key.clone(),
                        label: if label.is_empty() { key } else { label },
                        default: f.default.read(cx).value().trim().to_string(),
                        placeholder: f.placeholder.read(cx).value().trim().to_string(),
                        optional: f.optional,
                        suggest: {
                            let argv =
                                crate::command::argv_from_text(&f.suggest_argv.read(cx).value());
                            if argv.is_empty() {
                                None
                            } else {
                                Some(crate::command::SuggestSpec {
                                    argv,
                                    strip_prefix: f
                                        .strip_prefix
                                        .read(cx)
                                        .value()
                                        .trim()
                                        .to_string(),
                                    multi: f.multi,
                                })
                            }
                        },
                    });
                }
                let mut resolve: Vec<crate::command::ResolveSpec> = Vec::new();
                for r in &d.p_resolve {
                    let key = r.key.read(cx).value().trim().to_string();
                    let argv = crate::command::argv_from_text(&r.argv.read(cx).value());
                    if key.is_empty() || argv.is_empty() {
                        continue;
                    }
                    resolve.push(crate::command::ResolveSpec { key, argv });
                }
                let maps: Vec<crate::command::MapSpec> = d
                    .p_maps
                    .iter()
                    .map(|m| crate::command::MapSpec {
                        key: m.key.clone(),
                        argv: crate::command::argv_from_text(&m.argv.read(cx).value()),
                    })
                    .filter(|m| !m.argv.is_empty() && !m.key.is_empty())
                    .collect();
                (
                    d.p_name.read(cx).value().trim().to_string(),
                    crate::command::argv_from_text(&d.p_argv.read(cx).value()),
                    d.p_local,
                    d.p_ssh,
                    d.preset_edit,
                    fields,
                    resolve,
                    d.p_level_cfg.clone(),
                    d.p_cols.clone(),
                    maps,
                )
            })
        else {
            return;
        };
        let existing = match edit {
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len() => {
                Some(self.settings.command_presets[i].clone())
            }
            _ => None,
        };
        let mut preset = existing.unwrap_or_else(|| crate::command::CommandPreset {
            id: crate::command::next_custom_id(&self.settings.command_presets),
            name: String::new(),
            local: true,
            ssh: false,
            argv: Vec::new(),
            fields: Vec::new(),
            resolve: Vec::new(),
            column_config_ids: Vec::new(),
            columns_customized: false,
            column_overrides: Vec::new(),
            map_specs: Vec::new(),
            level_config_id: None,
            builtin: false,
            favorite: false,
            disabled: false,
            use_count: 0,
        });
        preset.name = name;
        preset.argv = argv;
        preset.local = local;
        preset.ssh = ssh;
        preset.fields = fields;
        preset.resolve = resolve;
        preset.level_config_id = level_cfg;
        // 扩展列引用与字典映射:目标列必须真实存在,避免打开后无提取引擎
        let valid_cols: Vec<String> = self
            .settings
            .column_configs
            .iter()
            .map(|c| c.id.clone())
            .collect();
        preset.column_config_ids = cols
            .into_iter()
            .filter(|id| valid_cols.contains(id))
            .collect();
        preset.columns_customized = true;
        let valid_ids: Vec<String> = preset.column_config_ids.clone();
        preset.map_specs = maps
            .into_iter()
            .filter(|m| valid_ids.contains(&m.key))
            .collect();
        // 字段 key 必须唯一,否则展开 ${key} 会有歧义
        let mut seen = std::collections::HashSet::new();
        if preset.fields.iter().any(|f| !seen.insert(f.key.clone())) {
            if let Some(d) = self.settings_panel.as_mut() {
                d.p_err = Some(i18n::t("presets.err.dupkey").to_string());
            }
            return;
        }
        if let Err(e) = crate::command::validate(&preset) {
            let msg = match e {
                crate::command::PresetError::Name => i18n::t("presets.err.name"),
                crate::command::PresetError::Argv => i18n::t("presets.err.argv"),
                crate::command::PresetError::Scope => i18n::t("presets.err.scope"),
            };
            if let Some(d) = self.settings_panel.as_mut() {
                d.p_err = Some(msg.to_string());
            }
            return;
        }
        let is_new = !matches!(
            edit,
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len()
        );
        match edit {
            Some(PresetEdit::Existing(i)) if i < self.settings.command_presets.len() => {
                self.settings.command_presets[i] = preset;
            }
            _ => self.settings.command_presets.push(preset),
        }
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = None;
            d.p_err = None;
            d.p_notice = Some(i18n::t("presets.notice.saved").to_string());
            if is_new {
                d.pending_jump = Some(4);
            }
        }
        cx.notify();
    }

    fn preset_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(p) = self.settings.command_presets.get(i) else {
            return;
        };
        if p.builtin {
            return;
        }
        self.settings.command_presets.remove(i);
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.preset_edit = match d.preset_edit {
                Some(PresetEdit::Existing(j)) if j == i => None,
                Some(PresetEdit::Existing(j)) if j > i => Some(PresetEdit::Existing(j - 1)),
                other => other,
            };
            d.p_notice = Some(i18n::t("presets.notice.deleted").to_string());
        }
        cx.notify();
    }

    /// 内置预设不能直接改:复制成自定义项(id 重新生成)
    ///
    /// 复制后直接展开新项的编辑卡,并把新项滚进列表可视区(新项追加在末尾)。
    fn preset_duplicate(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(src) = self.settings.command_presets.get(i).cloned() else {
            return;
        };
        let mut copy = src;
        copy.id = crate::command::next_custom_id(&self.settings.command_presets);
        copy.name = format!("{}{}", i18n::td(&copy.name), i18n::t("presets.copy_suffix"));
        copy.builtin = false;
        self.settings.command_presets.push(copy);
        self.schedule_save(cx);
        let idx = self.settings.command_presets.len() - 1;
        self.preset_begin_edit(idx, window, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.p_notice = Some(i18n::t("presets.notice.copied").to_string());
            d.pending_jump = Some(4);
            d.pending_jump = Some(4);
            // 编辑卡随页面滚动,无需单独复位
        }
        cx.notify();
    }

    /// 从 `~/.ssh/config` 导入具体主机(通配/Match 块跳过;与现有条目去重)
    fn host_import_ssh_config(&mut self, cx: &mut Context<Self>) {
        let mut imported = 0usize;
        let notice = match crate::ssh_config::load() {
            Ok(list) => {
                let mut added = 0usize;
                let mut dup = 0usize;
                for h in list {
                    let exists = self.settings.ssh_hosts.iter().any(|e| {
                        e.host.eq_ignore_ascii_case(&h.host) && e.port == h.port && e.user == h.user
                    });
                    if exists {
                        dup += 1;
                        continue;
                    }
                    self.settings.ssh_hosts.push(h);
                    added += 1;
                }
                if added > 0 {
                    self.schedule_save(cx);
                }
                imported = added;
                match (added, dup) {
                    (0, 0) => i18n::t("ssh.import.empty").to_string(),
                    (0, n) => i18n::tf("ssh.import.duplicates", &[("n", n.to_string())]),
                    (n, 0) => i18n::tf("ssh.import.done", &[("n", n.to_string())]),
                    (n, d) => i18n::tf(
                        "ssh.import.done_with_dups",
                        &[("n", n.to_string()), ("d", d.to_string())],
                    ),
                }
            }
            Err(e) => e,
        };
        if let Some(d) = self.settings_panel.as_mut() {
            d.host_notice = Some(notice);
            d.host_err = None;
            if imported > 0 {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }

    /// 把最近打开里的 SSH 服务器批量加入已保存列表(已存在的主机跳过)
    fn host_import_recents(&mut self, cx: &mut Context<Self>) {
        let mut added = 0usize;
        for r in self.settings.recents.clone() {
            if let SourceParams::Ssh {
                host, port, user, ..
            } = &r.params
            {
                if self
                    .settings
                    .ssh_hosts
                    .iter()
                    .any(|h| &h.host == host && h.port == *port && &h.user == user)
                {
                    continue;
                }
                self.settings.ssh_hosts.push(crate::store::SavedHost {
                    name: String::new(),
                    host: host.clone(),
                    port: *port,
                    user: user.clone(),
                    proxy: SshProxy::None,
                    identity_file: String::new(),
                });
                added += 1;
            }
        }
        if added > 0 {
            self.schedule_save(cx);
            if let Some(d) = self.settings_panel.as_mut() {
                d.pending_jump = Some(5);
            }
        }
        cx.notify();
    }

    fn ssh_set_auth(&mut self, auth: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.auth = auth;
            // 键盘交互没有可保存的凭据
            if auth == 1 {
                f.remember = false;
            }
            f.err = None;
        }
    }

    fn ssh_set_proxy(&mut self, proxy: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.proxy = proxy;
            f.err = None;
        }
    }

    fn ssh_toggle_remember(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.remember = !f.remember;
        }
    }

    // ---- 跳板机列表编辑 ----

    fn ssh_jump_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh_jump_open(None, window, cx);
    }

    fn ssh_jump_edit(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh_jump_open(Some(idx), window, cx);
    }

    fn ssh_jump_open(&mut self, edit: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let servers: Vec<(String, u16, String)> = self
            .saved_ssh_servers()
            .into_iter()
            .map(|(_, host, port, user)| (host, port, user))
            .collect();
        let (default_user, existing) = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            (
                f.user.read(cx).value().trim().to_string(),
                edit.and_then(|i| f.jump_hosts.get(i).cloned()),
            )
        };
        let mut mk = |ph: &'static str, masked: bool, value: String| {
            let e = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(masked));
            if !value.is_empty() {
                e.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            e
        };
        let host = existing
            .as_ref()
            .map(|h| h.host.clone())
            .unwrap_or_default();
        let port = existing
            .as_ref()
            .map(|h| h.port.to_string())
            .unwrap_or_else(|| "22".to_string());
        let user = existing
            .as_ref()
            .map(|h| h.user.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or(default_user);
        let (auth, remember, password, key_path, passphrase) = existing
            .as_ref()
            .map(|h| {
                (
                    auth_index(&h.auth),
                    h.remember,
                    match &h.auth {
                        SshAuth::Password(p) => p.clone(),
                        _ => String::new(),
                    },
                    match &h.auth {
                        SshAuth::KeyFile { path, .. } => path.clone(),
                        _ => String::new(),
                    },
                    match &h.auth {
                        SshAuth::KeyFile { passphrase, .. } => {
                            passphrase.clone().unwrap_or_default()
                        }
                        _ => String::new(),
                    },
                )
            })
            .unwrap_or((4, false, String::new(), String::new(), String::new()));
        let form = JumpForm {
            edit,
            host: mk(i18n::t("ssh.proxy.jump_host_placeholder"), false, host),
            port: mk("22", false, port),
            user: mk(i18n::t("ssh.username"), false, user),
            password: mk(i18n::t("ssh.password"), true, password),
            key_path: mk(i18n::t("ssh.key.path_placeholder"), false, key_path),
            passphrase: mk(i18n::t("ssh.key.passphrase_placeholder"), true, passphrase),
            auth,
            remember,
            servers,
            err: None,
        };
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.jump_form = Some(form);
        }
    }

    fn ssh_jump_set_auth(&mut self, auth: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(j) = f.jump_form.as_mut() {
                j.auth = auth;
                if auth == 1 {
                    j.remember = false;
                }
                j.err = None;
            }
        }
    }

    fn ssh_jump_toggle_remember(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(j) = f.jump_form.as_mut() {
                j.remember = !j.remember;
            }
        }
    }

    fn ssh_jump_pick(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(j) = f.jump_form.as_mut() else {
            return;
        };
        let Some((host, port, user)) = j.servers.get(idx).cloned() else {
            return;
        };
        j.host
            .update(cx, |s, cx| s.set_value(host.clone(), window, cx));
        j.port
            .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
        j.user
            .update(cx, |s, cx| s.set_value(user.clone(), window, cx));
        if let Ok(Some(sec)) = secrets::load(&secrets::ssh_key(&user, &host, port)) {
            if let Some(pw) = sec.password {
                j.password.update(cx, |s, cx| s.set_value(pw, window, cx));
                j.remember = true;
            }
        }
    }

    fn ssh_jump_cancel(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.jump_form = None;
        }
    }

    fn ssh_jump_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(j) = f.jump_form.take() else {
            return;
        };
        let get = |e: &Entity<InputState>| e.read(cx).value().trim().to_string();
        let host = get(&j.host);
        if host.is_empty() {
            let mut j = j;
            j.err = Some(i18n::t("validation.ssh_jump_host_required").to_string());
            f.jump_form = Some(j);
            return;
        }
        let port = get(&j.port).parse().unwrap_or(22);
        let user = get(&j.user);
        let auth = match j.auth {
            1 => SshAuth::KeyboardInteractive(String::new()),
            2 => SshAuth::KeyFile {
                path: get(&j.key_path),
                passphrase: non_empty(get(&j.passphrase)),
            },
            3 => SshAuth::Agent,
            4 => SshAuth::Auto,
            _ => SshAuth::Password(get(&j.password)),
        };
        let item = JumpHost {
            host,
            port,
            user,
            auth,
            remember: j.remember,
        };
        match j.edit {
            Some(i) if i < f.jump_hosts.len() => f.jump_hosts[i] = item,
            _ => f.jump_hosts.push(item),
        }
    }

    fn ssh_jump_del(&mut self, idx: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            if idx < f.jump_hosts.len() {
                f.jump_hosts.remove(idx);
            }
        }
    }

    // ---- 远程路径浏览 ----

    /// 「浏览」:用表单当前的主机、端口与凭据打开服务器目录面板
    fn ssh_browse_open(&mut self, cx: &mut Context<Self>) {
        let (host, port_txt, user, path, auth, proxy) = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            let get = |e: &Entity<InputState>| e.read(cx).value().to_string();
            (
                get(&f.host),
                get(&f.port),
                get(&f.user),
                get(&f.path),
                form_auth(f, cx),
                form_proxy(f, cx),
            )
        };
        let host = host.trim().to_string();
        let user = user.trim().to_string();
        if let Some(e) = validate_ssh_conn(&host, &user, &port_txt) {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }
        if matches!(&auth, SshAuth::KeyFile { path, .. } if path.is_empty()) {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(i18n::t("validation.ssh_key_required").to_string());
            }
            return;
        }
        let port = port_txt.trim().parse().unwrap_or(22);
        let dir = browse_start_dir(&path);
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        f.err = None;
        f.browse = Some(SshBrowse {
            host,
            port,
            user,
            auth,
            proxy,
            dir,
            entries: Vec::new(),
            rx: None,
            prompt: None,
            err: None,
        });
        self.ssh_browse_load(cx);
    }

    /// 在后台线程列举当前目录:认证与主机密钥确认都在面板内部完成
    fn ssh_browse_load(&mut self, _cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if b.rx.is_some() || b.prompt.is_some() {
            return;
        }
        b.err = None;
        let (tx, rx) = crossbeam_channel::bounded(4);
        b.rx = Some(rx);
        let target =
            crate::session::SshTarget::new(b.host.clone(), b.port, b.user.clone(), b.auth.clone())
                .with_proxy(b.proxy.clone());
        let dir = b.dir.clone();
        let spawned = std::thread::Builder::new()
            .name("ssh-browse".into())
            .spawn(move || {
                let mut ask = |info: &crate::session::HostKeyInfo| {
                    let (dtx, drx) = crossbeam_channel::bounded(1);
                    if tx.send(BrowseMsg::Prompt(info.clone(), dtx)).is_err() {
                        return crate::session::HostKeyDecision::Reject;
                    }
                    // 面板已关闭或用户久不确认:放弃这次连接,避免线程永久阻塞
                    match drx.recv_timeout(Duration::from_secs(300)) {
                        Ok(d) => d,
                        Err(_) => crate::session::HostKeyDecision::Reject,
                    }
                };
                let mut auth_ask = |info: &AuthPromptInfo| {
                    let (atx, arx) = crossbeam_channel::bounded(1);
                    if tx.send(BrowseMsg::Auth(info.clone(), atx)).is_err() {
                        return None;
                    }
                    arx.recv_timeout(Duration::from_secs(300)).ok().flatten()
                };
                let res = (|| {
                    let sess = crate::session::acquire(
                        &target,
                        crate::session::ConnAsk {
                            host: &mut ask,
                            auth: &mut auth_ask,
                        },
                    )?;
                    // 空目录名表示从家目录开始
                    let dir = if dir.is_empty() {
                        sess.home_dir()?
                    } else {
                        dir
                    };
                    let entries = sess.list_dir(&dir)?;
                    Ok::<_, String>((dir, entries))
                })();
                let msg = match res {
                    Ok((dir, entries)) => BrowseMsg::Listed(dir, entries),
                    Err(e) => BrowseMsg::Failed(e),
                };
                let _ = tx.send(msg);
            });
        if spawned.is_err() {
            if let Dialog::Ssh(f) = &mut self.dialog {
                if let Some(b) = f.browse.as_mut() {
                    b.rx = None;
                    b.err = Some(i18n::t("error.thread_spawn").to_string());
                }
            }
        }
    }

    /// 切换到指定目录(面包屑点击)
    fn ssh_browse_jump(&mut self, path: String, cx: &mut Context<Self>) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if b.rx.is_some() || b.prompt.is_some() {
            return;
        }
        b.dir = path;
        self.ssh_browse_load(cx);
    }

    /// 浏览列表点击:目录进入,文件回填远程路径并关闭面板
    fn ssh_browse_click(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        enum Next {
            Enter(String),
            Pick(String),
            None,
        }
        let next = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            let Some(b) = f.browse.as_ref() else {
                return;
            };
            if b.rx.is_some() || b.prompt.is_some() {
                return;
            }
            if idx == 0 {
                remote_parent(&b.dir).map_or(Next::None, Next::Enter)
            } else if let Some(e) = b.entries.get(idx - 1) {
                let full = remote_join(&b.dir, &e.name);
                if e.is_dir {
                    Next::Enter(full)
                } else {
                    Next::Pick(full)
                }
            } else {
                Next::None
            }
        };
        match next {
            Next::Enter(dir) => {
                if let Dialog::Ssh(f) = &mut self.dialog {
                    if let Some(b) = f.browse.as_mut() {
                        b.dir = dir;
                    }
                }
                self.ssh_browse_load(cx);
            }
            Next::Pick(full) => {
                if let Dialog::Ssh(f) = &mut self.dialog {
                    f.path.update(cx, |s, cx| s.set_value(full, window, cx));
                    f.browse = None;
                    f.err = None;
                }
            }
            Next::None => {}
        }
    }

    fn ssh_browse_refresh(&mut self, cx: &mut Context<Self>) {
        self.ssh_browse_load(cx);
    }

    fn ssh_browse_close(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.browse = None;
        }
    }

    /// 面板内确认未知主机密钥
    fn ssh_browse_respond(&mut self, accept: bool, remember: bool) {
        let decision = if accept {
            crate::session::HostKeyDecision::Accept { remember }
        } else {
            crate::session::HostKeyDecision::Reject
        };
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        if let Some((_, tx)) = b.prompt.take() {
            let _ = tx.send(decision);
        }
    }

    /// 取回浏览线程结果(每帧调用,不阻塞 UI)
    fn drain_ssh_browse(&mut self) {
        let Dialog::Ssh(f) = &mut self.dialog else {
            return;
        };
        let Some(b) = f.browse.as_mut() else {
            return;
        };
        let Some(rx) = b.rx.take() else {
            return;
        };
        let mut done = false;
        let mut pending: Vec<PendingAuth> = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(BrowseMsg::Prompt(info, dtx)) => b.prompt = Some((info, dtx)),
                Ok(BrowseMsg::Auth(info, responder)) => pending.push(PendingAuth {
                    tab: None,
                    info,
                    responder,
                }),
                Ok(BrowseMsg::Listed(dir, entries)) => {
                    b.dir = dir;
                    b.entries = entries;
                    b.err = None;
                    done = true;
                }
                Ok(BrowseMsg::Failed(e)) => {
                    b.err = Some(e);
                    done = true;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if !done {
            b.rx = Some(rx);
        }
        if !pending.is_empty() {
            self.auth_queue.extend(pending);
        }
    }

    /// 从服务器联想列表选中一项:回填主机/端口/用户名(远程路径保持用户当前输入)
    fn ssh_pick_server(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, host, port, user)) = self.saved_ssh_servers().get(idx).cloned() else {
            return;
        };
        // 钥匙串中已有该服务器的密码时直接回填
        let saved = secrets::load(&secrets::ssh_key(&user, &host, port))
            .ok()
            .flatten();
        // 已保存主机上的代理与默认私钥(来自 ssh_config 导入或设置页)
        let saved_host = self
            .settings
            .ssh_hosts
            .iter()
            .find(|h| h.host == host && h.port == port && h.user == user)
            .cloned();
        if let Dialog::Ssh(f) = &mut self.dialog {
            if let Some(h) = saved_host {
                fill_form_proxy(f, &h.proxy, window, cx);
                if !h.identity_file.is_empty() {
                    f.auth = 2;
                    f.key_path
                        .update(cx, |s, cx| s.set_value(h.identity_file, window, cx));
                }
            }
            if let Some(sec) = saved {
                if let Some(pw) = sec.password {
                    f.remember = true;
                    if f.auth != 2 {
                        f.auth = 0;
                    }
                    f.password.update(cx, |s, cx| s.set_value(pw, window, cx));
                }
            }
            f.host.update(cx, |s, cx| s.set_value(host, window, cx));
            f.port
                .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
            f.user.update(cx, |s, cx| s.set_value(user, window, cx));
            // 远程路径不自动回填:焦点落到路径框,由用户自行填写(联想列表随主机框失焦收起)
            f.path.update(cx, |s, cx| s.focus(window, cx));
            f.err = None;
        }
    }

    /// 提交 SSH 表单:在当前空白页打开,否则新开标签页
    fn ssh_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (host, port_txt, user, path, auth, proxy, remember, retry, mode, cmd_fields) = {
            let Dialog::Ssh(f) = &self.dialog else {
                return;
            };
            let get = |e: &Entity<InputState>| e.read(cx).value().to_string();
            (
                get(&f.host),
                get(&f.port),
                get(&f.user),
                get(&f.path),
                form_auth(f, cx),
                form_proxy(f, cx),
                f.remember,
                f.retry,
                f.mode,
                f.cmd.clone(),
            )
        };
        let err = if mode == 0 {
            validate_ssh(&host, &user, &path, &port_txt)
        } else {
            validate_ssh_conn(&host, &user, &port_txt)
        };
        let err = err.or_else(|| match &auth {
            SshAuth::KeyFile { path, .. } if path.is_empty() => {
                Some(i18n::t("validation.ssh_key_required").to_string())
            }
            _ => None,
        });
        if let Some(e) = err {
            if let Dialog::Ssh(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }
        let port = port_txt.trim().parse().unwrap_or(22);
        let items = if mode == 0 {
            vec![(
                SourceParams::Ssh {
                    host: host.trim().to_string(),
                    port,
                    user: user.trim().to_string(),
                    auth,
                    proxy,
                    path,
                },
                String::new(),
            )]
        } else {
            let target = ExecTarget::Ssh {
                host: host.trim().to_string(),
                port,
                user: user.trim().to_string(),
                auth,
                proxy,
            };
            match self.cmd_items(&cmd_fields, false, target, cx) {
                Ok(v) => v,
                Err(e) => {
                    if let Dialog::Ssh(f) = &mut self.dialog {
                        f.err = Some(e);
                    }
                    return;
                }
            }
        };
        // 认证失败重试:在原标签页重新打开,不再新开标签
        if let Some(id) = retry {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                if let Some((params, _)) = items.into_iter().next() {
                    self.open_in_tab(i, params, remember);
                    self.dialog = Dialog::None;
                }
                return;
            }
        }
        if mode == 1 {
            // 命令模式提交成功:预设热度 +1 驱动选择器排序
            self.preset_bump_heat(cx);
        }
        self.open_sources(items, remember, window, cx);
    }

    fn url_set_auth(&mut self, i: usize) {
        if let Dialog::Url(f) = &mut self.dialog {
            f.auth = i;
            f.err = None;
        }
    }

    fn url_set_remember(&mut self, on: bool) {
        if let Dialog::Url(f) = &mut self.dialog {
            f.remember = on;
            f.err = None;
        }
    }

    /// 删除一条已保存的 URL 凭据:先删钥匙串条目,再把对应最近打开标记为未保存
    fn url_cred_delete(&mut self, key: String, cx: &mut Context<Self>) {
        let notice = match secrets::delete(&key) {
            Ok(()) => i18n::t("http.creds.deleted").to_string(),
            Err(e) => i18n::tf("error.delete_failed", &[("e", e.to_string())]),
        };
        let mut changed = false;
        for r in &mut self.settings.recents {
            if r.remembered && secrets::key_of(&r.params).as_deref() == Some(key.as_str()) {
                r.remembered = false;
                changed = true;
            }
        }
        if changed {
            self.schedule_save(cx);
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.url_cred_notice = Some(notice);
        }
        cx.notify();
    }

    /// 提交 URL 表单:网址 + 认证(无 / Basic / Bearer / API Key / 自定义头)
    fn url_submit(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Url(f)) = Some(&self.dialog) else {
            return;
        };
        let get = |e: &Entity<InputState>| e.read(cx).value().to_string();
        let url = get(&f.url);
        let auth = f.auth;
        let remember = f.remember;
        let retry = f.retry;
        let user = get(&f.user).trim().to_string();
        let password = get(&f.password);
        let token = get(&f.token).trim().to_string();
        let header_name = get(&f.header_name).trim().to_string();
        let header_value = get(&f.header_value);

        let u = url.trim();
        let err = match validate_url_addr(u) {
            Some(e) => Some(e),
            None => match auth {
                1 if user.is_empty() => {
                    Some(i18n::t("validation.basic_needs_username").to_string())
                }
                2 if token.is_empty() => Some(i18n::t("validation.bearer_needs_token").to_string()),
                3 | 4 => {
                    let name = if header_name.is_empty() && auth == 3 {
                        "X-API-Key"
                    } else {
                        header_name.as_str()
                    };
                    if name.is_empty() {
                        Some(i18n::t("validation.header_name_required").to_string())
                    } else if header_value.is_empty() {
                        Some(i18n::t("validation.header_value_required").to_string())
                    } else if matches!(
                        name.to_ascii_lowercase().as_str(),
                        "host" | "content-length" | "transfer-encoding" | "connection"
                    ) {
                        Some(i18n::tf(
                            "error.header_not_allowed",
                            &[("name", name.to_string())],
                        ))
                    } else if !name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                    {
                        Some(i18n::t("validation.header_name_charset").to_string())
                    } else {
                        None
                    }
                }
                _ => None,
            },
        };
        if let Some(e) = err {
            if let Dialog::Url(f) = &mut self.dialog {
                f.err = Some(e);
            }
            return;
        }

        let (kind, user, password, token, header_name, header_value) = match auth {
            1 => (
                crate::source::HttpAuthKind::Basic,
                Some(user).filter(|s| !s.is_empty()),
                Some(password).filter(|s| !s.is_empty()),
                None,
                None,
                None,
            ),
            2 => (
                crate::source::HttpAuthKind::Bearer,
                None,
                None,
                Some(token),
                None,
                None,
            ),
            3 => (
                crate::source::HttpAuthKind::ApiKey,
                None,
                None,
                None,
                Some(if header_name.is_empty() {
                    "X-API-Key".to_string()
                } else {
                    header_name
                }),
                Some(header_value),
            ),
            4 => (
                crate::source::HttpAuthKind::Header,
                None,
                None,
                None,
                Some(header_name),
                Some(header_value),
            ),
            _ => (
                crate::source::HttpAuthKind::None,
                None,
                None,
                None,
                None,
                None,
            ),
        };
        let params = SourceParams::Http {
            url: u.to_string(),
            auth: kind,
            user,
            password,
            token,
            header_name,
            header_value,
        };
        // 认证失败重试:在原标签页重新打开,不再新开标签
        if let Some(id) = retry {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.open_in_tab(i, params, remember);
                self.dialog = Dialog::None;
                return;
            }
        }
        let target = self.active;
        if self.tabs.get(target).is_some_and(|t| t.welcome) {
            self.open_in_tab(target, params, remember);
            self.dialog = Dialog::None;
        } else {
            self.open_source(params, remember);
        }
    }

    /// 从最近打开里移除一条;URL 记录按设置同时清除钥匙串凭据
    fn welcome_remove_recent(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.settings.recents.len() {
            return;
        }
        let r = self.settings.recents.remove(idx);
        self.purge_recent_cred(&r);
        self.recents_confirm = false;
        self.schedule_save(cx);
        cx.notify();
    }

    /// 退出「清除最近打开」的二次确认
    fn welcome_cancel_clear(&mut self, cx: &mut Context<Self>) {
        self.recents_confirm = false;
        cx.notify();
    }

    /// 清空最近打开:首次点击进入待确认,再次点击执行
    fn welcome_clear_recents(&mut self, cx: &mut Context<Self>) {
        if !self.recents_confirm {
            self.recents_confirm = true;
            cx.notify();
            return;
        }
        let all: Vec<Recent> = std::mem::take(&mut self.settings.recents);
        for r in &all {
            self.purge_recent_cred(r);
        }
        self.recents_confirm = false;
        self.schedule_save(cx);
        cx.notify();
    }

    /// 删除某条 URL 最近打开时,按设置清理其钥匙串凭据(SSH 凭据不在此列)
    fn purge_recent_cred(&mut self, r: &Recent) {
        if !self.settings.recents_purge_creds || !r.remembered {
            return;
        }
        if !matches!(r.params, SourceParams::Http { .. }) {
            return;
        }
        if let Some(k) = secrets::key_of(&r.params) {
            if let Err(e) = secrets::delete(&k) {
                self.cred_notice = Some(i18n::tf(
                    "error.creds_delete_failed",
                    &[("e", e.to_string())],
                ));
            }
        }
    }

    /// 「删除 URL 记录时清除凭据」开关
    fn toggle_recents_purge(&mut self, cx: &mut Context<Self>) {
        self.settings.recents_purge_creds = !self.settings.recents_purge_creds;
        self.settings_apply(false, cx);
    }

    /// 导出分析配置为 JSON(与导入同一格式:配置数组)
    fn export_configs(&mut self, cx: &mut Context<Self>) {
        let json = serde_json::to_string_pretty(&self.settings.configs).unwrap_or_default();
        let dir = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some("logview-configs.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let msg = match std::fs::write(&path, &json) {
                Ok(()) => i18n::tf("configs.exported", &[("path", path.display().to_string())]),
                Err(e) => i18n::tf("configs.export_failed", &[("e", e.to_string())]),
            };
            this.update(cx, |v, cx| {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 导入分析配置 JSON:整体替换配置列表,并立即重分析全部标签
    fn import_configs(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(p) = paths.first() else { return };
            let (cfg, msg) = match std::fs::read_to_string(p) {
                Ok(txt) => match serde_json::from_str::<Vec<LevelConfig>>(&txt) {
                    Ok(list) if !list.is_empty() => {
                        let n = list.len();
                        (
                            Some(list),
                            i18n::tf("configs.imported", &[("n", n.to_string())]),
                        )
                    }
                    _ => (None, i18n::t("configs.import_invalid").to_string()),
                },
                Err(e) => (
                    None,
                    i18n::tf("configs.import_failed", &[("e", e.to_string())]),
                ),
            };
            this.update(cx, |v, cx| {
                if let Some(cfgs) = cfg {
                    v.settings.configs = cfgs;
                    v.settings_apply(true, cx);
                }
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 切换设置分类(清空搜索,回到分类浏览)
    /// 点击左侧导航:清空搜索并跳转到目标分类(瀑布流滚过去,不再切页)
    fn set_settings_tab(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.settings_panel.as_ref().map(|d| d.search.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = i;
            d.pending_jump = Some(i);
            d.active_section = i;
        }
        if let Some(s) = search {
            s.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    /// 显示行号:立即生效
    fn toggle_show_line_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.show_line_numbers = !self.settings.show_line_numbers;
        self.settings_apply(false, cx);
    }

    /// 显示时间戳:立即生效(列宽变化会重算自动换行宽度,settings_apply 已清行缓存)
    fn toggle_show_timestamps(&mut self, cx: &mut Context<Self>) {
        self.settings.show_timestamps = !self.settings.show_timestamps;
        self.settings_apply(false, cx);
    }

    /// 切换界面语言:同步 gpui-kit 组件文案、窗口标题与已存在输入框的占位符
    fn set_language(&mut self, lang: i18n::Lang, window: &mut Window, cx: &mut Context<Self>) {
        if i18n::lang() == lang {
            return;
        }
        self.settings.language = lang.code().to_string();
        i18n::set(lang);
        gpui_kit::component::set_locale(lang.locale());
        window.set_window_title(i18n::t("app.name"));
        self.refresh_placeholders(window, cx);
        self.settings_apply(false, cx);
        cx.notify();
    }

    /// 刷新仍存活的输入框占位符:这些文本在创建 InputState 时写入,之后不会自动跟随语言
    fn refresh_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        set_input_placeholder(
            &self.search_input,
            i18n::t("search.placeholder"),
            window,
            cx,
        );
        if let Some(d) = self.settings_panel.as_ref() {
            set_input_placeholder(
                &d.search,
                i18n::t("settings.search.placeholder"),
                window,
                cx,
            );
        }
        match &self.dialog {
            Dialog::Ssh(f) => {
                set_input_placeholder(&f.host, i18n::t("ssh.host.placeholder"), window, cx);
                set_input_placeholder(&f.user, i18n::t("ssh.username"), window, cx);
                set_input_placeholder(
                    &f.password,
                    i18n::t("ssh.password.agent_placeholder"),
                    window,
                    cx,
                );
                refresh_cmd_placeholders(&f.cmd, window, cx);
            }
            Dialog::Cmd(f) => refresh_cmd_placeholders(&f.fields, window, cx),
            Dialog::AddSrc => {}
            Dialog::Time(f) => {
                set_input_placeholder(&f.from, i18n::t("timeline.time.placeholder"), window, cx);
                set_input_placeholder(&f.to, i18n::t("timeline.time.placeholder"), window, cx);
            }
            Dialog::Url(f) => {
                set_input_placeholder(&f.user, i18n::t("ssh.username"), window, cx);
                set_input_placeholder(&f.password, i18n::t("ssh.password"), window, cx);
                set_input_placeholder(&f.header_value, i18n::t("http.header.value"), window, cx);
            }
            Dialog::None | Dialog::HostKey(_) | Dialog::Aggregate(_) | Dialog::SearchGroups(_) => {}
        }
    }

    // ---- 弹层渲染 ----

    /// 时间线来源条:来源色标、状态、移除;右侧是「添加来源」与时间范围
    fn render_timeline_bar(
        &self,
        ti: usize,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(t) = self.tabs.get(ti) else {
            return div().into_any_element();
        };
        let Some(members) = t.timeline.as_ref() else {
            return div().into_any_element();
        };
        let off = crate::timestamps::local_offset_secs();
        let mut chips: Vec<AnyElement> = Vec::new();
        for (k, m) in members.iter().enumerate() {
            let color = tl_color(pal, k);
            let on = m.enabled;
            let (status, status_color) = if let Some(e) = &m.err {
                (i18n::td(e), theme::hex(pal.error))
            } else if let Some((loaded, total)) = m.loading {
                let pct = loaded
                    .saturating_mul(100)
                    .checked_div(total)
                    .map(|v| format!("{v}%"))
                    .unwrap_or_default();
                (pct, theme::hex(pal.primary))
            } else if let Some((note, bad)) = &m.note {
                (
                    i18n::td(note),
                    theme::hex(if *bad { pal.warning } else { pal.text3 }),
                )
            } else if m.no_follow || m.done {
                (
                    i18n::t("timeline.src.done").to_string(),
                    theme::hex(pal.text3),
                )
            } else {
                (String::new(), theme::hex(pal.text3))
            };
            let tip = m.params.location();
            let label = m.label.clone();
            let mut chip = div()
                .id(SharedString::from(format!("tl-chip-{k}")))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme::hex(pal.fill))
                .text_size(px(theme::scaled(11.5)))
                .child({
                    // 来源开关:关闭后该来源暂不参与合并视图(仍继续接收)
                    let tip: SharedString = if on {
                        i18n::t("timeline.src.on").into()
                    } else {
                        i18n::t("timeline.src.off").into()
                    };
                    div()
                        .id(SharedString::from(format!("tl-on-{k}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(12.0))
                        .flex_shrink_0()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(theme::hex(if on { pal.primary } else { pal.text3 }))
                        .bg(if on {
                            theme::hex(pal.primary)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_size(px(theme::scaled(9.0)))
                        .text_color(theme::hex(pal.bg_layout))
                        .child(if on { "✓" } else { "" })
                        .tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                            })
                            .build(window, cx)
                        })
                        .on_click(
                            cx.listener(move |v, _e, _w, cx| v.toggle_timeline_member(ti, k, cx)),
                        )
                })
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(color),
                )
                .child(
                    div()
                        .max_w(px(150.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(theme::hex(if on { pal.text1 } else { pal.text3 }))
                        .child(SharedString::from(label)),
                )
                .child({
                    // 该源编码:点击弹出编码菜单,切换后重建该源 worker 重新并入
                    let enc_label: SharedString = m
                        .encoding
                        .clone()
                        .unwrap_or_else(|| i18n::t("encoding.auto").to_string())
                        .into();
                    let current_choice = m.encoding_choice.clone();
                    let mut menu_items: Vec<(Option<String>, String)> =
                        vec![(None, i18n::t("encoding.auto").to_string())];
                    menu_items.push((Some("utf-8".into()), "UTF-8".into()));
                    for e in crate::encoding::Encoding::ALL {
                        menu_items.push((Some(e.name().to_string()), e.name().to_string()));
                    }
                    let entity = cx.entity();
                    Button::new(SharedString::from(format!("tl-enc-{k}")))
                        .compact()
                        .label(enc_label)
                        .text_size(px(theme::scaled(10.0)))
                        .dropdown_menu(move |menu, _w, _cx| {
                            let mut m = menu;
                            for (choice, name) in menu_items.clone() {
                                let checked = current_choice == choice;
                                let entity = entity.clone();
                                m = m.item(
                                    PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                        move |_, _, cx| {
                                            entity.update(cx, |v, cx| {
                                                v.switch_member_encoding(ti, k, choice.clone(), cx);
                                            });
                                        },
                                    ),
                                );
                            }
                            m
                        })
                });
            if !status.is_empty() {
                chip = chip.child(
                    div()
                        .max_w(px(120.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(status_color)
                        .child(SharedString::from(status)),
                );
            }
            chip = chip.child(
                div()
                    .id(SharedString::from(format!("tl-del-{k}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(3.0))
                    .rounded(px(3.0))
                    .text_color(theme::hex(pal.text3))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("×")
                    .on_click(
                        cx.listener(move |v, _e, _w, cx| v.remove_timeline_member(ti, k, cx)),
                    ),
            );
            chips.push(
                chip.tooltip(move |window, cx| {
                    let tip = tip.clone();
                    gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                        div()
                            .max_w(px(520.0))
                            .text_size(px(theme::scaled(11.0)))
                            .child(tip.clone())
                    })
                    .build(window, cx)
                })
                .into_any_element(),
            );
        }
        let add = div()
            .id("tl-add")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(11.5)))
            .text_color(theme::hex(pal.primary))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(format!("+ {}", i18n::t("timeline.add")))
            .on_click(cx.listener(|v, _e, _w, _cx| v.dialog = Dialog::AddSrc));

        let time_on = t.time_from.is_some() || t.time_to.is_some();
        let range = if time_on {
            let f = t
                .time_from
                .map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_else(|| "…".to_string());
            let e = t
                .time_to
                .map(|v| crate::lines::fmt_local_time(v, off))
                .unwrap_or_else(|| "…".to_string());
            format!("{f} – {e}")
        } else {
            i18n::t("timeline.time").to_string()
        };
        let time_tip = if time_on {
            i18n::t("timeline.time.on")
        } else {
            i18n::t("timeline.time.off")
        };
        let time_chip = div()
            .id("tl-time")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(24.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(if time_on {
                theme::hexa(pal.primary, 0.12)
            } else {
                theme::hex(pal.fill)
            })
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(if time_on { pal.primary } else { pal.text2 }))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                svg()
                    .path("icons/clock.svg")
                    .w(px(13.0))
                    .h(px(13.0))
                    .text_color(theme::hex(if time_on { pal.primary } else { pal.text2 })),
            )
            .child(SharedString::from(range))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div().text_size(px(theme::scaled(11.0))).child(time_tip)
                })
                .build(window, cx)
            })
            .on_click(cx.listener(|v, _e, window, cx| v.open_time_dialog(window, cx)));
        let mut right: Vec<AnyElement> = vec![time_chip.into_any_element()];
        if time_on {
            right.push(
                div()
                    .id("tl-time-off")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(22.0))
                    .h(px(22.0))
                    .rounded(px(4.0))
                    .text_color(theme::hex(pal.text3))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("×")
                    .on_click(cx.listener(|v, _e, _w, cx| v.time_clear(cx)))
                    .into_any_element(),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .overflow_hidden()
            .children(chips)
            .child(add)
            .child(div().flex_1())
            .children(right)
            .into_any_element()
    }

    /// 空时间线的引导页:说明 + 四个来源入口
    fn render_timeline_empty(&self, ti: usize, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .font_family(ui_font)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.0))
                    .max_w(px(560.0))
                    .child(
                        svg()
                            .path("icons/git-merge.svg")
                            .w(px(30.0))
                            .h(px(30.0))
                            .text_color(theme::hex(pal.primary)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(17.0)))
                            .text_color(theme::hex(pal.text1))
                            .child(i18n::t("timeline.title")),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(pal.text3))
                            .text_center()
                            .child(i18n::t("timeline.desc")),
                    )
                    .child(timeline_source_links(pal, cx, ti))
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .text_center()
                            .child(i18n::t("timeline.hint")),
                    ),
            )
            .into_any_element()
    }

    /// 给已有时间线追加来源的弹窗
    fn render_add_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let header = dlg_header(
            i18n::t("timeline.add"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(timeline_source_links(pal, cx, ti))
            .child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("timeline.hint")),
            );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("tl-add-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        dlg_shell("dlg-tl-add", header, body, footer, pal, ui_font)
    }

    /// 时间过滤弹窗
    fn render_time_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Time(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let has_range = self
            .tabs
            .iter()
            .find(|t| t.id == f.tab)
            .is_some_and(|t| t.time_from.is_some() || t.time_to.is_some());
        fn label(text: &'static str, pal: &'static Palette) -> AnyElement {
            div()
                .w(px(72.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
                .into_any_element()
        }
        let rows = vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("timeline.time.from"), pal))
                .child(div().flex_1().child(Input::new(&f.from).small()))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("timeline.time.to"), pal))
                .child(div().flex_1().child(Input::new(&f.to).small()))
                .into_any_element(),
            div()
                .pl(px(80.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("timeline.time.help"))
                .into_any_element(),
            err.map(|e| {
                div()
                    .pl(px(80.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
                    .into_any_element()
            })
            .unwrap_or_else(|| div().into_any_element()),
        ];
        let header = dlg_header(
            i18n::t("timeline.time"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(rows);
        let mut footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("tl-time-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        if has_range {
            footer = footer.child(
                dlg_btn("tl-time-clear", i18n::t("timeline.time.clear"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.time_clear(cx))),
            );
        }
        let footer = footer.child(
            dlg_btn("tl-time-ok", i18n::t("common.apply"), true, pal)
                .on_click(cx.listener(|v, _e, _w, cx| v.time_apply(cx))),
        );
        dlg_shell("dlg-tl-time", header, body, footer, pal, ui_font)
    }

    /// 时间线检索结果按来源分组:用现有命中集生成,不重新匹配
    fn open_search_groups(&mut self, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return;
        };
        if t.timeline.is_none() || t.matched.is_empty() {
            return;
        }
        let mut groups: Vec<SearchGroup> = Vec::new();
        for &li in &t.matched {
            let Some(line) = t.store.lines.get(li as usize) else {
                continue;
            };
            let src = line.src;
            let pos = match groups.iter().position(|g| g.src == src) {
                Some(p) => p,
                None => {
                    let label = t
                        .timeline
                        .as_ref()
                        .and_then(|m| m.get(src as usize))
                        .map(|m| m.label.clone())
                        .unwrap_or_else(|| i18n::t("search.group.unknown").to_string());
                    groups.push(SearchGroup {
                        src,
                        label,
                        rows: Vec::new(),
                        more: 0,
                    });
                    groups.len() - 1
                }
            };
            if groups[pos].rows.len() < 200 {
                groups[pos].rows.push(li);
            } else {
                groups[pos].more += 1;
            }
        }
        groups.sort_by_key(|g| g.src);
        self.dialog = Dialog::SearchGroups(groups);
        cx.notify();
    }

    /// 滚到指定行并关闭弹窗(行被级别隐藏时不做跳转)
    fn jump_to_line(&mut self, li: u32, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let Some(row) = t.row_index(li) else {
            return;
        };
        self.rows_cache.invalidate();
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
        self.list.scroll_to_item(row, ScrollStrategy::Center);
        self.dialog = Dialog::None;
        cx.notify();
    }

    /// 检索结果按来源分组弹窗
    fn render_search_groups_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::SearchGroups(groups) = &self.dialog else {
            return div().into_any_element();
        };
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get(ti) else {
            return div().into_any_element();
        };
        let total: usize = groups.iter().map(|g| g.rows.len() + g.more).sum();
        let mut rows_out: Vec<AnyElement> = Vec::new();
        for g in groups {
            rows_out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(tl_color(pal, g.src as usize)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(SharedString::from(g.label.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child((g.rows.len() + g.more).to_string()),
                    )
                    .into_any_element(),
            );
            for &li in &g.rows {
                let Some(line) = t.store.lines.get(li as usize) else {
                    continue;
                };
                rows_out.push(
                    div()
                        .id(SharedString::from(format!("sg-{li}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text1))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(SharedString::from(line.text.clone()))
                        .on_click(cx.listener(move |v, _e, _w, cx| v.jump_to_line(li, cx)))
                        .into_any_element(),
                );
            }
            if g.more > 0 {
                rows_out.push(
                    div()
                        .px(px(6.0))
                        .pb(px(4.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("search.group.more", &[("n", g.more.to_string())]))
                        .into_any_element(),
                );
            }
        }
        if rows_out.is_empty() {
            rows_out.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("search.group.empty"))
                    .into_any_element(),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(16.0))
            .py(px(12.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::tf(
                        "search.group.desc",
                        &[("n", total.to_string()), ("g", groups.len().to_string())],
                    )),
            )
            .child(
                div()
                    .id("sg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(420.0))
                    .overflow_y_scroll()
                    .children(rows_out),
            );
        let header = dlg_header(
            i18n::t("search.group.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("sg-close", i18n::t("common.close"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            );
        dlg_shell("dlg-search-groups", header, body, footer, pal, ui_font)
    }

    fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match &self.dialog {
            Dialog::None => None,
            Dialog::Ssh(_) => Some(self.render_ssh_dialog(window, cx)),
            Dialog::Url(_) => Some(self.render_url_dialog(cx)),
            Dialog::Cmd(_) => Some(self.render_cmd_dialog(cx)),
            Dialog::HostKey(_) => Some(self.render_host_key_dialog(cx)),
            Dialog::AddSrc => Some(self.render_add_dialog(cx)),
            Dialog::Time(_) => Some(self.render_time_dialog(cx)),
            Dialog::Aggregate(_) => Some(self.render_aggregate_dialog(cx)),
            Dialog::SearchGroups(_) => Some(self.render_search_groups_dialog(cx)),
        }
    }

    /// 聚合弹窗:勾选要合并的标签页(默认全选;至少两个才能聚合)
    fn render_aggregate_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Aggregate(f) = &self.dialog else {
            return div().into_any_element();
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        for t in self.tabs.iter().filter(|t| Self::can_aggregate(t)) {
            let id = t.id;
            let picked = f.picks.contains(&id);
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(6.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("agg-row-{id}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(pal.text1))
                            .child(t.display_title())
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .child(
                        switch_el(SharedString::from(format!("agg-sw-{id}")), picked, pal)
                            .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_agg_pick(id, cx))),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(
                div()
                    .py(px(10.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("agg.empty"))
                    .into_any_element(),
            );
        }
        let err = f.err.clone().map(|e| i18n::td(&e));
        let body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("agg.desc")),
            )
            .child(
                div()
                    .id("agg-list")
                    .flex()
                    .flex_col()
                    .max_h(px(320.0))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .children(err.map(|e| {
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
            }));
        let header = dlg_header(
            i18n::t("agg.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("agg-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("agg-ok", i18n::t("agg.apply"), true, pal)
                    .on_click(cx.listener(|v, _e, window, cx| v.agg_apply(window, cx))),
            );
        dlg_shell("dlg-agg", header, body, footer, pal, ui_font)
    }

    /// SSH 连接配置弹窗
    fn render_ssh_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Ssh(f) = &self.dialog else {
            return div().into_any_element();
        };
        // 浏览服务器文件是 SSH 弹窗的子面板:表单状态保留,关闭后原样回到表单
        if let Some(b) = &f.browse {
            return self.render_ssh_browse(b, pal, ui_font, cx);
        }
        let auth = f.auth;
        let proxy = f.proxy;
        let remember = f.remember;
        let mode = f.mode;
        let query = f.host.read(cx).value().trim().to_lowercase();
        // 服务器输入框获得焦点即展开已保存服务器列表,失焦(含选中后焦点移走)收起
        let host_focus = f.host.read(cx).presentation().focus_handle().clone();
        let show_servers = host_focus.is_focused(window);
        let err = f.err.clone().map(|e| i18n::td(&e));
        let (host_e, port_e, user_e, pass_e, path_e, key_e, phrase_e) = (
            f.host.clone(),
            f.port.clone(),
            f.user.clone(),
            f.password.clone(),
            f.path.clone(),
            f.key_path.clone(),
            f.passphrase.clone(),
        );
        let proxy_cmd = f.proxy_cmd.clone();
        let jump_hosts = f.jump_hosts.clone();
        let servers: Vec<(usize, String)> = if show_servers {
            self.saved_ssh_servers()
                .into_iter()
                .enumerate()
                .filter(|(_, (label, ..))| {
                    query.is_empty() || label.to_lowercase().contains(&query)
                })
                .map(|(i, (label, ..))| (i, label))
                .take(10)
                .collect()
        } else {
            Vec::new()
        };

        fn label(text: &'static str, pal: &'static Palette) -> AnyElement {
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
                .into_any_element()
        }

        let mut server_rows: Vec<AnyElement> = Vec::new();
        for (orig, name) in servers {
            server_rows.push(
                div()
                    .id(SharedString::from(format!("ssh-srv-{orig}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .py(px(5.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(name),
                    )
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.ssh_pick_server(orig, window, cx)),
                    )
                    .into_any_element(),
            );
        }
        if show_servers && server_rows.is_empty() {
            server_rows.push(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.no_match"))
                    .into_any_element(),
            );
        }
        let server_list = div()
            .id("ssh-servers")
            .ml(px(96.0))
            .max_h(px(170.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .bg(theme::hex(pal.bg_elevated))
            .children(server_rows);

        let mut rows: Vec<AnyElement> = Vec::new();
        // 第一行:服务器 + 端口(端口是服务器的属性,同一行更紧凑)
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.server"), pal))
                .child(div().flex_1().child(Input::new(&host_e).small()))
                .child(
                    div()
                        .w(px(40.0))
                        .text_right()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.port")),
                )
                .child(div().w(px(90.0)).child(Input::new(&port_e).small()))
                .into_any_element(),
        );
        if show_servers {
            rows.push(server_list.into_any_element());
        }
        // 用户名
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.username"), pal))
                .child(div().flex_1().child(Input::new(&user_e).small()))
                .into_any_element(),
        );
        // 认证方式补齐:密码 / 键盘交互 / 私钥文件 / Agent / 自动
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth"), pal))
                .child(segmented(
                    cx,
                    "ssh-auth",
                    &[
                        i18n::t("ssh.auth.password"),
                        i18n::t("ssh.auth.keyboard"),
                        i18n::t("ssh.auth.key"),
                        "Agent",
                        i18n::t("ssh.auth.auto"),
                    ],
                    auth,
                    pal,
                    |v, i| v.ssh_set_auth(i),
                ))
                .into_any_element(),
        );
        // 密码
        if auth == 0 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.password"), pal))
                    .child(
                        div().flex_1().child(
                            Input::new(&pass_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    )
                    .into_any_element(),
            );
        }
        // 私钥文件 + 口令
        if auth == 2 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.path"), pal))
                    .child(div().flex_1().child(Input::new(&key_e).small()))
                    .into_any_element(),
            );
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.passphrase"), pal))
                    .child(
                        div().flex_1().child(
                            Input::new(&phrase_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    )
                    .into_any_element(),
            );
        }
        // 键盘交互 / Agent / 自动:无需输入,说明与控件同列对齐
        if auth == 1 || auth == 3 || auth == 4 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if auth == 1 {
                                i18n::t("ssh.auth.keyboard_hint")
                            } else if auth == 4 {
                                i18n::t("ssh.auth.auto_hint")
                            } else {
                                i18n::t("ssh.auth.agent_hint")
                            }),
                    )
                    .into_any_element(),
            );
        }
        // 连接代理:直连 / 跳板机 / 代理命令
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.proxy"), pal))
                .child(segmented(
                    cx,
                    "ssh-proxy",
                    &[
                        i18n::t("ssh.proxy.none"),
                        i18n::t("ssh.proxy.jump"),
                        i18n::t("ssh.proxy.command"),
                    ],
                    proxy,
                    pal,
                    |v, i| v.ssh_set_proxy(i),
                ))
                .into_any_element(),
        );
        if proxy == 1 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(96.0))
                    .child(
                        host_btn(
                            SharedString::from("jump-add"),
                            i18n::t("ssh.proxy.add"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.ssh_jump_add(w, cx))),
                    )
                    .into_any_element(),
            );
            if jump_hosts.is_empty() {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ssh.proxy.jump_empty"))
                        .into_any_element(),
                );
            }
            for (i, h) in jump_hosts.iter().enumerate() {
                let addr = h.addr();
                let auth = auth_label(&h.auth);
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .pl(px(96.0))
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(theme::scaled(12.0)))
                                .child(format!("{addr}  ·  {auth}")),
                        )
                        .child(
                            host_btn(
                                SharedString::from(format!("jump-edit-{i}")),
                                i18n::t("common.edit"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, w, cx| v.ssh_jump_edit(i, w, cx))),
                        )
                        .child(
                            host_btn(
                                SharedString::from(format!("jump-del-{i}")),
                                i18n::t("common.delete"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, _w, _cx| v.ssh_jump_del(i))),
                        )
                        .into_any_element(),
                );
            }
        }
        if proxy == 2 {
            rows.push(
                div()
                    .pl(px(96.0))
                    .pr(px(4.0))
                    .child(Textarea::new(&proxy_cmd).small().w_full())
                    .into_any_element(),
            );
            rows.push(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.proxy.command_hint"))
                    .into_any_element(),
            );
        }
        // 记住连接(键盘交互的应答不落盘,没有可记住的内容)
        if auth != 1 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        switch_el("ssh-remember", remember, pal)
                            .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_toggle_remember())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if secrets::available() {
                                theme::hex(pal.text2)
                            } else {
                                theme::hex(pal.warning)
                            })
                            .child(if secrets::available() {
                                i18n::t("ssh.remember.keychain")
                            } else {
                                i18n::t("ssh.remember.memory")
                            }),
                    )
                    .into_any_element(),
            );
        }
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.method"), pal))
                .child(segmented(
                    cx,
                    "ssh-mode",
                    &[i18n::t("source.file"), i18n::t("source.command")],
                    mode,
                    pal,
                    |v, i| v.ssh_set_mode(i),
                ))
                .into_any_element(),
        );
        if mode == 0 {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.remote_path"), pal))
                    .child(div().flex_1().child(Input::new(&path_e).small()))
                    .child(
                        host_btn(
                            SharedString::from("ssh-browse"),
                            i18n::t("ssh.browse"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_open(cx))),
                    )
                    .into_any_element(),
            );
        } else {
            // 命令模式:左列预设选择器 + 右列字段表单(与本机命令弹窗同一布局)
            let fields_col = div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .children(command_field_rows(
                    cx,
                    &self.settings.command_presets,
                    false,
                    &f.cmd,
                    pal,
                    i18n::t("ssh.command.shell_hint"),
                    |v| v.ssh_cmd_toggle_restart(),
                ));
            rows.push(
                div()
                    .flex()
                    .gap(px(4.0))
                    .child(preset_picker(
                        cx,
                        &self.settings.command_presets,
                        false,
                        &f.cmd,
                        pal,
                        |v, id, w, cx| v.ssh_cmd_set_preset(id, w, cx),
                    ))
                    .child(fields_col)
                    .into_any_element(),
            );
        }
        if let Some(e) = err {
            rows.push(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
                    .into_any_element(),
            );
        }

        let header = dlg_header(
            i18n::t("ssh.connection"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(rows);
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("ssh-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn(
                    "ssh-ok",
                    if mode == 0 {
                        i18n::t("common.connect")
                    } else {
                        i18n::t("common.run")
                    },
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, w, cx| v.ssh_submit(w, cx))),
            );
        // 命令模式含左列预设选择器,面板加宽以容纳字段表单
        dlg_shell_w("dlg-ssh", 780.0, header, body, footer, pal, ui_font)
    }

    /// 远程路径浏览面板:SSH 弹窗的子页(表单状态保留)
    ///
    /// 列表只展示一层目录,点击目录进入(面包屑可回退),点击文件回填远程路径;未知主机在面板内核对指纹。
    fn render_ssh_browse(
        &self,
        b: &SshBrowse,
        pal: &'static Palette,
        ui_font: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Dialog::Ssh(f) = &self.dialog else {
            return div().into_any_element();
        };
        let cur_path = f.path.read(cx).value().to_string();
        let loading = b.loading();
        let err = b.err.clone().map(|e| i18n::td(&e));
        let header = dlg_header(
            i18n::t("ssh.browse.title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.ssh_browse_close()),
        );

        // 首次连接:在面板内核对主机密钥,不挡住已填好的表单
        if let Some((info, _)) = &b.prompt {
            let addr = format!("{}:{}", info.host, info.port);
            let algo = info.algo.clone();
            let fp = info.fingerprint.clone();
            let body = div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(14.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.browse.unknown_host")),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(12.5)))
                        .text_color(theme::hex(pal.text1))
                        .child(addr),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(algo),
                )
                .child(
                    div()
                        .font_family(theme::mono_family())
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text1))
                        .child(fp),
                )
                .child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ssh.host_key.warning")),
                );
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .px(px(16.0))
                .py(px(10.0))
                .border_t_1()
                .border_color(theme::hex(pal.split))
                .child(
                    dlg_btn("ssh-browse-reject", i18n::t("common.cancel"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(false, false))),
                )
                .child(
                    dlg_btn("ssh-browse-once", i18n::t("ssh.trust.once"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(true, false))),
                )
                .child(
                    dlg_btn(
                        "ssh-browse-remember",
                        i18n::t("ssh.trust.remember"),
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_respond(true, true))),
                );
            return dlg_shell_w(
                "dlg-ssh-browse-key",
                600.0,
                header,
                body,
                footer,
                pal,
                ui_font,
            );
        }

        let conn = format!("{}@{}:{}", b.user, b.host, b.port);
        // 面包屑:每一段都是可点击的绝对路径
        let mut segs: Vec<(String, String)> = Vec::new();
        let mut acc = String::new();
        for part in b.dir.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            segs.push((part.to_string(), acc.clone()));
        }
        let mut crumbs = div()
            .id("ssh-browse-crumbs")
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(2.0))
            .child(
                div()
                    .id("ssh-browse-root")
                    .cursor(CursorStyle::PointingHand)
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .font_family(theme::mono_family())
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child("/")
                    .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_jump("/".to_string(), cx))),
            );
        let n_segs = segs.len();
        for (i, (name, full)) in segs.into_iter().enumerate() {
            let last = i + 1 == n_segs;
            let target = full.clone();
            crumbs = crumbs.child(
                div()
                    .id(SharedString::from(format!("ssh-browse-crumb-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(4.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .font_family(theme::mono_family())
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(if last { pal.text1 } else { pal.text2 }))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(name)
                    .on_click(
                        cx.listener(move |v, _e, _w, cx| v.ssh_browse_jump(target.clone(), cx)),
                    ),
            );
            if !last {
                crumbs = crumbs.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .child("/"),
                );
            }
        }

        // 目录条目:第 0 项恒为「..」,便于逐层回退
        let mut items: Vec<AnyElement> = Vec::new();
        if remote_parent(&b.dir).is_some() {
            items.push(
                div()
                    .id("ssh-browse-up")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path("icons/folder.svg")
                            .w(px(13.0))
                            .h(px(13.0))
                            .text_color(theme::hex(pal.text3)),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("ssh.browse.parent")),
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.ssh_browse_click(0, w, cx)))
                    .into_any_element(),
            );
        }
        for (i, e) in b.entries.iter().enumerate() {
            let full = remote_join(&b.dir, &e.name);
            let selected = !e.is_dir && full == cur_path;
            let is_dir = e.is_dir;
            let size = if is_dir {
                String::new()
            } else {
                fmt_size(e.size)
            };
            let when = if is_dir {
                String::new()
            } else {
                fmt_mtime(e.mtime)
            };
            let mut row = div()
                .id(SharedString::from(format!("ssh-browse-e{i}")))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(4.0));
            if selected {
                row = row.bg(theme::hex(pal.bg_selected));
            }
            items.push(
                row.hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        svg()
                            .path(if is_dir {
                                "icons/folder.svg"
                            } else {
                                "icons/file-doc.svg"
                            })
                            .w(px(13.0))
                            .h(px(13.0))
                            .text_color(theme::hex(if is_dir { pal.primary } else { pal.text3 })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .child(e.name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(84.0))
                            .text_right()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(when),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(64.0))
                            .text_right()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(size),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.ssh_browse_click(i + 1, w, cx)))
                    .into_any_element(),
            );
        }
        if items.is_empty() && !loading {
            items.push(
                div()
                    .px(px(8.0))
                    .py(px(8.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.browse.empty"))
                    .into_any_element(),
            );
        }
        let list = div()
            .id("ssh-browse-list")
            .h(px(300.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .p(px(4.0))
            .children(items);

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .font_family(theme::mono_family())
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(conn),
                    )
                    .child(
                        host_btn(
                            SharedString::from("ssh-browse-refresh"),
                            i18n::t("ssh.browse.refresh"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.ssh_browse_refresh(cx))),
                    ),
            )
            .child(crumbs)
            .child(list);
        if loading {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.browse.loading")),
            );
        }
        if let Some(e) = err {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }
        body = body.child(
            div()
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("ssh.browse.hint")),
        );

        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("ssh-browse-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_browse_close())),
            );
        dlg_shell_w("dlg-ssh-browse", 720.0, header, body, footer, pal, ui_font)
    }

    /// 本机命令弹窗
    fn render_cmd_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Cmd(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let mut fields_col = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(command_field_rows(
                cx,
                &self.settings.command_presets,
                true,
                &f.fields,
                pal,
                i18n::t("command.local_shell_hint"),
                |v| v.cmd_toggle_restart(),
            ));
        if let Some(e) = err {
            fields_col = fields_col.child(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }

        let header = dlg_header(
            i18n::t("command.run"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        // 左列预设选择器 + 右列字段表单
        let body = div()
            .flex()
            .child(preset_picker(
                cx,
                &self.settings.command_presets,
                true,
                &f.fields,
                pal,
                |v, id, w, cx| v.cmd_set_preset(id, w, cx),
            ))
            .child(fields_col);
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("cmd-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("cmd-ok", i18n::t("common.run"), true, pal)
                    .on_click(cx.listener(|v, _e, w, cx| v.cmd_submit(w, cx))),
            );
        dlg_shell_w("dlg-cmd", 720.0, header, body, footer, pal, ui_font)
    }

    /// 首次连接未知主机:展示指纹,用户可选择仅本次信任或写入 known_hosts
    fn render_host_key_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::HostKey(f) = &self.dialog else {
            return div().into_any_element();
        };
        let host = format!("{}:{}", f.info.host, f.info.port);
        let algo = f.info.algo.clone();
        let fp = f.info.fingerprint.clone();
        let field = |k: &'static str, v: String, mono: bool| {
            let mut val = div()
                .text_size(px(theme::scaled(12.5)))
                .text_color(theme::hex(pal.text1));
            if mono {
                val = val.font_family(theme::mono_family());
            }
            div()
                .flex()
                .gap(px(10.0))
                .items_start()
                .child(
                    div()
                        .w(px(52.0))
                        .flex_none()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(k),
                )
                .child(val.child(v))
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0))
            .child(field(i18n::t("ssh.host"), host, false))
            .child(field(i18n::t("ssh.host_key.algorithm"), algo, false))
            .child(field(i18n::t("ssh.host_key.fingerprint"), fp, true))
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.host_key.warning")),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.host_key.mismatch_hint")),
            );
        let header = dlg_header(
            i18n::t("ssh.host_key.confirm"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.host_key_respond(false, false)),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("hk-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(false, false))),
            )
            .child(
                dlg_btn("hk-once", i18n::t("ssh.trust.once"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(true, false))),
            )
            .child(
                dlg_btn("hk-remember", i18n::t("ssh.trust.remember"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.host_key_respond(true, true))),
            );
        dlg_shell("dlg-hostkey", header, body, footer, pal, ui_font)
    }

    /// 键盘交互询问弹层:每一项按服务器要求实时输入(非回显项掩码)
    fn render_auth_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.auth_dialog.as_ref()?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0));
        body = body.child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(format!("{}@{}", f.user, f.host)),
        );
        if !f.title.trim().is_empty() {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(13.0)))
                    .child(f.title.clone()),
            );
        }
        if !f.instructions.trim().is_empty() {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(f.instructions.clone()),
            );
        }
        for (label, _echo, input) in &f.fields {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(label.clone()),
                    )
                    .child(div().flex_1().child(Input::new(input).small())),
            );
        }
        body = body.child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("ssh.auth.prompt_hint")),
        );
        let header = dlg_header(
            i18n::t("ssh.auth.prompt_title"),
            pal,
            cx.listener(|v, _e, _w, cx| v.auth_respond(false, cx)),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("auth-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.auth_respond(false, cx))),
            )
            .child(
                dlg_btn("auth-ok", i18n::t("ssh.auth.prompt_submit"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.auth_respond(true, cx))),
            );
        Some(dlg_shell_w(
            "dlg-auth", 520.0, header, body, footer, pal, ui_font,
        ))
    }

    /// 弹出台阶队列中的下一个键盘交互询问(需要 window 创建输入框)
    fn maybe_show_auth_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auth_dialog.is_some() {
            return;
        }
        let Some(p) = self.auth_queue.first() else {
            return;
        };
        // 普通标签的连接询问等其它弹窗关闭后再出;浏览面板的询问可直接覆盖在上面
        if p.tab.is_some() && !matches!(self.dialog, Dialog::None) {
            return;
        }
        let p = self.auth_queue.remove(0);
        let mut fields = Vec::with_capacity(p.info.prompts.len());
        for f in &p.info.prompts {
            let label = if f.text.trim().is_empty() {
                i18n::t("ssh.auth.prompt_field").to_string()
            } else {
                f.text.clone()
            };
            let input = cx.new(|cx| InputState::new(window, cx).masked(!f.echo));
            set_input_placeholder(&input, label.clone(), window, cx);
            fields.push((label, f.echo, input));
        }
        self.auth_dialog = Some(AuthDialog {
            host: p.info.host,
            user: p.info.user,
            title: p.info.title,
            instructions: p.info.instructions,
            fields,
            responder: p.responder,
        });
    }

    /// 回传键盘交互答案(取消 = None),并准备下一个询问
    fn auth_respond(&mut self, accept: bool, cx: &mut Context<Self>) {
        let Some(f) = self.auth_dialog.take() else {
            return;
        };
        let answers = if accept {
            Some(
                f.fields
                    .iter()
                    .map(|(_, _, e)| e.read(cx).value().to_string())
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };
        let _ = f.responder.send(answers);
    }

    /// 跳板机编辑弹层(叠加在 SSH 表单之上)
    fn render_jump_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Dialog::Ssh(f) = &self.dialog else {
            return None;
        };
        let j = f.jump_form.as_ref()?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let auth = j.auth;
        let remember = j.remember;
        let err = j.err.clone();
        let servers = j.servers.clone();
        let (host_e, port_e, user_e, pass_e, key_e, phrase_e) = (
            j.host.clone(),
            j.port.clone(),
            j.user.clone(),
            j.password.clone(),
            j.key_path.clone(),
            j.passphrase.clone(),
        );
        let label = |text: &'static str| {
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .max_w(px(560.0));
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("source.server")))
                .child(div().flex_1().child(Input::new(&host_e).small()))
                .child(
                    div()
                        .w(px(40.0))
                        .text_right()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text2))
                        .child(i18n::t("ssh.port")),
                )
                .child(div().w(px(90.0)).child(Input::new(&port_e).small())),
        );
        if !servers.is_empty() {
            let mut picks = div().flex().flex_wrap().gap(px(4.0)).pl(px(96.0));
            for (i, (h, p, u)) in servers.iter().take(6).enumerate() {
                picks = picks.child(
                    div()
                        .id(SharedString::from(format!("jump-srv-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .text_size(px(theme::scaled(11.0)))
                        .child(format!("{u}@{h}:{p}"))
                        .on_click(cx.listener(move |v, _e, w, cx| v.ssh_jump_pick(i, w, cx))),
                );
            }
            body = body.child(picks);
        }
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("ssh.username")))
                .child(div().flex_1().child(Input::new(&user_e).small())),
        );
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth")))
                .child(segmented(
                    cx,
                    "jump-auth",
                    &[
                        i18n::t("ssh.auth.password"),
                        i18n::t("ssh.auth.keyboard"),
                        i18n::t("ssh.auth.key"),
                        "Agent",
                        i18n::t("ssh.auth.auto"),
                    ],
                    auth,
                    pal,
                    |v, i| v.ssh_jump_set_auth(i),
                )),
        );
        if auth == 0 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.password")))
                    .child(
                        div().flex_1().child(
                            Input::new(&pass_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    ),
            );
        }
        if auth == 2 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.path")))
                    .child(div().flex_1().child(Input::new(&key_e).small())),
            );
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("ssh.key.passphrase")))
                    .child(
                        div().flex_1().child(
                            Input::new(&phrase_e)
                                .small()
                                .content_type(InputContentType::Password)
                                .mask_toggle(),
                        ),
                    ),
            );
        }
        if auth == 1 || auth == 3 || auth == 4 {
            let hint = if auth == 1 {
                i18n::t("ssh.auth.keyboard_hint")
            } else if auth == 4 {
                i18n::t("ssh.auth.auto_hint")
            } else {
                i18n::t("ssh.auth.agent_hint")
            };
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(hint),
                    ),
            );
        }
        if auth != 1 {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().w(px(88.0)).flex_shrink_0())
                    .child(
                        switch_el("jump-remember", remember, pal)
                            .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_jump_toggle_remember())),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("ssh.remember.keychain")),
                    ),
            );
        }
        if let Some(e) = err {
            body = body.child(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e),
            );
        }
        let header = dlg_header(
            i18n::t("ssh.proxy.jump_title"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.ssh_jump_cancel()),
        );
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("jump-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.ssh_jump_cancel())),
            )
            .child(
                dlg_btn("jump-save", i18n::t("common.save"), true, pal)
                    .on_click(cx.listener(|v, _e, w, cx| v.ssh_jump_save(w, cx))),
            );
        Some(dlg_shell_w(
            "dlg-jump", 580.0, header, body, footer, pal, ui_font,
        ))
    }

    /// 回传主机密钥决定并关闭弹窗
    fn host_key_respond(&mut self, accept: bool, remember: bool) {
        let Dialog::HostKey(f) = &self.dialog else {
            return;
        };
        let tab_id = f.tab;
        let host = f.info.host.clone();
        let port = f.info.port;
        if let Some(t) = self.tabs.iter().find(|t| t.id == tab_id) {
            let _ = t.cmd_tx.send(Cmd::HostKeyDecision { accept, remember });
        } else if let Some(m) = self
            .tabs
            .iter()
            .filter_map(|t| t.timeline.as_ref())
            .flatten()
            .find(|m| m.id == tab_id)
        {
            let _ = m.cmd_tx.send(Cmd::HostKeyDecision { accept, remember });
        }
        self.cred_notice = Some(if accept {
            if remember {
                i18n::tf(
                    "ssh.trusted.saved",
                    &[("host", host.clone()), ("port", port.to_string())],
                )
            } else {
                i18n::tf(
                    "ssh.trusted.once",
                    &[("host", host.clone()), ("port", port.to_string())],
                )
            }
        } else {
            i18n::tf(
                "ssh.trust.cancelled",
                &[("host", host.clone()), ("port", port.to_string())],
            )
        });
        self.dialog = Dialog::None;
        self.show_next_host_key();
    }

    /// 弹出台阶队列中的下一个未知主机确认
    fn show_next_host_key(&mut self) {
        if !matches!(self.dialog, Dialog::None) {
            return;
        }
        while let Some((tab, info)) = self.host_key_queue.first().cloned() {
            self.host_key_queue.remove(0);
            let alive = self.tabs.iter().any(|t| t.id == tab)
                || self
                    .tabs
                    .iter()
                    .filter_map(|t| t.timeline.as_ref())
                    .flatten()
                    .any(|m| m.id == tab);
            if alive {
                self.dialog = Dialog::HostKey(HostKeyForm { tab, info });
                return;
            }
        }
    }

    /// URL(HTTP)输入弹窗
    fn render_url_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Url(f) = &self.dialog else {
            return div().into_any_element();
        };
        let err = f.err.clone().map(|e| i18n::td(&e));
        let auth = f.auth;
        let remember = f.remember;
        let (url_e, user_e, pass_e, token_e, hname_e, hvalue_e) = (
            f.url.clone(),
            f.user.clone(),
            f.password.clone(),
            f.token.clone(),
            f.header_name.clone(),
            f.header_value.clone(),
        );

        fn label(text: &'static str, pal: &'static Palette) -> AnyElement {
            div()
                .w(px(88.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text2))
                .child(text)
                .into_any_element()
        }
        fn secret(e: &Entity<InputState>) -> AnyElement {
            div()
                .flex_1()
                .child(
                    Input::new(e)
                        .small()
                        .content_type(InputContentType::Password)
                        .mask_toggle(),
                )
                .into_any_element()
        }

        let mut rows: Vec<AnyElement> = vec![
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label("URL", pal))
                .child(div().flex_1().child(Input::new(&url_e).small()))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.auth"), pal))
                .child(segmented(
                    cx,
                    "url-auth",
                    &[
                        i18n::t("common.none"),
                        "Basic",
                        "Bearer",
                        "API Key",
                        i18n::t("http.header.custom_short"),
                    ],
                    auth,
                    pal,
                    |v, i| v.url_set_auth(i),
                ))
                .into_any_element(),
        ];

        match auth {
            1 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("ssh.username"), pal))
                        .child(div().flex_1().child(Input::new(&user_e).small()))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("ssh.password"), pal))
                        .child(secret(&pass_e))
                        .into_any_element(),
                );
            }
            2 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label("Token", pal))
                        .child(secret(&token_e))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("http.auth.bearer_hint"))
                        .into_any_element(),
                );
            }
            3 | 4 => {
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("http.header.name"), pal))
                        .child(div().flex_1().child(Input::new(&hname_e).small()))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(label(i18n::t("http.header.value_short"), pal))
                        .child(secret(&hvalue_e))
                        .into_any_element(),
                );
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(if auth == 3 {
                            i18n::t("http.auth.api_key_hint")
                        } else {
                            i18n::t("http.header.hint")
                        })
                        .into_any_element(),
                );
            }
            _ => {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("http.auth.none_hint"))
                        .into_any_element(),
                );
            }
        }
        rows.push(
            div()
                .pl(px(96.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("http.auth.security_note"))
                .into_any_element(),
        );
        rows.push(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(label(i18n::t("http.credentials"), pal))
                .child(segmented(
                    cx,
                    "url-remember",
                    &[
                        i18n::t("http.save_credentials"),
                        i18n::t("http.history_only"),
                    ],
                    if remember { 0 } else { 1 },
                    pal,
                    |v, i| v.url_set_remember(i == 0),
                ))
                .into_any_element(),
        );
        rows.push(
            div()
                .pl(px(96.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(if !remember {
                    i18n::t("http.history_only.desc")
                } else if secrets::available() {
                    i18n::t("http.save_credentials.desc")
                } else {
                    i18n::t("http.keychain_unavailable")
                })
                .into_any_element(),
        );
        if let Some(e) = err {
            rows.push(
                div()
                    .pl(px(96.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(e)
                    .into_any_element(),
            );
        }

        let header = dlg_header(
            i18n::t("dialog.open_url"),
            pal,
            cx.listener(|v, _e, _w, _cx| v.close_dialog()),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(16.0))
            .py(px(14.0))
            .children(rows);
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("url-cancel", i18n::t("common.cancel"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, _cx| v.close_dialog())),
            )
            .child(
                dlg_btn("url-ok", i18n::t("common.open"), true, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.url_submit(cx))),
            );
        dlg_shell("dlg-url", header, body, footer, pal, ui_font)
    }

    /// 分析配置多选下拉框(当前标签页;设置里的是新标签页的默认值)
    fn render_config_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (x, y) = self.config_menu?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let on_ids = self
            .tabs
            .get(ti)
            .map(|t| t.enabled_ids.clone())
            .unwrap_or_default();
        let configs: Vec<(usize, String, String, bool, bool)> = self
            .settings
            .configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    i,
                    c.id.clone(),
                    i18n::td(&c.name),
                    c.built_in,
                    on_ids.iter().any(|id| id == &c.id),
                )
            })
            .collect();

        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, _id, name, built_in, on) in configs {
            let mut label = name;
            if built_in {
                label.push_str(i18n::t("configs.builtin_marker_alt"));
            }
            list = list.child(
                div()
                    .id(SharedString::from(format!("cfg-menu-item-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .on_click(cx.listener(move |v, _e, _w, _cx| v.toggle_tab_config(i)))
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.border)
                            })
                            .bg(if on {
                                theme::hex(pal.primary)
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .text_size(px(10.0))
                            .text_color(theme::hex(pal.on_primary))
                            .child(if on { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if on {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(label),
                    ),
            );
        }

        Some(
            div()
                .id("cfg-overlay")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|v, _e, _w, _cx| v.close_config_menu()))
                .child(
                    div()
                        .id("cfg-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(290.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(8.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("analysis.for_tab")),
                        )
                        .child(list)
                        .child(div().h(px(1.0)).my(px(2.0)).bg(theme::hex(pal.split)))
                        .child(
                            div()
                                .id("cfg-manage")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .text_size(px(theme::scaled(12.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                .child(i18n::t("settings.manage_link"))
                                .on_click(cx.listener(|v, _e, window, cx| {
                                    v.config_menu = None;
                                    v.open_settings_tab(None, window, cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 状态栏编码菜单:锚定点击位置向上展开;单源与代码标签切换编码,时间线走来源条
    fn render_encoding_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (x, y) = self.encoding_menu?;
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        // 勾选态对齐「用户显式选择」;未选择时只有「自动检测」打勾
        // (代码标签切换时同步维护 t.encoding_choice,直接读标签级字段即可)
        let current_choice = self.tabs.get(ti).and_then(|t| t.encoding_choice.clone());
        let mut items: Vec<(Option<String>, String)> =
            vec![(None, i18n::t("encoding.auto").to_string())];
        items.push((Some("utf-8".into()), "UTF-8".into()));
        for e in crate::encoding::Encoding::ALL {
            items.push((Some(e.name().to_string()), e.name().to_string()));
        }

        let mut list = div().flex().flex_col().gap(px(2.0));
        for (k, (choice, name)) in items.into_iter().enumerate() {
            let checked = current_choice.as_ref() == choice.as_ref();
            list = list.child(
                div()
                    .id(SharedString::from(format!("enc-menu-item-{k}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.encoding_menu = None;
                        let kind = v
                            .tabs
                            .get(v.active)
                            .map(|t| t.view())
                            .unwrap_or(DocView::Log);
                        match kind {
                            DocView::Csv => v.switch_csv_encoding(v.active, choice.clone(), cx),
                            DocView::Code => v.switch_code_encoding(v.active, choice.clone(), cx),
                            DocView::Log => v.switch_source_encoding(v.active, choice.clone(), cx),
                        }
                    }))
                    .child(
                        div()
                            .w(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .child(if checked { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if checked {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text2)
                            })
                            .child(name),
                    ),
            );
        }

        // 状态栏贴近窗口底部:菜单以点击点为锚向上展开;左边界防溢出
        let viewport = window.viewport_size();
        let left = x.min(f32::from(viewport.width) - 232.0).max(8.0);
        let bottom = px((f32::from(viewport.height) - y + 6.0).max(8.0));

        Some(
            div()
                .id("enc-overlay")
                .absolute()
                .inset_0()
                .on_click(cx.listener(|v, _e, _w, _cx| v.close_encoding_menu()))
                .child(
                    div()
                        .id("enc-menu")
                        .absolute()
                        .left(px(left))
                        .bottom(bottom)
                        .w(px(220.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .p(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(list),
                )
                .into_any_element(),
        )
    }

    // —— 表格视图:表头 / 列过滤弹层 / 列宽拖拽 ——

    /// 表头是否处于过滤激活态(漏斗常亮)
    fn col_filter_active(&self, key: &str) -> bool {
        let Some(t) = self.active_tab() else {
            return false;
        };
        match key {
            "level" => t.hidden.iter().any(|h| *h),
            "time" => t.time_from.is_some() || t.time_to.is_some(),
            "src" => t
                .timeline
                .as_ref()
                .is_some_and(|m| m.iter().any(|x| !x.enabled)),
            "message" => t.msg_filter.is_some(),
            id => t.col_filters.get(id).is_some_and(|f| f.active()),
        }
    }

    /// 表格视图表头:与 render_rows 共用列清单与宽度;漏斗点开列过滤弹层
    fn render_table_header(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (cols, _) = self.table_cols()?;
        // 表头属日志区:字号跟日志字号(与列内容一致),字体也用等宽,
        // 这样列标题与列内容左右对齐。字号调大时表头一并变高。
        let hh = header_h();
        let mono = self.log_font(cx);
        let mut header = div()
            .h(px(hh))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.0))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .text_size(px(theme::log_scaled(11.0)))
            .font_family(mono)
            .text_color(theme::hex(pal.text3));
        // 首个有内容的列不加左边框:否则会贴着日志区左缘画一条多余的线
        let mut first_col = true;
        for c in cols {
            let Some(key) = c.key.clone() else {
                // 折叠 gutter:无表头、无交互
                header = header.child(div().w(px(c.width)).flex_shrink_0().h_full());
                continue;
            };
            // 列分隔线:用绝对定位的 1px 竖线画,不参与 flex 布局也不占列宽
            // (用 border_l 会在列宽内侧吃掉 1px,逐列累积后表头与行内容会错位)
            let with_sep = !first_col;
            first_col = false;
            let base = if c.width == 0.0 {
                div().flex_1().min_w(px(0.0))
            } else {
                div().w(px(c.width)).flex_shrink_0()
            };
            let base = base.relative().children(with_sep.then(|| {
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .w(px(1.0))
                    .bg(theme::hex(pal.split))
                    .into_any_element()
            }));
            let active = self.col_filter_active(&key);
            let title = c.title.clone().unwrap_or_default();
            // 窄列(来源 26px、级别默认 46px)放不下「文字 + 漏斗」:省掉文字,
            // 只留漏斗,列名进 tooltip;宽列照常显示文字。阈值按文字实测宽度定
            // 无 text_system 可量:按 11pt 估宽(ASCII ≈ 6px、其余 ≈ 11px),
            // 只用于「要不要显示列名」这个二选一,误差可容忍
            let text_w: f32 = title
                .chars()
                .map(|ch| if ch.is_ascii() { 6.0 } else { 11.0 })
                .sum();
            // 可用宽度 = 列宽 - 左右留白 - 漏斗(图标 10 + 左右内边距 4)
            let avail = if c.width == 0.0 {
                f32::MAX
            } else {
                c.width - 22.0
            };
            // 标题按可用宽度截断:放得下就完整显示,放不下则保留能容纳的字符并加
            // 省略号;连一个字都放不下时退化为纯省略号(至少提示这里有列名)。
            // 注意 avail 已经扣掉了漏斗与内边距,这里不能再扣一次(会双算导致误截断)。
            // 字符宽随日志字号缩放:ASCII ≈ 0.85 倍等宽字符宽,中文 ≈ 1.5 倍
            let cw = Self::log_char_w();
            let char_w = move |ch: char| if ch.is_ascii() { cw * 0.85 } else { cw * 1.5 };
            let label: Option<SharedString> = if title.is_empty() {
                None
            } else if text_w <= avail {
                Some(title.clone())
            } else {
                // 逐字累加,留出省略号的位置
                let budget = (avail - char_w('…')).max(0.0);
                let mut acc = 0.0f32;
                let mut cut = 0usize;
                for (i, ch) in title.chars().enumerate() {
                    acc += char_w(ch);
                    if acc > budget {
                        break;
                    }
                    cut = i + 1;
                }
                Some(if cut == 0 {
                    SharedString::from("…")
                } else {
                    SharedString::from(format!("{}…", title.chars().take(cut).collect::<String>()))
                })
            };
            // 过滤入口放在标题**前面**:列窄时标题先被裁掉,漏斗仍在,
            // 否则(图标在尾部)一窄就被挤出可视区,列就再也过滤不了。
            let mut cell = base
                .h(px(hh))
                .flex()
                .items_center()
                .gap(px(2.0))
                .overflow_hidden();
            if c.filter {
                // tooltip 始终带上列名:列标题可能被截断或省略,这里给出完整信息
                let tip = if title.is_empty() {
                    SharedString::from(i18n::t("table.filter"))
                } else {
                    SharedString::from(format!("{} · {}", title, i18n::t("table.filter")))
                };
                let key2 = key.clone();
                cell = cell.child(
                    div()
                        .id(SharedString::from(format!("col-filter-{}", key)))
                        .cursor(CursorStyle::PointingHand)
                        .flex_shrink_0()
                        .p(px(2.0))
                        .rounded(px(3.0))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                            let pos = e.position();
                            let (x, y) = (f32::from(pos.x), f32::from(pos.y) + 4.0);
                            v.open_col_menu(&key2, x, y, w, cx);
                        }))
                        .child(
                            svg()
                                .path("icons/funnel.svg")
                                .w(px(10.0))
                                .h(px(10.0))
                                .text_color(if active {
                                    theme::hex(pal.primary)
                                } else {
                                    theme::hex(pal.text3)
                                }),
                        ),
                );
            }
            // 标题:占剩余宽度(漏斗已先占位);内容已按可用宽度截断并带省略号
            if let Some(label) = label {
                cell = cell.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(label),
                );
            }
            // 拖拽把手:右缘 6px 热区(flex 的消息列不调宽)
            if c.width > 0.0 {
                let resize_key = key.clone();
                let w0 = c.width;
                cell = cell.child(
                    div()
                        .id(SharedString::from(format!("col-resize-{}", key)))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .w(px(6.0))
                        .h_full()
                        .flex_shrink_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                let x = f32::from(e.position.x);
                                v.begin_col_resize(&resize_key, x, w0);
                            }),
                        ),
                );
            }
            header = header.child(cell);
        }
        Some(header.into_any_element())
    }

    /// 重新执行指定列对应的字典映射。
    ///
    /// 通用逻辑:按预设声明的 `map_specs` 找列,不假设具体列名或命令。
    /// 单源直接通知;时间线只通知声明了该映射的成员。
    fn refresh_col_map(&mut self, key: &str) {
        let presets = self.settings.command_presets.clone();
        if !self
            .active_tab()
            .is_some_and(|t| t.map_keys(&presets).iter().any(|k| k == key))
        {
            return;
        }
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if let Some(members) = t.timeline.as_ref() {
            for m in members {
                if command_map_keys(&presets, &m.params)
                    .iter()
                    .any(|k| k == key)
                {
                    let _ = m.cmd_tx.send(Cmd::RefreshMaps);
                }
            }
        } else {
            let _ = t.cmd_tx.send(Cmd::RefreshMaps);
        }
    }

    /// 打开列过滤弹层:聚合扩展列的当前可见值清单(按出现次数降序,截断 200)
    fn open_col_menu(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab() else {
            return;
        };
        let tab_id = t.id;
        // 值清单:全量聚合(见 refresh_col_menu_values),清单筛选框留空
        let is_ext_col = t.enabled_cols.iter().any(|c| c == key);
        let mut values_opt: Option<(Vec<(String, u64)>, u64)> = None;
        if is_ext_col {
            // 记录该列是否存在无值行(供渲染「(未匹配)」项);明细在 refresh 里算
            let n = t.store.lines.len();
            values_opt = Some((Vec::new(), 0));
            let _ = n;
        }
        let (regex, cs) = t
            .msg_filter
            .as_ref()
            .map(|f| match &f.matcher {
                Matcher::Re { .. } => (true, f.case_sensitive),
                Matcher::Text { cs, .. } => (false, *cs),
            })
            .unwrap_or((false, false));
        self.col_menu_input = Some(cx.new(|icx| {
            let mut st = InputState::new(window, icx)
                .placeholder(SharedString::from(i18n::t("table.filter_message_ph")));
            if let Some(f) = &t.msg_filter {
                st.set_value(f.query.clone(), window, icx);
            }
            st
        }));
        // 值清单筛选框:输入即刷新清单(按值名过滤,不改变过滤结果)
        if is_ext_col {
            let vals = cx.new(|icx| {
                InputState::new(window, icx)
                    .placeholder(SharedString::from(i18n::t("table.filter_values_ph")))
            });
            cx.subscribe(&vals, |v, _e, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    v.refresh_col_menu_values(cx);
                }
            })
            .detach();
            self.col_menu_values_input = Some(vals);
        } else {
            self.col_menu_values_input = None;
        }
        // 贴右缘时往回收,保证弹层完整可见(弹层宽约 220–260)
        let max_x = f32::from(window.viewport_size().width).max(280.0) - 280.0;
        self.col_menu = Some(ColMenu {
            tab: tab_id,
            key: key.to_string(),
            x: x.min(max_x),
            y,
            regex,
            cs,
        });
        self.col_menu_values = values_opt;
        self.col_menu_scroll.set_offset(point(px(0.0), px(0.0)));
        // 清单明细在弹层建立后聚合(需要已就绪的筛选框取值)
        self.refresh_col_menu_values(cx);
    }

    fn close_col_menu(&mut self) {
        self.col_menu = None;
        self.col_menu_input = None;
        self.col_menu_values = None;
        self.col_menu_values_input = None;
    }

    /// 打开「列显隐」下拉(工具栏按钮),锚定到按钮下方
    fn open_col_vis_menu(&mut self, x: f32, y: f32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab() else {
            return;
        };
        let tab_id = t.id;
        // 贴右缘时往回收,保证弹层完整可见(弹层宽固定 236)
        let max_x = f32::from(window.viewport_size().width).max(280.0) - 280.0;
        self.col_vis_menu = Some((tab_id, x.min(max_x), y));
        cx.notify();
    }

    fn close_col_vis_menu(&mut self, cx: &mut Context<Self>) {
        if self.col_vis_menu.is_some() {
            self.col_vis_menu = None;
            cx.notify();
        }
    }

    /// 切换当前标签页某列的显示/隐藏(消息列不可隐藏,由调用方保证)
    fn toggle_col_visible(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "message" {
            return;
        }
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if let Some(pos) = t.hidden_cols.iter().position(|h| h == key) {
            t.hidden_cols.remove(pos);
        } else {
            t.hidden_cols.push(key.to_string());
        }
        // 列宽缓存与滚动位置依赖列集合,变更后重建派生视图
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }

    fn menu_title(&self, pal: &'static Palette, text: &str) -> AnyElement {
        let text = text.to_string();
        div()
            .px(px(6.0))
            .py(px(2.0))
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(pal.text3))
            .child(text)
            .into_any_element()
    }

    /// 列过滤弹层(级别/时间/来源/消息/扩展列值),各项与既有过滤状态同步
    fn render_col_menu(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.col_menu.clone()?;
        let ti = self.tabs.iter().position(|t| t.id == menu.tab)?;
        let key = menu.key.clone();
        let t = &self.tabs[ti];

        // 勾选行:勾选框 + 文案 + 计数;点击回调经 listener 走实体方法
        type ColToggle = Box<dyn Fn(&mut AppView, &mut Context<AppView>) + 'static>;
        fn item_check(
            label: String,
            on: bool,
            id: String,
            pal: &'static Palette,
            count: Option<u64>,
            cx: &mut Context<AppView>,
            toggle: ColToggle,
        ) -> AnyElement {
            let mut row = div()
                .id(SharedString::from(id))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(if on {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.border)
                        })
                        .bg(if on {
                            theme::hex(pal.primary)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_size(px(10.0))
                        .text_color(theme::hex(pal.on_primary))
                        .child(if on { "✓" } else { "" }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(if on {
                            theme::hex(pal.text1)
                        } else {
                            theme::hex(pal.text3)
                        })
                        .child(label),
                );
            if let Some(n) = count {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(format!("{n}")),
                );
            }
            row.on_click(cx.listener(move |v, _e, _w, cx| (toggle)(v, cx)))
                .into_any_element()
        }

        let clear_btn = |id: &'static str, pal: &'static Palette| {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("table.filter_clear"))
        };

        // 列多、值多时弹层要能滚:清除按钮与底部项不再被裁掉
        let mut panel = div()
            .id("col-menu-panel")
            .track_scroll(&self.col_menu_scroll)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .max_h(px(380.0))
            .overflow_y_scroll();
        let mut has_clear = false;

        match key.as_str() {
            "level" => {
                panel = panel.child(self.menu_title(pal, i18n::t("configs.level")));
                let names = crate::level::level_names();
                let counts = t.counts();
                for i in 0..LEVEL_COUNT {
                    let on = !t.hidden[i];
                    panel = panel.child(item_check(
                        names[i].to_string(),
                        on,
                        format!("lv-{i}"),
                        pal,
                        Some(counts[i]),
                        cx,
                        Box::new(move |v, _cx| v.toggle_hidden(i)),
                    ));
                }
                has_clear = true;
                panel = panel.child(clear_btn("lv-clear", pal).on_click(cx.listener(
                    |v, _e, _w, _cx| {
                        if let Some(t) = v.active_tab_mut() {
                            t.hidden = [false; LEVEL_COUNT];
                            t.rebuild_view();
                        }
                        v.close_col_menu();
                    },
                )));
            }
            "time" => {
                panel = panel
                    .child(self.menu_title(pal, i18n::t("table.col.time")))
                    .child(
                        div()
                            .px(px(6.0))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("table.filter_time_hint")),
                    )
                    .child(
                        div()
                            .id("time-open-btn")
                            .cursor(CursorStyle::PointingHand)
                            .px(px(6.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.primary))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("table.filter_time_open"))
                            .on_click(cx.listener(|v, _e, w, cx| {
                                v.close_col_menu();
                                v.open_time_dialog(w, cx);
                            })),
                    );
                has_clear = t.time_from.is_some() || t.time_to.is_some();
                if has_clear {
                    panel = panel.child(clear_btn("time-clear", pal).on_click(cx.listener(
                        |v, _e, _w, _cx| {
                            if let Some(t) = v.active_tab_mut() {
                                t.time_from = None;
                                t.time_to = None;
                                t.rebuild_view();
                            }
                            v.close_col_menu();
                        },
                    )));
                }
            }
            "src" => {
                panel = panel.child(self.menu_title(pal, i18n::t("table.col.src")));
                let members: Vec<(usize, bool, String)> = t
                    .timeline
                    .as_ref()
                    .map(|m| {
                        m.iter()
                            .enumerate()
                            .map(|(k, x)| (k, x.enabled, x.label.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                for (k, on, label) in members {
                    panel = panel.child(item_check(
                        i18n::td(&label),
                        on,
                        format!("src-{k}"),
                        pal,
                        None,
                        cx,
                        Box::new(move |v, cx| v.toggle_timeline_member_active(k, cx)),
                    ));
                }
            }
            "message" => {
                let regex = menu.regex;
                let cs = menu.cs;
                let cur = t.msg_filter.is_some();
                panel = panel.child(self.menu_title(pal, i18n::t("table.col.message")));
                if let Some(input) = self.col_menu_input.clone() {
                    panel = panel.child(Input::new(&input).small().w(px(200.0)).cleanable(true));
                }
                panel = panel
                    .child(item_check(
                        i18n::t("search.regex").to_string(),
                        regex,
                        "msg-regex".into(),
                        pal,
                        None,
                        cx,
                        Box::new(|v, _cx| v.flip_col_menu_msg_kind()),
                    ))
                    .child(item_check(
                        i18n::t("search.case").to_string(),
                        cs,
                        "msg-case".into(),
                        pal,
                        None,
                        cx,
                        Box::new(|v, _cx| v.flip_col_menu_msg_case()),
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id("msg-apply")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.primary))
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t("common.apply"))
                                    .on_click(cx.listener(|v, _e, _w, cx| {
                                        v.apply_col_msg_filter(cx);
                                    })),
                            )
                            .children(cur.then(|| {
                                div()
                                    .id("msg-clear")
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(6.0))
                                    .py(px(4.0))
                                    .rounded(px(4.0))
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.text3))
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t("table.filter_clear"))
                                    .on_click(cx.listener(|v, _e, _w, _cx| {
                                        if let Some(t) = v.active_tab_mut() {
                                            t.msg_filter = None;
                                            t.rebuild_view();
                                        }
                                        v.close_col_menu();
                                    }))
                            })),
                    );
            }
            id if t.enabled_cols.iter().any(|c| c == id) => {
                let name = self
                    .settings
                    .column_configs
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| i18n::td(&c.name))
                    .unwrap_or_else(|| id.to_string());
                let f = t.col_filters.get(id);
                let hidden = f.map(|f| f.hidden.clone()).unwrap_or_default();
                let hide_missing = f.map(|f| f.hide_missing).unwrap_or(false);
                let active = f.is_some_and(|f| f.active());
                let has_map = t
                    .map_keys(&self.settings.command_presets)
                    .iter()
                    .any(|k| k == id);
                panel = panel.child(self.menu_title(pal, &name)).child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .px(px(6.0))
                        .child(
                            div()
                                .id("val-all")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_all"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.set_col_values_hidden(&id2, false);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("val-invert")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_invert"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.invert_col_values(&id2);
                                    }
                                })),
                        )
                        .child(
                            div()
                                .id("val-none")
                                .cursor(CursorStyle::PointingHand)
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .hover(|s| s.text_color(theme::hex(pal.text1)))
                                .child(i18n::t("table.filter_none"))
                                .on_click(cx.listener({
                                    let id2 = id.to_string();
                                    move |v, _e, _w, _cx| {
                                        v.set_col_values_hidden(&id2, true);
                                    }
                                })),
                        ),
                );
                if has_map {
                    let id2 = id.to_string();
                    panel = panel.child(
                        div()
                            .id("val-refresh-map")
                            .cursor(CursorStyle::PointingHand)
                            .mx(px(6.0))
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("table.refresh_map"))
                            .on_click(cx.listener(move |v, _e, _w, _cx| {
                                v.refresh_col_map(&id2);
                                v.close_col_menu();
                            })),
                    );
                }
                // 清单筛选框(按值名过滤清单内容;命中项自动作为「要显示的值」)
                if let Some(input) = self.col_menu_values_input.clone() {
                    panel = panel.child(Input::new(&input).small().w(px(200.0)).cleanable(true));
                }
                // 搜索命中时提供一键「只看命中」:不必先清空搜索再手动反选
                if self
                    .col_menu_values
                    .as_ref()
                    .is_some_and(|(v, _)| !v.is_empty())
                {
                    let searching = self
                        .col_menu_values_input
                        .as_ref()
                        .is_some_and(|i| !i.read(cx).value().trim().is_empty());
                    if searching {
                        let id2 = id.to_string();
                        panel = panel.child(
                            div()
                                .id("val-only-hits")
                                .cursor(CursorStyle::PointingHand)
                                .mx(px(6.0))
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(theme::hexa(pal.primary, 0.12))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.primary))
                                .hover(|s| s.bg(theme::hexa(pal.primary, 0.2)))
                                .child(i18n::t("table.filter_only_hits"))
                                .on_click(cx.listener(move |v, _e, _w, _cx| {
                                    v.apply_only_matching_values(&id2);
                                })),
                        );
                    }
                }
                if let Some((values, missing)) = self.col_menu_values.clone() {
                    for (val, n) in values {
                        let on = !hidden.contains(&val);
                        let v = val.clone();
                        let id2 = id.to_string();
                        panel = panel.child(item_check(
                            v.clone(),
                            on,
                            format!("val-{}", simple_hash(&v)),
                            pal,
                            Some(n),
                            cx,
                            Box::new(move |x, _cx| x.toggle_col_value(&id2, v.clone())),
                        ));
                    }
                    if missing > 0 {
                        let id2 = id.to_string();
                        panel = panel.child(item_check(
                            i18n::t("table.filter_missing").to_string(),
                            !hide_missing,
                            "val-missing".into(),
                            pal,
                            Some(missing),
                            cx,
                            Box::new(move |x, _cx| x.toggle_col_missing(&id2)),
                        ));
                    }
                }
                has_clear = active;
                if active {
                    let id2 = id.to_string();
                    panel = panel.child(clear_btn("val-clear", pal).on_click(cx.listener(
                        move |v, _e, _w, _cx| {
                            if let Some(t) = v.active_tab_mut() {
                                t.col_filters.remove(&id2);
                                t.rebuild_view();
                            }
                            v.close_col_menu();
                        },
                    )));
                }
            }
            _ => return None,
        }
        let _ = has_clear;

        Some(
            div()
                .id("col-menu-overlay")
                .absolute()
                .inset_0()
                // 关闭走「按下」而非单击:输入框拿焦点发生在按下阶段,
                // 若等释放才判点击,拖选文本/按住不动都会误关弹层。
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, _e: &MouseDownEvent, _w, _cx| v.close_col_menu()),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("col-menu")
                        .absolute()
                        .left(px(menu.x))
                        .top(px(menu.y))
                        .w(px(236.0))
                        .relative()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        // 按下阶段就拦住,别让点击穿透到下面的日志面板(会触发行选中、
                        // 也会把焦点抢走导致输入框无法输入)
                        .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation()
                        })
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(panel)
                        // 面板可滚动但没有滚动条:值多时看不出还能往下翻
                        .child(Scrollbar::vertical(&self.col_menu_scroll)),
                ),
        )
        .map(|d| d.into_any_element())
    }

    /// 列显隐下拉:列出当前标签页所有列(基础列 + 扩展列),勾选切换显示。
    /// 消息列固定显示(不可隐藏),因此不出现勾选框。
    fn render_col_vis_menu(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (tab_id, x, y) = self.col_vis_menu?;
        let ti = self.tabs.iter().position(|t| t.id == tab_id)?;
        let t = &self.tabs[ti];
        let is_timeline = t.timeline.as_ref().is_some_and(|m| !m.is_empty());
        let hidden = t.hidden_cols.clone();

        // 当前列清单(与表头一致):key + 名称;按 shows_table 判定是否在表格视图
        // 折叠列不出现在这里:它是行内的展开/收起图标(功能按钮),不是数据列,
        // 是否显示由「跟随上一条级别」等设置驱动,不该被当成可隐藏的列。
        let mut items: Vec<(String, String)> = Vec::new();
        if is_timeline {
            items.push(("src".into(), i18n::t("table.col.src").into()));
        }
        if shows_time_column(t, self.settings.show_timestamps) {
            items.push(("time".into(), i18n::t("table.col.time").into()));
        }
        if self.settings.show_line_numbers {
            items.push(("line".into(), i18n::t("table.col.line").into()));
        }
        items.push(("level".into(), i18n::t("configs.level").into()));
        for id in t.enabled_cols.iter() {
            let name = self
                .settings
                .column_configs
                .iter()
                .find(|c| &c.id == id)
                .map(|c| i18n::td(&c.name))
                .unwrap_or_else(|| id.clone());
            items.push((id.clone(), name));
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        for (key, name) in items {
            let on = !hidden.iter().any(|h| h == &key);
            let key2 = key.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("colvis-{key}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .w(px(14.0))
                            .h(px(14.0))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.border)
                            })
                            .bg(if on {
                                theme::hex(pal.primary)
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .text_size(px(10.0))
                            .text_color(theme::hex(pal.on_primary))
                            .child(if on { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(if on {
                                theme::hex(pal.text1)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(name),
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_col_visible(&key2, cx)))
                    .into_any_element(),
            );
        }

        Some(
            div()
                .id("col-vis-overlay")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, _e: &MouseDownEvent, _w, cx| v.close_col_vis_menu(cx)),
                )
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("col-vis-menu")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(236.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(theme::hex(pal.border))
                        .bg(theme::hex(pal.bg_elevated))
                        .shadow_lg()
                        .p(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation()
                        })
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .px(px(8.0))
                                .py(px(2.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("table.colvis.title")),
                        )
                        .children(rows),
                ),
        )
        .map(|d| d.into_any_element())
    }

    /// 消息过滤弹层:切换正则/大小写(重开时生效于「应用」)
    fn flip_col_menu_msg_kind(&mut self) {
        if let Some(m) = &mut self.col_menu {
            m.regex = !m.regex;
        }
    }

    fn flip_col_menu_msg_case(&mut self) {
        if let Some(m) = &mut self.col_menu {
            m.cs = !m.cs;
        }
    }

    // —— 列宽拖拽 ——

    fn begin_col_resize(&mut self, key: &str, start_x: f32, start_w: f32) {
        self.col_resize = Some(ColResize {
            key: key.to_string(),
            start_x,
            start_w,
        });
    }

    /// 拖拽中的全窗覆盖层:接住鼠标移动实时调宽,松手防抖落盘
    fn render_col_resize_overlay(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.col_resize.as_ref()?;
        let _ = pal;
        Some(
            div()
                .id("col-resize-overlay")
                .absolute()
                .inset_0()
                // 吞掉按下的那一下:否则起手会穿透到表头/行,顺带触发行选中
                .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation()
                })
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _w, cx| {
                    let Some(r) = v.col_resize.clone() else {
                        return;
                    };
                    let new_w = r.start_w + (f32::from(e.position.x) - r.start_x);
                    let new_w = new_w.clamp(Self::col_min_w(), 800.0);
                    if v.col_width(&r.key, 0.0) != new_w {
                        v.settings.table_col_widths.insert(r.key.clone(), new_w);
                        v.rows_cache.invalidate();
                        if let Some(t) = v.active_tab_mut() {
                            t.heights.clear();
                            t.heights_w = 0.0;
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _e, _w, cx| {
                        if v.col_resize.take().is_some() {
                            v.schedule_save(cx);
                        }
                    }),
                ),
        )
        .map(|d| d.into_any_element())
    }

    // —— 表格过滤处理器 ——

    /// 应用消息列过滤(表格视图):与检索同一套匹配语义,按显示文本判定
    fn apply_col_msg_filter(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.col_menu.clone() else {
            return;
        };
        let query = self
            .col_menu_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_string())
            .unwrap_or_default();
        let matcher = if query.is_empty() {
            None
        } else {
            search::compile(&search::SearchState {
                query: query.clone(),
                regex: menu.regex,
                case_sensitive: menu.cs,
            })
            .ok()
            .flatten()
        };
        if let Some(t) = self.active_tab_mut() {
            t.msg_filter = matcher.map(|m| MsgFilter {
                query,
                matcher: m,
                case_sensitive: menu.cs,
            });
            t.rebuild_view();
        }
        self.close_col_menu();
        cx.notify();
    }

    /// 勾选/取消一个扩展列值(勾选 = 可见;取消即隐藏该值)
    fn toggle_col_value(&mut self, key: &str, val: String) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        if !f.hidden.remove(&val) {
            f.hidden.insert(val);
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }

    /// 「全部应用 / 只留这一步」:清单里所有值一次性勾掉或恢复
    fn set_col_values_hidden(&mut self, key: &str, hidden: bool) {
        let values: Vec<String> = self
            .col_menu_values
            .as_ref()
            .map(|(v, _)| v.iter().map(|(val, _)| val.clone()).collect())
            .unwrap_or_default();
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        if hidden {
            f.hidden.extend(values);
        } else {
            f.hidden.clear();
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }

    /// 反选:已勾选的取消、未勾选的勾上(按当前清单,即搜索命中的那些)
    fn invert_col_values(&mut self, key: &str) {
        let values: Vec<String> = self
            .col_menu_values
            .as_ref()
            .map(|(v, _)| v.iter().map(|(val, _)| val.clone()).collect())
            .unwrap_or_default();
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        for v in values {
            if !f.hidden.remove(&v) {
                f.hidden.insert(v);
            }
        }
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }

    /// 「只看命中」:把当前清单(搜索命中的值)之外的全部值隐藏,命中的保持可见。
    ///
    /// 这是搜索场景下最常用的意图——用户搜到几个值就是想只看这几个,
    /// 此前必须先清空搜索再手动取消其余勾选,顺序完全反了。
    fn apply_only_matching_values(&mut self, key: &str) {
        let Some((listed, _)) = self.col_menu_values.clone() else {
            return;
        };
        let keep: std::collections::HashSet<String> = listed.into_iter().map(|(v, _)| v).collect();
        // 清单只是当前可见行聚合的一个子集,可能有值不在其中(被截断/其它来源),
        // 那些也要隐藏——所以需要拿到该列的全量值集合来取差集。
        let all = self.col_all_values(key);
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        f.hidden = all.into_iter().filter(|v| !keep.contains(v)).collect();
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }

    /// 某扩展列在当前标签全量行上的取值集合(用于「只看命中」取差集)
    fn col_all_values(&self, key: &str) -> std::collections::HashSet<String> {
        let Some(t) = self.active_tab() else {
            return Default::default();
        };
        let Some(idx) = t.enabled_cols.iter().position(|c| c == key) else {
            return Default::default();
        };
        let idx = idx as u8;
        let mut out = std::collections::HashSet::new();
        for (li, line) in t.store.lines.iter().enumerate() {
            if !t.member_on(line.src) {
                continue;
            }
            if let Some(sp) = t.store.fields.get(li) {
                if let Some((_, s, e)) = sp.iter().find(|(c, _, _)| *c == idx) {
                    let raw = &line.text[*s as usize..*e as usize];
                    let v = t
                        .dictionary
                        .get(&(line.src, key.to_string()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string());
                    out.insert(v);
                }
            }
        }
        out
    }

    /// 勾选/取消「(未匹配)」:控制无提取值的行是否隐藏
    fn toggle_col_missing(&mut self, key: &str) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let f = t.col_filters.entry(key.to_string()).or_default();
        f.hide_missing = !f.hide_missing;
        Self::prune_col_filter(t, key);
        t.rebuild_view();
    }

    /// 过滤项已空(什么都没勾掉)时移除该列状态,避免留下空壳
    fn prune_col_filter(t: &mut Tab, key: &str) {
        if t.col_filters.get(key).is_some_and(|f| !f.active()) {
            t.col_filters.remove(key);
        }
    }

    /// 值清单里的筛选框:打开弹层时把输入框聚合成清单,并记录无值行数。
    ///
    /// 语义:**搜索命中 = 要显示**。用户搜索即表达"我想看这些",因此命中项会从
    /// 隐藏集中移除(等同自动勾选),无需先清空搜索再手动取消其它勾选。
    fn refresh_col_menu_values(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.col_menu.clone() else {
            return;
        };
        let Some(t) = self.active_tab() else {
            return;
        };
        let key = menu.key.clone();
        let Some(idx) = t.enabled_cols.iter().position(|c| c == &key) else {
            return;
        };
        let idx = idx as u8;
        // 汇总口径:全部行(而非当前可见行)——过滤激活后仍能看到清单里的其它值,
        // 否则一旦勾掉某项就再也勾不回来了。全量扫描较重,由按键触发的刷新承担。
        let needle = self
            .col_menu_values_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_lowercase())
            .unwrap_or_default();
        let mut counts: BTreeMap<String, u64> = BTreeMap::new();
        let mut missing = 0u64;
        for (li, line) in t.store.lines.iter().enumerate() {
            if !t.member_on(line.src) {
                continue;
            }
            let val = t.store.fields.get(li).and_then(|sp| {
                sp.iter().find(|(c, _, _)| *c == idx).map(|(_, s, e)| {
                    let raw = &line.text[*s as usize..*e as usize];
                    t.dictionary
                        .get(&(line.src, key.clone()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string())
                })
            });
            match val {
                Some(v) => *counts.entry(v).or_insert(0) += 1,
                None => missing += 1,
            }
        }
        let mut list: Vec<(String, u64)> = counts
            .into_iter()
            .filter(|(v, _)| needle.is_empty() || v.to_lowercase().contains(&needle))
            .collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        // 明细清单截断(筛选框下等价于「按名称过滤」,排序仍按出现次数)
        list.truncate(300);

        // 有搜索文本时,命中项自动置为「可见」(即从隐藏集移除):
        // 搜索就是"我要看这些"的表达,不该让用户再手动反选一遍。
        if !needle.is_empty() {
            let hits: Vec<String> = list.iter().map(|(v, _)| v.clone()).collect();
            if let Some(t) = self.active_tab_mut() {
                if let Some(f) = t.col_filters.get_mut(&key) {
                    for v in &hits {
                        f.hidden.remove(v);
                    }
                }
                Self::prune_col_filter(t, &key);
            }
        }
        self.col_menu_values = Some((list, missing));
    }

    /// 切换时间线成员参与状态(列过滤弹层入口;与来源条同一状态)
    fn toggle_timeline_member_active(&mut self, k: usize, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        self.toggle_timeline_member(ti, k, cx);
    }

    /// 切换当前标签的表格/经典视图
    ///
    /// 只在「真实日志标签」上翻转(代码/JSON 文本标签没有表格概念,不响应);
    /// 注意翻转是双向的——不能用 `is_table_view()` 做前置判断,那样切到经典后
    /// 判定随之为假,按钮就再也点不动了。
    fn toggle_table_view(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        // 文本标签(代码/JSON)豁免:没有日志源就没有表格可言
        if t.params.is_none() || t.is_code() {
            return;
        }
        t.table = !t.table;
        t.heights.clear();
        t.heights_w = 0.0;
        self.rows_cache.invalidate();
        cx.notify();
    }

    // —— 设置页:扩展列配置编辑 ——

    /// 用设置里选中列的内容重建编辑输入框
    fn col_editor_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        let cur = self
            .settings
            .column_configs
            .get(d.col_sel)
            .cloned()
            .unwrap_or(crate::columns::ColumnConfig {
                id: String::new(),
                name: String::new(),
                regex: String::new(),
                enabled: true,
                width: 0.0,
                ellipsis: crate::columns::Ellipsis::default(),
            });
        let (name, regex) = (cur.name.clone(), cur.regex.clone());
        d.col_name
            .update(cx, |st, cx| st.set_value(name, window, cx));
        d.col_regex
            .update(cx, |st, cx| st.set_value(regex, window, cx));
        let width = if cur.width > 0.0 {
            format!("{}", cur.width.round() as i64)
        } else {
            String::new()
        };
        d.col_width
            .update(cx, |st, cx| st.set_value(width, window, cx));
        d.col_ellipsis = cur.ellipsis;
        d.col_err = None;
        d.col_notice = None;
    }

    fn select_column(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        d.col_sel = i;
        d.col_editing = true;
        self.col_editor_reload(window, cx);
    }

    fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = format!(
            "col-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.settings
            .column_configs
            .push(crate::columns::ColumnConfig {
                id: id.clone(),
                name: i18n::t("columns.new_name").to_string(),
                regex: String::new(),
                enabled: true,
                width: 0.0,
                ellipsis: crate::columns::Ellipsis::default(),
            });
        let i = self.settings.column_configs.len() - 1;
        self.settings_apply(true, cx);
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        d.col_sel = i;
        d.col_editing = true;
        self.col_editor_reload(window, cx);
        cx.notify();
    }

    /// 请求删除某扩展列(按 id,不依赖当前选中项):无预设引用直接删,有引用进入
    /// 行内二次确认。此前按 `col_sel` 取列,与用户实际点击的行可能不一致,确认框
    /// 会出现在上次选中行上。
    fn del_column(&mut self, id: &str, cx: &mut Context<Self>) {
        let used = self
            .settings
            .command_presets
            .iter()
            .filter(|p| p.column_config_ids.iter().any(|x| x == id))
            .count();
        if used > 0 {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_del_confirm = Some(id.to_string());
            }
        } else if let Some(sel) = self.settings.column_configs.iter().position(|c| c.id == id) {
            self.remove_column(sel, cx);
        }
        cx.notify();
    }

    /// 取消删除确认
    fn cancel_del_column(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_del_confirm = None;
        }
        cx.notify();
    }

    /// 确认删除:按确认态里记下的列 id 删除(与点击行一致)
    fn confirm_del_column(&mut self, cx: &mut Context<Self>) {
        let id = self
            .settings_panel
            .as_ref()
            .and_then(|d| d.col_del_confirm.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_del_confirm = None;
        }
        if let Some(id) = id {
            if let Some(sel) = self.settings.column_configs.iter().position(|c| c.id == id) {
                self.remove_column(sel, cx);
            }
        }
        cx.notify();
    }

    /// 恢复内置扩展列:按 id 补回缺失的内置列(PID / TID / Tag / 包名)。
    ///
    /// 与 `store::load` 的补齐逻辑一致,但作用于当前会话(不必重启);
    /// 已存在的内置列保留用户改动,不覆盖。返回补回的列数。
    fn reset_builtin_columns(&mut self, cx: &mut Context<Self>) {
        let added = crate::columns::restore_builtin(&mut self.settings.column_configs);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_notice = Some(if added > 0 {
                i18n::tf("columns.builtin_restored", &[("n", added.to_string())])
            } else {
                i18n::t("columns.builtin_all_present").to_string()
            });
        }
        cx.notify();
    }

    /// 真正移除某下标列:同时清理各预设对它的引用并标记已自定义(防内置预设回灌)
    fn remove_column(&mut self, sel: usize, cx: &mut Context<Self>) {
        let Some(c) = self.settings.column_configs.get(sel) else {
            return;
        };
        let id = c.id.clone();
        self.settings.column_configs.remove(sel);
        crate::command::strip_column_ref(&mut self.settings.command_presets, &id);
        let n = self.settings.column_configs.len();
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_sel = sel.min(n.saturating_sub(1));
            // 删空后退出编辑态,编辑表单随之隐藏
            if n == 0 {
                d.col_editing = false;
            }
        }
        self.settings_apply(true, cx);
        cx.notify();
    }

    /// 保存选中列的名称与正则(正则非法时红字提示,不落盘)
    fn save_column(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let sel = d.col_sel;
        let name = d.col_name.read(cx).value().trim().to_string();
        let regex = d.col_regex.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_err = Some(i18n::t("columns.name_required").to_string());
            }
            return;
        }
        if let Err(e) = crate::columns::validate_regex(&regex) {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_err = Some(i18n::tf("columns.regex_bad", &[("e", e)]));
            }
            return;
        }
        if let Some(c) = self.settings.column_configs.get_mut(sel) {
            c.name = name;
            c.regex = regex;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_err = None;
        }
        self.settings_apply(true, cx);
        cx.notify();
    }

    fn toggle_column_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.column_configs.get_mut(i) {
            c.enabled = !c.enabled;
            self.settings_apply(true, cx);
            cx.notify();
        }
    }

    /// 「分析配置」页底部的扩展列编辑区:列表(点选)+ 名称/正则 + 保存/删除
    fn render_columns_editor(
        &mut self,
        pal: &'static Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mono = self.log_font(cx);
        let sel = self.settings_panel.as_ref().map(|d| d.col_sel).unwrap_or(0);
        let confirm_id = self
            .settings_panel
            .as_ref()
            .and_then(|d| d.col_del_confirm.clone());
        let cols: Vec<(String, bool, String)> = self
            .settings
            .column_configs
            .iter()
            .map(|c| (i18n::td(&c.name), c.enabled, c.id.clone()))
            .collect();
        let mut rows = Vec::new();
        let editing = self.settings_panel.as_ref().is_some_and(|d| d.col_editing);
        for (i, (name, enabled, id)) in cols.iter().enumerate() {
            // 仅编辑态下高亮选中行;未进入编辑态时列表不高亮任何行
            let on = editing && i == sel;
            let sw = switch_el(SharedString::from(format!("col-on-{id}")), *enabled, pal)
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .max_w(px(280.0))
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("columns.enabled.tip"))
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |v, _e, _w, cx| v.toggle_column_enabled(i, cx)));
            let used = self
                .settings
                .command_presets
                .iter()
                .filter(|p| p.column_config_ids.contains(id))
                .count();
            let mut row = div()
                .id(SharedString::from(format!("col-item-{i}")))
                .cursor(CursorStyle::PointingHand)
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .bg(if on {
                    theme::hex(pal.fill)
                } else {
                    gpui_kit::transparent_black()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                        .child(name.clone()),
                )
                .children((used > 0).then(|| {
                    div()
                        .px(px(5.0))
                        .rounded(px(4.0))
                        .bg(theme::hex(pal.fill))
                        .text_size(px(theme::scaled(10.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("columns.used_by", &[("n", used.to_string())]))
                }))
                .child(div().w(px(36.0)).child(sw))
                .child(if confirm_id.as_deref() == Some(id.as_str()) {
                    // 有预设引用:行内二次确认,直接列出受影响的预设名,确认后连带清引用
                    let ref_names: Vec<String> = self
                        .settings
                        .command_presets
                        .iter()
                        .filter(|p| p.column_config_ids.iter().any(|x| x == id))
                        .map(|p| i18n::td(&p.name))
                        .collect();
                    let ref_n = ref_names.len();
                    let names = ref_names.join("、");
                    let cancel = div()
                        .id(SharedString::from(format!("col-del-cancel-{id}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(i18n::t("common.cancel"))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|v, _e, _w, cx| v.cancel_del_column(cx)));
                    let confirm = div()
                        .id(SharedString::from(format!("col-del-confirm-{id}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(theme::hex(pal.error))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.on_primary))
                        .hover(|s| s.opacity(0.9))
                        .child(i18n::t("common.delete"))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|v, _e, _w, cx| v.confirm_del_column(cx)));
                    // 显著的后果提示:红字列出会被一并移除引用的预设名(超长省略,悬浮看全)
                    let warn = div()
                        .id(SharedString::from(format!("col-del-warn-{id}")))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.error))
                        .max_w(px(240.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(i18n::tf(
                            "columns.del_confirm.warn",
                            &[("n", ref_n.to_string()), ("names", names.clone())],
                        ))
                        .tooltip(move |window, cx| {
                            let names = names.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(360.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(names.clone())
                            })
                            .build(window, cx)
                        });
                    div()
                        .id(SharedString::from(format!("col-del-btns-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(warn)
                        .child(cancel)
                        .child(confirm)
                        .into_any_element()
                } else {
                    let del_id = id.clone();
                    panel_icon_btn(
                        SharedString::from(format!("col-del-{id}")),
                        "icons/delete.svg",
                        SharedString::from(i18n::t("columns.del.tip")),
                        pal,
                    )
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        // 先选中该列,再按 id 请求删除(不依赖旧的 col_sel)
                        if let Some(sel) = v
                            .settings
                            .column_configs
                            .iter()
                            .position(|c| c.id == del_id)
                        {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.col_sel = sel;
                            }
                        }
                        v.del_column(&del_id, cx);
                    }))
                    .into_any_element()
                })
                .on_click(cx.listener(move |v, _e, w, cx| v.select_column(i, w, cx)));
            let _ = &mut row;
            rows.push(row.into_any_element());
        }
        let add_btn = panel_icon_btn(
            "col-add",
            "icons/config-new.svg",
            SharedString::from(i18n::t("columns.add.tip")),
            pal,
        )
        .on_click(cx.listener(|v, _e, w, cx| v.add_column(w, cx)));
        // 恢复内置列:误删内置列后一键补回(当前会话即时生效,无需重启)
        let restore_btn = panel_icon_btn(
            "col-restore",
            "icons/config-restore.svg",
            SharedString::from(i18n::t("columns.restore_builtin.tip")),
            pal,
        )
        .on_click(cx.listener(|v, _e, _w, cx| v.reset_builtin_columns(cx)));
        let col_actions = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .child(restore_btn)
            .child(add_btn)
            .into_any_element();

        // 编辑表单仅在编辑态(点选某列或新建)且目标列存在时显示;
        // 未进入编辑态时不渲染表单,避免默认展示上一列的内容。
        let has = editing && self.settings.column_configs.get(sel).is_some();
        let mut editor = div().flex().flex_col().gap(px(8.0));
        if has {
            let d = self.settings_panel.as_ref().unwrap();
            editor = editor
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.name")),
                        )
                        .child(Input::new(&d.col_name).small().w(px(220.0))),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .pt(px(5.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.regex")),
                        )
                        .child(
                            Textarea::new(&d.col_regex)
                                .small()
                                .w(px(420.0))
                                .font_family(mono)
                                .text_size(px(theme::scaled(12.0))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.width")),
                        )
                        .child(Input::new(&d.col_width).small().w(px(90.0)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.width_unit")),
                        )
                        .child(div().w(px(16.0)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.ellipsis")),
                        )
                        .children(
                            [
                                (crate::columns::Ellipsis::Left, "columns.ell_left"),
                                (crate::columns::Ellipsis::Middle, "columns.ell_middle"),
                                (crate::columns::Ellipsis::Right, "columns.ell_right"),
                            ]
                            .into_iter()
                            .map(|(mode, id)| {
                                let on = d.col_ellipsis == mode;
                                div()
                                    .id(SharedString::from(format!("col-ell-{}", id)))
                                    .cursor(CursorStyle::PointingHand)
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(if on {
                                        theme::hexa(pal.primary, 0.12)
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .text_size(px(theme::scaled(11.0)))
                                    .text_color(if on {
                                        theme::hex(pal.primary)
                                    } else {
                                        theme::hex(pal.text3)
                                    })
                                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                    .child(i18n::t(id))
                                    .on_click(cx.listener(move |v, _e, _w, cx| {
                                        if let Some(d) = v.settings_panel.as_mut() {
                                            d.col_ellipsis = mode;
                                        }
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .id("col-save")
                                .cursor(CursorStyle::PointingHand)
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(theme::hex(pal.primary))
                                .text_size(px(theme::scaled(11.5)))
                                .text_color(theme::hex(pal.on_primary))
                                .hover(|s| s.opacity(0.9))
                                .child(i18n::t("common.save"))
                                .on_click(cx.listener(|v, _e, _w, cx| v.save_column(cx))),
                        )
                        .child(
                            div()
                                .text_size(px(theme::scaled(10.5)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::t("columns.hint")),
                        ),
                );
            if let Some(e) = &self.settings_panel.as_ref().unwrap().col_err {
                editor = editor.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(e.clone()),
                );
            }
            if let Some(n) = &self.settings_panel.as_ref().unwrap().col_notice {
                editor = editor.child(
                    div()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text2))
                        .child(n.clone()),
                );
            }
        } else if self.settings.column_configs.is_empty() {
            // 列表为空:提示新建(留一个可作为引导的空态)
            editor = editor.child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("columns.empty")),
            );
        }

        let mut block = div().flex().flex_col().gap(px(14.0)).child(settings_group(
            "columns-editor",
            i18n::t("columns.title"),
            Some(col_actions),
            rows,
            pal,
        ));
        // 编辑区仅在「有编辑目标」(点选某列 / 新建)或「列表为空需引导」时出现;
        // 其余情况(浏览列表但未选中)不占位,看似列表直接结束。
        if has || self.settings.column_configs.is_empty() {
            block = block.child(
                div()
                    .px(px(16.0))
                    .pb(px(14.0))
                    .bg(theme::hex(pal.bg_bar))
                    .border_1()
                    .border_color(theme::hex(pal.split))
                    .rounded(px(8.0))
                    .child(editor),
            );
        }
        block.into_any_element()
    }

    /// 空白标签页:VS Code 式欢迎页(内嵌「打开日志源」表单 + 最近打开)
    fn render_welcome(&self, ti: usize, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let recents: Vec<(usize, String, String)> = self
            .settings
            .recents
            .iter()
            .enumerate()
            .map(|(i, r)| (i, r.label.clone(), r.params.summary()))
            .collect();
        let recents_confirm = self.recents_confirm;

        // 竖排链接入口
        fn link(
            id: &'static str,
            label: &str,
            pal: &'static Palette,
            on_click: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
            cx: &Context<AppView>,
        ) -> AnyElement {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .text_size(px(theme::scaled(14.0)))
                .text_color(theme::hex(pal.primary))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(label.to_string())
                .on_click(cx.listener(on_click))
                .into_any_element()
        }

        let links = div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.0))
            .child(link(
                "welcome-open",
                i18n::t("common.open"),
                pal,
                move |v, _e, _w, cx| v.welcome_browse(ti, cx),
                cx,
            ))
            .child(link(
                "welcome-ssh",
                "SSH",
                pal,
                move |v, _e, window, cx| v.open_ssh_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-url",
                "URL",
                pal,
                move |v, _e, window, cx| v.open_url_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-cmd",
                i18n::t("source.command"),
                pal,
                move |v, _e, window, cx| v.open_cmd_dialog(window, cx),
                cx,
            ))
            .child(link(
                "welcome-settings",
                i18n::t("settings.title"),
                pal,
                move |v, _e, window, cx| v.open_settings_tab(Some(ti), window, cx),
                cx,
            ));
        let links = links.child(
            div()
                .mt(px(6.0))
                .pl(px(10.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("welcome.drag_hint")),
        );

        let mut recent_rows: Vec<AnyElement> = Vec::new();
        for (i, label, summary) in recents {
            recent_rows.push(
                div()
                    .id(SharedString::from(format!("welcome-recent-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill)))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .whitespace_nowrap()
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(summary),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| {
                        v.welcome_open_recent(ti, i, w, cx);
                    }))
                    .child(
                        div()
                            .id(SharedString::from(format!("welcome-recent-del-{i}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_shrink_0()
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text3))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(
                                svg()
                                    .path("icons/close.svg")
                                    .w(px(12.0))
                                    .h(px(12.0))
                                    .text_color(theme::hex(pal.text3)),
                            )
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("welcome.recent_remove.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_click(cx.listener(move |v, _e, _w, cx| {
                                // 阻止冒泡到整行,避免删记录的同时又把源重新打开
                                cx.stop_propagation();
                                v.welcome_remove_recent(i, cx);
                            })),
                    )
                    .into_any_element(),
            );
        }
        let has_recents = !recent_rows.is_empty();
        let link_block = div().w_full().flex().flex_col().gap(px(4.0)).child(links);

        // 小号文字按钮:确认态下同时给出「取消」与「确认清除」,可随时退出确认
        let text_btn = |id: &'static str, label: &'static str, color: &'static str| {
            div()
                .id(id)
                .cursor(CursorStyle::PointingHand)
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(color))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(label)
        };
        let clear_ctl = if recents_confirm {
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    text_btn(
                        "welcome-recents-cancel",
                        i18n::t("common.cancel"),
                        pal.text3,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.welcome_cancel_clear(cx))),
                )
                .child(
                    text_btn(
                        "welcome-recents-clear",
                        i18n::t("dialog.clear.title"),
                        pal.error,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.welcome_clear_recents(cx))),
                )
        } else {
            div().child(
                text_btn(
                    "welcome-recents-clear",
                    i18n::t("dialog.clear.action"),
                    pal.text3,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.welcome_clear_recents(cx))),
            )
        };

        let recent_head = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("menu.recent")),
            )
            .child(div().flex_1())
            .child(clear_ctl);

        // 超出可视高度后滚动,避免遮挡下方内容
        let recent_list = div()
            .id("welcome-recents")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(320.0))
            .overflow_y_scroll()
            .children(recent_rows);

        let recent_block = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(recent_head)
            .child(recent_list);

        fn column() -> Div {
            div().w(px(720.0)).px(px(24.0))
        }

        let content = if has_recents {
            // 链接入口贴着页面中线向上收束,最近打开从中线向下展开
            div()
                .w_full()
                .min_h_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .flex()
                        .items_end()
                        .justify_center()
                        .pb(px(20.0))
                        .child(column().child(link_block)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .flex()
                        .items_start()
                        .justify_center()
                        .pt(px(20.0))
                        .child(column().child(recent_block)),
                )
        } else {
            // 无最近打开:入口在页面中垂直居中
            div()
                .w_full()
                .min_h_full()
                .flex()
                .items_center()
                .justify_center()
                .child(column().child(link_block))
        };

        div()
            .id("welcome-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .child(content)
            .into_any_element()
    }

    /// 设置面板(VS Code 式双栏):左侧分类 + 搜索,右侧分组设置项;改动即时生效
    fn render_settings_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        // 正则着色装饰是颜色快照:主题切换后按新配色重算一次
        if self.settings_panel.as_ref().and_then(|d| d.deco_light) != Some(light) {
            let (regex_inputs, ts_inputs): (
                Vec<Entity<TextareaState>>,
                Vec<Entity<TextareaState>>,
            ) = self
                .settings_panel
                .as_ref()
                .map(|d| {
                    (
                        d.rule_inputs.iter().map(|(re, _)| re.clone()).collect(),
                        d.ts_inputs.clone(),
                    )
                })
                .unwrap_or_default();
            for e in regex_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            for e in ts_inputs {
                e.update(cx, |s, cx| {
                    let text = s.value().to_string();
                    let deco = crate::code_input::chrono_decorations(&text, light);
                    s.set_decorations(deco, cx);
                });
            }
            if let Some(d) = self.settings_panel.as_mut() {
                d.deco_light = Some(light);
            }
        }
        // 瀑布流:扩展列编辑器不依赖设置面板状态,先单独渲染,避免与 d 的可变借用冲突
        let columns_editor = self.render_columns_editor(pal, cx);
        let (Some(d), settings) = (self.settings_panel.as_mut(), &self.settings) else {
            return div().flex_1().min_h(px(0.0)).into_any_element();
        };

        let _tab_sel = d.tab.min(SETTINGS_PAGE_COUNT - 1);
        let sel = d.sel_config;
        // 正则代码框字体:优先用户设置的日志字体(本就用于取等宽),否则平台等宽字体
        let code_mono: SharedString = if settings.log_font_family.trim().is_empty() {
            theme::mono_family().into()
        } else {
            settings.log_font_family.clone().into()
        };
        let query = d.search.read(cx).value().trim().to_lowercase();
        let searching = !query.is_empty();
        let saved_recent = d
            .saved_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let search_e = d.search.clone();
        let poll_e = d.poll_ms.clone();
        let max_e = d.max_lines.clone();
        let maxmb_e = d.max_mb.clone();
        let init_e = d.initial_mb.clone();
        let tail_e = d.tail_mb.clone();
        let ui_size_e = d.ui_font_size.clone();
        let log_size_e = d.log_font_size.clone();
        let (ui_fam_e, log_fam_e) = (d.ui_font_family.clone(), d.log_font_family.clone());
        let color_dark = d.color_dark.clone();
        let color_light = d.color_light.clone();
        let (hl_dark_e, hl_light_e) = (d.hl_dark.clone(), d.hl_light.clone());
        let pick_dark = d.pick_dark.clone();
        let pick_light = d.pick_light.clone();
        let (pick_hl_dark, pick_hl_light) = (d.pick_hl_dark.clone(), d.pick_hl_light.clone());
        let rule_inputs = d.rule_inputs.clone();

        let names = level_labels();
        let lvl_colors = settings.level_colors_hex(light);
        let show_ln = settings.show_line_numbers;
        let show_ts = settings.show_timestamps;
        let wrap_default = settings.wrap;
        let follow_level = settings.follow_prev_level;
        let fold_multi = settings.fold_multiline;
        let fold_n_e = d.fold_lines.clone();
        let csv_font_e = d.csv_font_size.clone();
        let csv_rows_e = d.csv_max_rows.clone();
        let csv_mb_e = d.csv_max_mb.clone();
        let configs: Vec<(String, bool, bool, usize)> = settings
            .configs
            .iter()
            .map(|c| (i18n::td(&c.name), c.built_in, c.enabled, c.rules.len()))
            .collect();
        let rules: Vec<(bool, u8)> = settings
            .configs
            .get(sel)
            .map(|c| c.rules.iter().map(|r| (r.auto, r.level)).collect())
            .unwrap_or_default();

        // —— 连接:已保存的 SSH 主机(增删改;只存连接目标,不含凭据) ——
        let hosts: Vec<(String, String, u16, String)> = settings
            .ssh_hosts
            .iter()
            .map(|h| (h.name.clone(), h.host.clone(), h.port, h.user.clone()))
            .collect();
        let host_edit = d.host_edit;
        let host_err = d.host_err.clone();
        let host_notice = d.host_notice.clone();
        let (hn_e, hh_e, hp_e, hu_e, hk_e, hx_e) = (
            d.h_name.clone(),
            d.h_host.clone(),
            d.h_port.clone(),
            d.h_user.clone(),
            d.h_key.clone(),
            d.h_proxy.clone(),
        );
        let mut host_rows: Vec<AnyElement> = Vec::new();
        if hosts.is_empty() {
            host_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.empty"))
                    .into_any_element(),
            );
        }
        for (i, (name, host, port, user)) in hosts.iter().enumerate() {
            let addr = format!("{user}@{host}:{port}");
            let title = if name.trim().is_empty() {
                addr
            } else {
                format!("{} · {addr}", name.trim())
            };
            let mut row = div()
                .id(SharedString::from(format!("set-host-{i}")))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(8.0));
            if host_edit == Some(HostEdit::Existing(i)) {
                row = row.bg(theme::hex(pal.fill));
            }
            host_rows.push(
                row.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(theme::scaled(13.0)))
                                .text_color(theme::hex(pal.text1))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(i18n::tf(
                                    "ssh.host.user",
                                    &[
                                        ("host", host.to_string()),
                                        ("port", port.to_string()),
                                        ("user", user.to_string()),
                                    ],
                                )),
                        ),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("set-host-edit-{i}")),
                        "icons/edit-outline.svg",
                        SharedString::from(i18n::t("ssh.hosts.edit.tip")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| {
                        v.host_begin_edit(i, w, cx);
                        cx.notify();
                    })),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("set-host-del-{i}")),
                        "icons/delete.svg",
                        SharedString::from(i18n::t("ssh.hosts.delete.tip")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.host_delete(i, cx))),
                )
                .into_any_element(),
            );
        }
        if !hosts.is_empty() {
            host_rows.push(
                div()
                    .px(px(16.0))
                    .pb(px(4.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("ssh.hosts.delete_note"))
                    .into_any_element(),
            );
        }
        // 三个主机动作放在区块标题栏右上角:图标 + 悬停提示;编辑中暂时收起,避免与表单操作冲突
        let host_actions: Option<AnyElement> = if host_edit.is_none() {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "set-host-add",
                            "icons/host-add.svg",
                            SharedString::from(i18n::t("ssh.hosts.add.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| {
                            v.host_begin_new(w, cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        panel_icon_btn(
                            "set-host-import",
                            "icons/host-import-recent.svg",
                            SharedString::from(i18n::t("ssh.hosts.import_recent.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.host_import_recents(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "set-host-import-ssh",
                            "icons/host-import-ssh.svg",
                            SharedString::from(i18n::t("ssh.hosts.import_ssh_config.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.host_import_ssh_config(cx))),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        match host_edit {
            None => {}
            Some(ed) => {
                let mut ed_box = div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .bg(theme::hex(pal.fill))
                    .border_t_1()
                    .border_color(theme::hex(pal.split))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text2))
                            .child(if ed == HostEdit::New {
                                i18n::t("ssh.hosts.add_short")
                            } else {
                                i18n::t("ssh.hosts.edit")
                            }),
                    )
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.hosts.note"),
                        Some(i18n::t("ssh.hosts.note_placeholder").into()),
                        text_input(&hn_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.host"),
                        None,
                        text_input(&hh_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.port"),
                        None,
                        number_field(&hp_e, 96.0, false),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.username"),
                        None,
                        text_input(&hu_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.key.path"),
                        Some(i18n::t("ssh.key.path_placeholder").into()),
                        text_input(&hk_e, 220.0),
                    ))
                    .child(settings_row(
                        pal,
                        i18n::t("ssh.proxy"),
                        Some(i18n::t("ssh.proxy.settings_placeholder").into()),
                        text_input(&hx_e, 220.0),
                    ));
                if let Some(e) = host_err {
                    ed_box = ed_box.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.error))
                            .child(e),
                    );
                }
                host_rows.push(
                    ed_box
                        .child(
                            div()
                                .flex()
                                .gap(px(8.0))
                                .child(
                                    host_btn(
                                        "set-host-save".into(),
                                        i18n::t("common.save"),
                                        true,
                                        pal,
                                    )
                                    .on_click(cx.listener(|v, _e, _w, cx| v.host_save(cx))),
                                )
                                .child(
                                    host_btn(
                                        "set-host-cancel".into(),
                                        i18n::t("common.cancel"),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(|v, _e, _w, cx| v.host_edit_cancel(cx))),
                                ),
                        )
                        .into_any_element(),
                );
            }
        }
        let host_entries: Vec<(String, AnyElement)> = vec![(
            "已保存的 ssh 主机 服务器 连接 账号 删除 新增 导入 config".into(),
            div()
                .flex()
                .flex_col()
                .children(host_rows)
                .children(host_notice.map(|n| {
                    div()
                        .px(px(16.0))
                        .pb(px(10.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text2))
                        .child(n)
                        .into_any_element()
                }))
                .into_any_element(),
        )];

        // —— 连接:已保存 URL 凭据(系统钥匙串里 remembered 的 HTTP 条目) ——
        let url_cred_notice = d.url_cred_notice.clone();
        let url_creds: Vec<(String, String, String, String)> = {
            let mut out: Vec<(String, String, String, String)> = Vec::new();
            for r in &settings.recents {
                if !r.remembered {
                    continue;
                }
                let SourceParams::Http {
                    url,
                    auth,
                    user,
                    header_name,
                    ..
                } = &r.params
                else {
                    continue;
                };
                let Some(key) = secrets::key_of(&r.params) else {
                    continue;
                };
                if out.iter().any(|(k, ..)| k == &key) {
                    continue;
                }
                let principal = match auth {
                    crate::source::HttpAuthKind::Basic => user.clone().unwrap_or_default(),
                    crate::source::HttpAuthKind::ApiKey | crate::source::HttpAuthKind::Header => {
                        header_name.clone().unwrap_or_default()
                    }
                    _ => String::new(),
                };
                out.push((
                    key,
                    url.clone(),
                    http_auth_label(*auth).to_string(),
                    principal,
                ));
            }
            out
        };
        let mut url_cred_rows: Vec<AnyElement> = Vec::new();
        if url_creds.is_empty() {
            url_cred_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("http.creds.empty"))
                    .into_any_element(),
            );
        }
        for (i, (key, url, kind, principal)) in url_creds.iter().enumerate() {
            let sub = if principal.is_empty() {
                kind.clone()
            } else {
                format!("{kind} · {principal}")
            };
            let del_key = key.clone();
            url_cred_rows.push(
                div()
                    .id(SharedString::from(format!("set-urlcred-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(16.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(theme::scaled(13.0)))
                                    .text_color(theme::hex(pal.text1))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(url.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(11.0)))
                                    .text_color(theme::hex(pal.text3))
                                    .child(sub),
                            ),
                    )
                    .child(
                        host_btn(
                            SharedString::from(format!("set-urlcred-del-{i}")),
                            i18n::t("common.delete"),
                            false,
                            pal,
                        )
                        .on_click(
                            cx.listener(move |v, _e, _w, cx| {
                                v.url_cred_delete(del_key.clone(), cx)
                            }),
                        ),
                    )
                    .into_any_element(),
            );
        }
        if let Some(n) = url_cred_notice {
            url_cred_rows.push(
                div()
                    .px(px(16.0))
                    .pb(px(10.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::td(&n))
                    .into_any_element(),
            );
        }
        let url_cred_entries: Vec<(String, AnyElement)> = vec![(
            "url 凭据 http basic bearer token api key 钥匙串 密码 删除".into(),
            div()
                .flex()
                .flex_col()
                .children(url_cred_rows)
                .into_any_element(),
        )];

        // —— 连接:最近打开的行为 ——
        let rl_e = d.recents_limit.clone();
        let purge_creds = settings.recents_purge_creds;
        let recents_cfg: Vec<(String, AnyElement)> = vec![
            (
                "最近打开记录保存条数 条数 上限 history limit".into(),
                settings_row(
                    pal,
                    i18n::t("settings.recents_limit"),
                    Some(i18n::t("settings.recents_limit.desc").into()),
                    num_input(&rl_e, 120.0, i18n::t("unit.items"), pal),
                ),
            ),
            (
                "删除 url 最近打开记录时清除凭据 钥匙串 keychain 密码 token".into(),
                settings_row(
                    pal,
                    i18n::t("settings.recents_purge"),
                    Some(i18n::t("settings.recents_purge.desc").into()),
                    switch_el("set-recents-purge", purge_creds, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_recents_purge(cx)))
                        .into_any_element(),
                ),
            ),
        ];

        // —— 外观与显示 ——
        let mut appearance: Vec<(String, AnyElement)> = vec![(
            "显示行号 行号 line numbers".into(),
            settings_row(
                pal,
                i18n::t("settings.line_numbers"),
                Some(i18n::t("settings.line_numbers.desc").into()),
                switch_el("set-ln", show_ln, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_show_line_numbers(cx)))
                    .into_any_element(),
            ),
        )];
        appearance.push((
            "显示时间戳 时间戳 timestamp time 输出时间".into(),
            settings_row(
                pal,
                i18n::t("settings.timestamps"),
                Some(i18n::t("settings.timestamps.desc").into()),
                switch_el("set-ts", show_ts, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_show_timestamps(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "默认表格视图 表格 table 列 lines".into(),
            settings_row(
                pal,
                i18n::t("settings.table_view"),
                Some(i18n::t("settings.table_view.desc").into()),
                switch_el("set-table", settings.table_view, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_table_default(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "日期推算 推算 补齐 缺日期 缺年 syslog".into(),
            settings_row(
                pal,
                i18n::t("settings.infer_dates"),
                Some(i18n::t("settings.infer_dates.desc").into()),
                switch_el("set-infer-dates", settings.infer_dates, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_infer_dates(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "默认自动换行 换行 wrap".into(),
            settings_row(
                pal,
                i18n::t("settings.wrap_default"),
                Some(i18n::t("settings.wrap_default.desc").into()),
                switch_el("set-wrap", wrap_default, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_wrap_default(cx)))
                    .into_any_element(),
            ),
        ));
        appearance.push((
            "无级别跟随上一条已知级别 多行 异常 堆栈 inherit level".into(),
            settings_row(
                pal,
                i18n::t("settings.follow_prev_level"),
                Some(i18n::t("settings.follow_prev_level.desc").into()),
                switch_el("set-follow-level", follow_level, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| v.toggle_follow_prev_level(cx)))
                    .into_any_element(),
            ),
        ));
        // 折叠两项依赖「跟随上一条已知级别」;关闭时置灰并禁用输入
        let fold_ctl = if follow_level {
            switch_el("set-fold-multiline", fold_multi, pal)
                .on_click(cx.listener(|v, _e, _w, cx| v.toggle_fold_multiline(cx)))
                .into_any_element()
        } else {
            div()
                .opacity(0.45)
                .child(switch_el("set-fold-multiline", fold_multi, pal))
                .into_any_element()
        };
        appearance.push((
            "多行记录折叠 默认折叠 多行 collapse".into(),
            settings_row(
                pal,
                i18n::t("settings.fold_multiline"),
                Some(i18n::t("settings.fold_multiline.desc").into()),
                fold_ctl,
            ),
        ));
        appearance.push((
            "多行记录折叠行数 折叠行数 保留行数 lines".into(),
            settings_row(
                pal,
                i18n::t("settings.fold_lines"),
                Some(i18n::t("settings.fold_lines.desc").into()),
                div()
                    .opacity(if follow_level { 1.0 } else { 0.45 })
                    .child(num_input_ex(
                        &fold_n_e,
                        120.0,
                        i18n::t("unit.lines"),
                        pal,
                        !follow_level,
                    ))
                    .into_any_element(),
            ),
        ));
        // 界面语言:三态选择,切换后立即重绘(仅影响已迁移文案与组件库 locale)
        let mut lang_picker = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(6.0))
            .bg(theme::hex(pal.fill_hover));
        for lang in i18n::Lang::ALL {
            let on = i18n::lang() == lang;
            lang_picker = lang_picker.child(
                div()
                    .id(SharedString::from(format!("set-lang-{}", lang.code())))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                    .bg(if on {
                        theme::hex(pal.bg_elevated)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .child(lang.label())
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.set_language(lang, window, cx)),
                    ),
            );
        }
        appearance.push((
            "界面语言 language language 文".into(),
            settings_row(
                pal,
                i18n::t("settings.language"),
                Some(i18n::t("settings.language.desc").into()),
                lang_picker.into_any_element(),
            ),
        ));
        let typography: Vec<(String, AnyElement)> = vec![
            (
                "界面字号 字号 font size".into(),
                settings_row(
                    pal,
                    i18n::t("settings.ui_font_size"),
                    Some(i18n::t("settings.ui_font_size.desc").into()),
                    num_input(&ui_size_e, 120.0, "pt", pal),
                ),
            ),
            (
                "日志字号 字号 font size".into(),
                settings_row(
                    pal,
                    i18n::t("settings.log_font_size"),
                    Some(i18n::t("settings.log_font_size.desc").into()),
                    num_input(&log_size_e, 120.0, "pt", pal),
                ),
            ),
            (
                "界面字体 字体 family".into(),
                settings_row(
                    pal,
                    i18n::t("settings.ui_font"),
                    Some(i18n::t("settings.ui_font.desc").into()),
                    text_input(&ui_fam_e, 220.0),
                ),
            ),
            (
                "日志字体 等宽 字体 family".into(),
                settings_row(
                    pal,
                    i18n::t("settings.log_font"),
                    Some(i18n::t("settings.log_font.desc").into()),
                    text_input(&log_fam_e, 220.0),
                ),
            ),
        ];

        // —— 颜色管理:两行表头(主题 / 日志级别 / 搜索高亮),每个主题一行 ——
        let cell_w = 108.0;
        let theme_w = 40.0;
        let col_gap = 5.0;
        let levels_w = cell_w * LEVEL_COUNT as f32 + col_gap * (LEVEL_COUNT as f32 - 1.0);
        let head1 = div()
            .flex()
            .items_center()
            .gap(px(col_gap))
            .child(
                div()
                    .w(px(theme_w))
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("settings.theme")),
            )
            .child(
                div()
                    .w(px(levels_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.5)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("settings.level_colors")),
            )
            .child(
                div()
                    .w(px(cell_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.5)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("settings.search_highlight")),
            );
        let mut head2 = div()
            .flex()
            .items_center()
            .gap(px(col_gap))
            .child(div().w(px(theme_w)));
        for i in 0..LEVEL_COUNT {
            head2 = head2.child(
                div()
                    .w(px(cell_w))
                    .flex()
                    .justify_center()
                    .text_size(px(theme::scaled(10.0)))
                    .text_color(theme::hex(&lvl_colors[i]))
                    .child(names[i].clone()),
            );
        }
        head2 = head2.child(
            div()
                .w(px(cell_w))
                .flex()
                .justify_center()
                .text_size(px(theme::scaled(10.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("settings.background")),
        );
        let mut body = div().flex().flex_col().gap(px(4.0));
        for light_row in [false, true] {
            let (picks, inputs) = if light_row {
                (&pick_light, &color_light)
            } else {
                (&pick_dark, &color_dark)
            };
            let (hp, he) = if light_row {
                (&pick_hl_light, &hl_light_e)
            } else {
                (&pick_hl_dark, &hl_dark_e)
            };
            let mut row = div().flex().items_center().gap(px(col_gap)).child(
                div()
                    .w(px(theme_w))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text1))
                    .child(if light_row {
                        i18n::t("theme.light")
                    } else {
                        i18n::t("theme.dark")
                    }),
            );
            for i in 0..LEVEL_COUNT {
                row = row.child(color_cell(&picks[i], &inputs[i], cell_w));
            }
            row = row.child(color_cell(hp, he, cell_w));
            body = body.child(row);
        }
        let color_rows: Vec<(String, AnyElement)> = vec![(
            "颜色管理 颜色 日志级别 搜索高亮 高亮 暗色 亮色 hex".into(),
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .px(px(16.0))
                        .py(px(10.0))
                        .child(head1)
                        .child(head2)
                        .child(div().h(px(1.0)).my(px(2.0)).bg(theme::hex(pal.split)))
                        .child(body),
                )
                .child(
                    div()
                        .px(px(16.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(theme::hex(pal.split))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("settings.level_colors.desc")),
                )
                .into_any_element(),
        )];

        // —— 日志与性能 ——
        let load: Vec<(String, AnyElement)> = vec![
            (
                "轮询间隔 poll ms".into(),
                settings_row(
                    pal,
                    i18n::t("settings.poll_interval"),
                    Some(i18n::t("settings.poll_interval.desc").into()),
                    num_input(&poll_e, 134.0, "ms", pal),
                ),
            ),
            (
                "初始加载 initial mb".into(),
                settings_row(
                    pal,
                    i18n::t("settings.initial_load"),
                    Some(i18n::t("settings.initial_load.desc").into()),
                    num_input(&init_e, 134.0, "MB", pal),
                ),
            ),
            (
                "尾部加载上限 tail mb".into(),
                settings_row(
                    pal,
                    i18n::t("settings.tail_limit"),
                    Some(i18n::t("settings.tail_limit.desc").into()),
                    num_input(&tail_e, 134.0, "MB", pal),
                ),
            ),
        ];
        let memory: Vec<(String, AnyElement)> = vec![
            (
                "行数上限 max lines 内存".into(),
                settings_row(
                    pal,
                    i18n::t("settings.max_lines"),
                    Some(i18n::t("settings.max_lines.desc").into()),
                    num_input(&max_e, 154.0, i18n::t("unit.lines"), pal),
                ),
            ),
            (
                "字节预算 max mb 内存".into(),
                settings_row(
                    pal,
                    i18n::t("settings.max_mb"),
                    Some(i18n::t("settings.max_mb.desc").into()),
                    num_input(&maxmb_e, 134.0, "MB", pal),
                ),
            ),
        ];

        // —— 分析配置(搜索时的条目)——
        let mut cfg_entries: Vec<(String, AnyElement)> = Vec::new();
        for (i, (name, built_in, enabled, rules_n)) in configs.iter().enumerate() {
            let open = div()
                .id(SharedString::from(format!("cfg-open-{i}")))
                .cursor(CursorStyle::PointingHand)
                .px(px(12.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(theme::hex(pal.border))
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text1))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("common.edit"))
                .on_click(cx.listener(move |v, _e, window, cx| v.open_config_page(i, window, cx)))
                .into_any_element();
            let meta = i18n::tnf(
                *rules_n as u64,
                "configs.summary",
                &[
                    (
                        "status",
                        if *enabled {
                            i18n::t("common.enabled").to_string()
                        } else {
                            i18n::t("common.disabled").to_string()
                        },
                    ),
                    ("n", rules_n.to_string()),
                    (
                        "suffix",
                        if *built_in {
                            i18n::t("configs.builtin_marker_alt").to_string()
                        } else {
                            String::new()
                        },
                    ),
                ],
            );
            cfg_entries.push((
                format!("{name} 配置 分析规则 正则"),
                settings_row(pal, name.clone(), Some(meta.into()), open),
            ));
        }

        // 配置导入 / 导出(导入为整体替换;导出同格式的 JSON)
        let cfg_notice = d.cfg_notice.clone();
        let mut cfg_act = div().flex().items_center().gap(px(8.0));
        cfg_act = cfg_act
            .child(
                host_btn(
                    "cfg-import".into(),
                    i18n::t("configs.import_json"),
                    false,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.import_configs(cx))),
            )
            .child(
                host_btn(
                    "cfg-export".into(),
                    i18n::t("configs.export_json"),
                    false,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.export_configs(cx))),
            );
        if let Some(n) = cfg_notice {
            cfg_act = cfg_act.child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(n),
            );
        }
        cfg_entries.push((
            "配置 导入 导出 json 备份 恢复".into(),
            settings_row(
                pal,
                i18n::t("settings.config_io"),
                Some(i18n::t("settings.config_io.desc").into()),
                cfg_act.into_any_element(),
            ),
        ));

        // —— 分析配置页:左侧列表 + 右侧规则编辑 ——
        // —— 时间格式配置页:与「分析配置」同构(左列表 + 右侧详情 + 逐条格式行) ——
        let ts_page: AnyElement = {
            let ts_list: Vec<(String, bool, bool, usize)> = settings
                .ts_configs
                .iter()
                .map(|c| (i18n::td(&c.name), c.built_in, c.enabled, c.formats.len()))
                .collect();
            let ts_sel = d.ts_sel.min(ts_list.len().saturating_sub(1));
            let ts_unlock = d.ts_unlock;
            let ts_err = d.ts_err.clone();
            let ts_notice = d.ts_notice.clone();
            let ts_name_e = d.ts_name.clone();
            let ts_inputs = d.ts_inputs.clone();
            let ts_bad = d.ts_bad.clone();

            let mut list = div()
                .id("ts-list")
                .w(px(216.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(8.0))
                .py(px(8.0))
                .border_r_1()
                .border_color(theme::hex(pal.split))
                .bg(theme::hex(pal.bg_bar));
            for (i, (name, built_in, enabled, n)) in ts_list.iter().enumerate() {
                let on = i == ts_sel;
                list = list.child(
                    div()
                        .id(SharedString::from(format!("ts-item-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if on {
                            theme::hex(pal.fill)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                        .child(
                            div()
                                .text_size(px(theme::scaled(12.5)))
                                .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .child(
                                    div().size(px(6.0)).rounded_full().bg(theme::hex(
                                        if *enabled { pal.success } else { pal.text3 },
                                    )),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::scaled(10.5)))
                                        .text_color(theme::hex(pal.text3))
                                        .child(i18n::tnf(
                                            *n as u64,
                                            "ts.formats_count",
                                            &[
                                                ("n", n.to_string()),
                                                (
                                                    "suffix",
                                                    if *built_in {
                                                        i18n::t("configs.builtin_marker_alt")
                                                            .to_string()
                                                    } else {
                                                        String::new()
                                                    },
                                                ),
                                            ],
                                        )),
                                ),
                        )
                        .on_click(cx.listener(move |v, _e, w, cx| v.select_ts_config(i, w, cx))),
                );
            }

            let mut detail = div()
                .id("ts-detail")
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(22.0))
                .py(px(18.0));
            if let Some((name, built_in, enabled, _)) = ts_list.get(ts_sel).cloned() {
                // 内置配置默认只读:解锁后才允许改名称/格式
                let readonly = built_in && !ts_unlock;
                let mut head = div().flex().items_center().gap(px(10.0));
                if readonly {
                    head = head.child(
                        div()
                            .text_size(px(theme::scaled(16.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(name.clone()),
                    );
                } else {
                    head = head.child(div().w(px(220.0)).child(Input::new(&ts_name_e).small()));
                }
                head = head
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if built_in {
                                i18n::t("configs.builtin")
                            } else {
                                i18n::t("configs.custom")
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("configs.enabled_default")),
                    )
                    .child(switch_el("ts-enable", enabled, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| v.toggle_ts_enabled(ts_sel, cx)),
                    ))
                    .child(
                        panel_icon_btn(
                            "ts-edit",
                            if readonly {
                                "icons/lock.svg"
                            } else {
                                "icons/edit-outline.svg"
                            },
                            SharedString::from(if readonly {
                                i18n::t("configs.edit.tip")
                            } else {
                                i18n::t("configs.readonly.tip")
                            }),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_ts_edit(cx))),
                    );
                if !built_in {
                    head = head.child(
                        dlg_btn("ts-del", i18n::t("configs.delete"), false, pal)
                            .on_click(cx.listener(move |v, _e, w, cx| v.del_ts_config(w, cx))),
                    );
                } else if !readonly {
                    head = head.child(
                        dlg_btn("ts-reset", i18n::t("configs.restore_default"), false, pal)
                            .on_click(cx.listener(move |v, _e, w, cx| v.reset_ts_config(w, cx))),
                    );
                }
                detail = detail.child(head);

                // 逐条格式行:与规则行同样的「序号 + 输入 + 删除」布局
                let mut fmt_rows: Vec<AnyElement> = Vec::new();
                fmt_rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(div().w(px(24.0)).child("#"))
                        .child(div().flex_1().child(i18n::t("ts.formats")))
                        .child(div().w(px(28.0)).child(""))
                        .into_any_element(),
                );
                for (i, e) in ts_inputs.iter().enumerate() {
                    let mut row = div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .child(
                            div()
                                .w(px(24.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(format!("{}", i + 1)),
                        )
                        .child({
                            // 非法格式:输入框加红框提示(内容仍在,便于就地改)
                            let bad = ts_bad.get(i).copied().unwrap_or(false);
                            let box_el = div().flex_1().min_w(px(0.0)).rounded(px(6.0)).child(
                                Textarea::new(e)
                                    .small()
                                    .w_full()
                                    .readonly(readonly)
                                    .font_family(code_mono.clone())
                                    .text_size(px(theme::scaled(12.0)))
                                    .text_color(theme::hex(pal.text1)),
                            );
                            if bad {
                                box_el
                                    .border_1()
                                    .border_color(theme::hex(pal.error))
                                    .into_any_element()
                            } else {
                                box_el.into_any_element()
                            }
                        });
                    if !readonly {
                        row = row.child(
                            panel_icon_btn(
                                SharedString::from(format!("ts-fmt-del-{i}")),
                                "icons/delete.svg",
                                SharedString::from(i18n::t("ts.format_del.tip")),
                                pal,
                            )
                            .on_click(cx.listener(move |v, _e, w, cx| v.del_ts_format(i, w, cx))),
                        );
                    }
                    fmt_rows.push(row.into_any_element());
                }
                let fmt_action: Option<AnyElement> = if readonly {
                    None
                } else {
                    Some(
                        panel_icon_btn(
                            "ts-fmt-add",
                            "icons/rule-add.svg",
                            SharedString::from(i18n::t("ts.format_add.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.add_ts_format(w, cx)))
                        .into_any_element(),
                    )
                };
                detail = detail.child(settings_group(
                    "ts-formats",
                    i18n::t("ts.formats"),
                    fmt_action,
                    fmt_rows,
                    pal,
                ));
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ts.formats.hint")),
                );
                if let Some(e) = ts_err {
                    detail = detail.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.error))
                            .child(e),
                    );
                }
                if let Some(n) = ts_notice {
                    detail = detail.child(
                        div()
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.success))
                            .child(n),
                    );
                }
            } else {
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("ts.empty")),
                );
            }

            // 左右两栏随页面瀑布流滚动,块内不再滚动
            div()
                .flex()
                .min_h(px(0.0))
                .child(list)
                .child(detail)
                .into_any_element()
        };

        let config_page: AnyElement = {
            let mut list = div()
                .id("cfg-list")
                .w(px(216.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(8.0))
                .py(px(8.0))
                .border_r_1()
                .border_color(theme::hex(pal.split))
                .bg(theme::hex(pal.bg_bar));
            for (i, (name, built_in, enabled, rules_n)) in configs.iter().enumerate() {
                let on = i == sel;
                let item = div()
                    .id(SharedString::from(format!("cfg-item-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(if on {
                        theme::hex(pal.fill)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.5)))
                            .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(theme::hex(if *enabled { pal.success } else { pal.text3 })),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(10.5)))
                                    .text_color(theme::hex(pal.text3))
                                    .child(i18n::tnf(
                                        *rules_n as u64,
                                        "configs.rules_count",
                                        &[
                                            ("n", rules_n.to_string()),
                                            (
                                                "suffix",
                                                if *built_in {
                                                    i18n::t("configs.builtin_marker_alt")
                                                        .to_string()
                                                } else {
                                                    String::new()
                                                },
                                            ),
                                        ],
                                    )),
                            ),
                    )
                    .on_click(cx.listener(move |v, _e, window, cx| v.select_config(i, window, cx)));
                list = list.child(item);
            }
            if let Some(n) = d.cfg_notice.clone() {
                list = list.child(
                    div()
                        .pt(px(4.0))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(n),
                );
            }

            let mut detail = div()
                .id("cfg-detail")
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .px(px(22.0))
                .py(px(18.0));
            if let Some((name, built_in, enabled, _)) = configs.get(sel) {
                // 内置配置默认只读:规则输入框不可编辑,解锁后才允许改动
                let readonly = *built_in && !d.cfg_unlock;
                let mut head = div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(16.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(if *built_in {
                                i18n::t("configs.builtin")
                            } else {
                                i18n::t("configs.custom")
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("configs.enabled_default")),
                    )
                    .child(switch_el("cfg-enable", *enabled, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| v.toggle_config_enabled(sel, cx)),
                    ));
                if !*built_in {
                    head = head.child(
                        dlg_btn("cfg-del", i18n::t("configs.delete"), false, pal)
                            .on_click(cx.listener(|v, _e, window, cx| v.del_config(window, cx))),
                    );
                } else if !readonly {
                    head = head.child(
                        dlg_btn(
                            "cfg-reset-one",
                            i18n::t("configs.restore_default"),
                            false,
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, window, cx| {
                            v.reset_builtin_config(sel, window, cx)
                        })),
                    );
                }
                detail = detail.child(head);

                let mut rule_rows: Vec<AnyElement> = Vec::new();
                rule_rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .text_size(px(theme::scaled(10.5)))
                        .text_color(theme::hex(pal.text3))
                        .child(div().w(px(24.0)).child("#"))
                        .child(div().flex_1().child(i18n::t("configs.regex_auto")))
                        .child(div().w(px(56.0)).child(i18n::t("configs.flags")))
                        .child(div().w(px(44.0)).child(i18n::t("configs.auto")))
                        .child(div().w(px(72.0)).child(i18n::t("configs.level")))
                        .child(div().w(px(18.0)).child(""))
                        .into_any_element(),
                );
                for (i, (auto, level)) in rules.iter().enumerate() {
                    let Some((re, fl)) = rule_inputs.get(i) else {
                        break;
                    };
                    let mut r = div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(7.0))
                        .border_b_1()
                        .border_color(theme::hex(pal.split))
                        .child(
                            div()
                                .w(px(24.0))
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(format!("{}", i + 1)),
                        )
                        .child(
                            div().flex_1().min_w(px(0.0)).child(
                                Textarea::new(re)
                                    .small()
                                    .w_full()
                                    .readonly(readonly)
                                    .font_family(code_mono.clone())
                                    .text_size(px(theme::scaled(12.0)))
                                    .text_color(theme::hex(pal.text1)),
                            ),
                        )
                        .child(
                            div()
                                .w(px(56.0))
                                .child(Input::new(fl).small().w_full().readonly(readonly)),
                        )
                        .child({
                            // 只读时开关淡出且不挂点击,避免误以为可以改
                            let sw =
                                switch_el(SharedString::from(format!("rule-auto-{i}")), *auto, pal);
                            let sw = if readonly {
                                sw.opacity(0.5)
                            } else {
                                sw.on_click(
                                    cx.listener(move |v, _e, _w, cx| v.toggle_rule_auto(i, cx)),
                                )
                            };
                            div().w(px(44.0)).child(sw)
                        });
                    let chip = if *auto {
                        div()
                            .w(px(72.0))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("configs.capture_group"))
                            .into_any_element()
                    } else {
                        let lname = names
                            .get(*level as usize)
                            .cloned()
                            .unwrap_or_else(|| "—".to_string());
                        let lc = lvl_colors
                            .get(*level as usize)
                            .map(|s| theme::hex(s))
                            .unwrap_or_else(|| theme::hex(pal.text2));
                        let chip = div()
                            .id(SharedString::from(format!("rule-lvl-{i}")))
                            .w(px(72.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(lc)
                            .child(format!("{lname} ▸"));
                        if readonly {
                            chip.opacity(0.6).into_any_element()
                        } else {
                            chip.cursor(CursorStyle::PointingHand)
                                .on_click(
                                    cx.listener(move |v, _e, _w, cx| v.cycle_rule_level(i, cx)),
                                )
                                .into_any_element()
                        }
                    };
                    r = r.child(chip);
                    if rules.len() > 1 && !readonly {
                        r = r.child(
                            div()
                                .id(SharedString::from(format!("rule-del-{i}")))
                                .cursor(CursorStyle::PointingHand)
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(18.0))
                                .h(px(18.0))
                                .rounded(px(4.0))
                                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                                .child(
                                    svg()
                                        .path("icons/close.svg")
                                        .w(px(12.0))
                                        .h(px(12.0))
                                        .text_color(theme::hex(pal.text3)),
                                )
                                .tooltip(|window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                        div()
                                            .text_size(px(theme::scaled(11.0)))
                                            .child(i18n::t("configs.delete_rule.tip"))
                                    })
                                    .build(window, cx)
                                })
                                .on_click(
                                    cx.listener(move |v, _e, window, cx| v.del_rule(i, window, cx)),
                                ),
                        );
                    }
                    rule_rows.push(r.into_any_element());
                }
                // 规则块的右上角:新增规则(只读时隐藏)+ 内置配置的只读/编辑切换
                let mut rules_action = div().flex().items_center().gap(px(2.0));
                if readonly {
                    // 内置配置默认只读:给出状态标记,避免误以为输入框坏了
                    rules_action = rules_action.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("configs.readonly")),
                    );
                }
                if !readonly {
                    rules_action = rules_action.child(
                        panel_icon_btn(
                            "rule-add",
                            "icons/rule-add.svg",
                            SharedString::from(i18n::t("configs.add_rule.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_rule(window, cx))),
                    );
                }
                if *built_in {
                    rules_action = rules_action.child(
                        panel_icon_btn(
                            "cfg-edit-toggle",
                            if readonly {
                                "icons/edit-outline.svg"
                            } else {
                                "icons/lock.svg"
                            },
                            SharedString::from(if readonly {
                                i18n::t("configs.edit.tip")
                            } else {
                                i18n::t("configs.readonly.tip")
                            }),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.toggle_config_edit(window, cx)),
                        ),
                    );
                }
                detail = detail.child(settings_group(
                    "cfg-rules",
                    i18n::t("configs.rules"),
                    Some(rules_action.into_any_element()),
                    rule_rows,
                    pal,
                ));
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("configs.auto.desc")),
                );
            } else {
                detail = detail.child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::t("configs.empty")),
                );
            }

            // 左右两栏随页面瀑布流滚动,块内不再滚动
            div()
                .flex()
                .min_h(px(0.0))
                .child(list)
                .child(detail)
                .into_any_element()
        };

        // —— 键盘快捷键(可重绑定;Enter/Esc 为固定绑定) ——
        let mut shortcut_entries: Vec<(String, AnyElement)> = Vec::new();
        for (action, desc) in store::SHORTCUT_ACTIONS {
            let desc = i18n::td(desc);
            let spec = settings.shortcut(action);
            let capturing = d.capture.as_deref() == Some(action);
            let mut ctl = div().flex().items_center().gap(px(6.0));
            if capturing {
                ctl = ctl.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.primary))
                        .child(i18n::t("shortcut.press")),
                );
            } else {
                ctl = ctl.child(shortcut_caps(&spec, pal));
            }
            ctl = ctl.child(
                panel_icon_btn(
                    SharedString::from(format!("sc-edit-{action}")),
                    if capturing {
                        "icons/close.svg"
                    } else {
                        "icons/edit-outline.svg"
                    },
                    SharedString::from(if capturing {
                        i18n::t("shortcut.cancel.tip")
                    } else {
                        i18n::t("shortcut.change.tip")
                    }),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, w, cx| {
                    if capturing {
                        v.cancel_shortcut_capture(cx);
                    } else {
                        v.begin_shortcut_capture(action, w, cx);
                    }
                })),
            );
            ctl = ctl.child(
                panel_icon_btn(
                    SharedString::from(format!("sc-reset-{action}")),
                    "icons/reset.svg",
                    SharedString::from(i18n::t("shortcut.reset.tip")),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, cx| v.reset_shortcut(action, cx))),
            );
            shortcut_entries.push((
                format!("{desc} {spec}"),
                settings_row(pal, &desc, None, ctl.into_any_element()),
            ));
        }
        for (keys, desc) in [
            ("⏎", i18n::t("shortcut.hint.next_match")),
            ("Esc", i18n::t("shortcut.hint.close_popups")),
        ] {
            let caps: AnyElement = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .children(keys.split(' ').map(|k| keycap(k, pal)))
                .into_any_element();
            shortcut_entries.push((
                format!("{desc} {keys}"),
                settings_row(pal, desc, Some(i18n::t("shortcut.fixed").into()), caps),
            ));
        }
        if let Some(n) = d.sc_notice.clone() {
            shortcut_entries.push((
                i18n::t("shortcut.hints").to_string(),
                div()
                    .px(px(16.0))
                    .py(px(8.0))
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::td(&n))
                    .into_any_element(),
            ));
        }

        // —— 关于:版本与构建、许可证、项目链接、检查更新 ——
        let version = env!("CARGO_PKG_VERSION");
        let build = env!("GIT_HASH");
        let about_mono = theme::mono_family();
        let ver_control = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font_family(about_mono)
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child(format!("{version} · {build}")),
            )
            .child(
                host_btn(
                    SharedString::from("about-copy"),
                    i18n::t("about.copy"),
                    false,
                    pal,
                )
                .on_click(cx.listener(move |v, e: &ClickEvent, _w, cx| {
                    // 报障时直接粘这一行:版本 + 构建 + 平台
                    let text = format!(
                        "{} {} ({build}), {}",
                        i18n::t("app.name"),
                        env!("CARGO_PKG_VERSION"),
                        std::env::consts::OS
                    );
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    v.show_toast(i18n::t("about.copied"), e.position(), cx);
                })),
            )
            .into_any_element();

        let license_control = host_btn(
            SharedString::from("about-license"),
            i18n::t("about.license.open"),
            false,
            pal,
        )
        .on_click(cx.listener(|_v, _e, _w, _cx| {
            let _ = open::that(format!("{REPO_URL}/blob/main/LICENSE"));
        }))
        .into_any_element();

        // 外链统一走系统默认程序(与日志内 URL 链接一致)
        let link_btn = |id: &'static str, url: String| -> AnyElement {
            host_btn(SharedString::from(id), i18n::t("common.open"), false, pal)
                .on_click(cx.listener(move |_v, _e, _w, _cx| {
                    let _ = open::that(&url);
                }))
                .into_any_element()
        };

        let update_control: AnyElement = match self.update_state.clone() {
            UpdateState::Idle => host_btn(
                SharedString::from("about-check"),
                i18n::t("about.update.action"),
                true,
                pal,
            )
            .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx)))
            .into_any_element(),
            UpdateState::Checking => div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("about.update.checking"))
                .into_any_element(),
            UpdateState::Latest(tag) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.success))
                        .child(i18n::tf("about.update.latest", &[("v", tag)])),
                )
                .child(
                    host_btn(
                        SharedString::from("about-recheck"),
                        i18n::t("about.update.retry"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx))),
                )
                .into_any_element(),
            UpdateState::Available(rel) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(theme::scaled(12.0)))
                        .text_color(theme::hex(pal.success))
                        .child(i18n::tf(
                            "about.update.available",
                            &[("v", rel.tag.clone())],
                        )),
                )
                .child(
                    host_btn(
                        SharedString::from("about-download"),
                        i18n::t("about.update.open"),
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |_v, _e, _w, _cx| {
                        let _ = open::that(&rel.url);
                    })),
                )
                .into_any_element(),
            UpdateState::Failed(err) => div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .max_w(px(360.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(i18n::tf("about.update.failed", &[("e", err)])),
                )
                .child(
                    host_btn(
                        SharedString::from("about-retry"),
                        i18n::t("about.update.retry"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.check_update(cx))),
                )
                .into_any_element(),
        };

        // 行标题同时作为设置搜索的命中文本
        let row = |title: &'static str, desc: &'static str, control: AnyElement| {
            (
                title.to_string(),
                settings_row(pal, title, Some(desc.into()), control),
            )
        };
        let about_rows: Vec<(String, AnyElement)> = vec![
            row(
                i18n::t("about.memory"),
                i18n::t("about.memory.desc"),
                div()
                    .font_family(about_mono)
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child({
                        let data = self
                            .tabs
                            .iter()
                            .map(|t| t.store.heap_bytes())
                            .sum::<usize>() as u64;
                        match rss_bytes() {
                            // 平台读不出 RSS(Windows):只显示日志数据
                            0 => {
                                format!("{} {}", i18n::t("about.memory.data"), format_memory(data))
                            }
                            rss => format!(
                                "{} · {} {}",
                                format_memory(rss),
                                i18n::t("about.memory.data"),
                                format_memory(data)
                            ),
                        }
                    })
                    .into_any_element(),
            ),
            row(
                i18n::t("about.license"),
                i18n::t("about.license.desc"),
                license_control,
            ),
        ];
        let link_rows: Vec<(String, AnyElement)> = vec![
            row(
                i18n::t("about.repo"),
                i18n::t("about.repo.desc"),
                link_btn("about-link-repo", REPO_URL.to_string()),
            ),
            row(
                i18n::t("about.issues"),
                i18n::t("about.issues.desc"),
                link_btn("about-link-issues", format!("{REPO_URL}/issues")),
            ),
            row(
                i18n::t("about.changelog"),
                i18n::t("about.changelog.desc"),
                link_btn(
                    "about-link-changelog",
                    format!("{REPO_URL}/blob/main/CHANGELOG.md"),
                ),
            ),
        ];

        // GitHub 图标入口:项目链接分组右上角(ionicons logo-github 单色化)
        let github_action = Some(
            panel_icon_btn(
                "about-github",
                "icons/github.svg",
                SharedString::from(i18n::t("about.repo.tip")),
                pal,
            )
            .on_click(cx.listener(|_v, _e, _w, _cx| {
                let _ = open::that(REPO_URL);
            }))
            .into_any_element(),
        );

        // 开源组件:只列直接依赖,版本号与传递依赖见 THIRD_PARTY_LICENSES.md
        const OSS: &[(&str, &str)] = &[
            ("gpui-kit / GPUI", "Apache-2.0"),
            ("ssh2 / libssh2", "MIT OR Apache-2.0 · BSD-3-Clause"),
            ("reqwest / rustls", "MIT OR Apache-2.0 · Apache-2.0 OR ISC"),
            ("keyring", "MIT OR Apache-2.0"),
            ("ropey", "MIT OR Apache-2.0"),
            ("regex", "MIT OR Apache-2.0"),
            ("serde / serde_json", "MIT OR Apache-2.0"),
            ("chrono", "MIT OR Apache-2.0"),
            ("sha2 / base64", "MIT OR Apache-2.0"),
            ("crossbeam-channel", "MIT OR Apache-2.0"),
            ("dirs / open / anyhow", "MIT OR Apache-2.0 · MIT"),
            ("toml", "MIT OR Apache-2.0"),
            ("Ionicons 5.0.0", "MIT"),
        ];
        let mut oss_rows: Vec<(String, AnyElement)> = OSS
            .iter()
            .map(|(name, lic)| {
                (
                    (*name).to_string(),
                    settings_row(pal, *name, Some((*lic).into()), div().into_any_element()),
                )
            })
            .collect();
        oss_rows.push(row(
            i18n::t("about.oss.full"),
            i18n::t("about.oss.full.desc"),
            host_btn(
                SharedString::from("about-oss"),
                i18n::t("common.open"),
                false,
                pal,
            )
            .on_click(cx.listener(|_v, _e, _w, _cx| {
                let _ = open::that(format!("{REPO_URL}/blob/main/THIRD_PARTY_LICENSES.md"));
            }))
            .into_any_element(),
        ));
        // —— 命令查找目录:本机命令解析的第一层(优先于进程 PATH 与登录 shell PATH) ——
        let mut path_rows: Vec<(String, AnyElement)> = Vec::new();
        if settings.command_path_dirs.is_empty() {
            path_rows.push((
                i18n::t("settings.command_paths.empty").to_string(),
                settings_row(
                    pal,
                    i18n::t("settings.command_paths.empty"),
                    Some(i18n::t("settings.command_paths.desc").into()),
                    host_btn(
                        SharedString::from("cmd-path-add"),
                        i18n::t("settings.command_paths.add"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.command_path_add(cx)))
                    .into_any_element(),
                ),
            ));
        } else {
            for (i, dir) in settings.command_path_dirs.iter().enumerate() {
                let control = panel_icon_btn(
                    SharedString::from(format!("cmd-path-del-{i}")),
                    "icons/delete.svg",
                    SharedString::from(i18n::t("settings.command_paths.remove")),
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, cx| v.command_path_remove(i, cx)))
                .into_any_element();
                path_rows.push((dir.clone(), settings_row(pal, dir.as_str(), None, control)));
            }
            path_rows.push((
                i18n::t("settings.command_paths.add").to_string(),
                settings_row(
                    pal,
                    i18n::t("settings.command_paths.add"),
                    Some(i18n::t("settings.command_paths.desc").into()),
                    host_btn(
                        SharedString::from("cmd-path-add"),
                        i18n::t("settings.command_paths.add"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.command_path_add(cx)))
                    .into_any_element(),
                ),
            ));
        }

        // —— CSV/TSV 显示参数:只作新文档默认值,不影响已打开文档与日志视图 ——
        let mut csv_cfg: Vec<(String, AnyElement)> = Vec::new();
        {
            // 分隔符:auto 表示按内容探测
            let cur_delim = csv::Delimiter::parse(&settings.csv.delimiter);
            let mut delim_row = div().flex().items_center().gap(px(6.0));
            let mut opts: Vec<(&'static str, &'static str, bool)> = vec![(
                "csv-delim-auto",
                i18n::t("csv.delimiter.auto"),
                cur_delim.is_none(),
            )];
            for d in csv::Delimiter::ALL {
                opts.push((
                    match d {
                        csv::Delimiter::Comma => "csv-delim-comma",
                        csv::Delimiter::Tab => "csv-delim-tab",
                        csv::Delimiter::Semicolon => "csv-delim-semicolon",
                        csv::Delimiter::Pipe => "csv-delim-pipe",
                    },
                    d.label(),
                    cur_delim == Some(d),
                ));
            }
            for (id, label, active) in opts {
                let key = if id == "csv-delim-auto" {
                    "auto".to_string()
                } else {
                    label.to_string()
                };
                delim_row = delim_row.child(
                    host_btn(SharedString::from(id), label, active, pal).on_click(cx.listener(
                        move |v, _e, _w, cx| {
                            v.set_csv_delimiter(&key, cx);
                        },
                    )),
                );
            }
            csv_cfg.push((
                "默认分隔符 逗号 制表符 分号 竖线 csv delimiter".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.delimiter"),
                    Some(i18n::t("settings.csv.delimiter.desc").into()),
                    delim_row.into_any_element(),
                ),
            ));
            // 表头策略
            let cur_hdr = csv::HeaderMode::parse(&settings.csv.header);
            let mut hdr_row = div().flex().items_center().gap(px(6.0));
            for (id, label, mode) in [
                (
                    "csv-hdr-auto",
                    i18n::t("csv.header.auto"),
                    csv::HeaderMode::Auto,
                ),
                (
                    "csv-hdr-always",
                    i18n::t("csv.header.always"),
                    csv::HeaderMode::Always,
                ),
                (
                    "csv-hdr-never",
                    i18n::t("csv.header.never"),
                    csv::HeaderMode::Never,
                ),
            ] {
                let key = mode.key().to_string();
                hdr_row = hdr_row.child(
                    host_btn(SharedString::from(id), label, cur_hdr == mode, pal).on_click(
                        cx.listener(move |v, _e, _w, cx| {
                            v.set_csv_header(&key, cx);
                        }),
                    ),
                );
            }
            csv_cfg.push((
                "默认表头 首行 总是 从不 csv header".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.header"),
                    Some(i18n::t("settings.csv.header.desc").into()),
                    hdr_row.into_any_element(),
                ),
            ));
            csv_cfg.push((
                "表格字号 字体 csv font".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.font"),
                    Some(i18n::t("settings.csv.font.desc").into()),
                    num_input(&csv_font_e, 100.0, "pt", pal),
                ),
            ));
            csv_cfg.push((
                "单元格自动换行 换行 csv wrap".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.wrap"),
                    Some(i18n::t("settings.csv.wrap.desc").into()),
                    switch_el("csv-set-wrap", settings.csv.wrap, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_csv_wrap(cx)))
                        .into_any_element(),
                ),
            ));
            csv_cfg.push((
                "显示行号列 行号 csv row numbers".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.row_numbers"),
                    Some(i18n::t("settings.csv.row_numbers.desc").into()),
                    switch_el("csv-set-rownum", settings.csv.show_row_numbers, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| v.toggle_csv_row_numbers(cx)))
                        .into_any_element(),
                ),
            ));
            csv_cfg.push((
                "行数上限 max rows csv 截断".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.max_rows"),
                    Some(i18n::t("settings.csv.max_rows.desc").into()),
                    num_input(&csv_rows_e, 154.0, i18n::t("unit.lines"), pal),
                ),
            ));
            csv_cfg.push((
                "字节上限 max mb csv 截断".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.max_mb"),
                    Some(i18n::t("settings.csv.max_mb.desc").into()),
                    num_input(&csv_mb_e, 134.0, "MB", pal),
                ),
            ));
            csv_cfg.push((
                "恢复默认 csv 重置".into(),
                settings_row(
                    pal,
                    i18n::t("settings.csv.reset"),
                    Some(i18n::t("settings.csv.reset.desc").into()),
                    host_btn(
                        SharedString::from("csv-set-reset"),
                        i18n::t("settings.csv.reset"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.reset_csv_settings(w, cx)))
                    .into_any_element(),
                ),
            ));
        }

        // —— 分组数据:按分类/分组组织,搜索时跨分类过滤 ——
        type SettingsGroup = (
            usize,
            &'static str,
            Vec<(String, AnyElement)>,
            Option<AnyElement>,
        );
        let groups_all: Vec<SettingsGroup> = vec![
            (0, i18n::t("settings.group.interface"), appearance, None),
            (0, i18n::t("settings.group.typography"), typography, None),
            (0, i18n::t("settings.group.colors"), color_rows, None),
            // CSV/TSV 作为「外观与显示」的最后一个子项(独立卡片),不再单独占一页
            (0, i18n::t("settings.group.csv"), csv_cfg, None),
            (1, i18n::t("settings.group.loading"), load, None),
            (1, i18n::t("settings.group.memory"), memory, None),
            (2, i18n::t("settings.group.analysis"), cfg_entries, None),
            (4, i18n::t("settings.group.command_paths"), path_rows, None),
            (
                5,
                i18n::t("settings.group.ssh_hosts"),
                host_entries,
                host_actions,
            ),
            (
                5,
                i18n::t("settings.group.url_creds"),
                url_cred_entries,
                None,
            ),
            (5, i18n::t("menu.recent"), recents_cfg, None),
            (
                6,
                i18n::t("settings.group.keyboard"),
                shortcut_entries,
                None,
            ),
            (7, i18n::t("about.group.app"), about_rows, None),
            (7, i18n::t("about.group.links"), link_rows, github_action),
            (7, i18n::t("about.group.oss"), oss_rows, None),
        ];
        let page_titles = [
            i18n::t("settings.group.appearance"),
            i18n::t("settings.group.logging"),
            i18n::t("settings.group.analysis"),
            i18n::t("settings.group.timestamps"),
            i18n::t("settings.group.presets"),
            i18n::t("common.connect"),
            i18n::t("settings.group.shortcuts"),
            i18n::t("settings.group.about"),
        ];
        let page_descs = [
            i18n::t("settings.section.appearance.desc"),
            i18n::t("settings.section.logging.desc"),
            i18n::t("settings.section.analysis.desc"),
            i18n::t("settings.section.timestamps.desc"),
            i18n::t("settings.section.presets.desc"),
            i18n::t("settings.section.connections.desc"),
            i18n::t("settings.section.shortcuts.desc"),
            i18n::t("settings.section.about.desc"),
        ];

        // —— 按分类聚合卡片:瀑布流里 9 个分类顺序堆叠,每个分类是一组连续卡片 ——
        // 非搜索态保留全部分类;搜索态同样全部分类参与(命中的卡片才保留),导航高亮首个命中分类
        let mut matched = 0usize;
        // 每个分类的卡片(含大标题在外层拼装),按 SETTINGS_PAGE_COUNT 对齐
        let mut section_cards: Vec<Vec<AnyElement>> =
            (0..SETTINGS_PAGE_COUNT).map(|_| Vec::new()).collect();
        let mut first_hit_section: Option<usize> = None;
        for (gi, (page, group_title, entries, action)) in groups_all.into_iter().enumerate() {
            let mut rows: Vec<AnyElement> = Vec::new();
            for (text, el) in entries {
                if setting_hit(&query, &[&text]) {
                    matched += 1;
                    rows.push(el);
                }
            }
            if rows.is_empty() {
                continue;
            }
            if first_hit_section.is_none() {
                first_hit_section = Some(page);
            }
            let title = if searching {
                format!("{} · {}", page_titles[page], group_title)
            } else {
                group_title.to_string()
            };
            section_cards[page].push(settings_group(
                SharedString::from(format!("set-group-{gi}")),
                title,
                action,
                rows,
                pal,
            ));
        }

        // —— 命令预设:图形化编辑(名称 / argv / 执行方式;字段与取值命令等高级项仍在 settings.json) ——
        let presets = settings.command_presets.clone();
        let preset_edit_sel = d.preset_edit;
        let (p_err, p_notice) = (d.p_err.clone(), d.p_notice.clone());
        let (pn_e, pa_e) = (d.p_name.clone(), d.p_argv.clone());
        let (p_local, p_ssh) = (d.p_local, d.p_ssh);
        let mut preset_rows: Vec<AnyElement> = Vec::new();
        if presets.is_empty() {
            preset_rows.push(
                div()
                    .px(px(16.0))
                    .py(px(12.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("presets.empty"))
                    .into_any_element(),
            );
        }
        for (i, p) in presets.iter().enumerate() {
            let scope = match (p.local, p.ssh) {
                (true, true) => i18n::t("presets.scope.both"),
                (true, false) => i18n::t("presets.scope.local"),
                (false, true) => i18n::t("presets.scope.ssh"),
                (false, false) => i18n::t("presets.scope.none"),
            };
            let scope = if p.disabled {
                format!("{scope} · {}", i18n::t("presets.disabled_tag"))
            } else {
                scope.to_string()
            };
            let title = if p.builtin {
                format!("{}  ·  {}", i18n::td(&p.name), i18n::t("presets.builtin"))
            } else {
                i18n::td(&p.name).to_string()
            };
            // 收藏项在选择器置顶,这里同样用 ★ 标记
            let title = if p.favorite {
                format!("★ {title}")
            } else {
                title
            };
            let mut row = div()
                .flex()
                // 顶部对齐:内置预设的标签区可能有两排,居中对齐会让左侧信息浮到中间
                .items_start()
                .gap(px(10.0))
                .px(px(16.0))
                .py(px(9.0))
                .border_b_1()
                .border_color(theme::hex(pal.split))
                .child(
                    div()
                        // 表格第一列(预设命令):固定宽度,各行左对齐成列
                        .w(px(PRESET_COL1_W))
                        .flex_shrink(0.0)
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(theme::scaled(12.5)))
                                .text_color(if p.disabled {
                                    theme::hex(pal.text3)
                                } else {
                                    theme::hex(pal.text1)
                                })
                                .child(title),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(theme::scaled(11.0)))
                                .text_color(theme::hex(pal.text3))
                                .child(format!("{} · {}", scope, crate::command::display(&p.argv))),
                        ),
                );
            // 内置预设的「默认显示列」:属用户偏好(argv/字段仍只读),放在收藏/禁用之前。
            // 以胶囊标签呈现——选中=主色实心底 + 白字,未选=浅灰底 + 次要字色(不用勾,
            // 靠底色深浅区分);文字水平居中,宽度按内容自适应。
            if p.builtin {
                let preset_id = p.id.clone();
                let mut col_tags = div().flex().flex_wrap().gap(px(6.0));
                for c in self.settings.column_configs.iter() {
                    let cid = c.id.clone();
                    let name = i18n::td(&c.name);
                    let on = p.column_config_ids.iter().any(|x| x == &cid);
                    col_tags = col_tags.child(
                        div()
                            .id(SharedString::from(format!("pbcol-{i}-{cid}")))
                            .cursor(CursorStyle::PointingHand)
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            // 单个 tag 就是一行文字:高度由内容 + 竖向内边距决定,不额外加高
                            .py(px(4.0))
                            .px(px(12.0))
                            .rounded_full()
                            .bg(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.fill)
                            })
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(if on { pal.on_primary } else { pal.text2 }))
                            .child(name)
                            .tooltip(|window, cx| {
                                gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                                    div()
                                        .max_w(px(300.0))
                                        .text_size(px(theme::scaled(11.0)))
                                        .child(i18n::t("presets.builtin.cols.tip"))
                                })
                                .build(window, cx)
                            })
                            .on_click(cx.listener({
                                let preset_id = preset_id.clone();
                                let cid = cid.clone();
                                move |v, _e, _w, cx| {
                                    v.preset_builtin_toggle_column(&preset_id, &cid, cx)
                                }
                            }))
                            .into_any_element(),
                    );
                }
                row = row.child(
                    div()
                        // 表格第二列(默认显示列):占满剩余宽度,标签整除排布;
                        // 列多时按可用宽度换行,最多两排,超出则区内滚动。
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("pbcols-{i}")))
                                .w_full()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.0))
                                .max_h(px(theme::scaled(56.0)))
                                .overflow_y_scroll()
                                .child(col_tags),
                        ),
                );
            }
            // 自定义预设没有标签区:补一个弹性空档,与内置预设的第二列对齐
            if !p.builtin {
                row = row.child(div().flex_1().min_w(px(0.0)));
            }
            // 表格第三列(操作):固定宽度,按钮右对齐成列
            let mut actions = div()
                .w(px(PRESET_ACT_W))
                .flex_shrink(0.0)
                .flex()
                .items_center()
                .justify_end()
                .gap(px(2.0));
            // 收藏/禁用开关(选择器排序与可见性由此驱动),含义由 tooltip 说明
            actions = actions
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-fav-{i}")),
                        "icons/star.svg",
                        SharedString::from(if p.favorite {
                            i18n::t("presets.unfavorite")
                        } else {
                            i18n::t("presets.favorite")
                        }),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        let Some(id) = v.settings.command_presets.get(i).map(|p| p.id.clone())
                        else {
                            return;
                        };
                        v.preset_toggle_favorite(&id, cx);
                    })),
                )
                .child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-disable-{i}")),
                        "icons/eye-off.svg",
                        SharedString::from(if p.disabled {
                            i18n::t("presets.enable")
                        } else {
                            i18n::t("presets.disable")
                        }),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        let Some(id) = v.settings.command_presets.get(i).map(|p| p.id.clone())
                        else {
                            return;
                        };
                        v.preset_toggle_disabled(&id, cx);
                    })),
                );
            // 行内动作统一用 Ionicons 图标按钮(与其它设置页一致),含义由 tooltip 说明
            if p.builtin {
                actions = actions.child(
                    panel_icon_btn(
                        SharedString::from(format!("preset-copy-{i}")),
                        "icons/copy.svg",
                        SharedString::from(i18n::t("presets.duplicate")),
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.preset_duplicate(i, w, cx))),
                );
            } else {
                actions = actions
                    .child(
                        panel_icon_btn(
                            SharedString::from(format!("preset-edit-{i}")),
                            "icons/edit.svg",
                            SharedString::from(i18n::t("presets.edit")),
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, w, cx| v.preset_begin_edit(i, w, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            SharedString::from(format!("preset-del-{i}")),
                            "icons/delete.svg",
                            SharedString::from(i18n::t("presets.delete")),
                            pal,
                        )
                        .on_click(cx.listener(move |v, _e, _w, cx| v.preset_delete(i, cx))),
                    );
            }
            row = row.child(actions);
            preset_rows.push(row.into_any_element());
        }
        // —— 字段定义 / 取值命令 / 级别配置的编辑行 ——
        let mut field_rows: Vec<AnyElement> = Vec::new();
        let mut resolve_rows: Vec<AnyElement> = Vec::new();
        let mut cfg_chips: Vec<AnyElement> = Vec::new();
        let p_cols: Vec<String> = d.p_cols.clone();
        let p_maps: Vec<PresetMapEdit> = d.p_maps.clone();
        if preset_edit_sel.is_some() {
            // 外层 d 即 settings_panel,不再重复借用
            {
                for (fi, f) in d.p_fields.iter().enumerate() {
                    field_rows.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(text_input(&f.key, 72.0))
                                    .child(text_input(&f.label, 100.0))
                                    .child(text_input(&f.default, 100.0))
                                    .child(text_input(&f.placeholder, 100.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-opt-{fi}")),
                                            f.optional,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_optional(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        panel_icon_btn(
                                            SharedString::from(format!("pf-del-{fi}")),
                                            "icons/delete.svg",
                                            SharedString::from(i18n::t("common.delete")),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_remove(fi, cx)
                                            }),
                                        ),
                                    ),
                            )
                            // 候选命令:打开字段时执行它列出可选值(一行一个参数);前缀用来剥掉工具自带的行首标记
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .w(px(52.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.suggest")),
                                    )
                                    .child(
                                        div()
                                            .w(px(220.0))
                                            .child(Textarea::new(&f.suggest_argv).small().w_full()),
                                    )
                                    .child(
                                        div()
                                            .w(px(28.0))
                                            .flex_shrink_0()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.prefix")),
                                    )
                                    .child(text_input(&f.strip_prefix, 56.0))
                                    .child(
                                        switch_el(
                                            SharedString::from(format!("pf-multi-{fi}")),
                                            f.multi,
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(move |v, _e, _w, cx| {
                                                v.preset_field_toggle_multi(fi, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::scaled(11.0)))
                                            .text_color(theme::hex(pal.text3))
                                            .child(i18n::t("presets.fields.multi")),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                for (ri, r) in d.p_resolve.iter().enumerate() {
                    resolve_rows.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(text_input(&r.key, 72.0))
                            .child(
                                div()
                                    .w(px(300.0))
                                    .child(Textarea::new(&r.argv).small().w_full())
                                    .into_any_element(),
                            )
                            .child(
                                panel_icon_btn(
                                    SharedString::from(format!("prm-del-{ri}")),
                                    "icons/delete.svg",
                                    SharedString::from(i18n::t("common.delete")),
                                    pal,
                                )
                                .on_click(
                                    cx.listener(move |v, _e, _w, cx| {
                                        v.preset_resolve_remove(ri, cx)
                                    }),
                                ),
                            )
                            .into_any_element(),
                    );
                }
            }
            let sel = d.p_level_cfg.clone();
            let mut items: Vec<(Option<String>, String)> =
                vec![(None, i18n::t("presets.level_cfg.none").to_string())];
            for c in &self.settings.configs {
                items.push((Some(c.id.clone()), c.name.clone()));
            }
            for (ci, (id, name)) in items.into_iter().enumerate() {
                let on = sel == id;
                let pick = id.clone();
                cfg_chips.push(
                    div()
                        .id(SharedString::from(format!("pcfg-{ci}")))
                        .cursor(CursorStyle::PointingHand)
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(if on {
                            theme::hexa(pal.primary, 0.12)
                        } else {
                            theme::hex(pal.fill)
                        })
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(if on { pal.primary } else { pal.text2 }))
                        .child(SharedString::from(name))
                        .on_click(cx.listener(move |v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_level_cfg = pick.clone();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        // 编辑卡与列表块分开渲染:两块各自限高、各自滚动
        let mut preset_editor: Option<AnyElement> = None;
        if let Some(ed) = preset_edit_sel {
            let mut ed_box = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .py(px(6.0))
                .child(settings_row(
                    pal,
                    i18n::t("presets.name"),
                    None,
                    text_input(&pn_e, 220.0),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.argv"),
                    Some(i18n::t("presets.argv.desc").into()),
                    div()
                        .w(px(360.0))
                        .child(Textarea::new(&pa_e).small().w_full())
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.local"),
                    None,
                    switch_el("preset-local", p_local, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_local = !d.p_local;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.ssh"),
                    None,
                    switch_el("preset-ssh", p_ssh, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            if let Some(d) = v.settings_panel.as_mut() {
                                d.p_ssh = !d.p_ssh;
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.fields"),
                    Some(i18n::t("presets.fields.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(field_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-field-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.fields.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_field_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.resolve"),
                    Some(i18n::t("presets.resolve.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(resolve_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-resolve-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.resolve.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_resolve_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.level_cfg"),
                    Some(i18n::t("presets.level_cfg.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(cfg_chips)
                        .into_any_element(),
                ));

            // —— 扩展列引用 + 字典映射命令 ——
            let mut col_rows: Vec<AnyElement> = Vec::new();
            for (i, c) in self.settings.column_configs.iter().enumerate() {
                let id = c.id.clone();
                let col_name = i18n::td(&c.name);
                let on = p_cols.iter().any(|x| x == &id);
                col_rows.push(
                    div()
                        .id(SharedString::from(format!("pcol-{i}")))
                        .cursor(CursorStyle::PointingHand)
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(if on {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.border)
                        })
                        .bg(if on {
                            theme::hexa(pal.primary, 0.10)
                        } else {
                            gpui_kit::transparent_black()
                        })
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(if on {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.text2)
                        })
                        .child(if on { "✓ " } else { "" })
                        .child(col_name.clone())
                        .tooltip(move |window, cx| {
                            let name = col_name.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(300.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(i18n::tf(
                                        "presets.columns.tip",
                                        &[("name", name.clone())],
                                    ))
                            })
                            .build(window, cx)
                        })
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |v, _e, _w, cx| v.preset_toggle_column(&id, cx)
                        }))
                        .into_any_element(),
                );
            }
            let mut map_rows: Vec<AnyElement> = Vec::new();
            let col_options: Vec<String> = self
                .settings
                .column_configs
                .iter()
                .map(|c| c.id.clone())
                .collect();
            for (mi, m) in p_maps.iter().enumerate() {
                let mut chips = div().flex().flex_wrap().gap(px(4.0));
                for cid in &col_options {
                    let name = self
                        .settings
                        .column_configs
                        .iter()
                        .find(|c| c.id == *cid)
                        .map(|c| i18n::td(&c.name))
                        .unwrap_or_else(|| cid.clone());
                    let on = &m.key == cid;
                    chips = chips.child(
                        div()
                            .id(SharedString::from(format!("pmap-key-{mi}-{cid}")))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(if on {
                                theme::hexa(pal.primary, 0.12)
                            } else {
                                theme::hex(pal.fill)
                            })
                            .text_size(px(theme::scaled(10.5)))
                            .text_color(if on {
                                theme::hex(pal.primary)
                            } else {
                                theme::hex(pal.text3)
                            })
                            .child(name)
                            .on_click(cx.listener({
                                let cid = cid.clone();
                                move |v, _e, _w, _cx| {
                                    if let Some(d) = v.settings_panel.as_mut() {
                                        if let Some(m) = d.p_maps.get_mut(mi) {
                                            m.key = cid.clone();
                                        }
                                    }
                                    _cx.notify();
                                }
                            })),
                    );
                }
                map_rows.push(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .w_full()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .w(px(150.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(theme::scaled(10.5)))
                                        .text_color(theme::hex(pal.text3))
                                        .child(i18n::t("presets.map.target")),
                                )
                                .child(chips),
                        )
                        .child(Textarea::new(&m.argv).small().w(px(280.0)))
                        .child(
                            panel_icon_btn(
                                SharedString::from(format!("pmap-del-{mi}")),
                                "icons/delete.svg",
                                SharedString::from(i18n::t("presets.map.del")),
                                pal,
                            )
                            .on_click(
                                cx.listener(move |v, _e, _w, cx| v.preset_map_remove(mi, cx)),
                            ),
                        )
                        .into_any_element(),
                );
            }
            ed_box = ed_box
                .child(settings_row(
                    pal,
                    i18n::t("presets.columns"),
                    Some(i18n::t("presets.columns.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(col_rows)
                        .into_any_element(),
                ))
                .child(settings_row(
                    pal,
                    i18n::t("presets.map"),
                    Some(i18n::t("presets.map.desc").into()),
                    div()
                        .w(px(520.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .children(map_rows)
                        .child(
                            div().flex().justify_end().child(
                                panel_icon_btn(
                                    "preset-map-add",
                                    "icons/config-new.svg",
                                    SharedString::from(i18n::t("presets.map.add")),
                                    pal,
                                )
                                .on_click(cx.listener(|v, _e, w, cx| v.preset_map_add(w, cx))),
                            ),
                        )
                        .into_any_element(),
                ));
            if let Some(e) = p_err {
                ed_box = ed_box.child(
                    div()
                        .px(px(16.0))
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.error))
                        .child(e),
                );
            }
            // 编辑卡:标题栏右侧收「保存 / 取消」图标,内容区限高后内部滚动
            preset_editor = Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_bar))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .px(px(16.0))
                            .py(px(8.0))
                            .border_b_1()
                            .border_color(theme::hex(pal.split))
                            .bg(theme::hex(pal.fill))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(theme::scaled(11.5)))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme::hex(pal.text2))
                                    .child(if ed == PresetEdit::New {
                                        i18n::t("presets.editing_new")
                                    } else {
                                        i18n::t("presets.editing")
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(2.0))
                                    .child(
                                        panel_icon_btn(
                                            "preset-save",
                                            "icons/save.svg",
                                            SharedString::from(i18n::t("common.save")),
                                            pal,
                                        )
                                        .on_click(cx.listener(|v, _e, _w, cx| v.preset_save(cx))),
                                    )
                                    .child(
                                        panel_icon_btn(
                                            "preset-cancel",
                                            "icons/close.svg",
                                            SharedString::from(i18n::t("common.cancel")),
                                            pal,
                                        )
                                        .on_click(
                                            cx.listener(|v, _e, _w, cx| v.preset_edit_cancel(cx)),
                                        ),
                                    ),
                            ),
                    )
                    // 编辑卡:内容随页面瀑布流滚动,不再块内限高
                    .child(ed_box)
                    .into_any_element(),
            );
        }
        let mut preset_page = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text2))
                            .child(i18n::t("presets.hint")),
                    )
                    .child(
                        panel_icon_btn(
                            "preset-add",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("presets.add")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, w, cx| v.preset_begin_new(w, cx))),
                    ),
            )
            // 列表块:随内容自然撑开,由页面瀑布流统一滚动
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_bar))
                    .overflow_hidden()
                    .child(
                        // 表头:三列各出现一次(预设命令 | 默认显示列 | 操作),不再逐行重复
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .px(px(16.0))
                            .py(px(7.0))
                            .border_b_1()
                            .border_color(theme::hex(pal.split))
                            .bg(theme::hex(pal.fill))
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(
                                div()
                                    .w(px(PRESET_COL1_W))
                                    .flex_shrink(0.0)
                                    .child(i18n::t("presets.table.cmd")),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(i18n::t("presets.table.cols")),
                            )
                            .child(
                                div()
                                    .w(px(PRESET_ACT_W))
                                    .flex_shrink(0.0)
                                    .text_right()
                                    .child(i18n::t("presets.table.actions")),
                            ),
                    )
                    .child(div().flex().flex_col().children(preset_rows)),
            );
        if let Some(editor) = preset_editor {
            preset_page = preset_page.child(editor);
        }
        if let Some(n) = p_notice {
            preset_page = preset_page.child(
                div()
                    .px(px(2.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(n),
            );
        }
        // 预设页内容并入分类 4;其余分类卡片已在 section_cards 里备好
        section_cards[4].splice(0..0, [preset_page.into_any_element()]);
        // 分类 2(分析配置)额外带上扩展列编辑器;分类 3 放时间格式页
        section_cards[2].push(columns_editor);
        section_cards[3].splice(0..0, [ts_page]);
        // 分类 2 的主体(左列表 + 右规则编辑)已由 config_page 产出,插到最前
        section_cards[2].insert(0, config_page);

        // —— 单页瀑布流:8 个分类顺序堆叠,唯一滚动区;记录每个分类的顶层子项下标 ——
        // absolute + inset_0 让滚动容器直接取父容器(body)的已确定尺寸。
        // 不能用 flex_1:flex item 的 flex-basis 为 auto 时按内容高度计算,会把滚动容器
        // 撑成内容高度(max_offset=0),滚轮被 clamp 回 0(祖先加 overflow_hidden 也救不回)。
        let mut page = div()
            .id("settings-scroll")
            .track_scroll(&d.page)
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(24.0))
            .py(px(16.0))
            .overflow_y_scroll();
        d.section_ix.clear();
        let mut child_ix = 0usize;
        let mut any_section = false;
        for (sec, cards) in section_cards.into_iter().enumerate() {
            if cards.is_empty() {
                // 搜索态下该分类无命中:占位下标,保证 section_ix 与分类号对齐
                d.section_ix.push(usize::MAX);
                continue;
            }
            any_section = true;
            d.section_ix.push(child_ix);
            child_ix += 1;
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    // 分类锚点:滚动到视野顶部时对齐到本分类标题
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(theme::scaled(16.0)))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(theme::hex(pal.text1))
                                    .child(page_titles[sec]),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::scaled(11.5)))
                                    .text_color(theme::hex(pal.text2))
                                    .child(page_descs[sec]),
                            ),
                    )
                    .children(cards),
            );
        }
        if !any_section {
            page = page.child(
                div()
                    .py(px(24.0))
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("settings.search.no_match")),
            );
        }
        // 点击导航后的跳转:渲染帧消费,滚到目标分类顶部
        if let Some(jump) = d.pending_jump.take() {
            if let Some(&ix) = d.section_ix.get(jump) {
                if ix != usize::MAX {
                    d.page.scroll_to_top_of_item(ix);
                }
            }
            d.active_section = jump;
            // 跳转生效前的滚动事件会读到旧偏移,先屏蔽一次高亮判定
            d.jump_guard = true;
        }
        // 搜索态:高亮并滚到首个命中分类(由结果驱动,不跟随滚动)
        if searching {
            let sec = first_hit_section.unwrap_or(0);
            d.active_section = sec;
            if first_hit_section.is_some() {
                if let Some(&ix) = d.section_ix.get(sec) {
                    if ix != usize::MAX {
                        d.page.scroll_to_top_of_item(ix);
                    }
                }
                d.jump_guard = true;
            }
        }
        // 滚动 → 高亮:滚动位置落在哪个分类区间就高亮哪个(搜索态由结果固定,不跟随)
        let sec_count = d.section_ix.clone();
        let page_scroll = d.page.clone();
        page = page.on_scroll(cx.listener(move |v, _ev, _w, cx| {
            let Some(d) = v.settings_panel.as_ref() else {
                return;
            };
            if d.jump_guard {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.jump_guard = false;
                }
                return;
            }
            // 搜索时高亮固定在首个命中分类,滚动只翻看结果
            if !d.search.read(cx).value().trim().is_empty() {
                return;
            }
            let cur = settings_section_at(&page_scroll, &sec_count);
            if cur != d.active_section {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.active_section = cur;
                }
                cx.notify();
            }
        }));
        // 页面级滚动条:滚动条作滚动元素的兄弟节点,不随内容滚走。
        // body 必须有 overflow_hidden:否则它的自动最小高度=page 的内容高度,page 会被撑满而不滚动
        let body: AnyElement = div()
            .flex_1()
            .min_h(px(0.0))
            .relative()
            .overflow_hidden()
            .child(page)
            .child(Scrollbar::vertical(&d.page))
            .into_any_element();

        // —— 页头 ——
        // 瀑布流里 8 个分类同页可见:页头固定为「设置」总标题,分类标题在滚动内容里
        let head_title = if searching {
            i18n::t("settings.search.results").to_string()
        } else {
            i18n::t("settings.title").to_string()
        };
        let head_desc = if searching {
            if matched == 0 {
                i18n::tf("settings.search.empty", &[("query", query.to_string())])
            } else {
                i18n::tnf(
                    matched as u64,
                    "settings.search.matches",
                    &[("n", matched.to_string()), ("query", query.to_string())],
                )
            }
        } else {
            i18n::t("settings.changes_live.desc").to_string()
        };
        let head_text = div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(theme::scaled(18.0)))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::hex(pal.text1))
                    .child(head_title),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(head_desc),
            );
        // 分析配置页的 4 个动作收进页头右上角:图标 + 悬停提示,不复用旧版文字按钮
        let cfg_actions: Option<AnyElement> = if d.active_section == 2 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "cfg-add",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("configs.new.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_config(window, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-import",
                            "icons/config-import.svg",
                            SharedString::from(i18n::t("configs.import_json.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _window, cx| v.import_configs(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-export",
                            "icons/config-export.svg",
                            SharedString::from(i18n::t("configs.export_json.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, _w, cx| v.export_configs(cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "cfg-reset",
                            "icons/config-restore.svg",
                            SharedString::from(i18n::t("configs.restore_builtin.tip")),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.reset_all_builtins(window, cx)),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        // 时间格式页的动作:新增配置 / 恢复所有内置默认(与分析配置一致)
        let ts_actions: Option<AnyElement> = if d.active_section == 3 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        panel_icon_btn(
                            "ts-new",
                            "icons/config-new.svg",
                            SharedString::from(i18n::t("ts.new.tip")),
                            pal,
                        )
                        .on_click(cx.listener(|v, _e, window, cx| v.add_ts_config(window, cx))),
                    )
                    .child(
                        panel_icon_btn(
                            "ts-reset-all",
                            "icons/config-restore.svg",
                            SharedString::from(i18n::t("ts.restore_builtin.tip")),
                            pal,
                        )
                        .on_click(
                            cx.listener(|v, _e, window, cx| v.reset_all_ts_builtins(window, cx)),
                        ),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };
        // 关于页(第 7 页,与 page_titles 顺序一致):版本号与更新检查都收进页头右侧
        let about_actions: Option<AnyElement> = if d.active_section == 7 && !searching {
            Some(
                div()
                    .flex_shrink_0()
                    .max_w(px(320.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(10.0))
                    .flex_wrap()
                    .child(ver_control)
                    .child(update_control)
                    .into_any_element(),
            )
        } else {
            None
        };
        let page_head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .px(px(24.0))
            .pt(px(18.0))
            .pb(px(10.0))
            .child(head_text)
            .children(cfg_actions)
            .children(ts_actions)
            .children(about_actions);

        // —— 左侧分类导航 ——
        let mut nav = div()
            .w(px(224.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(10.0))
            .bg(theme::hex(pal.bg_bar))
            .border_r_1()
            .border_color(theme::hex(pal.split))
            .child(
                div()
                    .w_full()
                    .pb(px(6.0))
                    .child(Input::new(&search_e).small().w_full()),
            );
        for (i, label) in [
            i18n::t("settings.group.appearance"),
            i18n::t("settings.group.logging"),
            i18n::t("settings.group.analysis"),
            i18n::t("settings.group.timestamps"),
            i18n::t("settings.group.presets"),
            i18n::t("common.connect"),
            i18n::t("settings.group.shortcuts"),
            i18n::t("settings.group.about"),
        ]
        .iter()
        .enumerate()
        {
            // 高亮当前视野所在分类(由滚动位置驱动);搜索态高亮首个命中分类
            let on = i == d.active_section;
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("set-nav-{i}")))
                    .cursor(CursorStyle::PointingHand)
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(5.0))
                    .bg(if on {
                        theme::hex(pal.fill)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .text_size(px(theme::scaled(12.5)))
                    .text_color(theme::hex(if on { pal.text1 } else { pal.text2 }))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(*label)
                    .on_click(
                        cx.listener(move |v, _e, window, cx| v.set_settings_tab(i, window, cx)),
                    ),
            );
        }
        nav = nav.child(div().flex_1()).child(
            div()
                .px(px(10.0))
                .pb(px(2.0))
                .text_size(px(theme::scaled(10.5)))
                .text_color(theme::hex(pal.text3))
                .child(if saved_recent {
                    i18n::t("settings.saved_auto")
                } else {
                    i18n::t("settings.changes_live")
                }),
        );

        // —— 顶部标题栏 ——
        let header = div()
            .flex()
            .items_center()
            .h(px(44.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(theme::hex(pal.split))
            .bg(theme::hex(pal.bg_bar))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(theme::scaled(14.0)))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::hex(pal.text1))
                            .child(i18n::t("settings.title")),
                    )
                    .child(
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.text3))
                            .child(i18n::t("settings.changes_live.desc")),
                    ),
            );

        div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            // overflow_hidden 是让 flex item 收缩到容器高度的前提:否则自动最小尺寸=内容尺寸,
            // 滚动的 page 会被撑到内容高度,max_offset 恒为 0,滚轮无效
            .overflow_hidden()
            .bg(theme::hex(pal.bg_layout))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .overflow_hidden()
                    .child(nav)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .overflow_hidden()
                            .child(page_head)
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    // ---- 检索联动 ----

    fn apply_search(&mut self, cx: &mut Context<Self>) {
        let text = self.search_input.read(cx).value().to_string();
        let ti = self.active;
        if let Some(t) = self.tabs.get_mut(ti) {
            if t.query != text {
                t.query = text;
                t.compile_search();
            }
        }
    }

    fn toggle_hidden(&mut self, idx: usize) {
        if let Some(t) = self.active_tab_mut() {
            if idx < LEVEL_COUNT {
                t.hidden[idx] = !t.hidden[idx];
                t.rebuild_view();
            }
        }
    }

    /// 配置多选下拉框:切换当前标签页的一项分析配置
    fn toggle_tab_config(&mut self, idx: usize) {
        let Some(cfg) = self.settings.configs.get(idx) else {
            return;
        };
        let id = cfg.id.clone();
        let configs = self.settings.configs.clone();
        let rev = self.settings_rev;
        let ti = self.active;
        if let Some(t) = self.tabs.get_mut(ti) {
            t.toggle_config(&configs, &id, rev, &mut self.engines);
        }
        self.rows_cache.invalidate();
    }

    /// 自动换行开关:只影响当前标签页
    fn toggle_tab_wrap(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            let on = !t.wrap;
            t.set_wrap(on);
        }
        self.rows_cache.invalidate();
    }

    fn open_config_menu(&mut self, x: f32, y: f32) {
        self.config_menu = Some((x, y));
    }

    fn close_config_menu(&mut self) {
        self.config_menu = None;
    }

    fn open_encoding_menu(&mut self, x: f32, y: f32) {
        self.encoding_menu = Some((x, y));
    }

    fn close_encoding_menu(&mut self) {
        self.encoding_menu = None;
    }

    /// 日期推算开关:立即生效(需重建各标签 Stamper 并重算已有行的时间)
    fn toggle_infer_dates(&mut self, cx: &mut Context<Self>) {
        self.settings.infer_dates = !self.settings.infer_dates;
        let allow = self.settings.infer_dates;
        // 各标签重建 Stamper(沿用现有锚点)并按新设置重算时间
        for tab in &mut self.tabs {
            tab.infer_dates = allow;
            tab.stamp = apply_infer_dates(tab.stamp.clone(), allow);
            if let Some(members) = &mut tab.timeline {
                for m in members.iter_mut() {
                    m.stamp = apply_infer_dates(m.stamp.clone(), allow);
                }
            }
        }
        let ts = self.engines.ts.clone();
        for tab in &mut self.tabs {
            tab.restamp(ts.clone());
        }
        self.rows_cache.invalidate();
        self.settings_apply(false, cx);
    }

    /// 默认表格视图(新标签页初始值):立即生效
    fn toggle_table_default(&mut self, cx: &mut Context<Self>) {
        self.settings.table_view = !self.settings.table_view;
        self.settings_apply(false, cx);
    }

    /// 默认自动换行(新标签页初始值):立即生效
    fn toggle_wrap_default(&mut self, cx: &mut Context<Self>) {
        self.settings.wrap = !self.settings.wrap;
        self.settings_apply(false, cx);
    }

    /// CSV 默认分隔符(仅作为新文档默认值):改设置不影响已打开文档
    fn set_csv_delimiter(&mut self, key: &str, cx: &mut Context<Self>) {
        self.settings.csv.delimiter = if csv::Delimiter::parse(key).is_some() {
            key.to_string()
        } else {
            "auto".to_string()
        };
        self.settings_apply(false, cx);
    }

    /// CSV 默认表头策略(仅作为新文档默认值)
    fn set_csv_header(&mut self, key: &str, cx: &mut Context<Self>) {
        self.settings.csv.header = csv::HeaderMode::parse(key).key().to_string();
        self.settings_apply(false, cx);
    }

    /// CSV 单元格自动换行(默认值,新文档生效)
    fn toggle_csv_wrap(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.wrap = !self.settings.csv.wrap;
        self.settings_apply(false, cx);
    }

    /// CSV 行号列(默认值,新文档生效)
    fn toggle_csv_row_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.show_row_numbers = !self.settings.csv.show_row_numbers;
        self.settings_apply(false, cx);
    }

    /// CSV 设置恢复默认,并同步回设置页输入框
    fn reset_csv_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.csv = crate::store::CsvSettings::default();
        if let Some(d) = self.settings_panel.as_ref() {
            let (f, r, m) = (
                d.csv_font_size.clone(),
                d.csv_max_rows.clone(),
                d.csv_max_mb.clone(),
            );
            let (fv, rv, mv) = (
                format_size(self.settings.csv.font_size),
                self.settings.csv.max_rows.to_string(),
                self.settings.csv.max_mb.to_string(),
            );
            f.update(cx, |s, cx| s.set_value(fv, window, cx));
            r.update(cx, |s, cx| s.set_value(rv, window, cx));
            m.update(cx, |s, cx| s.set_value(mv, window, cx));
        }
        self.settings_apply(false, cx);
    }

    /// 无级别行跟随上一条已知级别:立即重算可见行与计数口径
    fn toggle_follow_prev_level(&mut self, cx: &mut Context<Self>) {
        self.settings.follow_prev_level = !self.settings.follow_prev_level;
        self.settings_apply(false, cx);
    }

    /// 多行记录默认折叠(依赖跟随设置):只切换折叠组的初始状态,单组手动状态随之重置
    fn toggle_fold_multiline(&mut self, cx: &mut Context<Self>) {
        self.settings.fold_multiline = !self.settings.fold_multiline;
        self.settings_apply(false, cx);
    }

    /// 展开/收起一条多行记录(只由行首图标触发,行点击不受影响)
    fn toggle_fold(&mut self, start: u32, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        let expanded = !t.group_expanded(start);
        t.fold_state.insert(start, expanded);
        t.rebuild_rows();
        t.view_gen = t.view_gen.wrapping_add(1);
        self.rows_cache.invalidate();
        cx.notify();
    }

    fn set_filter_mode(&mut self, on: bool) {
        if let Some(t) = self.active_tab_mut() {
            if t.filter_mode != on {
                t.filter_mode = on;
                t.compile_search();
            }
        }
    }

    fn toggle_regex(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            t.regex = !t.regex;
            t.compile_search();
        }
    }

    fn toggle_case(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            t.case_sensitive = !t.case_sensitive;
            t.compile_search();
        }
    }

    // ---- worker 消息轮询 ----

    /// 在鼠标位置上方弹出一条短提示(约 1.2s 后自动消失,由 poll 清理)
    fn show_toast(
        &mut self,
        text: impl Into<String>,
        at: gpui_kit::Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(Toast {
            text: text.into(),
            at,
            until: Instant::now() + Duration::from_millis(1200),
        });
        cx.notify();
    }

    // ---- 更新检查 ----

    /// 启动一次版本检查:阻塞请求放到独立线程,不占用 UI 线程
    fn check_update(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.update_rx = Some(rx);
        self.update_state = UpdateState::Checking;
        std::thread::spawn(move || {
            // 接收端被丢弃时 send 会失败，忽略即可
            let _ = tx.send(fetch_latest_release());
        });
        cx.notify();
    }

    /// 标题栏图标发起检查:结果提示贴在图标左侧
    ///
    /// 提示的显隐与「关于」页互不影响:只有从这里发起才置位 `bar_update`;
    /// 若已有在途请求(例如刚从「关于」页点了检查),接管这次请求的展示。
    fn check_update_from_bar(&mut self, cx: &mut Context<Self>) {
        self.bar_update = Some(BarUpdate { until: None });
        self.check_update(cx);
    }

    /// 取回在途检查的结果(由 poll 每帧调用)
    fn drain_update(&mut self) {
        let Some(rx) = self.update_rx.as_ref() else {
            return;
        };
        let Ok(res) = rx.try_recv() else { return };
        self.update_rx = None;
        let cur = env!("CARGO_PKG_VERSION");
        self.update_state = match res {
            // 404(尚无发布/仓库未公开)与空标签都当作「没有更新」
            Ok(None) => UpdateState::Latest(cur.to_string()),
            Ok(Some(rel)) => {
                if version_newer(&rel.tag, cur) {
                    UpdateState::Available(rel)
                } else {
                    UpdateState::Latest(rel.tag)
                }
            }
            Err(e) => UpdateState::Failed(e),
        };
        if self.bar_update.is_some() {
            let until = bar_update_deadline(&self.update_state, Instant::now());
            self.bar_update = Some(BarUpdate { until });
        }
    }

    /// 时间线标签:排空各来源的消息,把新行按时间有序并入共享行存储
    ///
    /// 返回 `(新增行数, 是否需要全量重建派生视图)`。两种情况下行下标会整体位移,
    /// 不能沿用「只在尾部追加」的增量维护:迟到行插到中间,或某个源重载/被环形丢弃。
    fn drain_timeline(
        &mut self,
        ti: usize,
        host_prompts: &mut Vec<(u64, crate::session::HostKeyInfo)>,
        auth_prompts: &mut Vec<PendingAuth>,
    ) -> (usize, bool) {
        let tab = &mut self.tabs[ti];
        let Tab {
            timeline,
            engine,
            col_engine,
            store,
            dictionary: tab_dictionary,
            ..
        } = tab;
        let Some(members) = timeline.as_mut() else {
            return (0, false);
        };
        let mut grew = 0usize;
        let mut resync = false;
        for (k, member) in members.iter_mut().enumerate() {
            let src = k as u8;
            while let Ok(m) = member.msg_rx.try_recv() {
                match m {
                    Msg::Append {
                        data,
                        offset,
                        size,
                        at,
                    } => {
                        let dropped_before = store.dropped;
                        let len_before = store.len();
                        member.bytes = offset;
                        member.total = size;
                        member.err = None;
                        member.note = None;
                        member.done = false;
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, at, src);
                        if !block.is_empty() {
                            let pos = store.insert_block(block, spans);
                            if pos < len_before {
                                resync = true;
                            }
                        }
                        grew += store.len().saturating_sub(len_before);
                        if store.dropped != dropped_before {
                            resync = true;
                        }
                    }
                    Msg::Replace { data, offset, size } => {
                        member.stamp.reset(Some(member.anchor_ms));
                        member.prev_level = crate::level::NONE;
                        member.splitter.clear();
                        member.bytes = offset;
                        member.total = size;
                        member.loading = None;
                        member.err = None;
                        member.no_follow = false;
                        member.done = true;
                        // 该源的历史整体替换:先抽掉旧行,再按新内容并入
                        store.retain_src(src);
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, None, src);
                        if !block.is_empty() {
                            store.insert_block(block, spans);
                        }
                        resync = true;
                    }
                    Msg::Truncated { size } => {
                        member.total = size;
                        member.done = false;
                        store.insert_separator(i18n::t("banner.rotation"));
                        resync = true;
                    }
                    Msg::Partial { loaded, total } => member.loading = Some((loaded, total)),
                    Msg::Complete => member.loading = None,
                    Msg::NoFollow => {
                        member.no_follow = true;
                        member.done = true;
                    }
                    Msg::EncodingDetected { name } => member.encoding = name,
                    Msg::Map { key, pairs } => {
                        let dict = tab_dictionary.entry((src, key)).or_default();
                        dict.clear();
                        dict.extend(pairs);
                    }
                    Msg::Exited { code, retry_in } => {
                        let note = match (code, retry_in) {
                            (Some(c), Some(s)) => i18n::tf(
                                "command.retry.after_exit",
                                &[("code", c.to_string()), ("secs", s.to_string())],
                            ),
                            (Some(c), None) => {
                                i18n::tf("command.exited.code", &[("code", c.to_string())])
                            }
                            (None, Some(s)) => {
                                i18n::tf("command.retry.after_end", &[("secs", s.to_string())])
                            }
                            (None, None) => i18n::t("command.exited").to_string(),
                        };
                        let bad = code.is_some_and(|c| c != 0) || retry_in.is_some();
                        member.note = Some((note, bad));
                        member.done = true;
                    }
                    Msg::Error { msg, fatal } => {
                        member.err = Some(msg);
                        if fatal {
                            member.done = true;
                        }
                    }
                    Msg::HostKeyPrompt(info) => host_prompts.push((member.id, info)),
                    Msg::AuthPrompt(info, responder) => auth_prompts.push(PendingAuth {
                        tab: Some(member.id),
                        info,
                        responder,
                    }),
                }
            }
        }
        (grew, resync)
    }

    fn poll(&mut self) {
        // 版本检查结果:由独立线程取回,这里只做无阻塞读取
        self.drain_update();
        // 远程路径浏览:取回后台列举结果
        self.drain_ssh_browse();
        // 命令字段候选值:取回后台读取结果
        self.drain_suggest();
        // 短提示到期即清除(渲染侧用同一截止时间判断是否展示)
        if self
            .toast
            .as_ref()
            .is_some_and(|t| Instant::now() >= t.until)
        {
            self.toast = None;
        }
        // 标题栏更新提示:「已是最新」3 秒后隐藏
        if self
            .bar_update
            .as_ref()
            .and_then(|b| b.until)
            .is_some_and(|until| Instant::now() >= until)
        {
            self.bar_update = None;
        }

        // 分帧重判定:每个标签最多 RELEVEL_CHUNK 行,期间状态栏提示
        for tab in self.tabs.iter_mut() {
            let Some(next) = tab.relevel else { continue };
            let end =
                tab.store
                    .relevel_range(&tab.engine, &tab.col_engine, next, next + RELEVEL_CHUNK);
            if end >= tab.store.len() {
                tab.relevel = None;
                tab.rebuild_matched();
                tab.rebuild_view();
            } else {
                tab.relevel = Some(end);
            }
        }

        let mut active_grew = 0usize;
        // 本帧发现的认证失败(标签页索引, 错误):轮询结束后再弹表单,避免嵌套借用
        let mut auth_fail: Option<(usize, String)> = None;
        // 本帧收到的未知主机确认请求(TOFU)
        let mut host_prompts: Vec<(u64, crate::session::HostKeyInfo)> = Vec::new();
        // 本帧收到的键盘交互询问
        let mut auth_prompts: Vec<PendingAuth> = Vec::new();
        // 本帧活动标签的视图被重建(跳尾 Replace / 日志轮换),跟随中需要重新贴底
        let mut active_view_reset = false;
        // 本帧活动标签要求滚到顶部(加载全部)
        let mut active_scroll_top = false;
        for ti in 0..self.tabs.len() {
            let mut grew = 0usize;
            // 派生视图(匹配集/可见行/折叠组/行高)需要全量重建:时间线中间插入、
            // 源重载、环形丢弃都会让行下标位移
            let mut resync = false;
            if self.tabs[ti].timeline.is_some() {
                let (g, r) = self.drain_timeline(ti, &mut host_prompts, &mut auth_prompts);
                grew += g;
                resync = r;
            } else {
                while let Ok(m) = self.tabs[ti].msg_rx.try_recv() {
                    let tab = &mut self.tabs[ti];
                    match m {
                        Msg::Append {
                            data,
                            offset,
                            size,
                            at,
                        } => {
                            let dropped_before = tab.store.dropped;
                            tab.exit_note = None;
                            let len_before = tab.store.len();
                            tab.store.push_bytes(
                                &data,
                                &tab.engine,
                                &tab.col_engine,
                                at,
                                Some(&mut tab.stamp),
                                0,
                            );
                            tab.store.bytes_loaded = offset;
                            tab.store.set_total(size);
                            tab.err = None;
                            let new_total = tab.store.len();
                            grew += new_total.saturating_sub(len_before);
                            if tab.store.dropped != dropped_before {
                                // 环形丢弃后索引整体前移,全量重建(折叠组按旧下标失效)
                                resync = true;
                            } else {
                                tab.incremental_grow(len_before);
                            }
                        }
                        Msg::Replace { data, offset, size } => {
                            tab.stamp.reset(None);
                            tab.store.reset_with(
                                &data,
                                offset,
                                &tab.engine,
                                &tab.col_engine,
                                Some(&mut tab.stamp),
                            );
                            tab.store.set_total(size);
                            tab.err = None;
                            tab.pending_new = 0;
                            // 行下标整体更换,折叠组不再有对应位置
                            tab.fold_state.clear();
                            // 跳尾请求的响应:显示「已跳至末尾」banner;其他 Replace 清除旧 banner
                            if tab.pending_tail_banner {
                                tab.tail_banner = Some((offset, size));
                                tab.pending_tail_banner = false;
                                if ti == self.active {
                                    active_view_reset = true;
                                }
                            } else {
                                tab.tail_banner = None;
                            }
                            if tab.pending_scroll_top {
                                tab.pending_scroll_top = false;
                                if ti == self.active {
                                    active_scroll_top = true;
                                }
                            }
                            tab.rebuild_matched();
                            tab.rebuild_view();
                        }
                        Msg::Truncated { size } => {
                            tab.store.insert_separator(i18n::t("banner.rotation"));
                            tab.store.set_total(size);
                            tab.rebuild_matched();
                            tab.rebuild_view();
                            if ti == self.active {
                                active_view_reset = true;
                            }
                        }
                        Msg::Partial { loaded, total } => tab.loading = Some((loaded, total)),
                        Msg::Complete => tab.loading = None,
                        Msg::NoFollow => tab.no_follow = true,
                        Msg::EncodingDetected { name } => tab.encoding = name,
                        Msg::Map { key, pairs } => {
                            let dict = tab.dictionary.entry((0, key)).or_default();
                            dict.clear();
                            dict.extend(pairs);
                        }
                        Msg::Exited { code, retry_in } => {
                            let note = match (code, retry_in) {
                                (Some(c), Some(s)) => i18n::tf(
                                    "command.retry.after_exit",
                                    &[("code", c.to_string()), ("secs", s.to_string())],
                                ),
                                (Some(c), None) => {
                                    i18n::tf("command.exited.code", &[("code", c.to_string())])
                                }
                                (None, Some(s)) => {
                                    i18n::tf("command.retry.after_end", &[("secs", s.to_string())])
                                }
                                (None, None) => i18n::t("command.exited").to_string(),
                            };
                            let bad = code.is_some_and(|c| c != 0) || retry_in.is_some();
                            tab.exit_note = Some((note, bad));
                        }
                        Msg::Error { msg, fatal } => {
                            tab.err = Some(msg.clone());
                            if fatal {
                                tab.paused = true;
                                if is_auth_error(&msg) {
                                    auth_fail = Some((ti, msg));
                                }
                            }
                        }
                        Msg::HostKeyPrompt(info) => host_prompts.push((tab.id, info)),
                        Msg::AuthPrompt(info, responder) => auth_prompts.push(PendingAuth {
                            tab: Some(tab.id),
                            info,
                            responder,
                        }),
                    }
                }
            }
            let tab = &mut self.tabs[ti];
            if resync {
                // 行下标整体变化:折叠组/行高缓存/游标/选区不再对应,全部重置
                tab.fold_state.clear();
                tab.heights.clear();
                tab.heights_w = 0.0;
                tab.match_cursor = 0;
                tab.sel_anchor = None;
                tab.sel_focus = None;
                tab.rebuild_matched();
                tab.rebuild_view();
                if ti == self.active {
                    active_view_reset = true;
                }
            }
            // 折叠组可能因新行加入而延长:本帧消息处理完后统一重建一次
            if tab.rows_dirty {
                tab.rebuild_rows();
            }
            // 批量加载完成后释放 Vec 翻倍扩容留下的多余空间(最多可省一半容量)
            if tab.loading.is_none()
                && tab.store.lines.capacity() > tab.store.lines.len().saturating_mul(2) + 1024
            {
                tab.store.lines.shrink_to_fit();
            }
            if grew > 0 {
                if tab.follow {
                    if ti == self.active {
                        active_grew += grew;
                    }
                } else {
                    tab.pending_new = tab.pending_new.saturating_add(grew);
                }
            }
        }

        // 活动标签的认证失败:标记为待弹表单,由下一帧渲染前处理(需要 window/cx 建输入框)
        if !host_prompts.is_empty() {
            self.host_key_queue.extend(host_prompts);
            self.show_next_host_key();
        }
        if !auth_prompts.is_empty() {
            self.auth_queue.extend(auth_prompts);
        }
        if let Some((ti, msg)) = auth_fail {
            if ti == self.active && matches!(self.dialog, Dialog::None) {
                if let Some(t) = self.tabs.get(ti) {
                    if let Some(params) = t.params.clone() {
                        self.auth_retry = Some((t.id, params, msg));
                    }
                }
            }
        }

        // 活动标签:粘底跟随(对齐 egui 版语义)
        // - 跟随中且本轮有新行:立即贴底,并刷新 1s 宽限(吸收触板惯性产生的残余滚动)
        // - 跟随中但视图已离开底部超过 2 行,连续 2 次轮询才解除跟随(去抖)
        // - 不自动恢复:回到底部后由用户点「继续/跳到末尾」显式恢复(egui 同)
        if active_scroll_top {
            self.rows_cache.invalidate();
            self.list.scroll_to_item(0, ScrollStrategy::Top);
            self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
        }
        let now = Instant::now();
        let following = self.tabs.get(self.active).is_some_and(|t| t.follow);
        if following && (active_grew > 0 || active_view_reset) {
            self.scroll_to_end();
            self.off_bottom_frames = 0;
            self.suppress_follow_until = Some(now + Duration::from_millis(1000));
        } else if following {
            let in_grace = self.suppress_follow_until.is_some_and(|u| now < u);
            if in_grace || self.at_bottom() {
                self.off_bottom_frames = 0;
            } else {
                self.off_bottom_frames = self.off_bottom_frames.saturating_add(1);
                if self.off_bottom_frames >= 2 {
                    self.off_bottom_frames = 0;
                    if let Some(t) = self.active_tab_mut() {
                        t.follow = false;
                    }
                }
            }
        } else {
            self.off_bottom_frames = 0;
        }
    }

    /// 贴底(跟随/跳尾用):按当前可见行数定位到最后一行。
    ///
    /// 不能用 `VirtualListScrollHandle::scroll_to_bottom()` —— 它读的是 handle
    /// 里上一次 prepaint 记录的 items_count,刚追加完新行时调用会退化成「滚到上一批的末行」,
    /// 于是视图与滚动条永远比真实末尾少一批行(表现为「日志在滚、滚动条停住不动」
    /// 以及跟随被 `at_bottom` 判定连续失败后自行解除)。
    fn scroll_to_end(&self) {
        let n = self.tabs.get(self.active).map_or(0, |t| t.row_count());
        if n == 0 {
            return;
        }
        self.list.scroll_to_item(n - 1, ScrollStrategy::Top);
    }

    /// 视图是否贴底:gpui 的 offset 自底部累加且符号约定随版本变化,
    /// 用与 max_offset 的绝对差值判断(内容不足一屏时两者同为 0)
    fn at_bottom(&self) -> bool {
        bottom_distance(self.list.offset().y, self.list.max_offset().y) <= px(theme::row_h() * 2.0)
    }

    // ---- 行渲染(虚拟列表回调,只渲染可见区间) ----

    fn row_sizes(&mut self, window: &mut Window, mono: &SharedString) -> Rc<Vec<Size<Pixels>>> {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t0) = self.tabs.get(ti) else {
            return Rc::new(Vec::new());
        };
        let key_tab = t0.id;
        let n = t0.row_count();
        let gen = t0.view_gen;
        let wrap = t0.wrap;
        let show_ln = self.settings.show_line_numbers;
        // 时间戳列只对真实日志源开放(代码/JSON/欢迎页没有「输出时间」概念);
        // 时间线必须显示时间,否则合并顺序无从判断
        let show_ts = shows_time_column(t0, self.settings.show_timestamps);
        // 来源色标列:只在时间线里出现
        let show_src = t0.timeline.as_ref().is_some_and(|m| !m.is_empty());
        // 折叠图标列只对真实日志源显示(代码/JSON/欢迎页没有多行记录概念)
        let show_fold = t0.follow_level && t0.params.is_some() && t0.is_log();
        // 可用文本宽度:优先用滚动区实际宽度(首帧回退到窗口宽度)
        let viewport_w = {
            let w = self.list.bounds().size.width;
            if w > px(1.0) {
                w
            } else {
                window.viewport_size().width
            }
        };
        // 表格视图的列宽来自设置(含扩展列),与表头/行渲染同一份
        let gutter = if let Some((_, g)) = self.table_cols() {
            px(g)
        } else {
            px(24.0)
                + if show_fold { px(FOLD_W) } else { px(0.0) }
                + if show_ln { px(52.0) } else { px(0.0) }
                + if show_ts { px(TS_W) } else { px(0.0) }
                + if show_src { px(SRC_W) } else { px(0.0) }
        };
        let wrap_w = f32::from((viewport_w - gutter).max(px(120.0)));
        let row_h = theme::row_h();
        let font_size = theme::log_scaled(13.0);

        // 自动换行:增量测量每行的真实高度(每帧限量,未测到的先用估算)
        // 表格标志先算好:下面的测量对 tab 是可借用,不能在里面调 &self 的判定
        let table_on =
            self.tabs[ti].table && self.tabs[ti].params.is_some() && self.tabs[ti].is_log();
        {
            let tab = &mut self.tabs[ti];
            if wrap {
                if (tab.heights_w - wrap_w).abs() > 0.5 {
                    tab.heights.clear();
                    tab.heights_w = wrap_w;
                }
                let len = tab.store.len();
                if tab.heights.len() > len {
                    tab.heights.truncate(len);
                }
                let mut budget = MEASURE_CHUNK;
                let font = gpui_kit::font(mono.clone());
                while tab.heights.len() < len && budget > 0 {
                    let i = tab.heights.len();
                    // 表格视图按剥离时间戳后的显示文本测量
                    let line = &tab.store.lines[i];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    let text = &line.text[off..];
                    let h = measure_row_height(window, text, &font, font_size, row_h, wrap_w);
                    tab.heights.push(h);
                    budget -= 1;
                }
            } else if !tab.heights.is_empty() {
                tab.heights.clear();
                tab.heights_w = 0.0;
            }
        }

        let tab = &self.tabs[ti];
        // 表格/经典切换会改变行显示内容(时间戳剥离),必须区分;
        // 判定口径与表头/行渲染一致(文本标签非日志源,恒为经典)
        let table_on = shows_table(tab);
        let key = (key_tab, n, gen, wrap, wrap_w, table_on);
        let measured_now = tab.heights.len();
        if self.rows_cache.key != key || measured_now < self.rows_cache.measured {
            // 结构变化(换标签/开关换行/重建视图/宽度变化/高度被截断):整表重建
            let char_w = font_size * 0.6;
            let mut v = Vec::with_capacity(n);
            for pos in 0..n {
                let li = match tab.row_line(pos) {
                    Some(l) => l as usize,
                    None => continue,
                };
                let height = if wrap {
                    let line = &tab.store.lines[li];
                    let off = AppView::message_offset(table_on, show_ts, line);
                    tab.heights.get(li).copied().unwrap_or_else(|| {
                        estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                    })
                } else {
                    row_h
                };
                v.push(Size {
                    width: px(0.0),
                    height: px(height.max(row_h)),
                });
            }
            self.rows_cache = RowsCache {
                key,
                measured: measured_now,
                sizes: Rc::new(v),
            };
        } else if measured_now > self.rows_cache.measured && wrap {
            // 测量推进:rows 按行号单调递增,测量边界之前的行不受影响,
            // 只补算边界之后的尾部(此前整帧重算 20 万行是明显的 CPU 抖动源)
            let old = self.rows_cache.measured;
            let split = if tab.rows.is_empty() {
                tab.view.partition_point(|&l| (l as usize) < old)
            } else {
                tab.rows.partition_point(|r| (r.line as usize) < old)
            };
            let char_w = font_size * 0.6;
            let sizes_rc = Rc::make_mut(&mut self.rows_cache.sizes);
            sizes_rc.truncate(split);
            for pos in split..n {
                let li = match tab.row_line(pos) {
                    Some(l) => l as usize,
                    None => continue,
                };
                let line = &tab.store.lines[li];
                let off = AppView::message_offset(table_on, show_ts, line);
                let height = tab.heights.get(li).copied().unwrap_or_else(|| {
                    estimate_row_height(&line.text[off..], wrap_w, char_w, row_h)
                });
                sizes_rc.push(Size {
                    width: px(0.0),
                    height: px(height.max(row_h)),
                });
            }
            self.rows_cache.measured = measured_now;
        }
        self.rows_cache.sizes.clone()
    }

    fn render_rows(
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

    // ---- 滚动行为 ----

    /// 把某行 JSON 格式化后开到新标签页(egui 版同)
    fn open_json_tab(&mut self, li: usize, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self
            .tabs
            .get(self.active)
            .and_then(|t| t.store.lines.get(li))
        else {
            return;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line.text.trim()) else {
            return;
        };
        let Ok(pretty) = serde_json::to_string_pretty(&v) else {
            return;
        };
        let mut tab = Tab::text(
            &self.settings,
            format!("JSON · {}", self.tabs[self.active].display_title()),
            &pretty,
            self.settings_rev,
            &mut self.engines,
        );
        tab.id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.rows_cache.invalidate();
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// 跳到末尾:重取尾部并恢复跟随(暂停中也一并恢复,否则新日志不会追加)
    fn jump_to_end(&mut self) {
        {
            let Some(t) = self.active_tab_mut() else {
                return;
            };
            if let Some(members) = t.timeline.as_ref() {
                // 时间线:每个来源各自跳到末尾;合并视图没有单一 Replace,不挂「已跳至末尾」banner
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::SeekEnd);
                    let _ = m.cmd_tx.send(Cmd::Pause(false));
                }
                t.pending_tail_banner = false;
            } else {
                let _ = t.cmd_tx.send(Cmd::SeekEnd);
                t.pending_tail_banner = true;
                let _ = t.cmd_tx.send(Cmd::Pause(false));
            }
            t.follow = true;
            t.pending_new = 0;
            t.paused = false;
        }
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
        self.off_bottom_frames = 0;
        self.scroll_to_end();
    }

    /// 从头部全量加载:进入浏览状态(停止跟随但不暂停 worker),加载完停在顶部。
    /// 命令源从输出缓存(spool)回放,文件源照旧重读文件;两者语义一致。
    fn load_all(&mut self) {
        if let Some(t) = self.active_tab_mut() {
            if let Some(members) = t.timeline.as_mut() {
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::SeekStart);
                    m.loading = None;
                    m.done = false;
                }
            } else {
                let _ = t.cmd_tx.send(Cmd::SeekStart);
            }
            t.follow = false;
            t.pending_new = 0;
            t.tail_banner = None;
            t.loading = None;
            t.pending_scroll_top = true;
        }
    }

    /// 关闭「已跳至末尾」banner
    fn dismiss_tail_banner(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.active_tab_mut() {
            t.tail_banner = None;
        }
        cx.notify();
    }

    /// 跟随开关(对齐 egui 版:暂停跟随时同时暂停 worker,恢复时继续并贴底)
    fn toggle_follow(&mut self) {
        let follow = {
            let Some(t) = self.active_tab_mut() else {
                return;
            };
            t.follow = !t.follow;
            t.pending_new = 0;
            t.paused = !t.follow; // 跟进中→暂停;暂停→恢复
            if let Some(members) = t.timeline.as_ref() {
                for m in members {
                    let _ = m.cmd_tx.send(Cmd::Pause(t.paused));
                }
            } else {
                let _ = t.cmd_tx.send(Cmd::Pause(t.paused));
            }
            t.follow
        };
        if follow {
            self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(1000));
            self.off_bottom_frames = 0;
            self.scroll_to_end();
        }
    }

    /// 清屏:清空当前标签的行与派生视图,worker 继续追加。
    /// 命令源同时清掉输出缓存(临时文件),保证“从头加载”不会把已清掉的内容找回来。
    fn clear_screen(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        t.store.clear();
        t.view.clear();
        t.rows.clear();
        t.rows_dirty = false;
        t.fold_state.clear();
        t.matched.clear();
        t.match_cursor = 0;
        t.pending_new = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.tail_banner = None;
        t.pending_tail_banner = false;
        t.pending_scroll_top = false;
        if t.stream {
            let _ = t.cmd_tx.send(Cmd::Clear);
        }
        if let Some(members) = t.timeline.as_mut() {
            // 时间线:清屏=所有来源一起清空(含各自的残行与继承链)
            for m in members {
                let _ = m.cmd_tx.send(Cmd::Clear);
                m.splitter.clear();
                m.stamp.reset(Some(m.anchor_ms));
                m.prev_level = crate::level::NONE;
                m.bytes = 0;
                m.total = 0;
                m.done = false;
            }
        }
        cx.notify();
    }

    /// 代码视图:只读 ⇄ 编辑(首次进入时用当前文本创建多行编辑器)
    fn toggle_code_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ni = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ni) else {
            return;
        };
        let Some(d) = t.code.as_mut() else { return };
        if d.editor.is_none() {
            let lang = d.lang;
            let text = d.text.clone();
            let light = !cx.theme().mode.is_dark();
            let palette = crate::code::CodePalette::from_theme(theme::palette(light));
            let ed = cx.new(|cx| EditorState::new(window, cx));
            ed.update(cx, |s, cx| {
                if let Some(lang) = lang {
                    // 语言名只用于状态展示;真正的着色由下面的 highlighter 提供
                    s.set_highlighter(lang.label(), cx);
                    let factory: InputHighlighterFactory = std::rc::Rc::new(move |_name: &str| {
                        Some(Box::new(crate::code::CodeHighlighter::new(lang, palette))
                            as Box<dyn InputHighlighter>)
                    });
                    s.set_highlighter_factory(factory, cx);
                }
                s.set_value(text.clone(), window, cx);
            });
            d.editor = Some(ed);
        }
        d.editing = !d.editing;
        let (editing, ed) = (d.editing, d.editor.clone());
        if editing {
            if let Some(ed) = ed {
                let h = ed.read(cx).focus_handle(cx);
                window.focus(&h, cx);
            }
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    /// 保存代码视图到磁盘,并刷新只读渲染的行缓存
    fn save_code(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let ni = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ni) else {
            return;
        };
        let Some(ed) = t.code.as_ref().and_then(|d| d.editor.clone()) else {
            return;
        };
        let text = ed.read(cx).value().to_string();
        let (path, encoding, bom, lang) = match t.code.as_ref() {
            Some(d) => (d.path.clone(), d.encoding, d.bom, d.lang),
            None => return,
        };
        // 按文件原编码回写(UTF-8 直写;非 UTF-8 用 encoding_rs 编码,不可表示字符替换)
        let payload = crate::encoding::encode_bytes(encoding, &text, bom);
        match std::fs::write(&path, &payload) {
            Ok(()) => {
                if let Some(d) = t.code.as_mut() {
                    d.text = text.clone();
                    d.spans = lang
                        .map(|l| crate::code::doc_spans(l, &text))
                        .unwrap_or_default();
                }
                t.err = None;
                t.store.clear();
                t.store.push_bytes(
                    text.as_bytes(),
                    &crate::code::no_level_engine(),
                    &Tab::no_cols(),
                    None,
                    None,
                    0,
                );
                t.rebuild_view();
                t.rebuild_matched();
                self.rows_cache.invalidate();
            }
            Err(e) => t.err = Some(i18n::tf("error.save_failed", &[("e", e.to_string())])),
        }
        cx.notify();
    }

    /// 单源日志标签切换编码:重建 worker 从头加载(worker 侧按新编码解码)
    fn switch_source_encoding(
        &mut self,
        ti: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        if t.encoding_choice == choice {
            return;
        }
        let Some(params) = t.params.clone() else {
            return;
        };
        let plan = command_plan(&self.settings, &params);
        // 显式停掉旧 worker(编码在 worker 内解码,必须重启)
        let _ = t.cmd_tx.send(Cmd::Stop);
        let (cmd_tx, msg_rx) = tail::spawn(
            params,
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            choice.clone(),
        );
        t.cmd_tx = cmd_tx;
        t.msg_rx = msg_rx;
        t.encoding_choice = choice;
        t.encoding = None;
        t.store.clear();
        t.stamp.reset(None);
        t.err = None;
        t.exit_note = None;
        t.no_follow = false;
        t.loading = None;
        t.tail_banner = None;
        t.pending_tail_banner = false;
        t.pending_new = 0;
        t.follow = true;
        t.fold_state.clear();
        t.heights.clear();
        t.heights_w = 0.0;
        t.match_cursor = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.rebuild_matched();
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }

    /// 时间线成员切换编码:重建该源 worker,抽掉该源旧行等新数据并入
    fn switch_member_encoding(
        &mut self,
        ti: usize,
        k: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = t.timeline.as_mut() else {
            return;
        };
        let Some(member) = members.get_mut(k) else {
            return;
        };
        if member.encoding_choice == choice {
            return;
        }
        let params = member.params.clone();
        let plan = command_plan(&self.settings, &params);
        let _ = member.cmd_tx.send(Cmd::Stop);
        let (cmd_tx, msg_rx) = tail::spawn(
            params,
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            choice.clone(),
        );
        member.cmd_tx = cmd_tx;
        member.msg_rx = msg_rx;
        member.encoding_choice = choice;
        member.encoding = None;
        member.bytes = 0;
        member.total = 0;
        member.loading = None;
        member.err = None;
        member.note = None;
        member.no_follow = false;
        member.done = false;
        member.stamp.reset(Some(member.anchor_ms));
        member.prev_level = crate::level::NONE;
        member.splitter.clear();
        // 该源旧行抽掉,新 worker 数据到位后重新并入
        let src = k as u8;
        t.store.retain_src(src);
        t.fold_state.clear();
        t.heights.clear();
        t.heights_w = 0.0;
        t.match_cursor = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.rebuild_matched();
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }

    /// 代码标签切换编码:按指定编码重读文件,重建文本/着色/行存储(退出编辑态)
    fn switch_code_encoding(&mut self, ti: usize, choice: Option<String>, cx: &mut Context<Self>) {
        let (path, lang, current) = {
            let Some(t) = self.tabs.get(ti) else {
                return;
            };
            let Some(d) = t.code.as_ref() else {
                return;
            };
            (d.path.clone(), d.lang, d.encoding_choice.clone())
        };
        if current == choice {
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                if let Some(t) = self.tabs.get_mut(ti) {
                    t.err = Some(i18n::tf("error.file_read", &[("e", e.to_string())]));
                }
                cx.notify();
                return;
            }
        };
        let mut dec = crate::encoding::StreamDecoder::new(choice.as_deref());
        let decoded = dec.push(&bytes, true);
        // 解码器输出恒为合法 UTF-8(无效序列已替换)
        let Ok(text) = String::from_utf8(decoded) else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(ti) {
            let Some(d) = t.code.as_mut() else {
                return;
            };
            d.encoding = dec.encoding_name().unwrap_or("UTF-8");
            d.bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
            d.text = text.clone();
            d.spans = lang
                .map(|l| crate::code::doc_spans(l, &text))
                .unwrap_or_default();
            d.editor = None; // 切换编码退出编辑态,避免编辑器内容与磁盘不一致
            d.editing = false;
            d.encoding_choice = choice.clone();
            t.encoding_choice = choice;
            t.err = None;
            t.store.clear();
            t.store.push_bytes(
                d.text.as_bytes(),
                &crate::code::no_level_engine(),
                &Tab::no_cols(),
                None,
                None,
                0,
            );
            t.rebuild_view();
            t.rebuild_matched();
            self.rows_cache.invalidate();
        }
        cx.notify();
    }

    /// CSV 文档切换编码:按新编码重新读取磁盘内容并按当前分隔符/表头重建模型
    fn switch_csv_encoding(&mut self, ti: usize, choice: Option<String>, cx: &mut Context<Self>) {
        self.csv_reload_text(ti, choice, false, cx);
    }

    /// 重新读取 CSV 文件并按 `choice` 解码重建模型(None = 自动检测);
    /// `force` 为真时即便编码未变也重读(「重新加载」用)
    fn csv_reload_text(
        &mut self,
        ti: usize,
        choice: Option<String>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let (path, current) = match self.tabs.get(ti).and_then(|t| t.csv_doc()) {
            Some(d) => (d.path.clone(), d.encoding_choice.clone()),
            None => return,
        };
        if !force && current == choice {
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                if let Some(t) = self.tabs.get_mut(ti) {
                    t.err = Some(i18n::tf("error.file_read", &[("e", e.to_string())]));
                }
                cx.notify();
                return;
            }
        };
        let mut dec = crate::encoding::StreamDecoder::new(choice.as_deref());
        let decoded = dec.push(&bytes, true);
        // 解码器输出恒为合法 UTF-8(无效序列已替换)
        let Ok(text) = String::from_utf8(decoded) else {
            return;
        };
        let name = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let header = crate::csv::HeaderMode::parse(&self.settings.csv.header);
        let max_rows = self.settings.csv.max_rows.max(1);
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        let res = match t.csv_doc_mut() {
            Some(d) => d.reload(text, Some(bytes), name, bom, header, max_rows, d.truncated),
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(d) = t.csv_doc_mut() {
                    d.encoding_choice = choice.clone();
                }
                t.encoding_choice = choice;
                t.err = None;
                self.rows_cache.invalidate();
            }
            Err(e) => {
                let (line, msg) = match e.split_once('|') {
                    Some((l, m)) => (l.to_string(), m.to_string()),
                    None => (String::new(), e.clone()),
                };
                t.err = Some(i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]));
            }
        }
        cx.notify();
    }

    /// 「覆盖确认」里的重新加载:丢弃本地改动,按当前编码重读磁盘
    fn csv_reload_tab(&mut self, tab: u64, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab) else {
            return;
        };
        let choice = match self.tabs.get(ti).and_then(|t| t.csv_doc()) {
            Some(d) => d.encoding_choice.clone(),
            None => return,
        };
        self.confirm_overwrite = false;
        self.csv_close_ask = None;
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.editing = None;
            u.confirm = None;
            u.rename = None;
            u.hint = None;
            u.sizes = None;
        }
        self.csv_reload_text(ti, choice, true, cx);
    }

    /// 关闭确认:保存后关闭标签
    fn csv_save_then_close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.csv_save(window, cx);
        let clean = self.csv_doc_of(id).is_some_and(|d| !d.dirty) && !self.confirm_overwrite;
        if clean {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.csv_close_ask = None;
                self.close_tab(i, window, cx);
                return;
            }
        }
        cx.notify();
    }

    /// 关闭确认:放弃修改并关闭标签
    fn csv_close_discard(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.csv_close_ask = None;
        // 先清掉脏标记:否则 close_tab 的「有未保存修改」判定会立刻再次弹出确认条,
        // 「放弃修改」看起来像没生效(改动随标签关闭一起丢弃,无需保留撤销栈)
        if let Some(d) = self.csv_doc_of_mut(id) {
            d.dirty = false;
        }
        match self.tabs.iter().position(|t| t.id == id) {
            Some(i) => self.close_tab(i, window, cx),
            None => cx.notify(),
        }
    }

    // —— CSV/TSV 文档视图:状态与编辑 ——

    /// CSV 标签的界面状态(不存在则新建)
    fn csv_ui_mut(&mut self, tab: u64) -> &mut CsvUi {
        self.csv_ui.entry(tab).or_default()
    }

    /// 当前激活标签若是 CSV 文档,返回(标签下标, 标签 id)
    fn active_csv(&self) -> Option<(usize, u64)> {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let t = self.tabs.get(ti)?;
        t.csv.is_some().then_some((ti, t.id))
    }

    /// 按标签 id 取 CSV 文档(只读)
    fn csv_doc_of(&self, tab: u64) -> Option<&crate::csv::CsvDoc> {
        self.tabs.iter().find(|t| t.id == tab)?.csv_doc()
    }

    /// 按标签 id 取 CSV 文档(可变)
    fn csv_doc_of_mut(&mut self, tab: u64) -> Option<&mut crate::csv::CsvDoc> {
        self.tabs.iter_mut().find(|t| t.id == tab)?.csv_doc_mut()
    }

    /// CSV 文档的错误提示写入(标签级 err,状态栏/横幅展示)
    fn csv_set_err(&mut self, tab: u64, msg: Option<String>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
            t.err = msg;
        }
    }

    /// 模型或列宽变化后让行尺寸缓存失效
    fn csv_touch(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.sizes = None;
        }
        cx.notify();
    }

    /// 文档是否处于可编辑态(编辑开关已打开且未被上限截断)
    fn csv_editable(&self, tab: u64) -> bool {
        self.csv_doc_of(tab)
            .is_some_and(|d| d.editing && !d.truncated)
    }

    /// 在一次结构性编辑后收口:结束单元格会话、失效缓存
    fn csv_after_edit(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.end_cell_session();
        }
        self.csv_touch(tab, cx);
    }

    /// 只读/编辑开关(截断时不可切)
    fn csv_toggle_edit(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let mut on = false;
        if let Some(d) = self.csv_doc_of_mut(tab) {
            if d.truncated {
                return;
            }
            d.editing = !d.editing;
            on = d.editing;
        }
        // 退出编辑态:丢弃就地编辑与会话
        if !on {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.editing = None;
            }
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        cx.notify();
    }

    /// 表格 / 代码面板切换;切回表格时先把代码缓冲解析进模型
    fn csv_set_pane(
        &mut self,
        pane: crate::csv::CsvPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        match pane {
            crate::csv::CsvPane::Table => {
                let buf = self
                    .csv_doc_of(tab)
                    .filter(|d| d.pane == crate::csv::CsvPane::Code)
                    .and_then(|d| d.code_editor.as_ref())
                    .map(|e| e.read(cx).value().to_string());
                if let Some(text) = buf {
                    let res = match self.csv_doc_of_mut(tab) {
                        Some(d) => d.replace_from_text(&text),
                        None => return,
                    };
                    if let Err(e) = res {
                        let (line, msg) = split_parse_error(&e);
                        let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                        self.csv_set_err(tab, Some(text));
                        cx.notify();
                        // 解析失败:留在代码面板
                        return;
                    }
                }
                if let Some(d) = self.csv_doc_of_mut(tab) {
                    d.pane = crate::csv::CsvPane::Table;
                }
                self.csv_touch(tab, cx);
            }
            crate::csv::CsvPane::Code => {
                if self
                    .csv_doc_of(tab)
                    .is_some_and(|d| d.pane != crate::csv::CsvPane::Code)
                {
                    let text = self
                        .csv_doc_of(tab)
                        .map(|d| d.editor_text())
                        .unwrap_or_default();
                    let ed = match self.csv_doc_of(tab).and_then(|d| d.code_editor.clone()) {
                        Some(ed) => {
                            ed.update(cx, |s, cx| s.set_value(text, window, cx));
                            ed
                        }
                        None => {
                            let ed = cx.new(|cx| EditorState::new(window, cx));
                            ed.update(cx, |s, cx| s.set_value(text, window, cx));
                            ed
                        }
                    };
                    if let Some(d) = self.csv_doc_of_mut(tab) {
                        d.code_editor = Some(ed);
                        d.pane = crate::csv::CsvPane::Code;
                    }
                }
                cx.notify();
            }
        }
    }

    /// 撤销表格编辑
    fn csv_undo(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.undo();
        }
        self.csv_after_edit(tab, cx);
    }

    /// 重做表格编辑
    fn csv_redo(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.redo();
        }
        self.csv_after_edit(tab, cx);
    }

    /// 保存失败的用户可读文案
    fn csv_save_error_text(e: &crate::csv::SaveError) -> String {
        match e {
            crate::csv::SaveError::Unencodable { row, col, encoding } => i18n::tf(
                "csv.save_unencodable",
                &[
                    ("row", (row + 1).to_string()),
                    ("col", (col + 1).to_string()),
                    ("enc", encoding.clone()),
                ],
            ),
            crate::csv::SaveError::Io(m) => i18n::tf("error.save_failed", &[("e", m.clone())]),
        }
    }

    /// 保存 CSV 文档:磁盘上已被外部改动时先确认
    fn csv_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 代码面板:先把缓冲解析进模型(失败则只报错,不落盘)
        let buf = self
            .csv_doc_of(tab)
            .filter(|d| d.pane == crate::csv::CsvPane::Code)
            .and_then(|d| d.code_editor.as_ref())
            .map(|e| e.read(cx).value().to_string());
        if let Some(text) = buf {
            let res = match self.csv_doc_of_mut(tab) {
                Some(d) => d.replace_from_text(&text),
                None => return,
            };
            if let Err(e) = res {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
                return;
            }
        }
        if self
            .csv_doc_of(tab)
            .is_some_and(|d| d.externally_modified())
            && !self.confirm_overwrite
        {
            self.confirm_overwrite = true;
            cx.notify();
            return;
        }
        self.confirm_overwrite = false;
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                d.end_cell_session();
                d.save()
            }
            None => return,
        };
        match res {
            Ok(()) => {
                self.csv_set_err(tab, None);
                // 代码面板同步为保存后的文本(序列化结果)
                if let Some(d) = self.csv_doc_of_mut(tab) {
                    if let Some(ed) = d.code_editor.clone() {
                        let text = d.editor_text();
                        ed.update(cx, |s, cx| s.set_value(text, window, cx));
                    }
                }
                self.csv_touch(tab, cx);
            }
            Err(e) => {
                let text = Self::csv_save_error_text(&e);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }

    /// 覆盖写确认按钮(保存前发现磁盘被外部改动)
    fn csv_save_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_overwrite = false;
        self.csv_save(window, cx);
    }

    /// 当前单元格(优先光标,其次选区左上角)
    fn csv_cursor_cell(&self, tab: u64) -> Option<CsvCell> {
        let ui = self.csv_ui.get(&tab)?;
        ui.cursor
    }

    /// 选区覆盖的模型行 id
    fn csv_selected_row_ids(&self, tab: u64) -> Vec<crate::csv::RowId> {
        let (Some(d), Some(u)) = (self.csv_doc_of(tab), self.csv_ui.get(&tab)) else {
            return Vec::new();
        };
        match Self::csv_rect(d, u) {
            Some((r0, r1, _, _)) => (r0..=r1).filter_map(|r| d.row_id_at(r)).collect(),
            None => Vec::new(),
        }
    }

    /// 复制命中的整行(按可见列拼 TSV)
    fn csv_copy_row(&mut self, at: Option<gpui_kit::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(cur) = self.csv_cursor_cell(tab) else {
                return;
            };
            let cols = d.visible_columns();
            (!cols.is_empty()).then(|| d.copy_tsv(&[cur.row], &cols))
        }) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }

    /// 复制命中的整列(按可见行拼 TSV)
    fn csv_copy_col(&mut self, at: Option<gpui_kit::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(cur) = self.csv_cursor_cell(tab) else {
                return;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            (!rows.is_empty()).then(|| d.copy_tsv(&rows, &[cur.col]))
        }) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }

    /// 插入行:`at = None` 追加到末尾,否则插到该模型下标之前
    fn csv_insert_row(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let ix = at.unwrap_or_else(|| self.csv_doc_of(tab).map(|d| d.row_count()).unwrap_or(0));
        let added = match self.csv_doc_of_mut(tab) {
            Some(d) => d.insert_rows(ix, 1),
            None => return,
        };
        if added.is_empty() {
            return;
        }
        // 新增行若被当前筛选隐藏,状态栏给出提示(否则用户以为没插入成功)
        let hidden_by_filter = added
            .first()
            .and_then(|id| self.csv_doc_of(tab).and_then(|d| d.row_index(*id)))
            .is_some_and(|rix| self.csv_doc_of(tab).is_some_and(|d| !d.row_visible(rix)));
        self.csv_ui_mut(tab).hint = if hidden_by_filter {
            Some(i18n::t("csv.hint.row_hidden").to_string())
        } else {
            None
        };
        // 新行落在插入点,跟随光标到该行首列
        if let (Some(new), Some(d)) = (added.first().copied(), self.csv_doc_of(tab)) {
            if let Some(rix) = d.row_index(new) {
                let col = self
                    .csv_cursor_cell(tab)
                    .map(|c| c.col)
                    .unwrap_or(0)
                    .min(d.column_count().saturating_sub(1));
                let ui = self.csv_ui_mut(tab);
                ui.cursor = Some(CsvCell { row: rix, col });
                ui.anchor = ui.cursor;
            }
        }
        self.csv_after_edit(tab, cx);
    }

    /// 删除选中行:多行先二次确认
    fn csv_request_delete_rows(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let ids = self.csv_selected_row_ids(tab);
        if ids.is_empty() {
            return;
        }
        if ids.len() == 1 {
            let removed = match self.csv_doc_of_mut(tab) {
                Some(d) => d.delete_rows(&ids),
                None => return,
            };
            if removed > 0 {
                self.csv_clear_selection(tab);
                self.csv_after_edit(tab, cx);
            }
            return;
        }
        let ui = self.csv_ui_mut(tab);
        ui.confirm = Some(CsvConfirm::DeleteRows(ids));
        cx.notify();
    }

    /// 插入列:插到选中列左侧 / 右侧
    fn csv_insert_column(&mut self, left: bool, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let at = if left { cur.col } else { cur.col + 1 };
        let (id, ix) = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                let id = d.insert_column(at, None);
                (id, d.column_index(id))
            }
            None => return,
        };
        // 新列默认空表头:按「列N」自动命名(与列显隐菜单的展示口径一致)
        if let Some(ix) = ix {
            let name = i18n::tf("csv.column_unnamed", &[("n", (ix + 1).to_string())]);
            if let Some(d) = self.csv_doc_of_mut(tab) {
                let _ = d.rename_column(ix, &name);
            }
            let ui = self.csv_ui_mut(tab);
            ui.cursor = Some(CsvCell {
                row: cur.row,
                col: ix,
            });
            ui.anchor = ui.cursor;
        }
        let _ = id;
        self.csv_after_edit(tab, cx);
    }

    /// 左移 / 右移选中列(`dir` 为 -1 / +1)
    fn csv_move_column(&mut self, dir: i32, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let to = cur.col as i32 + dir;
        if to < 0 {
            return;
        }
        let to = to as usize;
        let moved = match self.csv_doc_of_mut(tab) {
            Some(d) => to < d.column_count() && d.move_column(cur.col, to),
            None => return,
        };
        if !moved {
            return;
        }
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.cursor = Some(CsvCell {
                row: cur.row,
                col: to,
            });
            u.anchor = u.cursor;
        }
        self.csv_after_edit(tab, cx);
    }

    /// 删除列:列内还有数据时先二次确认
    fn csv_request_delete_column(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        let has_data = self
            .csv_doc_of(tab)
            .is_some_and(|d| (0..d.row_count()).any(|r| !d.cell(r, cur.col).is_empty()));
        if has_data {
            let ui = self.csv_ui_mut(tab);
            ui.confirm = Some(CsvConfirm::DeleteColumn(cur.col));
            cx.notify();
            return;
        }
        self.csv_delete_column_now(cur.col, cx);
    }

    /// 立即删除某列(已确认)
    fn csv_delete_column_now(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let ok = match self.csv_doc_of_mut(tab) {
            Some(d) => d.delete_column(ix),
            None => return,
        };
        if !ok {
            return;
        }
        if let Some(d) = self.csv_doc_of(tab) {
            let col = ix.min(d.column_count().saturating_sub(1));
            let row = self
                .csv_cursor_cell(tab)
                .map(|c| c.row)
                .unwrap_or(0)
                .min(d.row_count().saturating_sub(1));
            let ui = self.csv_ui_mut(tab);
            ui.cursor = Some(CsvCell { row, col });
            ui.anchor = ui.cursor;
        }
        self.csv_after_edit(tab, cx);
    }

    /// 执行待确认操作
    fn csv_confirm_apply(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(pending) = self.csv_ui.get_mut(&tab).and_then(|u| u.confirm.take()) else {
            return;
        };
        match pending {
            CsvConfirm::DeleteRows(ids) => {
                let removed = match self.csv_doc_of_mut(tab) {
                    Some(d) => d.delete_rows(&ids),
                    None => return,
                };
                if removed > 0 {
                    self.csv_clear_selection(tab);
                    self.csv_after_edit(tab, cx);
                } else {
                    cx.notify();
                }
            }
            CsvConfirm::DeleteColumn(ix) => self.csv_delete_column_now(ix, cx),
        }
    }

    /// 打开列重命名输入框
    fn csv_begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(cur) = self.csv_cursor_cell(tab) else {
            return;
        };
        // 先把正在编辑的单元格静默提交,避免旧输入框失焦时把焦点抢回根节点
        self.csv_commit_edit_quiet(cx);
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.column_name(cur.col).to_string())
            .unwrap_or_default();
        let ed =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("csv.rename.placeholder")));
        if !init.is_empty() {
            ed.update(cx, |s, cx| s.set_value(init, window, cx));
        }
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.subscribe_in(&ed, window, |v, _e, ev: &InputEvent, w, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                v.csv_commit_rename(w, cx);
            }
        })
        .detach();
        let ui = self.csv_ui_mut(tab);
        ui.rename = Some((cur.col, ed));
        cx.notify();
    }

    /// 提交列重命名(空名自动命名「列N」,重名给出提示)
    fn csv_commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((ix, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.rename.take()) else {
            return;
        };
        let mut name = ed.read(cx).value().trim().to_string();
        if name.is_empty() {
            name = i18n::tf("csv.column_unnamed", &[("n", (ix + 1).to_string())]);
        }
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => d.rename_column(ix, &name),
            None => return,
        };
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        match res {
            Ok(()) => self.csv_touch(tab, cx),
            Err(e) => {
                let msg = if e == "duplicate" {
                    i18n::t("csv.column_duplicate").to_string()
                } else {
                    i18n::t("columns.name_required").to_string()
                };
                self.csv_set_err(tab, Some(msg));
                cx.notify();
            }
        }
    }

    /// 取消列重命名
    fn csv_cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, tab)) = self.active_csv() {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.rename = None;
            }
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    /// 清空选区与光标
    fn csv_clear_selection(&mut self, tab: u64) {
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.anchor = None;
            u.cursor = None;
        }
    }

    /// CSV 视图的快捷键:命中返回 true(不再走日志/代码快捷键)
    fn csv_handle_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &e.keystroke;
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        let ui_state = self.csv_ui.get(&tab);
        let editing = ui_state.is_some_and(|u| u.editing.is_some());
        let renaming = ui_state.is_some_and(|u| u.rename.is_some());
        // 就地编辑/重命名中:按键交给输入框,只吞 Esc 取消与 ⌘/Ctrl+S 保存;
        // Tab 横向移动由窗口级拦截器处理,Enter 由输入框的 PressEnter 订阅处理
        if editing || renaming {
            if ks.key == "escape" {
                if editing {
                    self.csv_cancel_edit(window, cx);
                } else {
                    self.csv_cancel_rename(window, cx);
                }
                return true;
            }
            if ks.key == "s" && ks.modifiers.secondary(cx) {
                // 先提交进行中的编辑再落盘:否则刚敲入的内容不进文档,会被丢失
                self.csv_commit_edit_quiet(cx);
                let h = self.focus_handle.clone();
                window.focus(&h, cx);
                self.csv_save(window, cx);
                return true;
            }
            // Enter 由输入框自身的 PressEnter 事件驱动(见 csv_begin_edit 的订阅),
            // 此处不再重复处理,避免同一次回车被连推两格
            return false;
        }
        if ks.key == "escape" {
            let has_menu = ui_state.is_some_and(|u| {
                u.delim_menu.is_some()
                    || u.cols_menu.is_some()
                    || u.filter.is_some()
                    || u.ctx.is_some()
                    || u.confirm.is_some()
            });
            let has_sel = ui_state.is_some_and(|u| u.cursor.is_some());
            if self.encoding_menu.is_some() {
                self.close_encoding_menu();
                return true;
            }
            if has_menu {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.ctx = None;
                    u.confirm = None;
                }
                self.csv_close_menus();
                cx.notify();
                return true;
            }
            if has_sel {
                self.csv_clear_selection(tab);
                cx.notify();
                return true;
            }
            return false;
        }
        let sec = ks.modifiers.secondary(cx);
        let shift = ks.modifiers.shift;
        match ks.key.as_str() {
            // 表格内移动单元格(Excel 顺序:行尾折行,末行补行)
            "tab" if !sec => {
                let dir = if shift { -1 } else { 1 };
                self.csv_move_cursor_linear(0, dir, cx);
                true
            }
            "enter" => {
                // 参考 Excel:提交当前格并下移一行(末行补一行)
                let drow = if shift { -1 } else { 1 };
                self.csv_move_cursor_linear(drow, 0, cx);
                true
            }
            "z" if sec => {
                if shift {
                    self.csv_redo(cx);
                } else {
                    self.csv_undo(cx);
                }
                true
            }
            "e" if sec => {
                self.csv_toggle_edit(cx);
                true
            }
            "s" if sec => {
                self.csv_save(window, cx);
                true
            }
            "f" if sec => {
                // 打开并聚焦当前列的过滤输入框
                let (ix, pos) = match (self.csv_cursor_cell(tab), self.csv_ui.get(&tab)) {
                    (Some(cur), Some(u)) => (Some(cur.col), u.last.unwrap_or((260.0, 150.0))),
                    _ => (None, (260.0, 150.0)),
                };
                let ix = ix.or_else(|| {
                    self.csv_doc_of(tab)
                        .and_then(|d| d.visible_columns().first().copied())
                });
                if let Some(ix) = ix {
                    self.csv_open_filter_menu(ix, pos.0, pos.1, window, cx);
                }
                true
            }
            "a" if sec => {
                // 全选:覆盖全部可见行与可见列
                if let Some(d) = self.csv_doc_of(tab) {
                    let (r0, r1) = match (d.visible_rows().first(), d.visible_rows().last()) {
                        (Some(a), Some(b)) => (Some(*a), Some(*b)),
                        _ => (None, None),
                    };
                    let (c0, c1) = match (d.visible_columns().first(), d.visible_columns().last()) {
                        (Some(a), Some(b)) => (Some(*a), Some(*b)),
                        _ => (None, None),
                    };
                    if let (Some(r0), Some(r1), Some(c0), Some(c1)) = (r0, r1, c0, c1) {
                        let ui = self.csv_ui_mut(tab);
                        ui.anchor = Some(CsvCell { row: r0, col: c0 });
                        ui.cursor = Some(CsvCell { row: r1, col: c1 });
                    }
                }
                cx.notify();
                true
            }
            "c" if sec => {
                self.csv_copy(None, cx);
                true
            }
            "v" if sec => {
                self.csv_paste(cx);
                true
            }
            // 方向键在可见行列之间移动(Shift 扩展选区)
            "up" => {
                self.csv_move_cursor(-1, 0, shift, cx);
                true
            }
            "down" => {
                self.csv_move_cursor(1, 0, shift, cx);
                true
            }
            "left" => {
                self.csv_move_cursor(0, -1, shift, cx);
                true
            }
            "right" => {
                self.csv_move_cursor(0, 1, shift, cx);
                true
            }
            _ => {
                // 直接键入进入编辑:以敲入的字符为初值
                if !sec && !ks.modifiers.control && !ks.modifiers.alt {
                    if let Some(ch) = ks.key_char.as_deref() {
                        if !ch.is_empty() && !ch.chars().any(|c| c.is_control()) {
                            if let Some(cur) = self.csv_cursor_cell(tab) {
                                if self.csv_editable(tab) {
                                    self.csv_begin_edit_with(cur, ch, window, cx);
                                    return true;
                                }
                            }
                        }
                    }
                }
                false
            }
        }
    }

    /// 清除全部列过滤
    fn csv_clear_filters(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.clear_filters();
        }
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.filter = None;
            u.filter_input = None;
            // 筛选已清空,「新增行被当前筛选隐藏」的反馈不再成立
            u.hint = None;
        }
        self.csv_touch(tab, cx);
    }

    /// 列显隐切换(隐藏列仍写回文件)
    fn csv_toggle_column(&mut self, col: crate::csv::ColumnId, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            let hidden = d.is_hidden(col);
            d.set_hidden(col, !hidden);
        }
        self.csv_touch(tab, cx);
    }

    /// 切换当前文档的分隔符(按新分隔符重新解析当前文本)
    fn csv_set_delimiter(&mut self, dlm: crate::csv::Delimiter, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                // 文本已重新序列化时不能保留原始字节,否则保存会写回旧内容
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
            ),
            None => return,
        };
        let header = crate::csv::HeaderMode::parse(&self.settings.csv.header);
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                d.delimiter = dlm;
                d.reload(text, bytes, enc, bom, header, max_rows, truncated)
            }
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }

    /// 首行表头开关(按相反策略重新解析)
    fn csv_toggle_header(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (text, bytes, enc, bom, truncated, has_header) = match self.csv_doc_of(tab) {
            Some(d) => (
                if d.dirty {
                    d.to_text()
                } else {
                    d.editor_text()
                },
                if d.dirty {
                    None
                } else {
                    d.original_bytes.clone()
                },
                d.encoding,
                d.bom,
                d.truncated,
                d.has_header,
            ),
            None => return,
        };
        let header = if has_header {
            crate::csv::HeaderMode::Never
        } else {
            crate::csv::HeaderMode::Always
        };
        let max_rows = self.settings.csv.max_rows.max(1);
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => d.reload(text, bytes, enc, bom, header, max_rows, truncated),
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(u) = self.csv_ui.get_mut(&tab) {
                    u.sizes = None;
                    u.cursor = None;
                    u.anchor = None;
                    u.editing = None;
                }
                self.csv_set_err(tab, None);
                cx.notify();
            }
            Err(e) => {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }

    /// 选区矩形(源行区间, 源列区间);无光标时返回 None
    fn csv_rect(d: &crate::csv::CsvDoc, ui: &CsvUi) -> Option<(usize, usize, usize, usize)> {
        if d.row_count() == 0 || d.column_count() == 0 {
            return None;
        }
        let cur = ui.cursor.or(ui.anchor)?;
        let anc = ui.anchor.unwrap_or(cur);
        let mut r0 = cur.row.min(anc.row);
        let mut r1 = cur.row.max(anc.row);
        let mut c0 = cur.col.min(anc.col);
        let mut c1 = cur.col.max(anc.col);
        r0 = r0.min(d.row_count() - 1);
        r1 = r1.min(d.row_count() - 1);
        c0 = c0.min(d.column_count() - 1);
        c1 = c1.min(d.column_count() - 1);
        Some((r0, r1, c0, c1))
    }

    /// 复制选区为 TSV(只取可见行/列,隐藏列与过滤掉的行不参与)
    fn csv_copy(&mut self, at: Option<gpui_kit::Point<Pixels>>, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(text) = ({
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let Some(ui) = self.csv_ui.get(&tab) else {
                return;
            };
            let rect = Self::csv_rect(d, ui);
            rect.map(|(r0, r1, c0, c1)| {
                let rows: Vec<usize> = d
                    .visible_rows()
                    .iter()
                    .copied()
                    .filter(|r| *r >= r0 && *r <= r1)
                    .collect();
                let cols: Vec<usize> = d
                    .visible_columns()
                    .into_iter()
                    .filter(|c| *c >= c0 && *c <= c1)
                    .collect();
                (!rows.is_empty() && !cols.is_empty()).then(|| d.copy_tsv(&rows, &cols))
            })
        })
        .flatten() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if let Some(at) = at {
            self.show_toast(i18n::t("csv.copied"), at, cx);
        }
    }

    /// 以当前单元格为锚点粘贴 TSV(需要编辑态)
    fn csv_paste(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let Some(cell) = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.cursor)
            .or(Some(CsvCell { row: 0, col: 0 }))
        else {
            return;
        };
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.paste_tsv(cell.row, cell.col, &text),
            None => return,
        };
        if changed {
            self.csv_after_edit(tab, cx);
        }
    }

    /// 点击单元格:选中并（可选）扩展选区;编辑模式下单击即进入编辑并聚焦输入框
    fn csv_click_cell(
        &mut self,
        cell: CsvCell,
        extend: bool,
        start_edit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 切换单元格即结束上一格的编辑会话(连续编辑同一格才合并撤销)
        let same = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.cursor)
            .is_some_and(|c| c.row == cell.row && c.col == cell.col);
        let editing_cell = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, _)| *c));
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        // 正在编辑别的单元格:先静默提交,避免随后聚焦新输入框时旧框失焦又把焦点抢回根节点
        if editing_cell.is_some_and(|c| c != cell) {
            self.csv_commit_edit_quiet(cx);
        }
        {
            let ui = self.csv_ui_mut(tab);
            if !extend || ui.anchor.is_none() {
                ui.anchor = Some(cell);
            }
            ui.cursor = Some(cell);
        }
        // 单击即编辑(Shift 点击只扩选);已在该格编辑时不重建输入框
        if start_edit && !extend && self.csv_editable(tab) && editing_cell != Some(cell) {
            // 阻止根节点在 mouse down 阶段把焦点从新输入框抢回,
            // 否则单击只会把单元格变成输入框,不聚焦(要再点一下)
            window.prevent_default();
            self.csv_begin_edit(cell, window, cx);
        } else {
            cx.notify();
        }
    }

    /// 结束就地编辑并提交,但不改变输入焦点。
    ///
    /// 在点击其它单元格 / 打开浮层前调用:先把编辑值落盘,再聚焦新输入框,
    /// 否则旧输入框失焦会走提交路径并把焦点抢回根节点,新输入框拿不到焦点。
    fn csv_commit_edit_quiet(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((cell, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.editing.take()) else {
            return;
        };
        // 直接键入进入的编辑会预选中原文(整格替换语义):没敲键就离开时不要把原文刷掉
        if ed.read(cx).text().len_chars() == 0 {
            let keep = self
                .csv_doc_of(tab)
                .map(|d| !d.cell(cell.row, cell.col).is_empty())
                .unwrap_or(false);
            if keep {
                cx.notify();
                return;
            }
        }
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cell.row, cell.col, &value, true),
            None => return,
        };
        if changed {
            self.csv_touch(tab, cx);
        }
    }

    /// 单元格就地编辑:进入编辑态
    fn csv_begin_edit(&mut self, cell: CsvCell, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        // 已在该格编辑时不重建输入框(否则双击或单击会被重复触发)
        if self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, _)| *c))
            == Some(cell)
        {
            return;
        }
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.cell(cell.row, cell.col).to_string())
            .unwrap_or_default();
        // 从左侧进入(Shift+Tab / 向左)时把光标放到行尾,否则停在开头
        let caret_end = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.prev_cell)
            .is_some_and(|c| c.col < cell.col);
        let ed = cx.new(|cx| InputState::new(window, cx));
        ed.update(cx, |s, cx| {
            s.set_value(init, window, cx);
            if caret_end {
                let n = s.text().len();
                s.set_selected_range(n..n, cx);
            }
        });
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        // 回车提交、失焦提交(取消走 Esc,在 handle_key 里处理)
        cx.subscribe_in(&ed, window, |v, src, ev: &InputEvent, w, cx| match ev {
            // Enter:提交并把输入框移到上/下一行的同列单元格(Shift 反向)
            InputEvent::PressEnter { shift, .. } => {
                let drow = if *shift { -1 } else { 1 };
                v.csv_advance_edit(drow, 0, w, cx);
            }
            InputEvent::Blur => {
                // 仅当失焦的仍是当前编辑的输入框时才提交;Tab/Enter 会复用输入框,
                // 若旧框的 Blur 跑到新框上提交,会把新框内容刷掉并抢走焦点
                let current = v
                    .active_csv()
                    .and_then(|(_, tab)| v.csv_ui.get(&tab))
                    .and_then(|u| u.editing.as_ref())
                    .map(|(_, cur)| cur.entity_id());
                if current == Some(src.entity_id()) {
                    v.csv_commit_edit(w, cx);
                }
            }
            _ => {}
        })
        .detach();
        self.csv_ui_mut(tab).editing = Some((cell, ed));
        cx.notify();
    }

    /// 直接键入进入编辑:以敲入的首个字符作为初值
    fn csv_begin_edit_with(
        &mut self,
        cell: CsvCell,
        ch: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.csv_begin_edit(cell, window, cx);
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let ed = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref())
            .filter(|(c, _)| *c == cell)
            .map(|(_, ed)| ed.clone());
        if let Some(ed) = ed {
            // 参考 Excel:直接键入即替换原内容 —— 写入首字符并全选,
            // 继续输入的字符会顶掉它,光标停在内容末尾
            ed.update(cx, |st, cx| {
                st.set_value(ch, window, cx);
                st.select_all(window, cx);
            });
        }
    }

    /// 在 action 分发之前接管 CSV 编辑态的 Tab/Shift+Tab(见构造处的 keystroke 拦截器)。
    /// 返回 true 表示已处理,调用方应阻止输入框自身的 Tab 行为。
    fn csv_intercept_tab(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(self.dialog, Dialog::None)
            || self
                .settings_panel
                .as_ref()
                .and_then(|d| d.capture.clone())
                .is_some()
        {
            return false;
        }
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        if self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref())
            .is_none()
        {
            return false;
        }
        let dir: i32 = if shift { -1 } else { 1 };
        self.csv_advance_edit(0, dir, window, cx);
        true
    }

    /// 提交当前就地编辑并把输入框移动到相邻单元格(Excel 式 Tab/Enter 连续编辑)。
    ///
    /// 复用同一个输入框实体:提交值后把输入框挪到新格并刷新内容,焦点始终留在它上面,
    /// 避免提交时把焦点交回根节点、重建成新输入框却拿不到焦点。
    fn csv_advance_edit(
        &mut self,
        drow: i32,
        dcol: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 复用同一个输入框:先提交当前值但不销毁它,焦点因此不会离开输入框
        let Some((cur_cell, ed)) = self.csv_ui.get(&tab).and_then(|u| u.editing.clone()) else {
            return;
        };
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cur_cell.row, cur_cell.col, &value, true),
            None => return,
        };
        if changed {
            self.csv_touch(tab, cx);
        }
        // 移动游标;无处可去(且未新建行)时保持当前编辑态
        if !self.csv_move_cursor_linear(drow, dcol, cx) {
            return;
        }
        let Some(cell) = self.csv_cursor_cell(tab) else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        // 把同一个输入框挪到新格:刷新内容后仍持有焦点,可继续直接键入
        let init = self
            .csv_doc_of(tab)
            .map(|d| d.cell(cell.row, cell.col).to_string())
            .unwrap_or_default();
        ed.update(cx, |s, cx| s.set_value(init, window, cx));
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        self.csv_ui_mut(tab).editing = Some((cell, ed));
        cx.notify();
    }

    /// Excel 式顺序移动:Tab 到右侧相邻格,行尾折到下一行行首;
    /// Enter 到下方相邻格,末行自动补一行。`drow` / `dcol` 只会传其中一个。
    /// 返回 false 表示无处可去且没有新建行。
    fn csv_move_cursor_linear(&mut self, drow: i32, dcol: i32, cx: &mut Context<Self>) -> bool {
        let Some((_, tab)) = self.active_csv() else {
            return false;
        };
        let (rows, cols, cur) = {
            let Some(d) = self.csv_doc_of(tab) else {
                return false;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            let cols = d.visible_columns();
            let cur = self.csv_ui.get(&tab).and_then(|u| u.cursor);
            (rows, cols, cur)
        };
        if cols.is_empty() {
            return false;
        }
        let start = cur.unwrap_or(CsvCell {
            row: rows.first().copied().unwrap_or(0),
            col: cols[0],
        });
        let ci = cols.iter().position(|c| *c == start.col).unwrap_or(0);
        let mut ri = rows.iter().position(|r| *r == start.row).unwrap_or(0);
        let mut new_row = false;
        let target_col = if dcol != 0 {
            let next = ci as i32 + dcol;
            if next >= 0 && (next as usize) < cols.len() {
                next as usize
            } else if dcol > 0 {
                // 行尾向右:折到下一行行首;没有下一行就补一行
                if ri + 1 < rows.len() {
                    ri += 1;
                } else {
                    new_row = true;
                }
                0
            } else {
                // 行首向左:折到上一行末列
                if ri == 0 {
                    return false;
                }
                ri -= 1;
                cols.len() - 1
            }
        } else if drow > 0 {
            if (ri as i32 + drow) < rows.len() as i32 {
                ri += drow as usize;
            } else {
                // 末行再向下:补一行落到新行
                new_row = true;
            }
            ci
        } else {
            if ri == 0 {
                return false;
            }
            ri -= 1;
            ci
        };
        if new_row {
            let ids = match self.csv_doc_of_mut(tab) {
                Some(d) => d.insert_rows(d.row_count(), 1),
                None => return false,
            };
            if ids.is_empty() {
                return false;
            }
            self.csv_after_edit(tab, cx);
            let visible: Vec<usize> = match self.csv_doc_of(tab) {
                Some(d) => d.visible_rows().to_vec(),
                None => return false,
            };
            // 新行可能被当前筛选隐藏:退回最后一个可见行,别把光标落在看不见的格子上
            ri = visible.len().saturating_sub(1);
        }
        let visible: Vec<usize> = match self.csv_doc_of(tab) {
            Some(d) => d.visible_rows().to_vec(),
            None => return false,
        };
        let Some(&row) = visible.get(ri.min(visible.len().saturating_sub(1))) else {
            return false;
        };
        let cell = CsvCell {
            row,
            col: cols[target_col.min(cols.len() - 1)],
        };
        let same = cur.is_some_and(|c| c.row == cell.row && c.col == cell.col);
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        let ui = self.csv_ui_mut(tab);
        ui.prev_cell = cur;
        ui.anchor = Some(cell);
        ui.cursor = Some(cell);
        cx.notify();
        true
    }

    /// 提交就地编辑(保留会话:连续编辑同一单元格合并成一条撤销)
    fn csv_commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((cell, ed)) = self.csv_ui.get_mut(&tab).and_then(|u| u.editing.take()) else {
            return;
        };
        let value = ed.read(cx).value().to_string();
        let changed = match self.csv_doc_of_mut(tab) {
            Some(d) => d.set_cell(cell.row, cell.col, &value, true),
            None => return,
        };
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        if changed {
            self.csv_touch(tab, cx);
        } else {
            cx.notify();
        }
    }

    /// 取消就地编辑
    fn csv_cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.editing = None;
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    /// 键盘导航:在可见行列之间移动当前单元格
    fn csv_move_cursor(&mut self, drow: i32, dcol: i32, extend: bool, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let (rows, cols, cur) = {
            let Some(d) = self.csv_doc_of(tab) else {
                return;
            };
            let rows: Vec<usize> = d.visible_rows().to_vec();
            let cols = d.visible_columns();
            let cur = self.csv_ui.get(&tab).and_then(|u| u.cursor);
            (rows, cols, cur)
        };
        if rows.is_empty() || cols.is_empty() {
            return;
        }
        let start = cur.unwrap_or(CsvCell {
            row: rows[0],
            col: cols[0],
        });
        let ri = rows
            .iter()
            .position(|r| *r == start.row)
            .unwrap_or(0)
            .saturating_add_signed(drow as isize)
            .min(rows.len() - 1);
        let ci = cols
            .iter()
            .position(|c| *c == start.col)
            .unwrap_or(0)
            .saturating_add_signed(dcol as isize)
            .min(cols.len() - 1);
        let cell = CsvCell {
            row: rows[ri],
            col: cols[ci],
        };
        let same = cur.is_some_and(|c| c.row == cell.row && c.col == cell.col);
        if !same {
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        let ui = self.csv_ui_mut(tab);
        if !extend || ui.anchor.is_none() {
            ui.anchor = Some(cell);
        }
        ui.cursor = Some(cell);
        // 让当前行保持在视口内
        if drow != 0 {
            if let Some(u) = self.csv_ui.get(&tab) {
                u.list.scroll_to_item(ri, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    /// 行尺寸缓存签名:可见行数 + 换行/字号/列宽总和(模型变更由 `sizes = None` 直接失效)
    fn csv_sizes_sig(rows: usize, wrap: bool, font: f32, total_w: f32) -> u64 {
        let mut h: u64 = rows as u64;
        h = h.wrapping_mul(31).wrapping_add(wrap as u64);
        h = h.wrapping_mul(31).wrapping_add(font.to_bits() as u64);
        h = h.wrapping_mul(31).wrapping_add(total_w.to_bits() as u64);
        h
    }

    // ---------- CSV/TSV 文档视图:几何 ----------

    /// 行号列宽
    const CSV_ROWNUM_W: f32 = 52.0;

    /// 计算列几何:可见列宽 + 行号列 + 内容总宽(每帧只算一次)
    fn csv_layout(d: &csv::CsvDoc, row_numbers: bool, font: f32, row_h: f32) -> CsvLayout {
        let row_num_w = if row_numbers { Self::CSV_ROWNUM_W } else { 0.0 };
        let mut cols = Vec::with_capacity(d.columns.len());
        let mut x = row_num_w;
        for ix in d.visible_columns() {
            let Some(id) = d.column_id_at(ix) else {
                continue;
            };
            let w = d.column_width(ix);
            cols.push((id, ix, w, x));
            x += w;
        }
        CsvLayout {
            cols,
            row_num_w,
            total_w: x.max(1.0),
            row_h,
            header_h: (row_h + 8.0).max(28.0),
            font,
        }
    }

    /// 单行高:不换行时固定行高,换行时按各单元格估算取最大
    fn csv_row_height(d: &csv::CsvDoc, row_ix: usize, layout: &CsvLayout, wrap: bool) -> f32 {
        if !wrap {
            return layout.row_h;
        }
        let char_w = (layout.font * 0.6).max(1.0);
        let mut h = layout.row_h;
        for (_, ix, w, _) in &layout.cols {
            let text = d.cell(row_ix, *ix);
            h = h.max(estimate_row_height(
                text,
                (w - 12.0).max(16.0),
                char_w,
                layout.row_h,
            ));
        }
        h
    }

    /// 计算全部可见行的尺寸(虚拟列表只取高度,宽度统一为内容总宽)
    fn csv_compute_sizes(&self, tab: u64, layout: &CsvLayout, wrap: bool) -> Vec<Size<Pixels>> {
        let Some(d) = self.csv_doc_of(tab) else {
            return Vec::new();
        };
        let w = px(layout.total_w);
        d.visible_rows()
            .iter()
            .map(|src| Size {
                width: w,
                height: px(Self::csv_row_height(d, *src, layout, wrap)),
            })
            .collect()
    }

    // ---------- CSV/TSV 文档视图:渲染 ----------

    /// CSV 工具栏文字按钮(与日志工具栏图标按钮同高)
    fn csv_text_btn(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        enabled: bool,
        pal: &'static Palette,
    ) -> Stateful<Div> {
        let color = if !enabled {
            theme::hexa(pal.text3, 0.45)
        } else if active {
            theme::hex(pal.primary)
        } else {
            theme::hex(pal.text1)
        };
        let mut d = div()
            .id(id)
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(11.5)))
            .text_color(color)
            .bg(if active {
                theme::hexa(pal.primary, 0.12)
            } else {
                gpui_kit::transparent_black()
            });
        if enabled {
            d = d
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(theme::hex(pal.fill_hover)));
        }
        d.child(label.into())
    }

    /// CSV 工具栏:类型徽标、表格|代码、只读/编辑、分隔符、表头、列显隐、撤销/重做/保存
    fn render_csv_toolbar(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let Some((_, tab)) = self.active_csv() else {
            return div().into_any_element();
        };
        // 先取完渲染数据(不可变借用),再挂监听
        let info = self.csv_doc_of(tab).map(|d| {
            (
                d.delimiter,
                d.has_header,
                d.editing,
                d.pane,
                d.truncated,
                d.dirty,
                d.can_undo(),
                d.can_redo(),
                d.filters_active(),
                d.columns
                    .iter()
                    .map(|c| (c.id, c.name.clone(), d.is_hidden(c.id)))
                    .collect::<Vec<_>>(),
            )
        });
        let Some((
            delimiter,
            header_on,
            editing,
            pane,
            truncated,
            dirty,
            can_undo,
            can_redo,
            filters_on,
            columns,
        )) = info
        else {
            return div().into_any_element();
        };
        let (delim_open, cols_open) = self
            .csv_ui
            .get(&tab)
            .map(|u| (u.delim_menu.is_some(), u.cols_menu.is_some()))
            .unwrap_or((false, false));
        let wrap = self.settings.csv.wrap;
        let row_numbers = self.settings.csv.show_row_numbers;
        let editable = editing && !truncated;
        let is_tsv = delimiter == csv::Delimiter::Tab;
        // 隐藏列只在按钮提示里计数,清单本身在浮层内渲染
        let hidden_n = columns.iter().filter(|(_, _, h)| *h).count();

        let mut seg = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            // 类型徽标
            .child(
                div()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.fill))
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(if is_tsv { "TSV" } else { "CSV" }),
            )
            // 表格 | 代码
            .child(
                div()
                    .flex()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .overflow_hidden()
                    .child(
                        Self::csv_text_btn(
                            "csv-pane-table",
                            i18n::t("csv.pane.table"),
                            pane == csv::CsvPane::Table,
                            true,
                            pal,
                        )
                        .rounded(px(0.0))
                        .on_click(
                            cx.listener(|v, _e, w, cx| v.csv_set_pane(csv::CsvPane::Table, w, cx)),
                        ),
                    )
                    .child(
                        Self::csv_text_btn(
                            "csv-pane-code",
                            i18n::t("csv.pane.code"),
                            pane == csv::CsvPane::Code,
                            true,
                            pal,
                        )
                        .rounded(px(0.0))
                        .on_click(
                            cx.listener(|v, _e, w, cx| v.csv_set_pane(csv::CsvPane::Code, w, cx)),
                        ),
                    ),
            )
            // 只读 / 编辑
            .child(
                toolbar_icon_btn(
                    "csv-edit",
                    "icons/edit.svg",
                    SharedString::from(if truncated {
                        i18n::t("csv.truncated_hint")
                    } else if editing {
                        i18n::t("csv.edit_hint")
                    } else {
                        i18n::t("csv.readonly_hint")
                    }),
                    editing,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_edit(cx))),
            )
            .child(
                toolbar_icon_btn(
                    "csv-save",
                    "icons/save.svg",
                    SharedString::from(i18n::t("common.save")),
                    dirty,
                    pal,
                )
                .on_click(cx.listener(|v, _e, w, cx| v.csv_save(w, cx))),
            )
            .child(div().w(px(6.0)))
            // 分隔符
            .child(
                Self::csv_text_btn(
                    "csv-delim",
                    format!("{} {}", i18n::t("csv.delimiter"), delimiter.label()),
                    delim_open,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                    let p = e.position();
                    v.csv_open_delim_menu(f32::from(p.x), f32::from(p.y));
                })),
            )
            // 表头开关
            .child(
                Self::csv_text_btn(
                    "csv-header-toggle",
                    i18n::t("csv.header.toggle"),
                    header_on,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_header(cx))),
            )
            // 列显隐
            .child(
                toolbar_icon_btn(
                    "csv-cols",
                    "icons/list.svg",
                    SharedString::from(if hidden_n > 0 {
                        format!("{} ({})", i18n::t("csv.columns.hint"), hidden_n)
                    } else {
                        i18n::t("csv.columns.hint").to_string()
                    }),
                    cols_open,
                    pal,
                )
                .on_click(cx.listener(|v, e: &ClickEvent, _w, _cx| {
                    let p = e.position();
                    v.csv_open_cols_menu(f32::from(p.x), f32::from(p.y));
                })),
            )
            // 换行
            .child(
                toolbar_icon_btn(
                    "csv-wrap",
                    "icons/wrap.svg",
                    SharedString::from(i18n::t("csv.wrap.hint")),
                    wrap,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_wrap(cx))),
            )
            // 行号
            .child(
                Self::csv_text_btn(
                    "csv-rownum",
                    i18n::t("csv.col.numbers"),
                    row_numbers,
                    true,
                    pal,
                )
                .on_click(cx.listener(|v, _e, _w, cx| v.csv_toggle_row_numbers(cx))),
            )
            .child(div().w(px(6.0)))
            // 撤销 / 重做
            .child(
                Self::csv_text_btn("csv-undo", "↺", false, can_undo, pal).on_click(cx.listener(
                    |v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if v.csv_editable(tab) {
                                v.csv_undo(cx);
                            }
                        }
                    },
                )),
            )
            .child(
                Self::csv_text_btn("csv-redo", "↻", false, can_redo, pal).on_click(cx.listener(
                    |v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if v.csv_editable(tab) {
                                v.csv_redo(cx);
                            }
                        }
                    },
                )),
            )
            .child(div().flex_1());
        // 清除过滤
        seg = seg.child(
            Self::csv_text_btn(
                "csv-clear-filters",
                i18n::t("csv.clear_filters"),
                filters_on,
                filters_on,
                pal,
            )
            .on_click(cx.listener(|v, _e, _w, cx| {
                if let Some((_, tab)) = v.active_csv() {
                    if v.csv_editable(tab) || v.csv_doc_of(tab).is_some() {
                        v.csv_clear_filters(cx);
                    }
                }
            })),
        );
        let _ = editable;
        seg.into_any_element()
    }

    /// CSV 内容区:表格网格 / 代码面板
    ///
    /// 代码面板固定用可编辑的 `Editor`(gpui-kit 的输入组件没有只读态);
    /// 「只读 / 编辑」开关管的是表格单元格编辑,代码面板的改动在切回表格时
    /// 经 `csv_set_pane(Table)` 解析提交。
    fn render_csv_pane(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, tab) = self.active_csv()?;
        // CSV 的 UI 状态是惰性建立的:不在这里建,首帧 csv_ui 缺失会让网格
        // 直接渲染成空白(连表头都没有),渲染是唯一必经入口,故在此收口。
        self.csv_ui_mut(tab);
        let notice = self.render_csv_notice(tab, cx);
        let body: AnyElement = match self.csv_doc_of(tab).map(|d| d.pane)? {
            crate::csv::CsvPane::Table => self.render_csv_grid(tab, cx),
            crate::csv::CsvPane::Code => {
                let ed = self.csv_doc_of(tab).and_then(|d| d.code_editor.clone())?;
                let mono = theme::mono_family();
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
                            .font_family(mono)
                            .child(Editor::new(&ed)),
                    )
                    .into_any_element()
            }
        };
        let mut root = div().flex().flex_col().size_full();
        if let Some(bar) = notice {
            root = root.child(bar);
        }
        Some(
            root.child(div().flex_1().min_h(px(0.0)).w_full().child(body))
                .into_any_element(),
        )
    }

    /// CSV 视图顶部的内联提示条:覆盖保存确认 / 删除确认 / 列重命名输入
    fn render_csv_notice(&mut self, tab: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let pending = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.confirm.as_ref())
            .map(|c| match c {
                CsvConfirm::DeleteRows(ids) => {
                    i18n::tf("csv.confirm.delete_rows", &[("n", ids.len().to_string())])
                }
                CsvConfirm::DeleteColumn(_) => i18n::t("csv.confirm.delete_col").to_string(),
            });
        let rename = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.rename.as_ref().map(|(_, ed)| ed.clone()));
        let overwrite = self.confirm_overwrite;
        // 打开阶段的告警(编码回退/疑似二进制):只在 CSV 视图里提示,可关闭
        let open_note = self
            .csv_doc_of(tab)
            .and_then(|d| {
                d.issues.iter().find_map(|i| match &i.kind {
                    crate::csv::CsvIssueKind::Open(m) => Some(m.clone()),
                    _ => None,
                })
            })
            .filter(|_| !self.csv_ui.get(&tab).is_some_and(|u| u.note_dismissed));
        // 关闭确认只对「当前活动的那个 CSV 标签」生效;切走即失效
        let mut close_id = self.csv_close_ask;
        if let Some(id) = close_id {
            let still_active = self.tabs.get(self.active).map(|t| t.id) == Some(id);
            if !still_active {
                self.csv_close_ask = None;
                close_id = None;
            }
        }
        if pending.is_none()
            && rename.is_none()
            && !overwrite
            && close_id.is_none()
            && open_note.is_none()
        {
            return None;
        }
        let mut bar = div()
            .w_full()
            .h(px(30.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .bg(theme::hexa(pal.warning, 0.12))
            .border_b_1()
            .border_color(theme::hexa(pal.split, 0.6))
            .text_size(px(theme::scaled(11.5)))
            .text_color(theme::hex(pal.text1));
        if overwrite {
            bar = bar
                .child(SharedString::from(i18n::t("csv.overwrite_confirm")))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn("csv-ow-yes", i18n::t("csv.overwrite_yes"), true, true, pal)
                        .on_click(cx.listener(|v, _e, w, cx| v.csv_save_confirmed(w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-ow-reload",
                        i18n::t("csv.overwrite_reload"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_reload_tab(tab, w, cx))),
                )
                .child(
                    Self::csv_text_btn("csv-ow-no", i18n::t("common.cancel"), false, true, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.confirm_overwrite = false;
                            cx.notify();
                        })),
                );
        } else if let Some(id) = close_id {
            bar = bar
                .child(SharedString::from(i18n::t("csv.close_confirm")))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-close-save",
                        i18n::t("csv.close_save"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_save_then_close(id, w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-close-discard",
                        i18n::t("csv.close_discard"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.csv_close_discard(id, w, cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-close-cancel",
                        i18n::t("common.cancel"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_ask = None;
                        cx.notify();
                    })),
                );
        } else if let Some(text) = pending {
            bar = bar
                .child(SharedString::from(text))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-confirm-yes",
                        i18n::t("common.confirm"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| v.csv_confirm_apply(cx))),
                )
                .child(
                    Self::csv_text_btn(
                        "csv-confirm-no",
                        i18n::t("common.cancel"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        if let Some((_, tab)) = v.active_csv() {
                            if let Some(u) = v.csv_ui.get_mut(&tab) {
                                u.confirm = None;
                            }
                        }
                        cx.notify();
                    })),
                );
        } else if let (Some(ed), Some(ix)) = (
            rename,
            self.csv_ui
                .get(&tab)
                .and_then(|u| u.rename.as_ref().map(|(ix, _)| *ix)),
        ) {
            let hint = i18n::tf("csv.rename.title", &[("n", (ix + 1).to_string())]);
            bar = bar
                .child(SharedString::from(hint))
                .child(Input::new(&ed).small().w(px(200.0)))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-rename-yes",
                        i18n::t("common.confirm"),
                        true,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, w, cx| v.csv_commit_rename(w, cx))),
                )
                .child(
                    Self::csv_text_btn("csv-rename-no", i18n::t("common.cancel"), false, true, pal)
                        .on_click(cx.listener(|v, _e, w, cx| v.csv_cancel_rename(w, cx))),
                );
        } else if let Some(note) = open_note {
            // 打开告警(编码回退 / 疑似二进制):内容可能不完整,给出原因而不是静默降级
            bar = bar
                .child(SharedString::from(note))
                .child(div().flex_1())
                .child(
                    Self::csv_text_btn(
                        "csv-note-ok",
                        i18n::t("csv.open.dismiss"),
                        false,
                        true,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.csv_ui_mut(tab).note_dismissed = true;
                        cx.notify();
                    })),
                );
        }
        Some(bar.into_any_element())
    }

    /// CSV 状态栏:行 / 列计数、选区、分隔符、编码菜单、解析告警与截断 / 未保存提示
    fn render_csv_status(&mut self, pal: &'static Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, tab)) = self.active_csv() else {
            return div().into_any_element();
        };
        let Some(d) = self.csv_doc_of(tab) else {
            return div().into_any_element();
        };
        let size = px(theme::scaled(11.0));
        let mut segs: Vec<(String, Hsla)> = Vec::new();
        segs.push((
            i18n::tf(
                "csv.status.rows",
                &[
                    ("total", d.row_count().to_string()),
                    ("visible", d.visible_row_count().to_string()),
                ],
            ),
            theme::hex(pal.text2),
        ));
        segs.push((
            i18n::tf("csv.status.columns", &[("n", d.column_count().to_string())]),
            theme::hex(pal.text3),
        ));
        if let Some((r0, r1, c0, c1)) = self.csv_ui.get(&tab).and_then(|u| Self::csv_rect(d, u)) {
            segs.push((
                i18n::tf(
                    "csv.status.selection",
                    &[
                        ("rows", (r1 - r0 + 1).to_string()),
                        ("cols", (c1 - c0 + 1).to_string()),
                    ],
                ),
                theme::hex(pal.primary),
            ));
        }
        segs.push((
            i18n::tf(
                "csv.status.delimiter",
                &[("d", d.delimiter.label().to_string())],
            ),
            theme::hex(pal.text3),
        ));
        if !d.issues.is_empty() {
            segs.push((
                i18n::tn(d.issues.len() as u64, "csv.status.issues"),
                theme::hex(pal.warning),
            ));
        }
        // 操作反馈只在筛选仍生效时展示:清除筛选后不应残留「新增行被筛掉」的误导
        if d.filters_active() {
            if let Some(h) = self.csv_ui.get(&tab).and_then(|u| u.hint.clone()) {
                segs.push((i18n::td(&h), theme::hex(pal.warning)));
            }
        }
        if d.dirty {
            segs.push((i18n::t("csv.dirty").to_string(), theme::hex(pal.primary)));
        }
        if d.truncated {
            segs.push((
                i18n::t("csv.truncated_hint").to_string(),
                theme::hex(pal.warning),
            ));
        }
        if !d.editing {
            segs.push((i18n::t("csv.readonly").to_string(), theme::hex(pal.text3)));
        }
        // 解析 / 保存错误(日志视图的 err 段在 CSV 分支不渲染,这里补上)
        if let Some(e) = self
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .and_then(|t| t.err.clone())
        {
            segs.push((i18n::td(&e), theme::hex(pal.error)));
        }
        // 编码:显示判定结果,点击切换(CSV 标签的菜单项走重读文件分支)
        let enc_label = d.encoding.to_string();
        let enc_el = div()
            .id("csv-status-encoding")
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(2.0))
            .px(px(4.0))
            .rounded(px(4.0))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .text_size(size)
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
            .child(SharedString::from(enc_label))
            .child(
                div()
                    .text_size(px(theme::scaled(9.0)))
                    .text_color(theme::hex(pal.text3))
                    .child("▾"),
            );
        let path = d.path.display().to_string();
        let path_tip = path.clone();
        let path_el = div()
            .id("csv-status-path")
            .min_w(px(0.0))
            .flex_shrink(1.0)
            .text_size(size)
            .text_color(theme::hex(pal.text3))
            .text_ellipsis()
            .tooltip(move |window, cx| {
                let tip = path_tip.clone();
                gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .child(SharedString::from(tip.clone()))
                })
                .build(window, cx)
            })
            .child(SharedString::from(path));
        div()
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
            .children(
                segs.into_iter()
                    .map(|(txt, color)| {
                        div()
                            .flex_shrink_0()
                            .text_size(size)
                            .text_color(color)
                            .whitespace_nowrap()
                            .child(SharedString::from(txt))
                    })
                    .collect::<Vec<_>>(),
            )
            .child(enc_el)
            .child(div().flex_1())
            .child(path_el)
            .into_any_element()
    }

    /// CSV 表格网格:吸顶表头 + 行号列 + 列宽拖拽 + 横向滚动 + 纵向虚拟列表
    fn render_csv_grid(&mut self, tab: u64, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let wrap = self.settings.csv.wrap;
        let row_numbers = self.settings.csv.show_row_numbers;
        let font = theme::log_scaled(self.settings.csv.font_size);
        let row_h = (font * 1.9).max(theme::row_h());
        let Some((vh, hh)) = self.csv_ui.get(&tab).map(|u| (u.list.clone(), u.h.clone())) else {
            return div().into_any_element();
        };
        // 列几何每帧只算一次(column_width 会采样可见行)
        let layout = match self.csv_doc_of(tab) {
            Some(d) => Rc::new(Self::csv_layout(d, row_numbers, font, row_h)),
            None => return div().into_any_element(),
        };
        let sig = self
            .csv_doc_of(tab)
            .map(|d| Self::csv_sizes_sig(d.visible_row_count(), wrap, font, layout.total_w))
            .unwrap_or(0);
        let sizes = match self
            .csv_ui
            .get(&tab)
            .filter(|u| u.sig == sig)
            .and_then(|u| u.sizes.clone())
        {
            Some(s) => s,
            None => {
                let s = Rc::new(self.csv_compute_sizes(tab, &layout, wrap));
                let ui = self.csv_ui_mut(tab);
                ui.sig = sig;
                ui.sizes = Some(s.clone());
                s
            }
        };
        self.csv_ui_mut(tab).layout = Some(layout.clone());
        // 表头数据(与 layout.cols 一一对应)
        let header_info: Vec<(String, bool)> = match self.csv_doc_of(tab) {
            Some(d) => layout
                .cols
                .iter()
                .map(|(id, ix, _, _)| {
                    let name = if d.has_header {
                        d.column_name(*ix).to_string()
                    } else {
                        format!("{}", ix + 1)
                    };
                    (name, d.filters.contains_key(id))
                })
                .collect(),
            None => Vec::new(),
        };

        let mono = theme::mono_family();
        // —— 表头 ——
        let mut header = div()
            .id("csv-header")
            .flex()
            .items_center()
            .flex_shrink_0()
            .w(px(layout.total_w))
            .h(px(layout.header_h))
            .bg(theme::hex(pal.bg_bar))
            .border_b_1()
            .border_color(theme::hex(pal.border));
        if row_numbers {
            header = header.child(
                div()
                    .w(px(layout.row_num_w))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .pr(px(6.0))
                    .border_r_1()
                    .border_color(theme::hex(pal.border))
                    .text_size(px((font - 1.5).max(9.0)))
                    .text_color(theme::hex(pal.text3))
                    .child("#"),
            );
        }
        for ((id, ix, w, _), (name, filtered)) in layout.cols.clone().into_iter().zip(header_info) {
            let cell = div()
                .id(SharedString::from(format!("csv-h-{id}")))
                .relative()
                .w(px(w))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .px(px(4.0))
                .border_r_1()
                .border_color(theme::hex(pal.border))
                .bg(if filtered {
                    theme::hexa(pal.primary, 0.10)
                } else {
                    gpui_kit::transparent_black()
                })
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                    let p = e.position();
                    v.csv_open_filter_menu(ix, f32::from(p.x), f32::from(p.y), w, cx);
                }))
                // 漏斗图标:过滤入口与状态,对齐日志表头筛选
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(12.0))
                        .h(px(12.0))
                        .child(
                            svg()
                                .path("icons/funnel.svg")
                                .w(px(10.0))
                                .h(px(10.0))
                                .text_color(if filtered {
                                    theme::hex(pal.primary)
                                } else {
                                    theme::hex(pal.text3)
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(if filtered {
                            theme::hex(pal.primary)
                        } else {
                            theme::hex(pal.text2)
                        })
                        .child(SharedString::from(name)),
                )
                // 拖拽把手:右缘 6px 热区
                .child(
                    div()
                        .id(SharedString::from(format!("csv-resize-{id}")))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .w(px(6.0))
                        .h_full()
                        .flex_shrink_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |v, e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                v.csv_begin_resize(id, f32::from(e.position.x), w, cx);
                            }),
                        ),
                );
            header = header.child(cell);
        }

        // —— 行体:虚拟列表 ——
        let entity = cx.entity();
        let rows_layout = layout.clone();
        let rows = v_virtual_list(
            entity,
            SharedString::from(format!("csv-list-{tab}")),
            sizes,
            move |this, range, _w, cx| this.render_csv_rows(tab, rows_layout.clone(), range, cx),
        )
        .track_scroll(&vh);

        let body = div()
            .id("csv-hscroll")
            .size_full()
            .overflow_x_scroll()
            .track_scroll(&hh)
            .child(
                div()
                    .w(px(layout.total_w))
                    .min_w(px(layout.total_w))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(rows.flex_1().min_h(px(0.0))),
            );

        // 外层必须给确定高度:父容器不是 flex 容器,仅 flex_1 会让高度退化为内容高度,
        // 行体虚拟列表拿不到视口高度 → 数据行不渲染(只出表头)
        div()
            .flex_1()
            .min_h(px(0.0))
            .h_full()
            .w_full()
            .relative()
            .overflow_hidden()
            .font_family(mono)
            .text_size(px(font))
            .child(body)
            .child(Scrollbar::vertical(&vh))
            .child(Scrollbar::horizontal(&hh))
            .into_any_element()
    }

    /// CSV 行体:每行 = 行号格 + 各列单元格(就地编辑 / 选区高亮)
    fn render_csv_rows(
        &mut self,
        tab: u64,
        layout: Rc<CsvLayout>,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let wrap = self.settings.csv.wrap;
        let Some(d) = self.csv_doc_of(tab) else {
            return Vec::new();
        };
        let rect = self.csv_ui.get(&tab).and_then(|u| Self::csv_rect(d, u));
        let editing = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.editing.as_ref().map(|(c, e)| (*c, e.clone())));
        let font = layout.font;
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for vix in range {
            let Some(src) = d.source_row(vix) else {
                continue;
            };
            let h = Self::csv_row_height(d, src, &layout, wrap);
            let mut row = div()
                .id(SharedString::from(format!("csv-row-{vix}")))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w(px(layout.total_w))
                .h(px(h))
                .border_b_1()
                .border_color(theme::hex(pal.border));
            if layout.row_num_w > 0.0 {
                // 行号从数据行首行开始计;表头是独立吸顶行,不占数据行号
                let no = src + 1;
                row = row.child(
                    div()
                        .w(px(layout.row_num_w))
                        .h_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .pr(px(6.0))
                        .border_r_1()
                        .border_color(theme::hex(pal.border))
                        .text_size(px((font - 1.5).max(9.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(SharedString::from(no.to_string())),
                );
            }
            for (_, ix, w, _) in layout.cols.iter() {
                let (ix, w) = (*ix, *w);
                let selected = rect
                    .is_some_and(|(r0, r1, c0, c1)| src >= r0 && src <= r1 && ix >= c0 && ix <= c1);
                let is_editing = editing
                    .as_ref()
                    .is_some_and(|(c, _)| c.row == src && c.col == ix);
                let mut cell = div()
                    .id(SharedString::from(format!("csv-c-{src}-{ix}")))
                    .w(px(w))
                    .h_full()
                    .flex_shrink_0()
                    .overflow_hidden()
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .border_r_1()
                    .border_color(theme::hex(pal.border))
                    .bg(if selected {
                        theme::hex(pal.bg_selected)
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                            let p = e.position;
                            if let Some((_, tab)) = v.active_csv() {
                                v.csv_ui_mut(tab).last = Some((f32::from(p.x), f32::from(p.y)));
                            }
                            // 编辑模式下单击即进入编辑并聚焦输入框(参考 Excel)
                            v.csv_click_cell(
                                CsvCell { row: src, col: ix },
                                e.modifiers.shift,
                                true,
                                w,
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |v, e: &ClickEvent, w, cx| {
                        // 双击进入就地编辑(只读态无效)
                        if e.click_count() >= 2 {
                            v.csv_begin_edit(CsvCell { row: src, col: ix }, w, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |v, e: &MouseDownEvent, w, cx| {
                            let p = e.position;
                            let pos = (f32::from(p.x), f32::from(p.y));
                            // 右键命中选区外时先落选区,后续操作以该格为准;
                            // 无选区时同样要落(用 is_some_and,不能用 is_none_or,否则
                            // 菜单会退化成只读的三项复制)
                            let inside = v
                                .active_csv()
                                .and_then(|(_, tab)| {
                                    let d = v.csv_doc_of(tab)?;
                                    let u = v.csv_ui.get(&tab)?;
                                    Self::csv_rect(d, u)
                                })
                                .is_some_and(|(r0, r1, c0, c1)| {
                                    src >= r0 && src <= r1 && ix >= c0 && ix <= c1
                                });
                            if !inside {
                                v.csv_click_cell(
                                    CsvCell { row: src, col: ix },
                                    false,
                                    false,
                                    w,
                                    cx,
                                );
                            }
                            if let Some((_, tab)) = v.active_csv() {
                                let ui = v.csv_ui_mut(tab);
                                ui.ctx = Some(pos);
                                ui.last = Some(pos);
                                ui.delim_menu = None;
                                ui.cols_menu = None;
                                ui.filter = None;
                                ui.filter_input = None;
                            }
                            cx.notify();
                        }),
                    );
                if is_editing {
                    if let Some((_, ed)) = editing.as_ref() {
                        cell = cell.child(Input::new(ed).small().w(px((w - 4.0).max(40.0))));
                    }
                } else {
                    let raw = d.cell(src, ix).to_string();
                    // 字段内含换行时行内只显示首行并加 ⏎ 标记,完整内容走悬停提示
                    let multiline = raw.contains('\n');
                    let text = if multiline {
                        format!("{} ⏎", raw.split('\n').next().unwrap_or(""))
                    } else {
                        raw.clone()
                    };
                    let mut txt = div()
                        .id(SharedString::from(format!("csv-t-{src}-{ix}")))
                        .w(px((w - 12.0).max(8.0)))
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(font))
                        .text_color(theme::hex(pal.text1))
                        .child(SharedString::from(text));
                    if multiline || raw.chars().count() > 24 {
                        let tip = raw.clone();
                        txt = txt.tooltip(move |window, cx| {
                            let tip = tip.clone();
                            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                                div()
                                    .max_w(px(420.0))
                                    .text_size(px(theme::scaled(11.0)))
                                    .child(SharedString::from(tip.clone()))
                            })
                            .build(window, cx)
                        });
                    }
                    cell = cell.child(txt);
                }
                row = row.child(cell);
            }
            out.push(row.into_any_element());
        }
        out
    }

    /// CSV 浮层:分隔符下拉 / 列显隐 / 列过滤
    fn render_csv_menus(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let Some((_, tab)) = self.active_csv() else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        // —— 分隔符 ——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.delim_menu) {
            let cur = self.csv_doc_of(tab).map(|d| d.delimiter);
            let mut list = div().flex().flex_col().gap(px(2.0));
            list = list.child(
                csv_menu_item("csv-delim-auto", i18n::t("csv.delimiter.auto"), false, pal)
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_auto_delimiter(cx);
                    })),
            );
            for d in csv::Delimiter::ALL {
                let name = match d {
                    csv::Delimiter::Comma => i18n::t("csv.delimiter.comma"),
                    csv::Delimiter::Tab => i18n::t("csv.delimiter.tab"),
                    csv::Delimiter::Semicolon => i18n::t("csv.delimiter.semicolon"),
                    csv::Delimiter::Pipe => i18n::t("csv.delimiter.pipe"),
                };
                let checked = cur == Some(d);
                list = list.child(
                    csv_menu_item(
                        SharedString::from(format!("csv-delim-{}", d.key())),
                        format!("{}  {}", name, d.label()),
                        checked,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_set_delimiter(d, cx);
                    })),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-delim",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        // —— 列显隐(菜单标题「显示列」,逐项列列名)——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.cols_menu) {
            let cols: Vec<(csv::ColumnId, String, bool)> = self
                .csv_doc_of(tab)
                .map(|d| {
                    d.columns
                        .iter()
                        .map(|c| (c.id, c.name.clone(), d.is_hidden(c.id)))
                        .collect()
                })
                .unwrap_or_default();
            let mut list = div().flex().flex_col().gap(px(2.0)).w_full().child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("csv.columns.hint")),
            );
            for (i, (id, name, hidden)) in cols.into_iter().enumerate() {
                let label = if name.is_empty() {
                    i18n::tf("csv.column_unnamed", &[("n", (i + 1).to_string())])
                } else {
                    name
                };
                list = list.child(
                    csv_menu_item(
                        SharedString::from(format!("csv-col-{id}")),
                        label,
                        !hidden,
                        pal,
                    )
                    .on_click(cx.listener(move |v, _e, _w, cx| v.csv_toggle_column(id, cx))),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-cols",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        // —— 列过滤 ——
        if let Some((col, x, y)) = self.csv_ui.get(&tab).and_then(|u| u.filter) {
            let (input, regex, cs) = self
                .csv_ui
                .get(&tab)
                .map(|u| (u.filter_input.clone(), u.filter_regex, u.filter_cs))
                .unwrap_or((None, false, false));
            let err = self
                .csv_doc_of(tab)
                .and_then(|d| d.filter_err.clone())
                .filter(|(c, _)| *c == col)
                .map(|(_, m)| m);
            // 过滤目标列名:空名回退「列N」(按模型下标)
            let col_name = self
                .csv_doc_of(tab)
                .and_then(|d| {
                    let named = d
                        .columns
                        .iter()
                        .find(|c| c.id == col)
                        .map(|c| c.name.clone())
                        .filter(|n| !n.is_empty());
                    named.or_else(|| {
                        let ix = d.columns.iter().position(|c| c.id == col)?;
                        Some(i18n::tf(
                            "csv.column_unnamed",
                            &[("n", (ix + 1).to_string())],
                        ))
                    })
                })
                .unwrap_or_else(|| i18n::tf("csv.column_unnamed", &[("n", "?".to_string())]));
            let mut panel = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w_full()
                .child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf("csv.filter.title", &[("name", col_name)])),
                )
                .children(input.map(|e| Input::new(&e).small().w_full()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            Self::csv_text_btn("csv-filter-regex", ".*", regex, true, pal)
                                .on_click(cx.listener(|v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter_regex = !u.filter_regex;
                                        }
                                    }
                                    v.csv_apply_filter(cx);
                                })),
                        )
                        .child(
                            Self::csv_text_btn("csv-filter-case", "Aa", cs, true, pal).on_click(
                                cx.listener(|v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter_cs = !u.filter_cs;
                                        }
                                    }
                                    v.csv_apply_filter(cx);
                                }),
                            ),
                        )
                        .child(div().flex_1())
                        .child(
                            Self::csv_text_btn(
                                "csv-filter-clear",
                                i18n::t("csv.filter.clear"),
                                false,
                                true,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    if let Some((_, tab)) = v.active_csv() {
                                        if let Some(u) = v.csv_ui.get_mut(&tab) {
                                            u.filter = None;
                                            u.filter_input = None;
                                        }
                                        if let Some(d) = v.csv_doc_of_mut(tab) {
                                            d.set_filter(col, None);
                                        }
                                        v.csv_touch(tab, cx);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if let Some(msg) = err {
                panel = panel.child(
                    div()
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.error))
                        .child(SharedString::from(msg)),
                );
            }
            out.push(Self::csv_menu_panel(
                "csv-filter",
                (x, y),
                pal,
                panel,
                window,
                cx,
            ));
        }
        // —— 单元格 / 行列右键菜单(只读态只保留复制) ——
        if let Some((x, y)) = self.csv_ui.get(&tab).and_then(|u| u.ctx) {
            let editable = self.csv_editable(tab);
            let cur = self.csv_cursor_cell(tab);
            let div_line = || {
                div()
                    .h(px(1.0))
                    .w_full()
                    .my(px(2.0))
                    .bg(theme::hexa(pal.split, 0.7))
            };
            let mut list = div().flex().flex_col().gap(px(2.0)).min_w(px(168.0));
            list = list
                .child(
                    csv_menu_item(
                        "csv-ctx-copy-cell",
                        i18n::t("csv.menu.copy_cell"),
                        false,
                        pal,
                    )
                    .on_click(cx.listener(|v, _e, _w, cx| {
                        v.csv_close_menus();
                        v.csv_copy(None, cx);
                    })),
                )
                .child(
                    csv_menu_item("csv-ctx-copy-row", i18n::t("csv.menu.copy_row"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.csv_close_menus();
                            v.csv_copy_row(None, cx);
                        })),
                )
                .child(
                    csv_menu_item("csv-ctx-copy-col", i18n::t("csv.menu.copy_col"), false, pal)
                        .on_click(cx.listener(|v, _e, _w, cx| {
                            v.csv_close_menus();
                            v.csv_copy_col(None, cx);
                        })),
                );
            if editable {
                if let Some(cur) = cur {
                    let row = cur.row;
                    list = list
                        .child(div_line())
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-above",
                                i18n::t("csv.menu.insert_row_above"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    v.csv_close_menus();
                                    v.csv_insert_row(Some(row), cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-below",
                                i18n::t("csv.menu.insert_row_below"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, _w, cx| {
                                    v.csv_close_menus();
                                    v.csv_insert_row(Some(row + 1), cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-append",
                                i18n::t("csv.menu.append_row"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_row(None, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-row-del",
                                i18n::t("csv.menu.delete_rows"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_request_delete_rows(cx);
                            })),
                        )
                        .child(div_line())
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-left",
                                i18n::t("csv.menu.insert_col_left"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_column(true, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-right",
                                i18n::t("csv.menu.insert_col_right"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_insert_column(false, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-rename",
                                i18n::t("csv.menu.rename_col"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(
                                move |v, _e, w, cx| {
                                    v.csv_close_menus();
                                    v.csv_begin_rename(w, cx);
                                },
                            )),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-left",
                                i18n::t("csv.menu.move_col_left"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_move_column(-1, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-right",
                                i18n::t("csv.menu.move_col_right"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_move_column(1, cx);
                            })),
                        )
                        .child(
                            csv_menu_item(
                                "csv-ctx-col-del",
                                i18n::t("csv.menu.delete_col"),
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|v, _e, _w, cx| {
                                v.csv_close_menus();
                                v.csv_request_delete_column(cx);
                            })),
                        );
                }
            }
            out.push(Self::csv_menu_panel(
                "csv-ctx",
                (x, y),
                pal,
                list,
                window,
                cx,
            ));
        }
        out
    }

    /// CSV 浮层外壳(点击空白关闭,内部点击不透传)
    fn csv_menu_panel(
        id: &'static str,
        (x, y): (f32, f32),
        pal: &'static Palette,
        content: impl IntoElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let vp = window.viewport_size();
        div()
            .id(SharedString::from(format!("{id}-overlay")))
            .absolute()
            .inset_0()
            // 关闭走「按下」而非单击:输入框拿焦点发生在按下阶段,
            // 若等释放才判点击,拖选文本/按住不动都会误关弹层。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, _e: &MouseDownEvent, _w, cx| {
                    v.csv_close_menus();
                    cx.stop_propagation();
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id(SharedString::from(format!("{id}-panel")))
                    .absolute()
                    .left(px((f32::from(vp.width) - 248.0).max(8.0).min(x.max(8.0))))
                    .top(px((y + 8.0).max(8.0)))
                    .w(px(232.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(6.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(theme::hex(pal.border))
                    .bg(theme::hex(pal.bg_elevated))
                    .shadow_lg()
                    // 按下阶段就拦住,别让点击穿透到下面的单元格(会进入编辑/抢焦点)
                    .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                        cx.stop_propagation()
                    })
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(content),
            )
            .into_any_element()
    }

    /// CSV 列宽拖拽覆盖层(与表格视图同款)
    fn render_csv_resize_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.csv_resize.as_ref()?;
        Some(
            div()
                .id("csv-resize-overlay")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, |_e: &MouseDownEvent, _w, cx| {
                    cx.stop_propagation()
                })
                .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _w, cx| {
                    let Some(r) = v.csv_resize.clone() else {
                        return;
                    };
                    let w = (r.start_w + (f32::from(e.position.x) - r.start_x)).clamp(48.0, 800.0);
                    let changed = match v.csv_doc_of_mut(r.tab) {
                        Some(d) => {
                            let diff = d.widths.get(&r.col).copied() != Some(w);
                            if diff {
                                d.set_column_width(r.col, w);
                            }
                            diff
                        }
                        None => false,
                    };
                    if changed {
                        if let Some(u) = v.csv_ui.get_mut(&r.tab) {
                            u.sizes = None;
                        }
                        cx.notify();
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|v, _e, _w, _cx| {
                        v.csv_resize = None;
                    }),
                )
                .into_any_element(),
        )
    }

    /// 开始拖拽列宽
    fn csv_begin_resize(
        &mut self,
        col: csv::ColumnId,
        start_x: f32,
        start_w: f32,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        self.csv_resize = Some(CsvResize {
            tab,
            col,
            start_x,
            start_w,
        });
        cx.notify();
    }

    /// 打开分隔符下拉
    fn csv_open_delim_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = Some((x, y));
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }

    /// 打开列显隐下拉
    fn csv_open_cols_menu(&mut self, x: f32, y: f32) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.cols_menu = Some((x, y));
            ui.delim_menu = None;
            ui.filter = None;
            ui.filter_input = None;
        }
    }

    /// 关闭全部 CSV 浮层
    fn csv_close_menus(&mut self) {
        if let Some((_, tab)) = self.active_csv() {
            let ui = self.csv_ui_mut(tab);
            ui.delim_menu = None;
            ui.cols_menu = None;
            ui.filter = None;
            ui.filter_input = None;
            ui.ctx = None;
        }
    }

    /// 打开列过滤弹层(带上该列已保存的条件)
    fn csv_open_filter_menu(
        &mut self,
        ix: usize,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(d) = self.csv_doc_of(tab) else {
            return;
        };
        let Some(col) = d.column_id_at(ix) else {
            return;
        };
        // 弹层回显该列已保存的条件(文本 / 正则 / 大小写敏感),而不是沿用上一次的全局开关
        let (text, regex, cs) = d
            .filters
            .get(&col)
            .map(|f| (f.text.clone(), f.regex, f.case_sensitive))
            .unwrap_or_default();
        // 先把正在编辑的单元格静默提交,避免旧输入框失焦时把焦点抢回根节点
        self.csv_commit_edit_quiet(cx);
        let ed =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("csv.filter.placeholder")));
        if !text.is_empty() {
            ed.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        cx.subscribe_in(&ed, window, |v, _e, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                v.csv_apply_filter(cx);
            }
        })
        .detach();
        // 打开即聚焦,⌘F 可直接输入条件
        let h = ed.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        let ui = self.csv_ui_mut(tab);
        ui.filter = Some((col, x, y));
        ui.filter_input = Some(ed);
        ui.filter_regex = regex;
        ui.filter_cs = cs;
        ui.delim_menu = None;
        ui.cols_menu = None;
        cx.notify();
    }

    /// 应用过滤弹层当前条件(立即重算可见行)
    fn csv_apply_filter(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some(col) = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.filter.map(|(c, _, _)| c))
        else {
            return;
        };
        let text = self
            .csv_ui
            .get(&tab)
            .and_then(|u| u.filter_input.clone())
            .map(|e| e.read(cx).value().to_string())
            .unwrap_or_default();
        let regex = self
            .csv_ui
            .get(&tab)
            .map(|u| u.filter_regex)
            .unwrap_or(false);
        let cs = self.csv_ui.get(&tab).map(|u| u.filter_cs).unwrap_or(false);
        let f = csv::ColumnFilter {
            text,
            regex,
            case_sensitive: cs,
        };
        let filter = if f.is_empty() { None } else { Some(f) };
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.set_filter(col, filter);
        }
        self.csv_touch(tab, cx);
    }

    /// 按内容重新探测分隔符(「自动」)
    fn csv_auto_delimiter(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let Some((text, prefer_tab)) = self.csv_doc_of(tab).map(|d| {
            let path = d.path.display().to_string();
            (
                d.original_text.clone().unwrap_or_else(|| d.to_text()),
                csv::Delimiter::for_path(&path) == Some(csv::Delimiter::Tab),
            )
        }) else {
            return;
        };
        let d = csv::detect_delimiter(&text, prefer_tab);
        self.csv_set_delimiter(d, cx);
    }

    /// 切换换行显示(设置项,重算行高)
    fn csv_toggle_wrap(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.wrap = !self.settings.csv.wrap;
        if let Some(tab) = self.active_csv().map(|(_, t)| t) {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.sizes = None;
                u.sig = 0;
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// 切换行号列显示
    fn csv_toggle_row_numbers(&mut self, cx: &mut Context<Self>) {
        self.settings.csv.show_row_numbers = !self.settings.csv.show_row_numbers;
        if let Some(tab) = self.active_csv().map(|(_, t)| t) {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.sizes = None;
                u.sig = 0;
                u.layout = None;
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// 检索结果跳转:在 matched 中循环,把命中行滚到视口中间,并解除跟随(egui 版同)
    fn jump_match(&mut self, next: bool, cx: &mut Context<Self>) {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        if t.matched.is_empty() {
            return;
        }
        let len = t.matched.len();
        let idx = if next {
            (t.match_cursor + 1) % len
        } else {
            (t.match_cursor + len - 1) % len
        };
        let real = t.matched[idx];
        // 过滤模式下命中行可能不可见,退化为不改位置;被折叠时先展开所在组
        let Some(row) = t.row_index(real) else {
            return;
        };
        t.match_cursor = idx;
        t.follow = false;
        self.rows_cache.invalidate();
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
        self.list.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify();
    }

    /// 行选中:普通点击重置为单行,Shift/⌘ 点击扩选(egui 版同)
    fn select_row(
        &mut self,
        li: usize,
        extend: bool,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if (extend || cmd) && t.sel_anchor.is_some() {
            t.sel_focus = Some(li);
        } else {
            t.sel_anchor = Some(li);
            t.sel_focus = Some(li);
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    /// 当前活动标签选中行的文本;无选区时返回 None
    fn selected_text(&self) -> Option<String> {
        self.tabs.get(self.active).and_then(Tab::selected_text)
    }

    /// 右键命中的行若不在当前选区内,先把它设为单行选区;
    /// 已在选区内则保留现有多行选择,避免右键破坏用户的选区
    fn select_row_for_context(&mut self, li: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        if t.sel_range().is_some_and(|(a, b)| li >= a && li <= b) {
            return;
        }
        t.sel_anchor = Some(li);
        t.sel_focus = Some(li);
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    /// 复制选中行的文本(⌘C);未选中时不动作
    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// 开始录制某动作的新快捷键(焦点交还根节点,否则收不到按键)
    fn begin_shortcut_capture(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = Some(action.to_string());
            d.sc_notice = Some(i18n::t("shortcut.record_hint").into());
        }
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    fn cancel_shortcut_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
        }
        cx.notify();
    }

    /// 写入新快捷键;与其他动作撞键时互换,保证一键一用
    fn assign_shortcut(&mut self, action: &str, spec: String, cx: &mut Context<Self>) {
        let old = self.settings.shortcut(action);
        let conflict = store::SHORTCUT_ACTIONS
            .iter()
            .map(|(a, desc)| (*a, *desc))
            .find(|(a, _)| *a != action && self.settings.shortcut(a) == spec);
        if let Some((other, _)) = conflict {
            self.settings.shortcuts.insert(other.to_string(), old);
        }
        self.settings
            .shortcuts
            .insert(action.to_string(), spec.clone());
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
            d.sc_notice = Some(match conflict {
                Some((_, desc)) => i18n::tf("shortcut.swapped", &[("desc", i18n::td(desc))]),
                None => i18n::tf("shortcut.set", &[("shortcut", shortcut_label(&spec))]),
            });
        }
        cx.notify();
    }

    fn reset_shortcut(&mut self, action: &str, cx: &mut Context<Self>) {
        self.settings.shortcuts.remove(action);
        self.schedule_save(cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.capture = None;
            d.sc_notice = Some(i18n::t("shortcut.restored").into());
        }
        cx.notify();
    }

    /// 根节点快捷键(egui 版同):⌘T 打开源、⌘W 关标签、⌘F 聚焦检索、⌘K 清屏、
    /// ⌘, 设置、⌘C 复制选中行、Esc 关弹层
    fn handle_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &e.keystroke;
        // CSV/TSV 文档视图有自己的按键语义(单元格导航 / 撤销 / 保存 / 复制粘贴)
        if matches!(self.dialog, Dialog::None)
            && self
                .settings_panel
                .as_ref()
                .and_then(|d| d.capture.clone())
                .is_none()
            && self.csv_handle_key(e, window, cx)
        {
            return;
        }
        if ks.key == "escape" {
            // 录制中优先取消录制
            if let Some(d) = self.settings_panel.as_mut() {
                if d.capture.take().is_some() {
                    d.sc_notice = Some(i18n::t("common.discard").into());
                    cx.notify();
                    return;
                }
            }
            if !matches!(self.dialog, Dialog::None) {
                self.close_dialog();
                cx.notify();
            } else if self.config_menu.is_some() {
                self.close_config_menu();
            } else if self.encoding_menu.is_some() {
                self.close_encoding_menu();
            } else if self.recents_confirm {
                self.welcome_cancel_clear(cx);
            }
            return;
        }
        // 快捷键录制:下一次带修饰键的组合写入设置
        if let Some(action) = self.settings_panel.as_ref().and_then(|d| d.capture.clone()) {
            let secondary = ks.modifiers.secondary(cx);
            match keystroke_spec(ks, secondary) {
                Some(spec) => self.assign_shortcut(&action, spec, cx),
                None => {
                    if let Some(d) = self.settings_panel.as_mut() {
                        d.sc_notice = Some(i18n::t("shortcut.modifier_required").into());
                    }
                    cx.notify();
                }
            }
            return;
        }
        // 普通分发:按设置里的绑定匹配(未改过时即默认 ⌘T/⌘W/…)
        let secondary = ks.modifiers.secondary(cx);
        let Some(spec) = keystroke_spec(ks, secondary) else {
            return;
        };
        let hit = store::SHORTCUT_ACTIONS
            .iter()
            .map(|(a, _)| *a)
            .find(|a| self.settings.shortcut(a) == spec);
        match hit {
            Some("new_tab") => self.add_blank_tab(window, cx),
            Some("close_tab") => self.close_tab(self.active, window, cx),
            Some("find") => {
                let h = self.search_input.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                cx.notify();
            }
            Some("clear") => self.clear_screen(cx),
            Some("settings") => self.open_settings_tab(None, window, cx),
            Some("copy_row") => self.copy_selection(cx),
            Some("save_code") => self.save_code(window, cx),
            _ => {}
        }
    }

    // ---- 主渲染 ----

    fn view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

impl Tab {
    /// 选中行范围(闭区间,真实行号);无选中时为 None
    fn sel_range(&self) -> Option<(usize, usize)> {
        let (a, b) = (self.sel_anchor?, self.sel_focus?);
        Some(if a <= b { (a, b) } else { (b, a) })
    }

    /// 选中行范围(闭区间)拼接文本;无选区、越界或全空时返回 None
    fn selected_text(&self) -> Option<String> {
        let (a, b) = self.sel_range()?;
        let rows = self.store.lines.get(a..=b)?;
        let text = rows
            .iter()
            .map(|l| l.text.as_ref())
            .collect::<Vec<_>>()
            .join("\n");
        (!text.is_empty()).then_some(text)
    }

    /// 检索是否处于激活状态(有查询词且编译成功)
    fn query_active(&self) -> bool {
        !self.query.is_empty() && self.matcher.is_some()
    }
}

/// 退出前把排队中的设置同步落盘，避免防抖窗口内的最后一次改动丢失；
/// 同时断开共享的 SSH 会话，不把连接留给系统回收
impl Drop for AppView {
    fn drop(&mut self) {
        if self.save_scheduled {
            store::save(&self.settings);
        }
        crate::session::close_all();
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 系统「打开方式」送达的文件:渲染帧取出打开(冷启动首帧即消费)
        #[cfg(target_os = "macos")]
        {
            let pending = take_pending_opens();
            if !pending.is_empty() {
                self.open_system_paths(pending);
                cx.notify();
            }
        }
        if let Some(cmd) = self.pending_menu.take() {
            match cmd {
                MenuCmd::About => {
                    self.open_settings_tab(None, window, cx);
                    self.settings_goto(7);
                }
                MenuCmd::Settings => {
                    self.open_settings_tab(None, window, cx);
                    self.settings_goto(0);
                }
                MenuCmd::Help => {
                    self.open_settings_tab(None, window, cx);
                    self.settings_goto(6);
                }
            }
            cx.notify();
        }
        self.view(window, cx)
    }
}

/// 修饰键键名(单独按下时不应生成组合)
const MODIFIER_KEYS: [&str; 9] = [
    "shift", "control", "ctrl", "alt", "option", "platform", "cmd", "meta", "fn",
];

/// 从按键事件生成规格字符串(如 "secondary+shift+k");无修饰键或只按修饰键返回 None
fn keystroke_spec(ks: &Keystroke, secondary: bool) -> Option<String> {
    let key = ks.key.to_ascii_lowercase();
    if key.is_empty() || MODIFIER_KEYS.contains(&key.as_str()) {
        return None;
    }
    let m = &ks.modifiers;
    let mut parts: Vec<&str> = Vec::new();
    if secondary {
        parts.push("secondary");
    }
    if m.control && !secondary {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    if m.shift {
        parts.push("shift");
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("{}+{}", parts.join("+"), key))
}

/// 规格 → 展示文本(macOS 用符号,其他平台用 Ctrl/Alt/Shift)
fn shortcut_label(spec: &str) -> String {
    let mac = cfg!(target_os = "macos");
    spec.split('+')
        .filter(|t| !t.is_empty())
        .map(|t| match t {
            "secondary" => if mac { "⌘" } else { "Ctrl" }.to_string(),
            "ctrl" => if mac { "⌃" } else { "Ctrl" }.to_string(),
            "alt" => if mac { "⌥" } else { "Alt" }.to_string(),
            "shift" => if mac { "⇧" } else { "Shift" }.to_string(),
            k => k.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 规格 → 键帽序列(设置页展示)
fn shortcut_caps(spec: &str, pal: &'static Palette) -> AnyElement {
    let mac = cfg!(target_os = "macos");
    let mut row = div().flex().items_center().gap(px(4.0));
    for tok in spec.split('+').filter(|t| !t.is_empty()) {
        let label = match tok {
            "secondary" => if mac { "⌘" } else { "Ctrl" }.to_string(),
            "ctrl" => if mac { "⌃" } else { "Ctrl" }.to_string(),
            "alt" => if mac { "⌥" } else { "Alt" }.to_string(),
            "shift" => if mac { "⇧" } else { "Shift" }.to_string(),
            k => k.to_ascii_uppercase(),
        };
        row = row.child(keycap(&label, pal));
    }
    row.into_any_element()
}

/// 键帽(快捷键展示用,不可点击)
fn keycap(text: &str, pal: &'static Palette) -> AnyElement {
    div()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .bg(theme::hex(pal.bg_input))
        .text_size(px(theme::scaled(10.5)))
        .text_color(theme::hex(pal.text2))
        .child(text.to_string())
        .into_any_element()
}

/// 字节数转人类可读文本(日志加载 banner 用)
fn fmt_mb(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if b as f64 >= MB {
        format!("{:.1} MB", b as f64 / MB)
    } else {
        format!("{} KB", (b as f64 / 1024.0).ceil() as u64)
    }
}

// ---- 设置页小部件(VS Code 风格) ----

/// 设置页一行:左侧标题/说明,右侧控件
/// 查询 GitHub 最新发布(blocking,调用方必须放到独立线程)。
///
/// 404(尚无发布 / 仓库未公开)与缺 `tag_name` 都返回 `Ok(None)`,按「没有更新」处理;
/// 其余非 2xx 与网络错误返回可读错误文本。只发版本号作 User-Agent,不上报任何本地信息。
fn fetch_latest_release() -> Result<Option<Release>, String> {
    // reqwest 默认走系统/环境代理(HTTPS_PROXY 等),国内网络由用户自行配置
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(concat!("logview/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        // 403/429 多半不是「仓库没权限」:匿名接口按出口 IP 计数(60 次/小时),公司/校园
        // NAT、公共 VPN 或代理网关都会让额度被别人吃掉,也有的网关直接回 403。
        // 先把响应头与正文取出来,再翻译成人话,避免用户只看到一句「HTTP 403」。
        let remaining = header_u64(resp.headers(), "x-ratelimit-remaining");
        let reset_at = header_u64(resp.headers(), "x-ratelimit-reset");
        let retry_after = header_u64(resp.headers(), "retry-after");
        let body = resp.text().unwrap_or_default();
        return Err(update_failure_text(
            status.as_u16(),
            remaining,
            reset_at,
            retry_after,
            &body,
            now_unix(),
        ));
    }
    let body = resp.text().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let tag = v["tag_name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if tag.is_empty() {
        return Ok(None);
    }
    let url = v["html_url"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| format!("{REPO_URL}/releases"));
    Ok(Some(Release { tag, url }))
}

/// 读取响应头里的整数;缺失或不是数字都返回 `None`
fn header_u64(headers: &reqwest::header::HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// GitHub 是否在限流:主限流会把 `x-ratelimit-remaining` 打成 0,
/// 次级限流(abuse 检测)没这个头,只能看正文措辞。
/// 只有 403/429 才可能是限流:2xx 带 remaining=0 只说明最后一个额度刚用完。
fn looks_rate_limited(status: u16, remaining: Option<u64>, body: &str) -> bool {
    if status != 403 && status != 429 {
        return false;
    }
    status == 429 || remaining == Some(0) || body.to_ascii_lowercase().contains("rate limit")
}

/// 还要等多久(分钟):优先 `Retry-After`,其次按配额重置时间估算;至少 1 分钟。
fn retry_minutes(reset_at: Option<u64>, retry_after: Option<u64>, now: u64) -> Option<u64> {
    let secs = retry_after.or_else(|| reset_at.map(|t| t.saturating_sub(now)))?;
    Some(secs.div_ceil(60).max(1))
}

/// 把更新检查的失败响应翻成用户能据以行动的一句话
fn update_failure_text(
    status: u16,
    remaining: Option<u64>,
    reset_at: Option<u64>,
    retry_after: Option<u64>,
    body: &str,
    now: u64,
) -> String {
    if looks_rate_limited(status, remaining, body) {
        // 额度按网络出口计算,换网络(手机热点)通常立刻可用,所以把这条出路一并写出来
        return match retry_minutes(reset_at, retry_after, now) {
            Some(mins) => i18n::tf("about.update.rate_limit", &[("mins", mins.to_string())]),
            None => i18n::t("about.update.rate_limit.plain").to_string(),
        };
    }
    if status == 403 {
        return i18n::t("about.update.forbidden").to_string();
    }
    format!("HTTP {status}")
}

/// 标题栏更新提示的到期时间:「已是最新」3 秒后隐藏;有更新/失败保持显示
fn bar_update_deadline(state: &UpdateState, now: Instant) -> Option<Instant> {
    matches!(state, UpdateState::Latest(_)).then(|| now + Duration::from_secs(3))
}

/// 拆语义化版本:`v1.2.3-rc.1` → ([1, 2, 3], Some("rc.1"))
fn split_version(s: &str) -> (Vec<u64>, Option<String>) {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (s, None),
    };
    let nums = core
        .split('.')
        .map(|p| p.trim().parse::<u64>().unwrap_or(0))
        .collect();
    (nums, pre)
}

/// `a` 是否比 `b` 新:缺失段补 0;核心号相同时预发布低于正式版,预发布之间按字符串比。
fn version_newer(a: &str, b: &str) -> bool {
    let (mut an, ap) = split_version(a);
    let (mut bn, bp) = split_version(b);
    an.resize(3, 0);
    bn.resize(3, 0);
    match an.cmp(&bn) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (ap, bp) {
            (None, Some(_)) => true,
            (Some(_), None) => false,
            (Some(x), Some(y)) => x > y,
            (None, None) => false,
        },
    }
}

fn settings_row(
    pal: &'static Palette,
    title: impl Into<SharedString>,
    desc: Option<SharedString>,
    control: AnyElement,
) -> AnyElement {
    let title: SharedString = title.into();
    let mut left = div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .flex_1()
        .min_w(px(0.0))
        .child(
            div()
                .text_size(px(theme::scaled(13.0)))
                .text_color(theme::hex(pal.text1))
                .child(title),
        );
    if let Some(desc) = desc {
        left = left.child(
            div()
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text2))
                .child(desc),
        );
    }
    div()
        .flex()
        .items_center()
        .gap(px(24.0))
        .px(px(16.0))
        .py(px(11.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .child(left)
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

// 分组内容区在瀑布流里随内容自然撑开(不再限高/块内滚动)

/// 设置页分组卡片:标题栏(可带右上角动作)+ 若干设置行
///
/// 卡片高度随内容自然撑开,由页面级瀑布流统一滚动,块内不再限高/滚动。
fn settings_group(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
    pal: &'static Palette,
) -> AnyElement {
    let title: SharedString = title.into();
    let mut head = div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(8.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .bg(theme::hex(pal.fill))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(theme::scaled(11.5)))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme::hex(pal.text2))
                .child(title),
        );
    if let Some(action) = action {
        head = head.child(div().flex_shrink_0().child(action));
    }
    div()
        .id(id)
        .flex()
        .flex_col()
        // 滚动容器是 flex 列,卡片必须禁止收缩,否则内容会被裁切
        .flex_shrink_0()
        .rounded(px(8.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .bg(theme::hex(pal.bg_bar))
        .overflow_hidden()
        .child(head)
        .child(div().flex().flex_col().children(rows))
        .into_any_element()
}

/// 设置项搜索匹配(标题/说明/关键词任一包含即命中,忽略大小写)
fn setting_hit(q: &str, parts: &[&str]) -> bool {
    q.is_empty() || parts.iter().any(|p| p.to_lowercase().contains(q))
}

/// 由页面滚动位置算出当前视野所在的分类下标。
///
/// `section_ix[sec]` 是该分类在页面滚动容器里的顶层子项下标(usize::MAX = 搜索态下无命中);
/// 取 top 已越过视野顶线(留 64px 阈值,避开固定页头)的最后一个分类。
fn settings_section_at(page: &ScrollHandle, section_ix: &[usize]) -> usize {
    // child_bounds 记录的是未施加滚动的容器内布局坐标(首个子项从内容原点起算),
    // 当前视野顶线 = 已滚过的距离(-offset.y) + 阈值(避开固定页头)
    const HEAD_THRESHOLD: f32 = 64.0;
    let probe = f32::from(-page.offset().y) + HEAD_THRESHOLD;
    let mut cur = 0usize;
    for (sec, &ix) in section_ix.iter().enumerate() {
        if ix == usize::MAX {
            continue;
        }
        let Some(bounds) = page.bounds_for_item(ix) else {
            continue;
        };
        if f32::from(bounds.top()) <= probe {
            cur = sec;
        }
    }
    cur
}

/// 是否为认证类错误(SSH 认证失败 / HTTP 401·403):需要让用户重填凭据
fn is_auth_error(msg: &str) -> bool {
    msg.contains("认证失败") || msg.contains("HTTP 401") || msg.contains("HTTP 403")
}

/// URL 认证方式的中文标签(设置页凭据列表用)
fn http_auth_label(k: crate::source::HttpAuthKind) -> &'static str {
    use crate::source::HttpAuthKind as K;
    match k {
        K::None => i18n::t("http.auth.none"),
        K::Basic => "Basic",
        K::Bearer => "Bearer",
        K::ApiKey => "API Key",
        K::Header => i18n::t("http.header.custom"),
    }
}

/// SSH 表单校验:主机/用户名、远程路径、端口依次校验,返回第一条错误
/// 远程路径浏览的起点:输入以 `/` 结尾视为目录本身,否则取其所在目录
fn browse_start_dir(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        // 空路径:从家目录开始
        return String::new();
    }
    if p.ends_with('/') {
        return p.to_string();
    }
    match p.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => p[..i].to_string(),
        None => String::new(),
    }
}

/// 拼接远端路径:空目录名返回相对名,根目录不出现 `//`
fn remote_join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir == "/" {
        return format!("/{name}");
    }
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// 远端路径的上一级;根目录与空路径没有上一级
fn remote_parent(dir: &str) -> Option<String> {
    let d = dir.trim_end_matches('/');
    if d.is_empty() {
        return None;
    }
    match d.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(i) => Some(d[..i].to_string()),
        None => None,
    }
}

fn validate_ssh(host: &str, user: &str, path: &str, port_txt: &str) -> Option<String> {
    if host.trim().is_empty() || user.trim().is_empty() {
        return Some(i18n::t("validation.host_user_required").to_string());
    }
    if path.trim().is_empty() {
        return Some(i18n::t("validation.remote_path_required").to_string());
    }
    validate_ssh_conn(host, user, port_txt)
}

/// SSH 命令模式:不需要远程路径
fn validate_ssh_conn(host: &str, user: &str, port_txt: &str) -> Option<String> {
    if host.trim().is_empty() || user.trim().is_empty() {
        return Some(i18n::t("validation.host_user_required").to_string());
    }
    match port_txt.trim().parse::<u16>() {
        Ok(p) if p > 0 => None,
        Ok(_) => Some(i18n::t("validation.port_range").to_string()),
        Err(e) => Some(i18n::tf("error.port_invalid", &[("e", e.to_string())])),
    }
}

/// 由参数生成命令执行计划(预设按当前字段值重新展开,避免沿用旧 PID)
/// 切分并标注某个来源的一批字节(时间线用)
///
/// 残行、级别继承链、时间继承链都留在这个来源里:合并不打断各源自己的续行语义
fn parse_member_block(
    member: &mut TlSrc,
    engine: &Engine,
    cols: &crate::columns::Engine,
    data: &[u8],
    at: Option<i64>,
    src: u8,
) -> (Vec<crate::lines::Line>, Vec<crate::lines::FieldSpans>) {
    let texts = member.splitter.push(data);
    let mut prev = member.prev_level;
    let mut block = Vec::with_capacity(texts.len());
    let mut spans = Vec::with_capacity(texts.len());
    for text in texts {
        let (line, fields) = crate::lines::annotate(
            text,
            engine,
            cols,
            Some(&mut member.stamp),
            at,
            src,
            &mut prev,
        );
        block.push(line);
        spans.push(fields);
    }
    member.prev_level = prev;
    (block, spans)
}

/// 源的时间锚点(Unix 毫秒):本地文件用 mtime,缺日期的时间戳据此补齐;
/// 其余源没有可用的历史时间,取打开时刻
fn source_anchor_ms(params: &SourceParams) -> i64 {
    if let SourceParams::Local { path } = params {
        if let Ok(md) = std::fs::metadata(path) {
            if let Ok(t) = md.modified() {
                if let Ok(d) = t.duration_since(std::time::UNIX_EPOCH) {
                    return d.as_millis() as i64;
                }
            }
        }
    }
    crate::timestamps::now_ms()
}

fn command_plan(settings: &Settings, params: &SourceParams) -> Option<CommandPlan> {
    let SourceParams::Command {
        argv,
        preset,
        values,
        raw,
        ..
    } = params
    else {
        return None;
    };
    match preset
        .as_ref()
        .and_then(|id| command::find(&settings.command_presets, id))
    {
        Some(p) => command::plan(p, values).ok(),
        None => Some(CommandPlan {
            argv: argv.clone(),
            resolve: Vec::new(),
            maps: Vec::new(),
            raw: *raw,
        }),
    }
}

/// 参数对应的钥匙串 key:SSH 命令复用主机凭据(与文件源同一个条目)
fn key_of_params(p: &SourceParams) -> Option<String> {
    secrets::key_of(p).or_else(|| match p {
        SourceParams::Command {
            target: ExecTarget::Ssh {
                host, port, user, ..
            },
            ..
        } => Some(secrets::ssh_key(user, host, *port)),
        _ => None,
    })
}

/// 命令表单 → 源参数
fn command_params(
    fields: &CmdFields,
    presets: &[CommandPreset],
    local: bool,
    target: ExecTarget,
    cx: &Context<AppView>,
) -> Result<SourceParams, String> {
    let restart = fields.restart;
    let Some(id) = fields.preset.as_deref() else {
        let text = fields.text.read(cx).value().trim().to_string();
        if text.is_empty() {
            return Err(i18n::t("validation.command_required").into());
        }
        let argv = if local {
            command::split_argv(&text)?
        } else {
            vec![text]
        };
        if argv.is_empty() {
            return Err(i18n::t("validation.command_required").into());
        }
        return Ok(SourceParams::Command {
            target,
            argv,
            preset: None,
            values: BTreeMap::new(),
            restart,
            raw: !local,
        });
    };
    let p = command::find_for(presets, local, id).ok_or(i18n::t("error.command.preset_missing"))?;
    let mut values = BTreeMap::new();
    for (f, e) in &fields.inputs {
        values.insert(f.key.clone(), e.read(cx).value().to_string());
    }
    let plan = command::plan(p, &values)?;
    Ok(SourceParams::Command {
        target,
        argv: plan.argv,
        preset: Some(p.id.clone()),
        values,
        restart,
        raw: false,
    })
}

/// 选择器行的点击回调(点击 = 选中该行,None = 自定义)
type PresetRowClick = Box<dyn Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static>;
/// 选择器行的右键菜单构造(context_menu 闭包签名)
type PresetRowMenu =
    Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static>;

/// 预设选择器左列:过滤框 + 可滚动预设列表 + 管理入口。
/// 「自定义」恒在顶部;预设按 收藏 → 热度 排序,收藏项带 ★,右键可收藏/禁用。
fn preset_picker(
    cx: &Context<AppView>,
    presets: &[CommandPreset],
    local: bool,
    fields: &CmdFields,
    pal: &'static Palette,
    on_pick: impl Fn(&mut AppView, Option<String>, &mut Window, &mut Context<AppView>) + Clone + 'static,
) -> AnyElement {
    let query = fields.filter.read(cx).value().trim().to_lowercase();
    // 名称按当前语言的反查译文匹配,预设 id 也可作为关键词
    let list: Vec<&CommandPreset> = command::picker_presets(presets, local)
        .into_iter()
        .filter(|p| {
            query.is_empty()
                || i18n::td(&p.name).to_lowercase().contains(&query)
                || p.id.to_lowercase().contains(&query)
        })
        .collect();
    let ent = cx.entity();

    // 单行:★ 占位(14px)保证名称对齐;选中高亮,悬停变色
    let row_el = |cx: &Context<AppView>,
                  id: SharedString,
                  name: &str,
                  favorite: bool,
                  selected: bool,
                  on_click: PresetRowClick,
                  menu: Option<PresetRowMenu>|
     -> AnyElement {
        let row = div()
            .id(id)
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(12.0)))
            .bg(if selected {
                theme::hex(pal.bg_selected)
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if selected {
                theme::hex(pal.text1)
            } else {
                theme::hex(pal.text2)
            })
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                div()
                    .w(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(if favorite {
                        svg()
                            .path("icons/star.svg")
                            .w(px(12.0))
                            .h(px(12.0))
                            .flex_shrink_0()
                            .text_color(theme::hex(pal.warning))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name.to_string()),
            )
            .on_click(cx.listener(move |v, _e, w, cx| on_click(v, w, cx)));
        // context_menu 会包一层元素,不能回赋给 row,按有无菜单分别收尾
        if let Some(menu) = menu {
            row.context_menu(move |m, w, cx| menu(m, w, cx))
                .into_any_element()
        } else {
            row.into_any_element()
        }
    };

    let mut rows: Vec<AnyElement> = vec![row_el(
        cx,
        SharedString::from(format!("cmd-pick-{local}-custom")),
        i18n::t("configs.custom_tag"),
        false,
        fields.preset.is_none(),
        Box::new({
            let f = on_pick.clone();
            move |v, w, cx| f(v, None, w, cx)
        }),
        None,
    )];
    for p in &list {
        let id = p.id.clone();
        let fav = p.favorite;
        // 菜单闭包要求 'static:每行克隆一份 Entity 句柄进闭包
        let ent_menu = ent.clone();
        let name = i18n::td(&p.name).to_string();
        rows.push(row_el(
            cx,
            SharedString::from(format!("cmd-pick-{local}-{}", p.id)),
            &name,
            fav,
            fields.preset.as_deref() == Some(p.id.as_str()),
            Box::new({
                let f = on_pick.clone();
                let id = id.clone();
                move |v, w, cx| f(v, Some(id.clone()), w, cx)
            }),
            Some(Box::new(move |menu, _w, _cx| {
                menu.item(
                    PopupMenuItem::new(if fav {
                        i18n::t("presets.unfavorite")
                    } else {
                        i18n::t("presets.favorite")
                    })
                    .on_click({
                        let ent = ent_menu.clone();
                        let id = id.clone();
                        move |_, _, cx| {
                            ent.update(cx, |v, cx| v.preset_toggle_favorite(&id, cx));
                        }
                    }),
                )
                .item(
                    PopupMenuItem::new(if fav {
                        i18n::t("presets.disable")
                    } else {
                        i18n::t("presets.enable")
                    })
                    .on_click({
                        let ent = ent_menu.clone();
                        let id = id.clone();
                        move |_, _, cx| {
                            ent.update(cx, |v, cx| v.preset_toggle_disabled(&id, cx));
                        }
                    }),
                )
            })),
        ));
    }
    if list.is_empty() {
        rows.push(
            div()
                .px(px(8.0))
                .py(px(5.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("presets.picker_empty"))
                .into_any_element(),
        );
    }

    div()
        .w(px(184.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(8.0))
        // 靠 flex 行的默认 stretch 撑满对面列的高度,底部「管理预设」才能沉底
        .self_stretch()
        .px(px(12.0))
        .py(px(14.0))
        .border_r_1()
        .border_color(theme::hex(pal.split))
        .bg(theme::hex(pal.bg_bar))
        .child(Input::new(&fields.filter).small())
        .child(
            div()
                .id(SharedString::from(format!("preset-picker-{local}")))
                .track_scroll(&fields.picker_scroll)
                .max_h(px(theme::scaled(PRESET_PICKER_MAX_H)))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .overflow_y_scroll()
                .children(rows),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .items_end()
                .child(
                    div()
                        .id(SharedString::from(format!("preset-manage-{local}")))
                        .cursor(CursorStyle::PointingHand)
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .hover(|s| s.text_color(theme::hex(pal.text1)))
                        .child(i18n::t("presets.manage"))
                        .on_click(cx.listener(|v, _e, w, cx| {
                            v.open_settings_tab(None, w, cx);
                            v.settings_goto(SETTINGS_PRESET_PAGE);
                        })),
                )
                .into_any_element(),
        )
        .into_any_element()
}

/// 命令表单右列行(字段/自定义命令 + 运行预览 + 自动重试 + 提示)
fn command_field_rows(
    cx: &Context<AppView>,
    presets: &[CommandPreset],
    local: bool,
    fields: &CmdFields,
    pal: &'static Palette,
    hint: &'static str,
    on_restart: impl Fn(&mut AppView) + 'static,
) -> Vec<AnyElement> {
    fn label(text: &str, pal: &'static Palette) -> AnyElement {
        div()
            .w(px(88.0))
            .flex_shrink_0()
            .text_right()
            .text_size(px(theme::scaled(12.0)))
            .text_color(theme::hex(pal.text2))
            .child(text.to_string())
            .into_any_element()
    }

    let mut rows: Vec<AnyElement> = Vec::new();
    let selected = fields
        .preset
        .as_deref()
        .and_then(|id| command::find_for(presets, local, id));
    match selected {
        None => {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("source.command"), pal))
                    .child(div().flex_1().child(Input::new(&fields.text).small()))
                    .into_any_element(),
            );
        }
        Some(p) => {
            for (f, e) in &fields.inputs {
                let key = f.key.clone();
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(&i18n::td(&f.label), pal))
                    .child(div().flex_1().child(Input::new(e).small()));
                if local && f.suggest.is_some() {
                    let k = key.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("cmd-suggest-{local}-{key}")))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(theme::hex(pal.border))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text2))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("suggest.open"))
                            .on_click(
                                cx.listener(move |v, _e, w, cx| v.suggest_open(k.clone(), w, cx)),
                            ),
                    );
                }
                rows.push(row.into_any_element());
                // 候选面板贴在所属字段下方
                if let Some(panel) = fields.suggest.as_ref().filter(|s| s.key == key) {
                    rows.push(suggest_panel(cx, panel, pal));
                }
            }
            let mut values = BTreeMap::new();
            for (f, e) in &fields.inputs {
                values.insert(f.key.clone(), e.read(cx).value().to_string());
            }
            if let Ok(plan) = command::plan(p, &values) {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf(
                            "command.will_run",
                            &[("cmd", command::display(&plan.argv))],
                        ))
                        .into_any_element(),
                );
            }
        }
    }

    rows.push(
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(88.0)).flex_shrink_0())
            .child(
                switch_el(
                    if local {
                        "cmd-restart"
                    } else {
                        "ssh-cmd-restart"
                    },
                    fields.restart,
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, _cx| on_restart(v))),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("command.restart_hint")),
            )
            .into_any_element(),
    );
    rows.push(
        div()
            .pl(px(96.0))
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(pal.text3))
            .child(hint)
            .into_any_element(),
    );
    rows
}

/// 候选值面板:过滤框 + 通配匹配/应用 + 候选列表(多选时逐项勾选)
fn suggest_panel(cx: &Context<AppView>, panel: &SuggestPanel, pal: &'static Palette) -> AnyElement {
    let q = panel.query.read(cx).value().to_string();
    let hits = command::filter_candidates(&panel.options, &q);
    let picked_n = panel.picked.len();

    let head = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().flex_1().child(Input::new(&panel.query).small()))
        .child(
            div()
                .id("suggest-match")
                .cursor(CursorStyle::PointingHand)
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text2))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(i18n::t("suggest.match"))
                .on_click(cx.listener(|v, _e, _w, cx| v.suggest_match(cx))),
        )
        .child(
            div()
                .id("suggest-apply")
                .cursor(CursorStyle::PointingHand)
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme::hex(pal.primary))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.primary))
                .child(i18n::t("suggest.apply"))
                .on_click(cx.listener(|v, _e, w, cx| v.suggest_apply(w, cx))),
        )
        .child(
            div()
                .id("suggest-close")
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(12.0)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child("×")
                .on_click(cx.listener(|v, _e, _w, _cx| v.suggest_close())),
        );

    let status = if panel.loading {
        Some((i18n::t("suggest.loading").to_string(), pal.text3))
    } else if let Some(e) = &panel.err {
        Some((i18n::td(e), pal.error))
    } else if picked_n > 0 {
        Some((
            i18n::tf("suggest.picked", &[("n", picked_n.to_string())]),
            pal.text2,
        ))
    } else {
        None
    };

    let mut items: Vec<AnyElement> = Vec::new();
    if !panel.loading {
        for name in hits.iter().take(200) {
            let picked = panel.picked.iter().any(|s| s == name.as_str());
            let n = (*name).clone();
            items.push(
                div()
                    .id(SharedString::from(format!("suggest-{name}")))
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .text_size(px(theme::scaled(11.0)))
                            .text_color(theme::hex(pal.primary))
                            .child(if picked { "✓" } else { "" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::scaled(12.0)))
                            .text_color(theme::hex(pal.text1))
                            .child((**name).clone()),
                    )
                    .on_click(cx.listener(move |v, _e, w, cx| v.suggest_pick(n.clone(), w, cx)))
                    .into_any_element(),
            );
        }
        if items.is_empty() {
            items.push(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(theme::scaled(11.5)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("suggest.empty"))
                    .into_any_element(),
            );
        }
    }

    let mut box_ = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pl(px(96.0))
        .child(head);
    if let Some((text, color)) = status {
        box_ = box_.child(
            div()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(color))
                .child(text),
        );
    }
    box_.child(
        div()
            .id("suggest-list")
            .max_h(px(180.0))
            .overflow_y_scroll()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .p(px(4.0))
            .children(items),
    )
    .into_any_element()
}

/// 日志地址校验:不能为空,且必须是 http/https
fn validate_url_addr(url: &str) -> Option<String> {
    let u = url.trim();
    if u.is_empty() {
        return Some(i18n::t("validation.url_required").to_string());
    }
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Some(i18n::t("validation.url_scheme").to_string());
    }
    None
}

/// 设置页数字输入(右侧单位)
///
/// 用步进组件:两侧 −/+ 按钮、上下键都能按步长增减;数值居中,单位紧跟右侧。
fn num_input(
    e: &Entity<InputState>,
    w: f32,
    unit: &'static str,
    pal: &'static Palette,
) -> AnyElement {
    num_input_ex(e, w, unit, pal, false)
}

/// 数字输入(可禁用):折叠行数在未开启「跟随上一条级别」时不可编辑
fn num_input_ex(
    e: &Entity<InputState>,
    w: f32,
    unit: &'static str,
    pal: &'static Palette,
    disabled: bool,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(number_field(e, w, disabled));
    if !unit.is_empty() {
        row = row.child(
            div()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.text3))
                .child(unit),
        );
    }
    row.into_any_element()
}

/// 数字输入本体:宽度含两侧步进按钮,数值由组件居中显示
fn number_field(e: &Entity<InputState>, w: f32, disabled: bool) -> AnyElement {
    NumberInput::new(e)
        .small()
        .w(px(w))
        .disabled(disabled)
        .into_any_element()
}

/// 颜色单元:色块(点击打开取色器)+ hex 输入框
fn color_cell(pick: &Entity<ColorPickerState>, input: &Entity<InputState>, w: f32) -> AnyElement {
    div()
        .w(px(w))
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(ColorPicker::new(pick).small())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .child(Input::new(input).small().w_full()),
        )
        .into_any_element()
}

/// 设置页文本输入
/// 新建一个带初值的单行输入框(预设字段编辑用)
fn new_input(v: &str, window: &mut Window, cx: &mut Context<AppView>) -> Entity<InputState> {
    let e = cx.new(|cx| InputState::new(window, cx));
    e.update(cx, |s, cx| s.set_value(v.to_string(), window, cx));
    e
}

/// 新建一个带初值的 argv 文本域(一行一个参数)
fn new_argv(v: &[String], window: &mut Window, cx: &mut Context<AppView>) -> Entity<TextareaState> {
    let e = cx.new(|cx| TextareaState::new(window, cx).rows(3).soft_wrap(false));
    e.update(cx, |s, cx| {
        s.set_value(crate::command::argv_to_text(v), window, cx)
    });
    e
}

fn text_input(e: &Entity<InputState>, w: f32) -> AnyElement {
    div()
        .w(px(w))
        .child(Input::new(e).small())
        .into_any_element()
}

// ---- 弹层通用小部件 ----

/// antd 风格分段选择(高亮/过滤、源类型等)
fn segmented<F>(
    cx: &Context<AppView>,
    id: &'static str,
    options: &[&str],
    sel: usize,
    pal: &'static Palette,
    on_change: F,
) -> AnyElement
where
    F: Fn(&mut AppView, usize) + Clone + 'static,
{
    let mut row = div()
        .id(SharedString::from(format!("{id}-seg")))
        .flex()
        .rounded(px(6.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .overflow_hidden();
    for (i, label) in options.iter().enumerate() {
        let f = on_change.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!("{id}-seg-{i}")))
                .cursor(CursorStyle::PointingHand)
                .px(px(12.0))
                .py(px(3.0))
                .text_size(px(theme::scaled(12.0)))
                .bg(if i == sel {
                    theme::hex(pal.bg_selected)
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if i == sel {
                    theme::hex(pal.text1)
                } else {
                    theme::hex(pal.text2)
                })
                .child(SharedString::from((*label).to_string()))
                .on_click(cx.listener(move |v, _e, _w, _cx| f(v, i))),
        );
    }
    row.into_any_element()
}

/// antd 开关(视觉 + 点击在调用处接)
fn switch_el(id: impl Into<ElementId>, on: bool, pal: &'static Palette) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .relative()
        .w(px(34.0))
        .h(px(18.0))
        .rounded_full()
        .bg(if on {
            theme::hex(pal.primary)
        } else {
            theme::hex(pal.fill_hover)
        })
        .child(
            div()
                .absolute()
                .top(px(2.0))
                .left(if on { px(17.0) } else { px(2.0) })
                .size(px(14.0))
                .rounded_full()
                .bg(theme::hex(if on { pal.on_primary } else { pal.text3 })),
        )
}

/// 时间线「添加来源」的四个入口(空引导页与添加弹窗共用)
fn timeline_source_links(
    pal: &'static Palette,
    cx: &mut Context<AppView>,
    ti: usize,
) -> AnyElement {
    fn entry(
        id: &'static str,
        label: &str,
        pal: &'static Palette,
        f: impl Fn(&mut AppView, &ClickEvent, &mut Window, &mut Context<AppView>) + 'static,
        cx: &Context<AppView>,
    ) -> AnyElement {
        div()
            .id(id)
            .cursor(CursorStyle::PointingHand)
            .px(px(14.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::hex(pal.border))
            .text_size(px(theme::scaled(12.5)))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(label.to_string())
            .on_click(cx.listener(f))
            .into_any_element()
    }
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .child(entry(
            "tl-src-file",
            i18n::t("timeline.src.file"),
            pal,
            move |v, _e, _w, cx| v.timeline_browse(ti, cx),
            cx,
        ))
        .child(entry(
            "tl-src-ssh",
            "SSH",
            pal,
            move |v, _e, window, cx| v.open_ssh_dialog(window, cx),
            cx,
        ))
        .child(entry(
            "tl-src-url",
            "URL",
            pal,
            move |v, _e, window, cx| v.open_url_dialog(window, cx),
            cx,
        ))
        .child(entry(
            "tl-src-cmd",
            i18n::t("source.command"),
            pal,
            move |v, _e, window, cx| v.open_cmd_dialog(window, cx),
            cx,
        ))
        .into_any_element()
}

/// 时间线来源短标记:取标签前两个字符(行首色标)
fn tl_badge(label: &str) -> String {
    label.chars().take(2).collect()
}

/// 时间线来源颜色:借用 ANSI 调色板按序号循环,同一标签页内可区分
fn tl_color(pal: &'static Palette, idx: usize) -> Hsla {
    theme::hex(pal.ansi[idx % pal.ansi.len()])
}

/// 对话框按钮(primary=主题色实底)
fn dlg_btn(
    id: &'static str,
    label: &'static str,
    primary: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(14.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .text_size(px(theme::scaled(12.5)))
        .child(label);
    if primary {
        base.bg(theme::hex(pal.primary))
            .text_color(theme::hex(pal.on_primary))
            .hover(|s| s.opacity(0.88))
    } else {
        base.border_1()
            .border_color(theme::hex(pal.border))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
    }
}

/// 设置页动态按钮(文案固定、id 可变)
fn host_btn(
    id: SharedString,
    label: &'static str,
    primary: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let base = div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .px(px(12.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .text_size(px(theme::scaled(12.0)))
        .child(label);
    if primary {
        base.bg(theme::hex(pal.primary))
            .text_color(theme::hex(pal.on_primary))
            .hover(|s| s.opacity(0.88))
    } else {
        base.border_1()
            .border_color(theme::hex(pal.border))
            .text_color(theme::hex(pal.text1))
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
    }
}

/// 对话框标题行(右侧 × 关闭)
fn dlg_header(
    title: &'static str,
    pal: &'static Palette,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(theme::hex(pal.split))
        .child(
            div()
                .text_size(px(theme::scaled(14.0)))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme::hex(pal.text1))
                .child(title),
        )
        .child(
            div()
                .id("dlg-close")
                .cursor(CursorStyle::PointingHand)
                .px(px(6.0))
                .rounded(px(4.0))
                .text_size(px(theme::scaled(14.0)))
                .text_color(theme::hex(pal.text3))
                .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                .child(
                    svg()
                        .path("icons/close.svg")
                        .w(px(14.0))
                        .h(px(14.0))
                        .text_color(theme::hex(pal.text3)),
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                        div()
                            .text_size(px(theme::scaled(11.0)))
                            .child(i18n::t("common.close"))
                    })
                    .build(window, cx)
                })
                .on_click(on_close),
        )
        .into_any_element()
}

/// 遮罩 + 居中面板
fn dlg_shell(
    id: &'static str,
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
    pal: &'static Palette,
    font: SharedString,
) -> AnyElement {
    dlg_shell_w(id, 640.0, header, body, footer, pal, font)
}

/// 同 [`dlg_shell`],可指定面板宽度(内容较宽的列表/浏览面板用)
fn dlg_shell_w(
    id: &'static str,
    width: f32,
    header: impl IntoElement,
    body: impl IntoElement,
    footer: impl IntoElement,
    pal: &'static Palette,
    font: SharedString,
) -> AnyElement {
    div()
        .id(format!("{id}-overlay"))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::hexa("#000000", 0.45))
        // 阻断遮罩后的命中测试,避免关闭弹窗的那次点击穿透到下方的最近打开列表
        .occlude()
        .font_family(font)
        .child(
            div()
                .id(id)
                .w(px(width))
                .flex()
                .flex_col()
                .bg(theme::hex(pal.bg_elevated))
                .border_1()
                .border_color(theme::hex(pal.border))
                .rounded(px(10.0))
                .shadow_lg()
                .overflow_hidden()
                .child(header)
                .child(body)
                .child(footer),
        )
        .into_any_element()
}

/// 状态栏位置文案的中间省略:保留开头目录与文件名,中间折叠为 …
///
/// 预算按像素计(`measure` 返回文本宽度):先尝试「头 h 段/…/尾 t 段」的各种组合,
/// 取放得下且信息量最大(同样多时头尾更均衡)的一个;若连最小分段形式都放不下,
/// 退化为字符级中间省略,仍优先保留末尾文件名。
fn elide_path(s: &str, avail: Pixels, measure: &mut dyn FnMut(&str) -> Pixels) -> String {
    if s.is_empty() {
        return String::new();
    }
    if avail <= px(0.0) {
        return "…".to_string();
    }
    if measure(s) <= avail {
        return s.to_string();
    }
    let abs = s.starts_with('/');
    let segs: Vec<&str> = s.split('/').filter(|p| !p.is_empty()).collect();
    if segs.len() >= 2 {
        // (保留字符数, 头尾段数差, 文案)
        let mut cands: Vec<(usize, usize, String)> = Vec::new();
        for h in 1..segs.len() {
            for t in 1..=(segs.len() - h) {
                let kept: usize = segs[..h].iter().map(|p| p.chars().count()).sum::<usize>()
                    + segs[segs.len() - t..]
                        .iter()
                        .map(|p| p.chars().count())
                        .sum::<usize>();
                let head = segs[..h].join("/");
                let tail = segs[segs.len() - t..].join("/");
                let prefix = if abs { "/" } else { "" };
                cands.push((kept, h.abs_diff(t), format!("{prefix}{head}/…/{tail}")));
            }
        }
        cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, _, text) in cands {
            if measure(&text) <= avail {
                return text;
            }
        }
    }
    // 字符级兜底:头部约 1/3、末尾(文件名)约 2/3,二分求放得下的最长形式
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut best = "…".to_string();
    let (mut lo, mut hi) = (1usize, n);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let head = mid / 3;
        let tail = mid.saturating_sub(head + 1);
        let h: String = chars[..head].iter().collect();
        let t: String = chars[n - tail..].iter().collect();
        let text = format!("{h}…{t}");
        if measure(&text) <= avail {
            best = text;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best
}

/// 视图离底部还有多远(屏幕像素)
///
/// gpui 的滚动 offset 始终 ≤ 0(向下累加为负),但 `max_offset()` 在不同版本里
/// 可能是正值也可能是负值;先把 max 归一到「底部对应的 offset」再取差值,两种约定都成立
fn bottom_distance(off: Pixels, max: Pixels) -> Pixels {
    let bottom = if max <= px(0.0) { max } else { -max };
    (off - bottom).abs()
}

/// 改写一个输入框的占位符(language 切换后调用)
fn set_input_placeholder(
    input: &Entity<InputState>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
    input.update(cx, {
        let placeholder: SharedString = placeholder.into();
        move |state, cx| state.set_placeholder(placeholder, window, cx)
    });
}

/// 命令表单的占位符来自预设数据(中文源文案),切语言后按 `i18n::td` 重新翻译
fn refresh_cmd_placeholders(fields: &CmdFields, window: &mut Window, cx: &mut Context<AppView>) {
    set_input_placeholder(&fields.text, i18n::t("command.example"), window, cx);
    set_input_placeholder(&fields.filter, i18n::t("presets.filter"), window, cx);
    for (field, input) in &fields.inputs {
        if !field.placeholder.is_empty() {
            set_input_placeholder(input, i18n::td(&field.placeholder), window, cx);
        }
    }
}

/// 级别显示文案:级别缩写直接用原文,「无级别」等标签走语言包
fn level_labels() -> Vec<String> {
    level_names()
        .iter()
        .map(|id| i18n::t(id).to_string())
        .collect()
}

/// 按可用宽度挑选级别芯片的显示密度:先试完整名称,再退到首字母+计数,最后只留首字母
fn pick_chip_style(avail: f32, others: f32, full_w: f32, short_w: f32) -> ChipStyle {
    if avail >= others + full_w {
        ChipStyle::Full
    } else if avail >= others + short_w {
        ChipStyle::Short
    } else {
        ChipStyle::Letter
    }
}

/// 级别芯片的显示密度:窗口变窄时逐档退让,避免工具栏溢出
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ChipStyle {
    /// `INFO · 153`
    Full,
    /// `I · 153`
    Short,
    /// `I`
    Letter,
}

/// 标题栏内的可点控件在按下时阻止「拖动窗口」的默认行为
///
/// gpui-component 的 TitleBar 把整条标签栏标成 `WindowControlArea::Drag`。Windows 上
/// 这会让 `WM_NCHITTEST` 对整条区域返回 `HTCAPTION`,左键按下被系统当成标题栏拖动并
/// 进入移动循环,按钮收不到完整的 down/up;`prevent_default()` 只影响 GPUI 内部的拖动
/// 判定,改不了原生命中测试。因此控件还要调用 `occlude()`(BlockMouse),让命中测试在控件
/// 处终止、不再把父级 Drag hitbox 计入,系统才会返回 `HTCLIENT`。
/// `prevent_default()` 保留,用于非 Windows 平台阻止 GPUI 自身的标题栏拖动逻辑。
/// 空白处未遮挡,仍可拖动窗口。
fn keep_titlebar_click(window: &mut Window) {
    window.prevent_default();
}

/// 面板图标按钮(28×28,悬停底色,tooltip 说明)
///
/// 设置页等无文字标签的位置用图标按钮;图标本身不表意时,悬停提示就是唯一的说明。
fn panel_icon_btn(
    id: impl Into<ElementId>,
    icon: &'static str,
    tip: SharedString,
    pal: &'static Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(6.0))
        .bg(gpui_kit::transparent_black())
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            svg()
                .path(icon)
                .w(px(16.0))
                .h(px(16.0))
                .text_color(theme::hex(pal.text2)),
        )
        .tooltip(move |window, cx| {
            let tip = tip.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
            })
            .build(window, cx)
        })
}

/// 工具栏图标按钮(26×26,悬停底色,tooltip 说明)
///
/// 工具栏按钮统一用图标而不是文字:窄窗口下文字按钮会把工具栏挤爆并裁掉右侧动作,
/// 图标恒定 26px,含义由 tooltip 说明。`active` 为真时用主题色描线 + 淡色底表示「已开启」。
fn toolbar_icon_btn(
    id: &'static str,
    icon: &'static str,
    tip: SharedString,
    active: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .justify_center()
        .w(px(26.0))
        .h(px(26.0))
        .rounded(px(4.0))
        .bg(if active {
            theme::hexa(pal.primary, 0.12)
        } else {
            gpui_kit::transparent_black()
        })
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            svg()
                .path(icon)
                .w(px(15.0))
                .h(px(15.0))
                .text_color(if active {
                    theme::hex(pal.primary)
                } else {
                    theme::hex(pal.text2)
                }),
        )
        .tooltip(move |window, cx| {
            let tip = tip.clone();
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                div().text_size(px(theme::scaled(11.0))).child(tip.clone())
            })
            .build(window, cx)
        })
}

/// CSV 浮层里的一行菜单项:左侧勾选位 + 文案(与编码菜单同款)
fn csv_menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    pal: &'static Palette,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .cursor(CursorStyle::PointingHand)
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .hover(|s| s.bg(theme::hex(pal.fill_hover)))
        .child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(theme::scaled(11.0)))
                .text_color(theme::hex(pal.primary))
                .child(if checked { "✓" } else { "" }),
        )
        .child(
            div()
                .text_size(px(theme::scaled(12.0)))
                .text_color(if checked {
                    theme::hex(pal.text1)
                } else {
                    theme::hex(pal.text2)
                })
                .child(label),
        )
}

#[cfg(test)]
mod tests {
    use super::{
        ansi_row_highlights, bar_update_deadline, bottom_distance, browse_start_dir, build_rows,
        col_hidden, elide_path, http_auth_label, is_auth_error, looks_rate_limited,
        merge_row_highlights, pick_chip_style, remote_join, remote_parent, retry_minutes,
        update_failure_text, validate_ssh, validate_url_addr, version_newer, ChipStyle, FoldMark,
        Release, Row, UpdateState,
    };
    use super::{shows_table, shows_time_column, AppView, CodeDoc, SharedEngines, Tab};
    use crate::ansi::{AnsiColor, AnsiSpan, AnsiStyle};
    use crate::i18n;
    use crate::links::{Link, LinkKind};
    use gpui_kit::px;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn version_compare_orders_semver() {
        // 前导 v 忽略；0.10 比 0.9 新（不能按字符串比）
        assert!(version_newer("v0.4.0", "0.3.0"));
        assert!(version_newer("0.10.0", "0.9.9"));
        assert!(!version_newer("v0.3.0", "0.3.0"));
        assert!(!version_newer("0.3.0", "0.3.1"));
        // 缺失段补 0；预发布低于同号正式版
        assert!(!version_newer("0.3", "0.3.0"));
        assert!(version_newer("1.0.0", "1.0.0-rc.1"));
        assert!(!version_newer("1.0.0-rc.1", "1.0.0"));
        assert!(version_newer("1.0.0-rc.2", "1.0.0-rc.1"));
    }

    #[test]
    fn csv_paths_route_to_csv_document_tab() {
        // CLI argv、拖入窗口、macOS「打开方式」、最近打开、链接都经
        // open_source / open_in_tab → document_tab_for_path,这里钉住该路由原语:
        // .csv/.tsv 必须构造 CSV 文档标签,绝不能落到日志视图
        let settings = crate::store::Settings::default();
        let mut engines = SharedEngines::new(&settings);
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");
        let t =
            super::document_tab_for_path(&settings, &format!("{dir}quoted.csv"), 0, &mut engines)
                .expect("quoted.csv 应构造文档标签");
        assert!(t.is_csv(), "CSV 必须走表格文档视图");
        assert!(!t.is_log() && !t.is_code(), "不能同时是日志或代码视图");
        let t =
            super::document_tab_for_path(&settings, &format!("{dir}sample.tsv"), 0, &mut engines)
                .expect("sample.tsv 应构造文档标签");
        assert!(t.is_csv());
        // 代码文件仍走代码视图;日志文件返回 None(交给日志路径)
        let t = super::document_tab_for_path(
            &settings,
            concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"),
            0,
            &mut engines,
        )
        .expect("Cargo.toml 应构造代码标签");
        assert!(t.is_code() && !t.is_csv());
        let log = concat!(env!("CARGO_MANIFEST_DIR"), "/sample/app.log");
        let t = super::document_tab_for_path(&settings, log, 0, &mut engines);
        assert!(t.is_none(), "日志文件不进文档视图");
        assert_eq!(super::kind_for_path("/tmp/a.CSV"), super::DocKind::Csv);
        assert_eq!(super::kind_for_path("/tmp/a.TSV"), super::DocKind::Csv);
        assert_eq!(super::kind_for_path("/tmp/a.log"), super::DocKind::Log);
    }

    #[test]
    fn every_csv_fixture_routes_to_csv_view() {
        // tests/fixtures 下的每个 .csv/.tsv 都必须进 CSV 文档视图:
        // 曾经 read/解码/二进制守卫任一失败都会静默回退成日志视图(用户报的「拖入还是日志视图」)
        let settings = crate::store::Settings::default();
        let mut engines = SharedEngines::new(&settings);
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures"));
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("fixtures 目录应存在")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| crate::csv::is_csv_path(n))
            .collect();
        names.sort();
        assert!(names.len() >= 15, "样本数量异常: {names:?}");
        for n in &names {
            let path = dir.join(n);
            let path = path.to_str().expect("样本路径应为 UTF-8");
            let t = super::document_tab_for_path(&settings, path, 0, &mut engines);
            let t = t.unwrap_or_else(|| panic!("{n} 没有构造出文档标签(会掉回日志视图)"));
            assert!(t.is_csv(), "{n} 没有进 CSV 视图");
            assert!(t.csv_doc().is_some_and(|d| d.path.exists()), "{n} 路径不对");
        }
    }

    #[test]
    fn csv_layout_has_header_geometry() {
        // 空白网格事故的护栏:网格渲染完全依赖 csv_layout 给出列与总宽,
        // 正常样本必须至少两列、总宽大于行号列,且不应带打开告警
        let settings = crate::store::Settings::default();
        let mut engines = SharedEngines::new(&settings);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/quoted.csv");
        let t = super::document_tab_for_path(&settings, path, 0, &mut engines).expect("CSV 标签");
        let d = t.csv_doc().expect("CSV 文档");
        assert!(
            !d.issues
                .iter()
                .any(|i| matches!(i.kind, crate::csv::CsvIssueKind::Open(_))),
            "正常样本不应有打开告警"
        );
        let l = super::AppView::csv_layout(d, true, 12.0, 24.0);
        assert!(l.cols.len() >= 2, "列数不足: {}", l.cols.len());
        assert!(l.total_w > l.row_num_w, "总宽必须大于行号列");
        assert!(l.row_h > 0.0 && l.header_h >= 28.0);
        let l2 = super::AppView::csv_layout(d, false, 12.0, 24.0);
        assert_eq!(l2.row_num_w, 0.0);
        assert!(l2.total_w > 0.0, "关掉行号列也不能是 0 宽网格");
    }

    #[test]
    fn degraded_csv_still_opens_in_csv_view() {
        // .csv 读得到字节就绝不允许掉回日志视图:疑似二进制也要开 CSV 视图并带打开告警
        let settings = crate::store::Settings::default();
        let mut engines = SharedEngines::new(&settings);
        let dir = std::env::temp_dir();
        let p = dir.join("logview_degraded_probe.csv");
        std::fs::write(&p, b"a,b\n\x00\x01\x02\n").expect("写临时样本");
        let path = p.to_str().expect("临时路径应为 UTF-8");
        let t = super::document_tab_for_path(&settings, path, 0, &mut engines)
            .expect("可读的 .csv 必须构造 CSV 标签");
        assert!(t.is_csv(), "疑似二进制也不能掉回日志视图");
        assert!(
            t.csv_doc().is_some_and(|d| d
                .issues
                .iter()
                .any(|i| matches!(i.kind, crate::csv::CsvIssueKind::Open(_)))),
            "降级打开应带打开告警"
        );
        // 读不到的文件仍交给日志路径(那里会显示打开错误)
        assert!(
            super::document_tab_for_path(
                &settings,
                "/tmp/logview-no-such-file-26120801.csv",
                0,
                &mut engines
            )
            .is_none(),
            "读不到的文件不该构造 CSV 标签"
        );
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn bar_update_hint_hides_only_when_latest() {
        // 「已是最新」3 秒后自动隐藏;有更新/失败/检查中保持显示
        let now = Instant::now();
        assert_eq!(
            bar_update_deadline(&UpdateState::Latest("v0.7.6".into()), now),
            Some(now + Duration::from_secs(3))
        );
        let rel = Release {
            tag: "v0.8.0".into(),
            url: String::new(),
        };
        assert!(bar_update_deadline(&UpdateState::Available(rel), now).is_none());
        assert!(bar_update_deadline(&UpdateState::Failed("timeout".into()), now).is_none());
        assert!(bar_update_deadline(&UpdateState::Checking, now).is_none());
        assert!(bar_update_deadline(&UpdateState::Idle, now).is_none());
    }

    #[test]
    fn tabs_share_compiled_engines() {
        // 多标签共享编译产物:同一设置下连续开标签,时间戳与级别引擎必须是同一实例
        let s = crate::store::Settings::default();
        let mut shared = super::SharedEngines::new(&s);
        let a = super::Tab::blank(&s, 0, &mut shared);
        let b = super::Tab::blank(&s, 0, &mut shared);
        assert!(std::sync::Arc::ptr_eq(&a.ts, &b.ts), "时间戳引擎应共享");
        assert!(
            std::sync::Arc::ptr_eq(&a.engine, &b.engine),
            "级别引擎应共享"
        );
    }

    /// 造一个带日志源的表格标签(不启动 worker,只做视图判定)
    ///
    /// 返回标签与其级别引擎(Arc,可克隆);扩展列引擎不便外借,按需在用例内重建。
    fn table_tab(settings: &crate::store::Settings) -> (Tab, std::sync::Arc<crate::level::Engine>) {
        let mut shared = SharedEngines::new(settings);
        let params = crate::source::SourceParams::Local {
            path: "/tmp/not-a-real-log".into(),
        };
        let tab = Tab::open(settings, params, 0, &mut shared);
        let eng = tab.engine.clone();
        (tab, eng)
    }

    #[test]
    fn table_flag_never_leaks_into_text_tabs() {
        // 代码/文本标签由 blank() 派生,table 会带着默认值;判定必须把它们排除,
        // 否则默认设置下代码视图会顶着日志表头(且工具栏按钮对它隐藏,关不掉)
        let s = crate::store::Settings::default();
        assert!(s.table_view, "默认应开启表格视图");
        let mut shared = SharedEngines::new(&s);
        let mut code = Tab::blank(&s, 0, &mut shared);
        assert!(code.table, "blank 会带上默认值");
        // 灌入内容后再看豁免判定

        code.code = Some(CodeDoc {
            path: std::path::PathBuf::from("/tmp/x.rs"),
            lang: None,
            text: String::new(),
            spans: crate::code::DocSpans::default(),
            encoding: "UTF-8",
            bom: false,
            encoding_choice: None,
            editor: None,
            editing: false,
        });
        assert!(!shows_table(&code), "代码标签必须判定为非表格");
        // 对照:同一标签去掉代码标记 + 补上日志源即为表格
        code.code = None;
        code.params = Some(crate::source::SourceParams::Local {
            path: "/tmp/app.log".into(),
        });
        assert!(shows_table(&code), "有日志源的标签应为表格视图");
    }

    #[test]
    fn time_column_defaults_on_in_table_view() {
        // 表格视图下时间列默认显示(开关默认关也不影响),否则时间只能挤在消息里;
        // 经典视图仍由「显示时间戳」开关控制(默认关)。
        let s = crate::store::Settings::default();
        assert!(!s.show_timestamps, "设置默认关闭");
        let (mut t, _eng) = table_tab(&s);
        assert!(shows_table(&t), "表格视图");
        assert!(
            shows_time_column(&t, s.show_timestamps),
            "表格视图应默认显示时间列"
        );
        // 切到经典视图:跟随开关(默认关)
        t.table = false;
        assert!(!shows_table(&t));
        assert!(
            !shows_time_column(&t, s.show_timestamps),
            "经典视图默认不显示时间列"
        );
        // 经典视图 + 用户打开开关 → 显示
        assert!(shows_time_column(&t, true));

        // 文本标签(无日志源)任何情况都不显示
        t.code = Some(CodeDoc {
            path: std::path::PathBuf::from("/tmp/x.rs"),
            lang: None,
            text: String::new(),
            spans: crate::code::DocSpans::default(),
            encoding: "UTF-8",
            bom: false,
            encoding_choice: None,
            editor: None,
            editing: false,
        });
        assert!(!shows_time_column(&t, true), "代码标签无输出时间概念");
    }

    #[test]
    fn col_hidden_skips_message_and_unknown_keys() {
        // 列显隐过滤:被点掉的列隐藏;消息列不可隐藏;None/未在清单中的 key 不隐藏
        let hidden = vec!["line".to_string(), "src".to_string(), "message".to_string()];
        assert!(
            col_hidden(Some("line"), &hidden),
            "手动隐藏的基础列应被过滤"
        );
        assert!(col_hidden(Some("src"), &hidden));
        assert!(
            !col_hidden(Some("message"), &hidden),
            "消息列不可隐藏(即使在清单里)"
        );
        assert!(!col_hidden(Some("time"), &hidden), "未隐藏的列照常显示");
        assert!(!col_hidden(None, &hidden), "无 key 的列不参与隐藏");
        assert!(!col_hidden(Some("level"), &[]), "空隐藏集一切照常");
    }

    #[test]
    fn table_toggle_is_bidirectional_for_log_tabs() {
        // 回归:切到经典后 is_table_view() 随之为假,若用它做前置守卫,
        // 按钮就会「切过去后点不动」。翻转必须只依赖「是否日志标签」。
        let s = crate::store::Settings::default();
        let (mut t, _eng) = table_tab(&s);
        assert!(shows_table(&t), "日志标签初始应为表格");

        // 模拟点击:表格 → 经典(守卫只看 params/code,不看当前标志)
        let togglable = |t: &Tab| t.params.is_some() && t.is_log();
        assert!(togglable(&t));
        t.table = !t.table;
        assert!(!shows_table(&t), "已切到经典");
        assert!(togglable(&t), "经典态仍应可切换(不能因判定为假而锁死)");

        // 再点一次:经典 → 表格
        t.table = !t.table;
        assert!(shows_table(&t), "应能切回表格");

        // 代码标签不可切换(工具栏按钮对它也隐藏)
        t.code = Some(CodeDoc {
            path: std::path::PathBuf::from("/tmp/x.rs"),
            lang: None,
            text: String::new(),
            spans: crate::code::DocSpans::default(),
            encoding: "UTF-8",
            bom: false,
            encoding_choice: None,
            editor: None,
            editing: false,
        });
        assert!(!togglable(&t), "代码标签不响应切换");
    }

    #[test]
    fn only_matching_values_hides_everything_else() {
        // 「只看命中」:搜索结果之外的每个值都应进入隐藏集,命中的保持可见。
        // 这是搜索场景的核心诉求——此前要先把搜索清掉再手动逐个取消勾选。
        let mut t = Tab::blank(
            &crate::store::Settings::default(),
            0,
            &mut SharedEngines::new(&crate::store::Settings::default()),
        );
        let mut f = super::ColFilter::default();
        // 全量值集合:3 个值,其中 2 个命中
        let all: Vec<String> = ["com.a", "com.b", "com.c"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let hits: std::collections::HashSet<String> =
            ["com.a", "com.b"].iter().map(|s| s.to_string()).collect();
        f.hidden = all.into_iter().filter(|v| !hits.contains(v)).collect();
        assert!(f.active());
        assert_eq!(f.hidden.len(), 1, "只应隐藏未命中的那一个");
        t.col_filters.insert("col".into(), f);
        let cf = t.col_filters.get("col").unwrap();
        assert!(cf.hidden.contains("com.c"));
        assert!(!cf.hidden.contains("com.a"));
        assert!(!cf.hidden.contains("com.b"));
    }

    #[test]
    fn invert_flips_hidden_state_of_listed_values() {
        // 反选:清单里已隐藏的恢复、可见的隐藏
        let mut f = super::ColFilter::default();
        let listed: Vec<String> = ["x", "y"].iter().map(|s| s.to_string()).collect();
        f.hidden.insert("x".to_string());
        for v in &listed {
            if !f.hidden.remove(v) {
                f.hidden.insert(v.clone());
            }
        }
        assert!(!f.hidden.contains("x"), "原先隐藏的应变可见");
        assert!(f.hidden.contains("y"), "原先可见的应变隐藏");
        assert!(f.active());
    }

    #[test]
    fn col_filter_hides_checked_values_and_keeps_missing() {
        // 「勾选 = 可见」:勾掉某值后该行隐藏;未匹配行默认保持可见
        let s = crate::store::Settings::default();
        let (mut t, eng) = table_tab(&s);
        let cfgs = vec![crate::columns::ColumnConfig {
            id: "pid".into(),
            name: "pid".into(),
            regex: r"pid=(?<v>\d+)".into(),
            enabled: true,
            width: 0.0,
            ellipsis: crate::columns::Ellipsis::default(),
        }];
        let cols = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
        t.enabled_cols = vec!["pid".to_string()];
        t.col_engine = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
        t.store
            .push_bytes(b"pid=1 a\nno field\npid=2 b\n", &eng, &cols, None, None, 0);
        t.rebuild_view();
        assert_eq!(t.view.len(), 3);

        // 勾掉 pid=1
        t.col_filters.entry("pid".to_string()).or_default();
        if let Some(f) = t.col_filters.get_mut("pid") {
            f.hidden.insert("1".to_string());
        }
        t.rebuild_view();
        assert_eq!(t.view.len(), 2, "被勾掉的值应隐藏");
        // 无值行仍可见(「(未匹配)」默认勾选)
        assert!(t
            .view
            .iter()
            .any(|&i| t.store.lines[i as usize].text.as_ref() == "no field"));

        // 再勾掉「未匹配」
        if let Some(f) = t.col_filters.get_mut("pid") {
            f.hide_missing = true;
        }
        t.rebuild_view();
        assert_eq!(t.view.len(), 1, "无值行也应隐藏");
        assert_eq!(t.store.lines[t.view[0] as usize].text.as_ref(), "pid=2 b");
    }

    #[test]
    fn col_filter_inactive_state_is_pruned() {
        // 全部恢复勾选后过滤项应被清掉,避免留下空壳影响「漏斗常亮」判定
        let s = crate::store::Settings::default();
        let (mut t, _eng) = table_tab(&s);
        let mut f = super::ColFilter::default();
        f.hidden.insert("x".to_string());
        assert!(f.active());
        t.col_filters.insert("pid".to_string(), f);
        let f = t.col_filters.get_mut("pid").unwrap();
        f.hidden.clear();
        assert!(!f.active());
    }

    #[test]
    fn message_offset_requires_table_and_visible_time_column() {
        // 三个条件缺一不可:表格视图 + 时间列在显示 + 该行确有行内时间戳。
        // 尤其「时间列未显示时不剥离」是数据完整性的保证——否则消息列裁掉时间戳、
        // 时间列又不存在,用户就彻底看不到时间了。
        use crate::timestamps::TS_END_NONE;
        let mut prev_level = crate::level::NONE;
        let mut line = crate::lines::annotate(
            "2026-11-25T09:30:01Z hello".to_string(),
            &crate::code::no_level_engine(),
            &crate::columns::Engine::compile(&[], &[]),
            None,
            None,
            0,
            &mut prev_level,
        )
        .0;
        line.ts_end = 20;
        // 表格 + 时间列可见 → 剥离
        assert_eq!(AppView::message_offset(true, true, &line), 20);
        // 经典视图 → 不剥离
        assert_eq!(AppView::message_offset(false, true, &line), 0);
        // 表格但时间列未开(关闭「显示时间戳」的非时间线标签)→ 不剥离,避免丢时间
        assert_eq!(AppView::message_offset(true, false, &line), 0);
        // 该行本身没有可剥离时间戳 → 0
        line.ts_end = TS_END_NONE;
        assert_eq!(AppView::message_offset(true, true, &line), 0);
    }

    #[test]
    fn selected_rows_text_joins_rows_and_handles_bounds() {
        // 右键/⌘C 复制共用同一段选区拼接:闭区间、支持反向拖选、越界不 panic
        let s = crate::store::Settings::default();
        let mut shared = super::SharedEngines::new(&s);
        let mut tab = super::Tab::blank(&s, 0, &mut shared);
        let engine = tab.engine.clone();
        tab.store.push_bytes(
            b"one\ntwo\nthree\n",
            &engine,
            &super::Tab::no_cols(),
            None,
            None,
            0,
        );
        assert_eq!(tab.selected_text(), None);
        tab.sel_anchor = Some(0);
        tab.sel_focus = Some(1);
        assert_eq!(tab.selected_text().as_deref(), Some("one\ntwo"));
        tab.sel_anchor = Some(1);
        tab.sel_focus = Some(0);
        assert_eq!(tab.selected_text().as_deref(), Some("one\ntwo"));
        tab.sel_anchor = Some(2);
        tab.sel_focus = Some(9);
        assert_eq!(tab.selected_text(), None);
    }

    #[test]
    fn browse_start_dir_uses_parent_for_files() {
        // 目录(以 / 结尾)直接进入;文件路径取所在目录;空路径从家目录开始
        assert_eq!(browse_start_dir("/var/log/"), "/var/log/");
        assert_eq!(browse_start_dir(" /var/log/app.log "), "/var/log");
        assert_eq!(browse_start_dir("/app.log"), "/");
        assert_eq!(browse_start_dir(""), "");
        assert_eq!(browse_start_dir("app.log"), "");
    }

    #[test]
    fn remote_path_join_and_parent() {
        assert_eq!(remote_join("", "app.log"), "app.log");
        assert_eq!(remote_join("/", "var"), "/var");
        assert_eq!(remote_join("/var/log/", "syslog"), "/var/log/syslog");
        assert_eq!(remote_parent("/var/log"), Some("/var".to_string()));
        assert_eq!(remote_parent("/var/"), Some("/".to_string()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(remote_parent(""), None);
        // 浮层列表里的每一行都能拼出绝对路径
        assert_eq!(remote_join("/", "etc"), "/etc");
    }

    #[test]
    fn fixed_tab_titles_use_semantic_ids() {
        let s = crate::store::Settings::default();
        let blank = super::Tab::blank(&s, 0, &mut super::SharedEngines::new(&s));
        assert_eq!(blank.title_id, Some("tab.new"));
        assert_eq!(blank.display_title(), i18n::t("tab.new"));

        let settings = super::Tab::settings(&s, 0, &mut super::SharedEngines::new(&s));
        assert_eq!(settings.title_id, Some("settings.title"));
        assert_eq!(settings.display_title(), i18n::t("settings.title"));

        let text = super::Tab::text(
            &s,
            "note.log".into(),
            "line\n",
            0,
            &mut super::SharedEngines::new(&s),
        );
        assert_eq!(text.title_id, None);
        assert_eq!(text.display_title(), "note.log");
    }

    #[test]
    fn chip_style_degrades_with_window_width() {
        // 其余控件 700、完整芯片 400、首字母+计数 250、仅首字母 120
        assert_eq!(
            pick_chip_style(1200.0, 700.0, 400.0, 250.0),
            ChipStyle::Full
        );
        // 差 1px 放不下完整名称 → 退到首字母+计数
        assert_eq!(
            pick_chip_style(1099.0, 700.0, 400.0, 250.0),
            ChipStyle::Short
        );
        assert_eq!(
            pick_chip_style(960.0, 700.0, 400.0, 250.0),
            ChipStyle::Short
        );
        // 连计数也放不下 → 只留首字母
        assert_eq!(
            pick_chip_style(840.0, 700.0, 400.0, 250.0),
            ChipStyle::Letter
        );
    }

    #[test]
    fn multiline_rows_fold_between_levelled_lines() {
        // 0=INFO, 1..4 无级别(NONE=6,继承 INFO), 5=ERROR
        let raw = [2u8, 6, 6, 6, 6, 4];
        let inh = [2u8, 2, 2, 2, 2, 4];
        let view: Vec<u32> = (0..6).collect();
        let raw_of = |i: u32| raw[i as usize];
        let inh_of = |i: u32| inh[i as usize];
        let row = |line: u32| Row { line, fold: None };
        let mark = |expanded: bool| FoldMark {
            start: 1,
            hidden: 1,
            expanded,
        };

        // 默认折叠:保留前 3 行,图标挂第 3 行(折叠内容前一行),第 4 行起隐藏
        let collapsed = build_rows(&view, raw_of, inh_of, true, true, 3, &HashMap::new());
        assert_eq!(
            collapsed,
            vec![
                row(0),
                row(1),
                row(2),
                Row {
                    line: 3,
                    fold: Some(mark(false))
                },
                row(5),
            ]
        );

        // 单组展开:同一行图标变为展开态,后续行照常输出
        let mut state = HashMap::new();
        state.insert(1, true);
        let expanded = build_rows(&view, raw_of, inh_of, true, true, 3, &state);
        assert_eq!(
            expanded,
            vec![
                row(0),
                row(1),
                row(2),
                Row {
                    line: 3,
                    fold: Some(mark(true))
                },
                row(4),
                row(5),
            ]
        );

        // 默认不折叠:图标仍在同一行,点击可收起
        let default_open = build_rows(&view, raw_of, inh_of, true, false, 3, &HashMap::new());
        assert_eq!(
            default_open,
            vec![
                row(0),
                row(1),
                row(2),
                Row {
                    line: 3,
                    fold: Some(mark(true))
                },
                row(4),
                row(5),
            ]
        );

        // 恰好等于折叠行数 → 完整显示;未开启跟随(继承级别为 NONE)不折叠
        let exact = build_rows(&view[..4], raw_of, inh_of, true, true, 3, &HashMap::new());
        assert_eq!(exact, vec![row(0), row(1), row(2), row(3)]);
        let no_inherit = build_rows(&view[..5], raw_of, |_| 6, true, true, 3, &HashMap::new());
        assert_eq!(
            no_inherit,
            (0..5).map(row).collect::<Vec<_>>(),
            "没有可跟随的级别时不折叠"
        );

        // 关闭跟随:不显示折叠标记
        let off = build_rows(&view, raw_of, inh_of, false, true, 3, &HashMap::new());
        assert_eq!(off, (0..6).map(row).collect::<Vec<_>>());
    }

    #[test]
    fn elide_path_keeps_head_and_tail_segments() {
        // 近似等宽:每字符 7px
        let mut m = |t: &str| px(t.chars().count() as f32 * 7.0);
        let p = "/tmp/aaaaaa/vvvv/bbbbb/xxxxxxxxxx/a.log";
        // 放得下 → 原样返回
        assert_eq!(elide_path(p, px(4000.0), &mut m), p);
        // 中等宽度 → 中间段折叠,首段与文件名保留
        let out = elide_path(p, px(210.0), &mut m);
        assert!(out.starts_with("/tmp"), "{out}");
        assert!(out.ends_with("a.log"), "{out}");
        assert!(out.contains("/…/"), "{out}");
        // 极窄 → 退化字符省略,仍以文件名结尾
        let out = elide_path(p, px(80.0), &mut m);
        assert!(out.ends_with("a.log"), "{out}");
        assert!(out.contains('…'), "{out}");
    }

    #[test]
    fn bottom_distance_covers_both_sign_conventions() {
        // max 为负:贴底时 offset == max
        assert_eq!(bottom_distance(px(-1000.0), px(-1000.0)), px(0.0));
        // max 为正:贴底时 offset == -max
        assert_eq!(bottom_distance(px(-1000.0), px(1000.0)), px(0.0));
        // 顶部离底部 = 整段可滚动量(与符号无关)
        assert_eq!(bottom_distance(px(0.0), px(1000.0)), px(1000.0));
        assert_eq!(bottom_distance(px(0.0), px(-1000.0)), px(1000.0));
        // 中间位置
        assert_eq!(bottom_distance(px(-500.0), px(1000.0)), px(500.0));
    }

    #[test]
    fn auth_kind_labels() {
        use crate::source::HttpAuthKind as K;
        assert_eq!(http_auth_label(K::None), i18n::t("http.auth.none"));
        assert_eq!(http_auth_label(K::Basic), "Basic");
        assert_eq!(http_auth_label(K::Bearer), "Bearer");
        assert_eq!(http_auth_label(K::ApiKey), "API Key");
        assert_eq!(http_auth_label(K::Header), i18n::t("http.header.custom"));
    }

    #[test]
    fn detects_auth_errors() {
        assert!(is_auth_error("SSH 认证失败(检查用户名/密码/密钥/agent)"));
        assert!(is_auth_error("HTTP 401 Unauthorized(认证失败)"));
        assert!(is_auth_error("HTTP 403 Forbidden(认证失败)"));
        assert!(!is_auth_error("SSH 连接失败 h:22: Connection refused"));
        assert!(!is_auth_error("HTTP 404 Not Found"));
        assert!(!is_auth_error("本地文件不存在: /nope"));
    }

    #[test]
    fn ssh_requires_remote_path() {
        let msg = validate_ssh("h", "u", "  ", "22").unwrap();
        assert!(msg.contains("远程日志路径"), "{msg}");
        assert!(validate_ssh("h", "u", "/var/log/app.log", "22").is_none());
        assert!(validate_ssh("", "u", "/a.log", "22")
            .unwrap()
            .contains(i18n::t("ssh.host")));
        assert!(validate_ssh("h", "", "/a.log", "22")
            .unwrap()
            .contains(i18n::t("ssh.username")));
        assert!(validate_ssh("h", "u", "/a.log", "0")
            .unwrap()
            .contains(i18n::t("ssh.port")));
        assert!(validate_ssh("h", "u", "/a.log", "abc")
            .unwrap()
            .contains(i18n::t("ssh.port")));
    }

    #[test]
    fn ansi_highlights_layer_below_search_and_links() {
        let pal = crate::theme::palette(false);
        let link_color = crate::theme::hex(pal.primary);
        let hl_bg = crate::theme::hex(pal.fill);
        let hl_fg = crate::theme::hex(pal.text1);
        let spans = [AnsiSpan {
            start: 0,
            end: 4,
            style: AnsiStyle::default().with_fg(AnsiColor::Indexed(1)),
        }];
        let ansi = ansi_row_highlights(&spans, pal);
        let links = [Link {
            start: 1,
            end: 3,
            kind: LinkKind::Url,
        }];
        let merged = merge_row_highlights(&ansi, &[(0, 2)], &links, link_color, hl_bg, hl_fg);

        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].0, 0..1);
        assert_eq!(merged[0].1.color, Some(hl_fg));
        assert_eq!(merged[0].1.background_color, Some(hl_bg));
        assert_eq!(merged[1].1.color, Some(link_color));
        assert!(merged[1].1.underline.is_some());
        assert_eq!(merged[2].1.color, Some(link_color));
        assert_eq!(merged[3].1.color, Some(crate::theme::hex(pal.ansi[1])));
    }

    #[test]
    fn url_requires_address() {
        assert!(validate_url_addr("   ").unwrap().contains("日志地址"));
        assert!(validate_url_addr("example.com/a.log")
            .unwrap()
            .contains("http"));
        assert!(validate_url_addr("https://example.com/a.log").is_none());
    }

    // ---- 检查更新:失败文案 ----

    #[test]
    fn update_failure_explains_rate_limit_with_wait() {
        // 主限流:remaining 归零,配额 5 分钟后重置
        let msg = update_failure_text(403, Some(0), Some(1_000_300), None, "{}", 1_000_000);
        assert!(msg.contains("5 分钟"), "{msg}");
        assert!(!msg.contains("403"), "不该再把裸状态码抛给用户: {msg}");
        assert!(!msg.contains("{mins}"), "占位符没替换: {msg}");
    }

    #[test]
    fn update_failure_rate_limit_prefers_retry_after() {
        // 次级限流:没有 remaining,只有 Retry-After 与正文措辞
        let msg = update_failure_text(
            403,
            None,
            None,
            Some(90),
            "You have exceeded a secondary rate limit.",
            0,
        );
        assert!(msg.contains("2 分钟"), "{msg}");
    }

    #[test]
    fn update_failure_rate_limit_without_hint_still_actionable() {
        let msg = update_failure_text(429, None, None, None, "", 0);
        assert!(msg.contains("稍后重试"), "{msg}");
        assert!(msg.contains("热点"), "{msg}");
    }

    #[test]
    fn update_failure_maps_blocked_403_and_other_status() {
        // 额度还在却不给:更像网关/代理拦截,不能误报成限流
        let msg = update_failure_text(403, Some(55), None, None, "<html>blocked</html>", 0);
        assert!(!msg.contains("限流"), "{msg}");
        assert!(msg.contains("403") && msg.contains("代理"), "{msg}");
        assert_eq!(
            update_failure_text(500, None, None, None, "", 0),
            "HTTP 500"
        );
    }

    #[test]
    fn rate_limit_detection_covers_remaining_and_wording() {
        assert!(looks_rate_limited(403, Some(0), ""));
        assert!(looks_rate_limited(403, None, "API RATE LIMIT exceeded"));
        assert!(looks_rate_limited(429, Some(9), ""));
        assert!(!looks_rate_limited(
            403,
            Some(9),
            "{\"message\":\"Forbidden\"}"
        ));
        assert!(!looks_rate_limited(200, Some(0), ""));
    }

    #[test]
    fn retry_minutes_rounds_up_and_floors_at_one() {
        assert_eq!(retry_minutes(Some(1_003), None, 1_000), Some(1));
        // 重置时间已过也要给出一个可读的等待值,而不是 0
        assert_eq!(retry_minutes(Some(1_000), None, 1_000), Some(1));
        assert_eq!(retry_minutes(Some(1_301), None, 1_000), Some(6));
        assert_eq!(retry_minutes(None, Some(600), 0), Some(10));
        assert_eq!(retry_minutes(None, None, 1_000), None);
    }
}
