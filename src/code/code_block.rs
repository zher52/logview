// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 围栏代码块着色入口与全局配色

use super::*;

/// 代码块着色使用的全局配色:主题切换时由渲染路径刷新
pub(super) static HL_PALETTE: std::sync::OnceLock<std::sync::RwLock<CodePalette>> =
    std::sync::OnceLock::new();
pub(super) fn hl_palette() -> &'static std::sync::RwLock<CodePalette> {
    HL_PALETTE.get_or_init(|| {
        std::sync::RwLock::new(CodePalette::from_theme(crate::theme::palette(false)))
    })
}
/// 主题变化时更新代码块着色配色(预览每帧调用,开销可忽略)
pub fn set_highlight_palette(palette: CodePalette) {
    if let Ok(mut guard) = hl_palette().write() {
        *guard = palette;
    }
}
/// 围栏代码块着色入口:按语言标签解析 + 当前主题配色产出样式区间
///
/// 供 Text View 实例级(`with_code_block_highlighter`)注入使用。
pub fn highlight_code_block(cb: &CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> {
    let Some(lang) = cb.lang().as_deref().and_then(lang_for_tag) else {
        return Vec::new();
    };
    let palette = hl_palette()
        .read()
        .map(|p| *p)
        .unwrap_or_else(|e| *e.into_inner());
    highlight_text(lang, &cb.code(), palette)
}
/// 安装全局 Text View 默认项:围栏代码块按语言着色
///
/// 注意:组件层的 `Theme::sync_base` 会在每次主题推送时重装全局
/// `TextViewDefaults`(且其代码块高亮器被 tree-sitter/syntect feature 门控,
/// 本项目未启用,重装后即为 None)。全局安装只作首帧兜底,
/// 真正的保障是预览标签用 `TextView::with_code_block_highlighter` 实例级注入。
pub fn install_code_block_highlighter(cx: &mut gpui_kit::App) {
    let _ = HL_PALETTE.set(std::sync::RwLock::new(CodePalette::from_theme(
        crate::theme::palette(false),
    )));
    gpui_kit::base::TextViewDefaults::new()
        .with_code_block_highlighter(highlight_code_block)
        .install(cx);
}
/// 无规则的级别引擎:代码文件不参与级别分析
pub fn no_level_engine() -> crate::level::Engine {
    crate::level::Engine::compile_selected(&[], &[])
}
