// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

use super::*;

/// 字号显示:去掉多余小数(13 → "13",12.5 → "12.5")
pub(super) fn format_size(v: f32) -> String {
    format!("{:.2}", v)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}
/// 字节量可读化(小文件显示 KB)
pub(super) fn fmt_size(bytes: u64) -> String {
    if bytes < (1 << 20) {
        format!("{:.1} KB", bytes as f64 / (1 << 10) as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / (1 << 20) as f64)
    }
}
/// 远端文件修改时间(Unix 秒 → 本地 `MM-DD HH:MM`,未知时返回空)
pub(super) fn fmt_mtime(secs: i64) -> String {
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
pub(super) fn estimate_row_height(text: &str, wrap_w: f32, char_w: f32, row_h: f32) -> f32 {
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
pub(super) fn measure_row_height(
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
pub(super) fn code_row_highlights(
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
pub(super) fn ansi_row_highlights(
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
pub(super) fn ansi_color(color: AnsiColor, pal: &Palette) -> Hsla {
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
pub(super) fn merge_row_highlights(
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
pub(super) fn short_link(text: &str) -> String {
    const MAX: usize = 48;
    if text.chars().count() <= MAX {
        return text.to_string();
    }
    let mut s: String = text.chars().take(MAX - 1).collect();
    s.push('…');
    s
}
/// 把窗口坐标映射为行内字节位置,返回鼠标下的链接(无命中返回 None)
pub(super) fn link_at_cursor(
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
/// 修饰键键名(单独按下时不应生成组合)
pub(super) const MODIFIER_KEYS: [&str; 9] = [
    "shift", "control", "ctrl", "alt", "option", "platform", "cmd", "meta", "fn",
];
/// 从按键事件生成规格字符串(如 "secondary+shift+k");无修饰键或只按修饰键返回 None
pub(super) fn keystroke_spec(ks: &Keystroke, secondary: bool) -> Option<String> {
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
pub(super) fn shortcut_label(spec: &str) -> String {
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
pub(super) fn shortcut_caps(spec: &str, pal: &'static Palette) -> AnyElement {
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
pub(super) fn keycap(text: &str, pal: &'static Palette) -> AnyElement {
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
pub(super) fn fmt_mb(b: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if b as f64 >= MB {
        format!("{:.1} MB", b as f64 / MB)
    } else {
        format!("{} KB", (b as f64 / 1024.0).ceil() as u64)
    }
}
