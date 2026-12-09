// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! types 相关

use super::*;

// ---- 设置页小部件(VS Code 风格) ----

/// 设置页一行:左侧标题/说明,右侧控件
/// 查询 GitHub 最新发布(blocking,调用方必须放到独立线程)。
///
/// 404(尚无发布 / 仓库未公开)与缺 `tag_name` 都返回 `Ok(None)`,按「没有更新」处理;
/// 其余非 2xx 与网络错误返回可读错误文本。只发版本号作 User-Agent,不上报任何本地信息。
pub(super) fn fetch_latest_release() -> Result<Option<Release>, String> {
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
pub(super) fn header_u64(headers: &reqwest::header::HeaderMap, name: &str) -> Option<u64> {
    headers.get(name)?.to_str().ok()?.trim().parse().ok()
}
pub(super) fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
/// GitHub 是否在限流:主限流会把 `x-ratelimit-remaining` 打成 0,
/// 次级限流(abuse 检测)没这个头,只能看正文措辞。
/// 只有 403/429 才可能是限流:2xx 带 remaining=0 只说明最后一个额度刚用完。
pub(super) fn looks_rate_limited(status: u16, remaining: Option<u64>, body: &str) -> bool {
    if status != 403 && status != 429 {
        return false;
    }
    status == 429 || remaining == Some(0) || body.to_ascii_lowercase().contains("rate limit")
}
/// 还要等多久(分钟):优先 `Retry-After`,其次按配额重置时间估算;至少 1 分钟。
pub(super) fn retry_minutes(
    reset_at: Option<u64>,
    retry_after: Option<u64>,
    now: u64,
) -> Option<u64> {
    let secs = retry_after.or_else(|| reset_at.map(|t| t.saturating_sub(now)))?;
    Some(secs.div_ceil(60).max(1))
}
/// 把更新检查的失败响应翻成用户能据以行动的一句话
pub(super) fn update_failure_text(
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
pub(super) fn bar_update_deadline(state: &UpdateState, now: Instant) -> Option<Instant> {
    matches!(state, UpdateState::Latest(_)).then(|| now + Duration::from_secs(3))
}
/// 拆语义化版本:`v1.2.3-rc.1` → ([1, 2, 3], Some("rc.1"))
pub(super) fn split_version(s: &str) -> (Vec<u64>, Option<String>) {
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
pub(super) fn version_newer(a: &str, b: &str) -> bool {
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
pub(super) fn settings_row(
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
pub(super) fn settings_group(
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
pub(super) fn setting_hit(q: &str, parts: &[&str]) -> bool {
    q.is_empty() || parts.iter().any(|p| p.to_lowercase().contains(q))
}
/// 由页面滚动位置算出当前视野所在的分类下标。
///
/// `section_ix[sec]` 是该分类在页面滚动容器里的顶层子项下标(usize::MAX = 搜索态下无命中);
/// 取 top 已越过视野顶线(留 64px 阈值,避开固定页头)的最后一个分类。
pub(super) fn settings_section_at(page: &ScrollHandle, section_ix: &[usize]) -> usize {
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
pub(super) fn is_auth_error(msg: &str) -> bool {
    msg.contains("认证失败") || msg.contains("HTTP 401") || msg.contains("HTTP 403")
}
/// URL 认证方式的中文标签(设置页凭据列表用)
pub(super) fn http_auth_label(k: crate::source::HttpAuthKind) -> &'static str {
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
pub(super) fn browse_start_dir(path: &str) -> String {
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
pub(super) fn remote_join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir == "/" {
        return format!("/{name}");
    }
    format!("{}/{name}", dir.trim_end_matches('/'))
}
/// 远端路径的上一级;根目录与空路径没有上一级
pub(super) fn remote_parent(dir: &str) -> Option<String> {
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
pub(super) fn validate_ssh(host: &str, user: &str, path: &str, port_txt: &str) -> Option<String> {
    if host.trim().is_empty() || user.trim().is_empty() {
        return Some(i18n::t("validation.host_user_required").to_string());
    }
    if path.trim().is_empty() {
        return Some(i18n::t("validation.remote_path_required").to_string());
    }
    validate_ssh_conn(host, user, port_txt)
}
/// SSH 命令模式:不需要远程路径
pub(super) fn validate_ssh_conn(host: &str, user: &str, port_txt: &str) -> Option<String> {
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
pub(super) fn parse_member_block(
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
pub(super) fn source_anchor_ms(params: &SourceParams) -> i64 {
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
pub(super) fn command_plan(settings: &Settings, params: &SourceParams) -> Option<CommandPlan> {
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
pub(super) fn key_of_params(p: &SourceParams) -> Option<String> {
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
pub(super) fn command_params(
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
pub(super) type PresetRowClick =
    Box<dyn Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static>;
/// 选择器行的右键菜单构造(context_menu 闭包签名)
pub(super) type PresetRowMenu =
    Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static>;
