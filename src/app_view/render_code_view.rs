// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 代码文件视图的三块可选元素:工具栏 / 编辑器 / Markdown 预览

use super::*;

/// 构建代码文件视图:返回 (工具栏, 编辑器, Markdown 预览)
pub(super) fn code_view_parts(
    code_doc: Option<&CodeDoc>,
    ti: usize,
    pal: &'static Palette,
    ui_font: SharedString,
    mono_font: SharedString,
    cx: &mut Context<AppView>,
) -> (Option<AnyElement>, Option<AnyElement>, Option<AnyElement>) {
    let code_bar: Option<AnyElement> = code_doc.map(|d| {
        let editing = d.editing;
        let lang = d
            .lang
            .map(|l| l.label())
            .unwrap_or(i18n::t("code.plain_text"));
        let mut bar = div().flex().items_center().gap(px(6.0)).child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme::hex(pal.fill))
                .text_size(px(theme::scaled(10.5)))
                .text_color(theme::hex(pal.text2))
                .child(lang),
        );
        bar = bar.child(
            toolbar_icon_btn(
                "code-edit",
                "icons/edit.svg",
                SharedString::from(if editing {
                    i18n::t("code.preview.readonly")
                } else {
                    i18n::t("code.edit_source")
                }),
                editing,
                pal,
            )
            .on_click(cx.listener(|v, _e, w, cx| v.toggle_code_edit(w, cx))),
        );
        if editing {
            bar = bar.child(
                div()
                    .id("code-save")
                    .cursor(CursorStyle::PointingHand)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded(px(4.0))
                    .bg(theme::hex(pal.primary))
                    .hover(|s| s.bg(theme::hexa(pal.primary, 0.85)))
                    .child(
                        svg()
                            .path("icons/save.svg")
                            .w(px(14.0))
                            .h(px(14.0))
                            .text_color(theme::hex(pal.on_primary)),
                    )
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::element(|_, _| {
                            div()
                                .text_size(px(theme::scaled(11.0)))
                                .child(i18n::t("code.save"))
                        })
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|v, _e, w, cx| v.save_code(w, cx))),
            );
        }
        if d.lang == Some(crate::code::Lang::Markdown)
            && !d.editing
            && d.text.len() as u64 > crate::code::MAX_PREVIEW_BYTES
        {
            bar = bar.child(
                div()
                    .text_size(px(theme::scaled(10.5)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("code.too_large")),
            );
        }
        bar.into_any_element()
    });
    let code_editor: Option<AnyElement> = code_doc.and_then(|d| {
        if !d.editing {
            return None;
        }
        let ed = d.editor.clone()?;
        // 多行输入元素按「父容器 100% 高度 + 绝对定位」布局:
        // 外层必须是确定高度的定位容器,否则只摊开一行
        Some(
            div()
                .flex_1()
                .min_h(px(0.0))
                .h_full()
                .w_full()
                .relative()
                .overflow_hidden()
                .child(
                    div()
                        .size_full()
                        .p(px(10.0))
                        .text_size(px(theme::log_scaled(13.0)))
                        .font_family(mono_font.clone())
                        .child(Editor::new(&ed)),
                )
                .into_any_element(),
        )
    });
    // Markdown 只读态:直接渲染预览(编辑态走上面的源码编辑器)
    let md_preview: Option<AnyElement> = code_doc.and_then(|d| {
        if d.editing
            || d.lang != Some(crate::code::Lang::Markdown)
            || d.text.len() as u64 > crate::code::MAX_PREVIEW_BYTES
        {
            return None;
        }
        // 图片按「文档所在目录」解析:markdown 里的相对路径本身不是 URI
        let base_dir = d
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        // 代码块着色用的配色跟随当前主题
        crate::code::set_highlight_palette(crate::code::CodePalette::from_theme(pal));
        // 自愈:组件层主题同步(Theme::sync_base → install_text_view_defaults)会
        // 重装全局 TextViewDefaults 并把代码块高亮器清成 None(其安装被
        // tree-sitter/syntect feature 门控,本项目未启用)。检测缺失即补装。
        if !cx
            .try_global::<gpui_kit::base::TextViewDefaults>()
            .is_some_and(|d| d.has_code_block_highlighter())
        {
            crate::code::install_code_block_highlighter(cx);
        }
        Some(
            div()
                .flex_1()
                .min_h(px(0.0))
                .h_full()
                .w_full()
                .relative()
                .child(
                    div()
                        .size_full()
                        .px(px(22.0))
                        .py(px(14.0))
                        .text_size(px(theme::scaled(14.0)))
                        .font_family(ui_font.clone())
                        .child(
                            TextView::markdown(
                                ElementId::Name(format!("md-preview-{ti}").into()),
                                SharedString::from(crate::code::stub_missing_images(
                                    &d.text, &base_dir,
                                )),
                            )
                            .scrollable(true)
                            .selectable(true)
                            .image_source(move |uri: &SharedUri| {
                                let src = uri.to_string();
                                // 远程与内嵌 data URL 交回默认处理
                                if src.starts_with("http://")
                                    || src.starts_with("https://")
                                    || src.starts_with("data:")
                                {
                                    return ImageSource::from(src);
                                }
                                let raw = src.strip_prefix("file://").unwrap_or(&src);
                                let p = std::path::Path::new(raw);
                                let full = if p.is_absolute() {
                                    p.to_path_buf()
                                } else {
                                    base_dir.join(p)
                                };
                                ImageSource::from(full)
                            }),
                        ),
                )
                .into_any_element(),
        )
    });
    (code_bar, code_editor, md_preview)
}
