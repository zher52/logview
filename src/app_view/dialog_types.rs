// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 对话框与表单状态类型

use super::*;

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
/// 列宽拖拽状态:起点横坐标与拖拽前列宽
#[derive(Clone)]
pub(super) struct ColResize {
    pub(super) key: String,
    pub(super) start_x: f32,
    pub(super) start_w: f32,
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
    /// 跳转到指定行号
    Goto(GotoForm),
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
/// 跳转到行弹窗状态
pub(super) struct GotoForm {
    /// 目标标签页 id(弹窗期间标签页可能被关闭)
    pub(super) tab: u64,
    pub(super) input: Entity<InputState>,
    pub(super) err: Option<String>,
    /// 正在从文件读取未缓存的目标行
    pub(super) loading: bool,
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
    /// 退出后自动重试(默认开:adb 类流式命令断线/设备重连是常态;
    /// 快速失败的命令最多 6 次退避后停,不会无限循环)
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
            restart: true,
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
