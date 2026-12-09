// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

use super::*;

/// 从参数回填命令表单(认证失败重试、凭据提示时用)
#[allow(clippy::too_many_arguments)]
pub(super) fn fill_command_fields(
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
pub(super) struct UrlForm {
    pub(super) url: Entity<InputState>,
    /// 0 无 / 1 Basic / 2 Bearer / 3 API Key / 4 自定义头
    pub(super) auth: usize,
    pub(super) user: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) token: Entity<InputState>,
    pub(super) header_name: Entity<InputState>,
    pub(super) header_value: Entity<InputState>,
    /// 「记住凭据」:凭据写入系统钥匙串
    pub(super) remember: bool,
    /// 认证失败后重试的目标标签页 id(Some = 重新提交时替换该标签页内容)
    pub(super) retry: Option<u64>,
    pub(super) err: Option<String>,
}
impl UrlForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<AppView>) -> UrlForm {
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
pub(super) struct SettingsDialog {
    /// 当前分类:0 外观与显示 1 日志与性能 2 分析配置 3 连接
    pub(super) tab: usize,
    /// 设置搜索框:跨分类过滤;为空时按分类浏览
    pub(super) search: Entity<InputState>,
    pub(super) sel_config: usize,
    /// 规则编辑输入框:(正则代码框, 标志),与选中配置的 rules 对齐
    pub(super) rule_inputs: Vec<(Entity<TextareaState>, Entity<InputState>)>,
    /// 时间格式配置页:选中的配置下标
    pub(super) ts_sel: usize,
    /// 时间格式配置编辑:名称 + 每条格式一个输入框
    pub(super) ts_name: Entity<InputState>,
    pub(super) ts_inputs: Vec<Entity<TextareaState>>,
    /// 内置时间格式配置是否已解锁编辑(默认只读)
    pub(super) ts_unlock: bool,
    /// 每条格式输入框是否有语法错误(逐行红框提示)
    pub(super) ts_bad: Vec<bool>,
    /// 格式校验失败的说明
    pub(super) ts_err: Option<String>,
    // —— 扩展列配置编辑 ——
    /// 选中的扩展列下标
    pub(super) col_sel: usize,
    /// 是否处于列编辑态:仅在用户点选某列或点「新建」后为真。为假时右侧编辑
    /// 表单与列表高亮都不显示(默认不留选中,避免凭空展示上一列的表单)。
    pub(super) col_editing: bool,
    /// 选中列的名称与提取正则输入框
    pub(super) col_name: Entity<InputState>,
    pub(super) col_regex: Entity<TextareaState>,
    /// 选中列的建议宽度(px,空 = 默认)
    pub(super) col_width: Entity<InputState>,
    /// 选中列的省略方式
    pub(super) col_ellipsis: crate::columns::Ellipsis,
    /// 正则校验失败说明
    pub(super) col_err: Option<String>,
    /// 待确认删除的扩展列 id(有预设引用时先二次确认;None = 无确认在途)
    pub(super) col_del_confirm: Option<String>,
    /// 扩展列操作提示(如恢复内置列后的反馈)
    pub(super) col_notice: Option<String>,
    /// 保存/恢复等操作的提示
    pub(super) ts_notice: Option<String>,
    /// 正则着色装饰基于哪个主题生成(None = 尚未生成,主题切换后据此重算)
    pub(super) deco_light: Option<bool>,
    // 数值参数(文本输入,停止输入后防抖生效)
    pub(super) poll_ms: Entity<InputState>,
    pub(super) max_lines: Entity<InputState>,
    pub(super) max_mb: Entity<InputState>,
    pub(super) initial_mb: Entity<InputState>,
    pub(super) tail_mb: Entity<InputState>,
    /// 最近打开保存条数
    pub(super) recents_limit: Entity<InputState>,
    /// 多行记录折叠行数
    pub(super) fold_lines: Entity<InputState>,
    // —— CSV/TSV 文档视图默认值(分隔符/表头用按钮组,无需输入框)——
    /// 表格字号(pt)
    pub(super) csv_font_size: Entity<InputState>,
    /// 自动加载的行数上限
    pub(super) csv_max_rows: Entity<InputState>,
    /// 自动加载的字节上限(MB)
    pub(super) csv_max_mb: Entity<InputState>,
    // 字形:界面/日志字号 + 字体族(空 = 系统默认)
    pub(super) ui_font_size: Entity<InputState>,
    pub(super) log_font_size: Entity<InputState>,
    pub(super) ui_font_family: Entity<InputState>,
    pub(super) log_font_family: Entity<InputState>,
    // 级别颜色(暗/亮各 7 个 hex 输入)
    pub(super) color_dark: Vec<Entity<InputState>>,
    pub(super) color_light: Vec<Entity<InputState>>,
    pub(super) hl_dark: Entity<InputState>,
    pub(super) hl_light: Entity<InputState>,
    // 取色器状态:与上面的 hex 输入一一对应,点击色块打开取色器
    pub(super) pick_dark: Vec<Entity<ColorPickerState>>,
    pub(super) pick_light: Vec<Entity<ColorPickerState>>,
    pub(super) pick_hl_dark: Entity<ColorPickerState>,
    pub(super) pick_hl_light: Entity<ColorPickerState>,
    /// 最近一次自动保存时间(页头「已自动保存」提示)
    pub(super) saved_at: Option<Instant>,
    // —— 已保存的 SSH 主机管理 ——
    /// 正在编辑的条目(None = 只浏览)
    pub(super) host_edit: Option<HostEdit>,
    pub(super) h_name: Entity<InputState>,
    pub(super) h_host: Entity<InputState>,
    pub(super) h_port: Entity<InputState>,
    pub(super) h_user: Entity<InputState>,
    /// 默认私钥文件(可空)
    pub(super) h_key: Entity<InputState>,
    /// 代理:空 = 直连;`command:`/`!` 前缀 = 代理命令;其余 = 跳板机
    pub(super) h_proxy: Entity<InputState>,
    pub(super) host_err: Option<String>,
    /// 导入等操作的提示(成功/失败)
    pub(super) host_notice: Option<String>,
    /// URL 凭据删除等操作的提示
    pub(super) url_cred_notice: Option<String>,
    /// 配置导入/导出的提示
    pub(super) cfg_notice: Option<String>,
    /// 内置配置是否已解锁编辑(默认只读;切换配置或重开面板时回到只读)
    pub(super) cfg_unlock: bool,
    /// 正在录制快捷键的动作 id(None = 未录制)
    pub(super) capture: Option<String>,
    /// 快捷键相关提示
    pub(super) sc_notice: Option<String>,
    // —— 命令预设管理 ——
    /// 正在编辑的预设(None = 只浏览)
    pub(super) preset_edit: Option<PresetEdit>,
    pub(super) p_name: Entity<InputState>,
    pub(super) p_argv: Entity<TextareaState>,
    pub(super) p_local: bool,
    pub(super) p_ssh: bool,
    /// 字段定义(打开命令时填写的输入框)
    pub(super) p_fields: Vec<PresetFieldEdit>,
    /// 取值命令(打开前执行,取 stdout 第一个词)
    pub(super) p_resolve: Vec<PresetResolveEdit>,
    /// 打开后自动启用的级别配置 id(None = 不指定)
    pub(super) p_level_cfg: Option<String>,
    /// 扩展列引用勾选(保存时写回 preset.column_config_ids)
    pub(super) p_cols: Vec<String>,
    /// 字典映射命令编辑行(保存时写回 preset.map_specs)
    pub(super) p_maps: Vec<PresetMapEdit>,
    pub(super) p_err: Option<String>,
    pub(super) p_notice: Option<String>,
    // —— 设置页滚动句柄:新增条目后把新项滚进可视区域 ——
    /// 页面级滚动句柄:单页瀑布流(8 个分类顺序堆叠在这一个滚动区里)
    pub(super) page: ScrollHandle,
    /// 各分类在该页里的顶层子项下标(用于滚动位置 ↔ 分类互查)
    pub(super) section_ix: Vec<usize>,
    /// 当前视野所在的分类(由滚动位置算出,驱动左侧导航高亮)
    pub(super) active_section: usize,
    /// 待执行的分类跳转(点击导航后置位,渲染帧消费并滚动)
    pub(super) pending_jump: Option<usize>,
    /// 跳转刚发出时屏蔽一次滚动高亮判定(跳转仍未生效,避免高亮被旧偏移覆盖)
    pub(super) jump_guard: bool,
}
/// 已保存主机的编辑目标
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HostEdit {
    /// 新增(未落盘)
    New,
    /// 编辑第 i 条
    Existing(usize),
}
/// 命令预设的编辑目标
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PresetEdit {
    New,
    Existing(usize),
}
/// 预设「字段」的一行编辑控件
pub(super) struct PresetFieldEdit {
    pub(super) key: Entity<InputState>,
    pub(super) label: Entity<InputState>,
    pub(super) default: Entity<InputState>,
    pub(super) placeholder: Entity<InputState>,
    pub(super) optional: bool,
    /// 候选值命令(一行一个参数;空 = 不提供候选列表)
    pub(super) suggest_argv: Entity<TextareaState>,
    /// 候选值的每行前缀(如 `package:`)
    pub(super) strip_prefix: Entity<InputState>,
    /// 是否允许多选并按通配展开
    pub(super) multi: bool,
}
/// 预设「取值命令」的一行编辑控件
pub(super) struct PresetResolveEdit {
    pub(super) key: Entity<InputState>,
    pub(super) argv: Entity<TextareaState>,
}
/// 字典映射命令编辑行:目标列 id + argv(每行一个参数)
#[derive(Clone)]
pub(super) struct PresetMapEdit {
    /// 选中的扩展列配置 id
    pub(super) key: String,
    pub(super) argv: Entity<TextareaState>,
}
/// 取色器的写回目标
#[derive(Clone, Copy)]
pub(super) enum PickTarget {
    LevelDark(usize),
    LevelLight(usize),
    HighlightDark,
    HighlightLight,
}
/// 需要防抖生效的设置项(文本输入停止后才写入设置,避免打字中间值生效)
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SetField {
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
pub(super) struct RowsCache {
    /// (tab_id, 可见行数, 视图代次, 换行, 可用宽度, 表格视图)
    pub(super) key: (u64, usize, u64, bool, f32, bool),
    /// 构建 sizes 时已测量的高度数:自动换行测量推进时只补算新增区间,不整帧重建
    pub(super) measured: usize,
    pub(super) sizes: Rc<Vec<Size<Pixels>>>,
}
impl RowsCache {
    pub(super) fn new() -> Self {
        Self {
            key: (0, usize::MAX, 0, false, 0.0, false),
            measured: 0,
            sizes: Rc::new(Vec::new()),
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.key = (0, usize::MAX, 0, false, 0.0, false);
        self.measured = 0;
    }
}
/// 当前进程最大常驻内存(RSS)。extern 直连 `getrusage`,避免只为读一个数引入 libc 依赖;
/// macOS 返回字节、Linux 返回 KB,这里统一换算成字节;失败返回 0。
#[cfg(not(windows))]
pub(super) fn rss_bytes() -> u64 {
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
pub(super) fn rss_bytes() -> u64 {
    0
}
/// 字节数 → 人类可读(MB / KB)
pub(super) fn format_memory(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.0} MB", bytes as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", bytes / 1024)
    }
}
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
/// 表格视图:表头高度(随日志字号缩放,字号调大时表头要跟着高)
pub(super) fn header_h() -> f32 {
    theme::log_scaled(26.0).max(22.0)
}
/// 表格视图的一列:渲染、表头与列宽计算共用同一份
pub(super) struct ColumnSpec {
    /// 列宽(0 = flex 占满剩余空间,仅消息列)
    pub(super) width: f32,
    /// 持久化用的列 id(None = 不持久化,如折叠列)
    pub(super) key: Option<String>,
    /// 表头文案(折叠列/经典模式无表头)
    pub(super) title: Option<SharedString>,
    /// 表头是否提供过滤入口
    pub(super) filter: bool,
    /// 内容超出宽度时的省略方式(仅扩展列按配置生效;其它列用默认中间省略)
    pub(super) ellipsis: crate::columns::Ellipsis,
}
/// 把按原文计算的高亮区间平移并裁剪进显示坐标系(表格视图剥离时间戳前缀后)
pub(super) fn project_ranges(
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
pub(super) fn project_links(links: &[links::Link], off: usize, len: usize) -> Vec<links::Link> {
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
pub(super) fn apply_infer_dates(st: Stamper, allow: bool) -> Stamper {
    if allow {
        st
    } else {
        st.without_date_inference()
    }
}
/// 时间列是否显示。经典视图里「显示时间戳」是可选的行首列(默认关,因为消息里
/// 本就带时间);表格视图里时间列是核心列——不显示就只能把时间挤在消息里,表格
/// 失去意义,所以默认开。用户仍可在设置里关掉(关掉时消息列也不再剥离,时间不丢)。
pub(super) fn shows_time_column(t: &Tab, setting_on: bool) -> bool {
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
pub(super) fn shows_table(t: &Tab) -> bool {
    t.table && t.params.is_some() && t.is_log()
}
/// 某列 key 是否被本标签页手动隐藏。
///
/// 消息列(`"message"`)不可隐藏:它是每行的正文,隐藏后整表只剩时间与级别,
/// 表格失去意义。`key` 为 `None`(无 key 的列)按不隐藏处理。
pub(super) fn col_hidden(key: Option<&str>, hidden: &[String]) -> bool {
    match key {
        Some(k) if k != "message" => hidden.iter().any(|h| h == k),
        _ => false,
    }
}
/// 把 `csv::CsvDoc` 的解析错误文本拆成(行号, 说明)。约定格式为 `"行号|说明"`,
/// 无分隔符时整串作为说明(`csv.rs` 只在解析失败时产生该格式)。
pub(super) fn split_parse_error(e: &str) -> (String, String) {
    match e.split_once('|') {
        Some((line, msg)) => (line.to_string(), msg.to_string()),
        None => (String::new(), e.to_string()),
    }
}
pub(super) fn is_hex_color(s: &str) -> bool {
    let t = s.trim().trim_start_matches('#');
    t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit())
}
/// 值过滤勾选行的元素 id(FNV-1a 足够;只要求同一弹层内稳定且互异)
pub(super) fn simple_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}
/// 为选中配置重建规则输入框(切换配置/增删规则后调用);文本改动防抖重判级别
/// 正则一侧是「代码框」:多行输入框 + 语法着色装饰,Enter 提交而不换行
pub(super) fn dlg_rebuild_rules(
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
pub(super) fn color_hex6(color: Hsla) -> String {
    let s = color.to_hex();
    let t = s.trim_start_matches('#');
    format!("#{}", &t[..t.len().min(6)])
}
/// 按 hex 创建取色器状态(供色块使用)
pub(super) fn new_color_picker(
    hex: &str,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Entity<ColorPickerState> {
    let color = theme::hex(hex);
    cx.new(|cx| ColorPickerState::new(window, cx).default_value(color))
}
