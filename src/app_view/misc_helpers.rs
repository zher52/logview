// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 内存/颜色/尺寸等杂项辅助

use super::*;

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
/// 表格视图:表头高度(随日志字号缩放,字号调大时表头要跟着高)
pub(super) fn header_h() -> f32 {
    theme::log_scaled(26.0).max(22.0)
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
    let Ok(ts) = jiff::Timestamp::from_second(secs) else {
        return String::new();
    };
    let dt = ts
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .datetime();
    format!(
        "{:02}-{:02} {:02}:{:02}",
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute()
    )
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
