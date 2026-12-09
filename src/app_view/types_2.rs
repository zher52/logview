// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

use super::*;

/// 列宽拖拽状态:起点横坐标与拖拽前列宽
#[derive(Clone)]
pub(super) struct ColResize {
    pub(super) key: String,
    pub(super) start_x: f32,
    pub(super) start_w: f32,
}
/// CSV 单元格坐标(源行下标, 源列下标)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct CsvCell {
    pub(super) row: usize,
    pub(super) col: usize,
}
/// CSV 列宽拖拽状态(按列 id 记宽度,不落盘)
#[derive(Clone)]
pub(super) struct CsvResize {
    pub(super) tab: u64,
    pub(super) col: crate::csv::ColumnId,
    pub(super) start_x: f32,
    pub(super) start_w: f32,
}
/// CSV 表格的列几何:每帧只算一次,行渲染与列宽拖拽共用
pub(super) struct CsvLayout {
    /// (列 id, 源列下标, 宽度, 起始 x)
    pub(super) cols: Vec<(crate::csv::ColumnId, usize, f32, f32)>,
    /// 行号列宽度(未显示为 0)
    pub(super) row_num_w: f32,
    /// 内容总宽(行号列 + 全部可见列)
    pub(super) total_w: f32,
    /// 单行高(不换行时)
    pub(super) row_h: f32,
    /// 表头高
    pub(super) header_h: f32,
    /// 单元格字号
    pub(super) font: f32,
}
/// CSV 文档视图的每标签临时界面状态(选区/就地编辑/列过滤弹层,均不落盘)
pub(super) struct CsvUi {
    /// 矩形选区起点(与 `cursor` 合成矩形范围)
    pub(super) anchor: Option<CsvCell>,
    /// 当前单元格(键盘导航与粘贴锚点)
    pub(super) cursor: Option<CsvCell>,
    /// 就地编辑中的单元格与输入框
    pub(super) editing: Option<(CsvCell, Entity<InputState>)>,
    /// 打开的列过滤弹层(列 id, 弹出位置)
    pub(super) filter: Option<(crate::csv::ColumnId, f32, f32)>,
    /// 列显隐下拉的弹出位置
    pub(super) cols_menu: Option<(f32, f32)>,
    /// 分隔符下拉的弹出位置
    pub(super) delim_menu: Option<(f32, f32)>,
    /// 过滤弹层里的输入框(关闭即丢弃)
    pub(super) filter_input: Option<Entity<InputState>>,
    /// 过滤弹层里的匹配开关(正则 / 区分大小写)
    pub(super) filter_regex: bool,
    pub(super) filter_cs: bool,
    /// 纵向虚拟列表滚动句柄
    pub(super) list: VirtualListScrollHandle,
    /// 横向滚动句柄(表头与网格共用,保证左右同步)
    pub(super) h: ScrollHandle,
    /// 行尺寸缓存签名(可见行数/换行/字号/列宽总和/模型代数)
    pub(super) sig: u64,
    /// 缓存的虚拟列表行尺寸
    pub(super) sizes: Option<std::rc::Rc<Vec<Size<Pixels>>>>,
    /// 本帧的列几何(行渲染与列宽拖拽共用,每帧只算一次)
    pub(super) layout: Option<std::rc::Rc<CsvLayout>>,
    /// 右键菜单弹出位置
    pub(super) ctx: Option<(f32, f32)>,
    /// 最近一次单元格点击位置(⌘F 打开列过滤时用)
    pub(super) last: Option<(f32, f32)>,
    /// 移动前的单元格(判断新输入框光标该放行首还是行尾)
    pub(super) prev_cell: Option<CsvCell>,
    /// 待确认的破坏性操作(删除多行 / 删除有数据的列)
    pub(super) confirm: Option<CsvConfirm>,
    /// 列重命名:目标列下标与输入框
    pub(super) rename: Option<(usize, Entity<InputState>)>,
    /// 操作反馈(如新增行被当前筛选隐藏),显示在状态栏
    pub(super) hint: Option<String>,
    /// 已关闭打开告警条(编码/二进制)
    pub(super) note_dismissed: bool,
}
/// CSV 表格里需要二次确认的操作
pub(super) enum CsvConfirm {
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
pub(super) enum Dialog {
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
pub(super) struct SearchGroup {
    pub(super) src: u8,
    pub(super) label: String,
    /// 命中行(store 下标),每组最多保留 200 条用于展示
    pub(super) rows: Vec<u32>,
    /// 超出展示上限的命中数
    pub(super) more: usize,
}
/// 聚合弹窗状态:勾选的标签 id(用 id 而非下标,弹窗期间关闭标签也不会错位)
pub(super) struct AggForm {
    pub(super) picks: Vec<u64>,
    pub(super) err: Option<String>,
}
/// 时间过滤弹窗状态
pub(super) struct TimeForm {
    /// 目标标签页 id(弹窗期间标签页可能被切换/关闭)
    pub(super) tab: u64,
    pub(super) from: Entity<InputState>,
    pub(super) to: Entity<InputState>,
    pub(super) err: Option<String>,
}
/// SSH 连接配置弹窗状态
pub(super) struct SshForm {
    pub(super) host: Entity<InputState>,
    pub(super) port: Entity<InputState>,
    pub(super) user: Entity<InputState>,
    /// 密码 / 键盘交互口令
    pub(super) password: Entity<InputState>,
    pub(super) path: Entity<InputState>,
    /// 认证方式:0=密码 1=键盘交互 2=私钥文件 3=Agent 4=自动
    pub(super) auth: usize,
    /// 私钥文件路径(私钥文件认证时生效)
    pub(super) key_path: Entity<InputState>,
    /// 私钥口令(可空)
    pub(super) passphrase: Entity<InputState>,
    /// 连接代理:0=直连 1=跳板机 2=代理命令
    pub(super) proxy: usize,
    /// 代理命令(shell 片段,多行)
    pub(super) proxy_cmd: Entity<TextareaState>,
    /// 跳板机列表(逐跳设置)
    pub(super) jump_hosts: Vec<JumpHost>,
    /// 正在编辑的跳板机(覆盖在连接表单之上)
    pub(super) jump_form: Option<JumpForm>,
    /// 「记住连接」:凭据写入系统钥匙串,设置文件始终不存凭据
    pub(super) remember: bool,
    /// 认证失败后重试的目标标签页 id(Some = 重新提交时替换该标签页内容)
    pub(super) retry: Option<u64>,
    pub(super) err: Option<String>,
    /// 0 = 打开文件,1 = 执行命令
    pub(super) mode: usize,
    /// 命令模式的预设/字段
    pub(super) cmd: CmdFields,
    /// 远程路径浏览器(Some = 正在浏览服务器文件,表单内容保持不动)
    pub(super) browse: Option<SshBrowse>,
}
/// 跳板机编辑弹窗:字段与主连接表单一致
pub(super) struct JumpForm {
    /// Some = 编辑列表中的该项,None = 新增
    pub(super) edit: Option<usize>,
    pub(super) host: Entity<InputState>,
    pub(super) port: Entity<InputState>,
    pub(super) user: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) key_path: Entity<InputState>,
    pub(super) passphrase: Entity<InputState>,
    pub(super) auth: usize,
    pub(super) remember: bool,
    /// 已记住的服务器(主机, 端口, 用户名)
    pub(super) servers: Vec<(String, u16, String)>,
    pub(super) err: Option<String>,
}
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
/// 远程路径浏览:后台线程列举目录,结果经通道回传 UI
pub(super) struct SshBrowse {
    /// 连接目标:打开浏览器时从表单取值,之后不随表单变化
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) user: String,
    pub(super) auth: SshAuth,
    pub(super) proxy: SshProxy,
    /// 当前目录(绝对路径)
    pub(super) dir: String,
    pub(super) entries: Vec<RemoteEntry>,
    /// 在途请求(Some = 正在读取目录)
    pub(super) rx: Option<crossbeam_channel::Receiver<BrowseMsg>>,
    /// 等待用户核对的主机密钥与回传通道
    pub(super) prompt: Option<(
        crate::session::HostKeyInfo,
        crossbeam_channel::Sender<crate::session::HostKeyDecision>,
    )>,
    pub(super) err: Option<String>,
}
impl SshBrowse {
    pub(super) fn loading(&self) -> bool {
        self.rx.is_some()
    }
}
/// 浏览线程回传的消息
pub(super) enum BrowseMsg {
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
    pub(super) fn new(window: &mut Window, cx: &mut Context<AppView>) -> SshForm {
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
pub(super) const SUGGEST_MAX: usize = 8;
/// 候选值面板:字段旁就地展开的列表(不叠第二层弹窗)
#[derive(Clone)]
pub(super) struct SuggestPanel {
    /// 归属字段的 key
    pub(super) key: String,
    /// 过滤/通配输入,变化即过滤
    pub(super) query: Entity<InputState>,
    /// 已取回的候选(剥前缀、去重、排序)
    pub(super) options: Vec<String>,
    /// 已勾选的候选(多选)
    pub(super) picked: Vec<String>,
    /// 是否允许多选并按通配展开
    pub(super) multi: bool,
    pub(super) loading: bool,
    pub(super) err: Option<String>,
    pub(super) rx: Option<crossbeam_channel::Receiver<Result<Vec<String>, String>>>,
}
/// 命令表单的字段部分(本机命令弹窗与 SSH 命令模式共用)
#[derive(Clone)]
pub(super) struct CmdFields {
    /// None = 自定义;Some(id) = 预设 id(列表随收藏/热度重排,不能记下标)
    pub(super) preset: Option<String>,
    /// 当前预设的字段输入框
    pub(super) inputs: Vec<(PresetField, Entity<InputState>)>,
    /// 自定义命令行
    pub(super) text: Entity<InputState>,
    /// 退出后自动重试
    pub(super) restart: bool,
    /// 候选值面板(临时 UI)
    pub(super) suggest: Option<SuggestPanel>,
    /// 已应用的多选:(字段 key, 值);提交时展开为多个来源
    pub(super) picked: (String, Vec<String>),
    /// 选择器的过滤输入框(随表单一起保留,关闭弹窗即丢弃)
    pub(super) filter: Entity<InputState>,
    /// 选择器列表滚动位置
    pub(super) picker_scroll: ScrollHandle,
}
impl CmdFields {
    pub(super) fn new(window: &mut Window, cx: &mut Context<AppView>) -> CmdFields {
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
    pub(super) fn reset_suggest(&mut self) {
        self.suggest = None;
        self.picked = (String::new(), Vec::new());
    }
}
/// 本机命令弹窗
pub(super) struct CmdForm {
    pub(super) fields: CmdFields,
    pub(super) err: Option<String>,
}
/// 未知 SSH 主机:首次连接时核对指纹(TOFU)
pub(super) struct HostKeyForm {
    pub(super) tab: u64,
    pub(super) info: crate::session::HostKeyInfo,
}
/// 服务器下发的键盘交互询问:连接时实时输入,不落盘
pub(super) struct AuthDialog {
    pub(super) host: String,
    pub(super) user: String,
    pub(super) title: String,
    pub(super) instructions: String,
    /// (服务器提示, 是否回显, 输入框)
    pub(super) fields: Vec<(String, bool, Entity<InputState>)>,
    pub(super) responder: crossbeam_channel::Sender<Option<Vec<String>>>,
}
/// 待展示的键盘交互询问
pub(super) struct PendingAuth {
    pub(super) tab: Option<u64>,
    pub(super) info: AuthPromptInfo,
    pub(super) responder: crossbeam_channel::Sender<Option<Vec<String>>>,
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
