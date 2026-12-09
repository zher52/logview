// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 工具栏级别芯片的三档宽度估算

use super::*;

/// 按各级真实字号实测宽度,窗口装不下就降档:完整 → 首字母+计数 → 仅首字母
#[allow(clippy::too_many_arguments)] // 参数为逐项测量所需的标量,拆结构体反而更绕
pub(super) fn pick_toolbar_chip_style(
    window: &Window,
    ui_font: SharedString,
    names: &[String],
    counts: [u64; LEVEL_COUNT],
    filter_mode: bool,
    matched_n: usize,
    is_timeline: bool,
    cfg_on: usize,
    cfg_total: usize,
) -> ChipStyle {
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
}
