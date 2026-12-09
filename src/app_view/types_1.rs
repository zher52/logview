// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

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
/// 远端最新发布(检查更新的结果)
#[derive(Clone)]
pub(super) struct Release {
    pub(super) tag: String,
    pub(super) url: String,
}
/// 「关于」页的更新检查状态
#[derive(Clone)]
pub(super) enum UpdateState {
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
pub(super) struct Row {
    /// 日志行在 `LineStore.lines` 中的下标
    pub(super) line: u32,
    /// 折叠标记只挂在「折叠内容前一行」,图标点按切换,行本身保持原有点击行为
    pub(super) fold: Option<FoldMark>,
}
/// 一条多行记录的折叠状态(图标显示在折叠内容前一行)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct FoldMark {
    /// 折叠组首行(用于记忆展开状态)
    pub(super) start: u32,
    /// 折叠时隐藏的续行数
    pub(super) hidden: u32,
    pub(super) expanded: bool,
}
/// 时间线里的一个日志源
///
/// 每个来源保留自己的 worker、残行缓冲、时间戳/级别继承链:合并只发生在行存储,
/// 切分与标注互不干扰(否则别的源的续行会打断本源的堆栈继承)。
pub(super) struct TlSrc {
    pub(super) id: u64,
    pub(super) label: String,
    pub(super) params: SourceParams,
    /// 是否参与合并视图(关闭后该来源暂不显示,仍继续接收)
    pub(super) enabled: bool,
    pub(super) cmd_tx: crossbeam_channel::Sender<Cmd>,
    pub(super) msg_rx: crossbeam_channel::Receiver<Msg>,
    pub(super) stamp: Stamper,
    /// 本源上一条已知级别
    pub(super) prev_level: u8,
    pub(super) splitter: LineSplitter,
    /// 时间锚点(本地文件取 mtime,其余取打开时刻),历史重载时重新定位
    pub(super) anchor_ms: i64,
    pub(super) bytes: u64,
    pub(super) total: u64,
    pub(super) loading: Option<(u64, u64)>,
    pub(super) err: Option<String>,
    /// 命令退出/自动重试等提示(文案, 是否异常)
    pub(super) note: Option<(String, bool)>,
    /// 源不支持跟随(HTTP 无 Range / 静态文件末尾)
    pub(super) no_follow: bool,
    /// 历史加载已完成(有 Follow 能力的源保持 false)
    pub(super) done: bool,
    /// 该源已判定的编码名("UTF-8"/"GB18030"/…);None = 尚未判定
    pub(super) encoding: Option<String>,
    /// 用户显式选择的编码(None = 自动识别;切换后重建 worker)
    pub(super) encoding_choice: Option<String>,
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
pub(super) enum MenuCmd {
    About,
    Settings,
    Help,
}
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
/// 聚合前的来源快照:用于「取消聚合」把时间线拆回原标签
pub(super) struct AggSrc {
    pub(super) title: String,
    pub(super) title_id: Option<&'static str>,
    pub(super) params: SourceParams,
    pub(super) enabled_ids: Vec<String>,
    pub(super) anchor_ms: i64,
}
/// 跨标签共享的编译产物:时间戳引擎单例 + 按启用集共享的级别引擎缓存
///
/// 每个标签独立编译同一套正则约 2MB/标签,共享后多标签场景显著省内存,开标签也更快。
/// `set_rev` 在 settings_rev 变化后整体失效缓存,不会跨配置代次串用。
pub(super) struct SharedEngines {
    /// 当前配置代次(与 AppView.settings_rev 同步)
    pub(super) rev: u64,
    pub(super) ts: Arc<TsEngine>,
    /// 排序后的启用集 + prefer 前缀 → 编译好的级别引擎
    pub(super) level: std::collections::HashMap<String, Arc<Engine>>,
}
impl SharedEngines {
    pub(super) fn new(settings: &Settings) -> Self {
        Self {
            rev: 0,
            ts: Arc::new(TsEngine::compile(&settings.ts_configs)),
            level: std::collections::HashMap::new(),
        }
    }
    /// 配置代次变化后丢弃上一代次的全部编译产物
    pub(super) fn set_rev(&mut self, rev: u64) {
        if self.rev != rev {
            self.rev = rev;
            self.level.clear();
        }
    }
    /// 取(或编译)某启用集对应的级别引擎;`prefer` 决定规则优先级(logcat 等)
    pub(super) fn level_engine(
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
pub(super) fn prefer_for(ids: &[String]) -> Vec<String> {
    if ids.iter().any(|x| x == "builtin-android-logcat") {
        vec!["builtin-android-logcat".to_string()]
    } else {
        Vec::new()
    }
}
/// 单个日志标签:worker 通道 + 行存储 + 检索/过滤状态 + 视图管线
pub struct Tab {
    pub(super) id: u64,
    /// 日志源/文件标签的显示名
    pub(super) title: String,
    /// 固定语义标题（新标签页、设置页）；None 表示使用 `title`
    pub(super) title_id: Option<&'static str>,
    /// 日志源参数;空白标签页(尚未选择来源)为 None
    pub(super) params: Option<SourceParams>,
    pub(super) cmd_tx: crossbeam_channel::Sender<Cmd>,
    pub(super) msg_rx: crossbeam_channel::Receiver<Msg>,
    /// worker 所有权已转交给时间线成员(聚合时):Drop 不能再发 Stop
    pub(super) worker_handed_off: bool,
    pub(super) store: LineStore,
    pub(super) engine: Arc<Engine>,
    // 检索
    pub(super) query: String,
    pub(super) regex: bool,
    pub(super) case_sensitive: bool,
    pub(super) filter_mode: bool,
    pub(super) matcher: Option<Matcher>,
    pub(super) match_err: Option<String>,
    pub(super) matched: Vec<u32>,
    /// 检索结果跳转游标(▲/▼ 循环定位)
    pub(super) match_cursor: usize,
    /// 行选中:锚点与焦点(真实行号,None = 未选中)
    pub(super) sel_anchor: Option<usize>,
    pub(super) sel_focus: Option<usize>,
    // 分析配置:本标签页启用的配置 id(设置里的 enabled 只是新标签页的默认值)
    pub(super) enabled_ids: Vec<String>,
    /// 已经见过的配置 id(用于设置里新增配置时补默认值)
    pub(super) known_ids: Vec<String>,
    /// 自动换行(标签页独立,初始值来自设置)
    pub(super) wrap: bool,
    /// 无级别行跟随上一条已知级别(显示/筛选/计数改用 `Line.inherit`)
    pub(super) follow_level: bool,
    /// 多行记录默认折叠(仅决定折叠组初始状态;跟随开启时始终显示折叠图标)
    pub(super) fold_default: bool,
    /// 折叠前保留的行数
    pub(super) fold_lines: usize,
    /// 虚拟列表行;`rows_dirty` 时在消息处理末尾重建
    pub(super) rows: Vec<Row>,
    pub(super) rows_dirty: bool,
    /// 用户手动切换过的折叠组:组首行 → 是否展开(缺省取 `fold_default` 的反值)
    pub(super) fold_state: HashMap<u32, bool>,
    /// 自动换行时的行高缓存(与 store.lines 一一对应)
    pub(super) heights: Vec<f32>,
    /// heights 对应的可用文本宽度
    pub(super) heights_w: f32,
    // 级别筛选与视图
    pub(super) hidden: [bool; LEVEL_COUNT],
    pub(super) view: Vec<u32>,
    /// 视图重建计数(行高缓存失效用)
    pub(super) view_gen: u64,
    // 跟随/加载状态
    pub(super) follow: bool,
    pub(super) paused: bool,
    pub(super) pending_new: usize,
    pub(super) loading: Option<(u64, u64)>,
    pub(super) no_follow: bool,
    pub(super) err: Option<String>,
    /// 跳尾 banner:(起始字节, 文件大小);Some = 显示「已跳至末尾」
    pub(super) tail_banner: Option<(u64, u64)>,
    /// SeekEnd 已发出,等 Replace 回来后再显示 banner
    pub(super) pending_tail_banner: bool,
    /// 配置变更后的分帧重判定起点(Some = 进行中)
    pub(super) relevel: Option<usize>,
    /// 空白标签页:内容为「打开日志源」欢迎页
    pub(super) welcome: bool,
    /// 设置标签页:内容为设置面板
    pub(super) settings: bool,
    /// 代码文件标签页(Some = 只读语法高亮视图,可切换编辑)
    pub(super) code: Option<CodeDoc>,
    /// 命令源(单向流):大小/历史来自输出缓存(spool),状态栏显示已接收字节
    pub(super) stream: bool,
    /// 已加载全部后待滚到顶部(等 Replace 回来再滚,避免被旧视图高度夹住)
    pub(super) pending_scroll_top: bool,
    /// 命令退出提示(文案, 是否异常);有新输出时清除
    pub(super) exit_note: Option<(String, bool)>,
    /// 日志源已判定的编码名("UTF-8"/"GB18030"/…);None = 尚未判定
    pub(super) encoding: Option<String>,
    /// 用户显式选择的编码(None = 自动识别;切换后重建 worker)
    pub(super) encoding_choice: Option<String>,
    /// 时间线合并:多个来源共用一个行存储(Some = 时间线标签,空表示还没有来源)
    pub(super) timeline: Option<Vec<TlSrc>>,
    /// 由聚合生成的时间线所保留的原标签快照(非空才提供「取消聚合」)
    pub(super) agg_src: Vec<AggSrc>,
    /// 单源标签的时间戳推导状态(时间线由每个来源各自持有)
    pub(super) stamp: Stamper,
    /// 时间过滤(Unix 毫秒,闭区间;None = 不限)
    pub(super) time_from: Option<i64>,
    pub(super) time_to: Option<i64>,
    /// 时间格式解析引擎(设置里的时间格式配置编译结果)
    pub(super) ts: Arc<TsEngine>,
    /// 本标签时间戳的锚点(本地文件 mtime;其余为打开时刻)
    pub(super) anchor_ms: i64,
    /// 表格视图(新标签默认取设置 `table_view`;代码/JSON 标签强制经典)
    pub(super) table: bool,
    /// 是否允许日期推算(快照自设置;变更走 settings_apply 重建 Stamper)
    pub(super) infer_dates: bool,
    /// 命令预设对本标签扩展列的显示覆盖(宽度/省略方式)
    pub(super) preset_column_overrides: Vec<crate::command::ColumnOverride>,
    /// 本标签启用的扩展列 id(有序;提取结果的列序号即此列表下标)
    pub(super) enabled_cols: Vec<String>,
    /// 已见过的扩展列配置 id(新增配置按设置默认值补齐,已见过的保持标签页选择)
    pub(super) known_col_ids: Vec<String>,
    /// 扩展列提取引擎(设置/启用集变更时重编译)
    pub(super) col_engine: crate::columns::Engine,
    /// 消息列过滤(表格表头入口;隐藏不匹配的行,与检索高亮互不影响)
    pub(super) msg_filter: Option<MsgFilter>,
    /// 扩展列值过滤:列 id → 条件;过滤激活时无提取值的行默认隐藏
    pub(super) col_filters: BTreeMap<String, ColFilter>,
    /// 本标签页手动隐藏的列 id(含基础列 "src"/"time"/"line"/"follow";消息列不可隐藏)。
    /// 仅内存态、不落盘:表格视图的列显隐是随用随调的临时偏好,与持久化的列宽不同。
    pub(super) hidden_cols: Vec<String>,
    /// 字典映射(pid→包名 等):(来源号, 列 id)→ 键值表;
    /// worker 每次打开/重连命令时执行映射命令并上报
    pub(super) dictionary: BTreeMap<(u8, String), BTreeMap<String, String>>,
    /// CSV/TSV 文档标签页(Some = 独立文档视图;与 `code` 互斥,由 `kind_for_path` 决定)
    pub(super) csv: Option<Box<crate::csv::CsvDoc>>,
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
pub(super) fn document_tab_for_path(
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
pub(super) struct MsgFilter {
    /// 原始输入(popover 回显)
    pub(super) query: String,
    /// 编译后的匹配器(文本/正则 × 大小写,与检索同一套语义)
    pub(super) matcher: Matcher,
    /// 大小写开关回显
    pub(super) case_sensitive: bool,
}
/// 扩展列值过滤状态(表格视图)
///
/// 「勾选 = 可见」:`hidden` 存的是被勾掉(隐藏)的显示值。用排除而非白名单,
/// 是因为过滤生效后清单里的值会变少,白名单模式下用户无法再扩大选择。
#[derive(Default)]
pub(super) struct ColFilter {
    /// 被勾掉(隐藏)的显示值;空且 `hide_missing` 为假 = 该列不过滤
    pub(super) hidden: std::collections::HashSet<String>,
    /// 无提取值的行是否勾掉(默认 false:保持可见,与「勾选 = 可见」一致)
    pub(super) hide_missing: bool,
}
impl ColFilter {
    /// 该列是否处于过滤态
    pub(super) fn active(&self) -> bool {
        !self.hidden.is_empty() || self.hide_missing
    }
}
/// 代码文件标签页的状态
pub struct CodeDoc {
    /// 磁盘路径(保存写回此处)
    pub(super) path: std::path::PathBuf,
    /// 识别出的语言(None = 纯文本)
    pub(super) lang: Option<crate::code::Lang>,
    /// 当前文本(进入编辑的初始值,保存后同步)
    pub(super) text: String,
    /// 整份文本的行级着色缓存(syntect 跨行状态;与 store 行一一对应)
    pub(super) spans: crate::code::DocSpans,
    /// 打开/切换时解析出的编码名("UTF-8"/"GB18030"/…;保存按此回写)
    pub(super) encoding: &'static str,
    /// 原文件带 UTF-8 BOM(保存时保留)
    pub(super) bom: bool,
    /// 用户显式选择的编码(None = 自动识别)
    pub(super) encoding_choice: Option<String>,
    /// 代码编辑器(首次进入编辑时创建,带行号与语法着色)
    pub(super) editor: Option<Entity<EditorState>>,
    /// 当前是否处于编辑态
    pub(super) editing: bool,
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
pub(super) fn command_map_keys(presets: &[CommandPreset], params: &SourceParams) -> Vec<String> {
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
/// 由可见行构造虚拟列表行。
///
/// 连续的无级别行视为一条多行记录(异常堆栈等),其范围天然被有级别的行或分隔行截断;
/// 超过 `limit` 行时,只保留前 `limit` 行,并把折叠图标挂到第 `limit` 行的行首。
/// 展开态继续输出剩余行,图标仍停在同一行(改为展开箭头),点击可再次收起。
/// 没有前序级别的无级别行不折叠。
pub(super) fn build_rows(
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
pub(super) struct ColMenu {
    pub(super) tab: u64,
    pub(super) key: String,
    pub(super) x: f32,
    pub(super) y: f32,
    /// 消息列弹层的匹配开关(应用时生效)
    pub(super) regex: bool,
    pub(super) cs: bool,
}
