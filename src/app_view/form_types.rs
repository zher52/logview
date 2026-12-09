// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 表单状态与 SSH/表单辅助

use super::*;

/// 表单里的认证方式 → 凭据
pub(super) fn form_auth(f: &SshForm, cx: &Context<AppView>) -> SshAuth {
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
pub(super) fn form_proxy(f: &SshForm, cx: &Context<AppView>) -> SshProxy {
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
pub(super) fn auth_label(auth: &SshAuth) -> String {
    match auth {
        SshAuth::Password(_) => i18n::t("ssh.auth.password").to_string(),
        SshAuth::KeyboardInteractive(_) => i18n::t("ssh.auth.keyboard").to_string(),
        SshAuth::KeyText { .. } | SshAuth::KeyFile { .. } => i18n::t("ssh.auth.key").to_string(),
        SshAuth::Agent => "Agent".to_string(),
        SshAuth::Auto => i18n::t("ssh.auth.auto").to_string(),
    }
}
pub(super) fn auth_index(auth: &SshAuth) -> usize {
    match auth {
        SshAuth::Password(_) => 0,
        SshAuth::KeyboardInteractive(_) => 1,
        SshAuth::KeyFile { .. } | SshAuth::KeyText { .. } => 2,
        SshAuth::Agent => 3,
        SshAuth::Auto => 4,
    }
}
pub(super) fn proxy_index(proxy: &SshProxy) -> usize {
    match proxy {
        SshProxy::None => 0,
        SshProxy::Jump { .. } => 1,
        SshProxy::Command { .. } => 2,
    }
}
pub(super) fn non_empty(s: String) -> Option<String> {
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}
/// 认证失败重试时把原参数回填到表单(凭据只存在内存参数里)
pub(super) fn fill_form_auth(
    f: &mut SshForm,
    auth: &SshAuth,
    window: &mut Window,
    cx: &mut Context<AppView>,
) {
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
pub(super) fn fill_form_proxy(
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
/// 按预设重建字段输入框(填默认值);`preset` 传 None 表示自定义命令
pub(super) fn build_preset_inputs(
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
impl Tab {
    /// 选中行范围(闭区间,真实行号);无选中时为 None
    pub(super) fn sel_range(&self) -> Option<(usize, usize)> {
        let (a, b) = (self.sel_anchor?, self.sel_focus?);
        Some(if a <= b { (a, b) } else { (b, a) })
    }
    /// 选中行范围(闭区间)拼接文本;无选区、越界或全空时返回 None
    pub(super) fn selected_text(&self) -> Option<String> {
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
    pub(super) fn query_active(&self) -> bool {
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
