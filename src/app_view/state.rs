// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! AppView/Tab 等核心状态类型

use super::*;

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
    /// 最近一次文本拖选覆盖的行范围((按下行, 松开行),松开时记录)。
    /// 跨多行的拖选在复制时映射为完整原始行,行内拖选仍复制片段。
    pub(super) drag_rows: Option<(usize, usize)>,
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
    /// 当前显示的是按行号读取的文件窗口(不是连续前缀,恢复跟随时需重新 SeekEnd)
    pub(super) line_window: bool,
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
/// 主视图:持有全部标签与全局 UI 状态
pub struct AppView {
    /// 菜单栏命令(渲染时消费,需要 Window)
    pub(super) pending_menu: Option<MenuCmd>,
    pub(super) tabs: Vec<Tab>,
    pub(super) active: usize,
    /// 多选待聚合的标签 id(⌘/Ctrl+点击标签加入;聚合后清空)
    pub(super) tab_pick: Vec<u64>,
    pub(super) settings: Settings,
    pub(super) next_tab_id: u64,
    pub(super) search_input: Entity<InputState>,
    /// 日志区滚动句柄(粘底/跳转)
    pub(super) list: VirtualListScrollHandle,
    /// 虚拟列表行尺寸缓存
    pub(super) rows_cache: RowsCache,
    /// 强制贴底后的宽限窗口:期间不解除跟随(吸收触板惯性产生的残余滚动事件)
    pub(super) suppress_follow_until: Option<Instant>,
    /// 未缓存行加载完成后待执行的跳转(tab_id, 1 起绝对行号)
    pub(super) pending_goto_jump: Option<(u64, u64)>,
    /// 跳转到行后的临时闪烁高亮
    pub(super) row_flash: Option<RowFlash>,
    /// 闪烁动画代数:再次跳转时让旧动画任务自行退出
    pub(super) flash_gen: u64,
    /// 离开底部的连续轮询次数(去抖:连续 2 次才解除跟随)
    pub(super) off_bottom_frames: u32,
    /// 当前弹层(SSH / URL)
    pub(super) dialog: Dialog,
    /// 设置面板状态(仅在设置标签页存在时有效)
    pub(super) settings_panel: Option<SettingsDialog>,
    /// 配置多选下拉框的弹出位置(窗口坐标)
    pub(super) config_menu: Option<(f32, f32)>,
    /// 状态栏编码切换菜单的弹出位置(窗口坐标)
    pub(super) encoding_menu: Option<(f32, f32)>,
    /// 表格视图列过滤弹层:(标签 id, 列 key, 弹出位置)
    pub(super) col_menu: Option<ColMenu>,
    /// 列显隐下拉(工具栏「列」按钮):当前标签页 id + 锚点坐标
    pub(super) col_vis_menu: Option<(u64, f32, f32)>,
    /// 表格视图列宽拖拽中的状态(拖拽期间渲染全窗覆盖层接鼠标移动)
    pub(super) col_resize: Option<ColResize>,
    /// CSV 列宽拖拽中的状态
    pub(super) csv_resize: Option<CsvResize>,
    /// CSV 文档视图的临时界面状态(按标签 id;关标签时清理)
    pub(super) csv_ui: HashMap<u64, CsvUi>,
    /// 列过滤弹层里消息列的输入框状态(弹层关闭即丢弃)
    pub(super) col_menu_input: Option<Entity<InputState>>,
    /// 打开弹层时聚合的扩展列值清单(值, 行数) + 无值行数
    pub(super) col_menu_values: Option<(Vec<(String, u64)>, u64)>,
    /// 值清单上方的筛选框(按名称过滤清单内容;弹层关闭即丢弃)
    pub(super) col_menu_values_input: Option<Entity<InputState>>,
    /// 列过滤弹层的滚动句柄(跨帧保持位置;换列时归零)
    pub(super) col_menu_scroll: ScrollHandle,
    /// 设置版本号:变更后驱动各标签重编译引擎
    pub(super) settings_rev: u64,
    /// 跨标签共享的编译产物(时间戳引擎 + 级别引擎缓存)
    pub(super) engines: SharedEngines,
    /// 凭据相关的一次性提示(状态栏展示,成功后清空)
    pub(super) cred_notice: Option<String>,
    /// 欢迎页「清除最近打开」的二次确认状态
    pub(super) recents_confirm: bool,
    /// CSV 保存前发现磁盘被外部改动时的覆盖确认状态
    pub(super) confirm_overwrite: bool,
    /// 关闭前待确认未保存修改的 CSV 标签 id(保存 / 放弃 / 取消)
    pub(super) csv_close_ask: Option<u64>,
    /// 是否已有一次防抖落盘在排队(避免每次改动都写文件)
    pub(super) save_scheduled: bool,
    /// 文本输入防抖的代数:同一设置项只有最后一次定时器生效
    pub(super) debounce_gen: u64,
    /// 已排队的(设置项, 代数),用于丢弃过期提交
    pub(super) pending_commits: Vec<(SetField, u64)>,
    /// 子线程报告认证失败后的待处理重试(标签页 id, 参数, 错误);下一帧弹出连接表单
    pub(super) auth_retry: Option<(u64, SourceParams, String)>,
    /// 等待确认的未知主机(标签页 id, 主机密钥);按到达顺序逐个弹窗
    pub(super) host_key_queue: Vec<(u64, crate::session::HostKeyInfo)>,
    /// 待展示的键盘交互询问(连接时由服务器下发)
    pub(super) auth_queue: Vec<PendingAuth>,
    /// 正在展示的键盘交互询问
    pub(super) auth_dialog: Option<AuthDialog>,
    /// 根节点焦点:快捷键(⌘T/⌘K… )的接收者
    pub(super) focus_handle: FocusHandle,
    /// CSV 编辑期的 Tab 键拦截器:单元格输入框会在 action 分发阶段吞掉 Tab,
    /// 只能在此(keystroke 拦截器,先于 action)提前接管。常驻订阅需持有以防被丢弃。
    pub(super) csv_tab_interceptor: Option<gpui_kit::Subscription>,
    /// 鼠标上方的短提示(如「已复制」),到期由 poll 清理
    pub(super) toast: Option<Toast>,
    /// 「关于」页的更新检查状态
    pub(super) update_state: UpdateState,
    /// 更新检查的结果通道(None = 没有在途请求)
    pub(super) update_rx: Option<crossbeam_channel::Receiver<Result<Option<Release>, String>>>,
    /// 标题栏「检查更新」的结果提示(仅由标题栏图标发起时出现)
    pub(super) bar_update: Option<BarUpdate>,
}
/// 跳转目标行的闪烁状态(按标签 id + store 行下标定位)
pub(super) struct RowFlash {
    pub(super) tab: u64,
    pub(super) line: u32,
    pub(super) started: Instant,
    /// 编辑器内跳转时的闪烁装饰(日志/CSV 表格走行渲染混合,无此字段)
    pub(super) editor: Option<FlashEditor>,
}
/// 编辑器目标行的范围装饰句柄
#[derive(Clone)]
pub(super) struct FlashEditor {
    pub(super) range: std::ops::Range<usize>,
    pub(super) deco: RangeDecorationCollection,
}
/// 标题栏「检查更新」的结果提示
pub(super) struct BarUpdate {
    /// 到期时间;None = 保持显示,直到再次检查
    pub(super) until: Option<Instant>,
}
/// 轻量 toast:在鼠标位置上方短暂提示一条消息
pub(super) struct Toast {
    pub(super) text: String,
    /// 触发时的鼠标位置(窗口坐标)
    pub(super) at: gpui_kit::Point<Pixels>,
    /// 过期时间
    pub(super) until: Instant,
}
