// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 跳转到行弹窗与行号解析

use super::row_flash::{editor_line_count, editor_line_range};
use super::*;

#[derive(Debug, PartialEq, Eq)]
enum GotoError {
    Invalid,
    Empty,
    OutOfRange(u64, u64),
    Hidden,
    NotAvailable,
}

impl GotoError {
    fn text(self) -> String {
        match self {
            Self::Invalid => i18n::t("goto.invalid").to_string(),
            Self::Empty => i18n::t("goto.empty").to_string(),
            Self::OutOfRange(min, max) => i18n::tf(
                "goto.out_of_range",
                &[("min", min.to_string()), ("max", max.to_string())],
            ),
            Self::Hidden => i18n::t("goto.hidden").to_string(),
            Self::NotAvailable => i18n::t("goto.not_available").to_string(),
        }
    }
}

/// 把用户输入的行号（1 起、按行号列显示的值）换算成 store 下标。
/// 行号列显示 `dropped + 下标 + 1`，因此清屏丢弃旧行后仍延续原编号。
fn parse_line_number(raw: &str, dropped: u64, total: usize) -> Result<u32, GotoError> {
    if total == 0 {
        return Err(GotoError::Empty);
    }
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(GotoError::Invalid);
    }
    let n = s.parse::<u64>().map_err(|_| GotoError::Invalid)?;
    let min = dropped + 1;
    let max = dropped + total as u64;
    if n < min || n > max {
        return Err(GotoError::OutOfRange(min, max));
    }
    Ok((n - dropped - 1) as u32)
}

/// 三类视图的跳转目标
enum GotoOutcome {
    /// 日志 / 只读代码 / Markdown 预览之外的行渲染列表
    List { real: u32, pos: usize },
    /// 代码编辑态 / CSV 代码面板
    Editor {
        editor: Entity<EditorState>,
        line: u32,
        range: std::ops::Range<usize>,
    },
    /// CSV 表格:源行下标、可见行下标
    Csv { src: usize, vix: usize },
}

/// 给代码/CSV 代码面板的编辑器安装右键菜单:默认编辑项 + 「跳转到行…」
pub(super) fn install_editor_goto_menu(ed: &Entity<EditorState>, cx: &mut Context<AppView>) {
    ed.update(cx, |s, _| {
        s.on_context_menu(std::rc::Rc::new(
            |_menu, capabilities, position, window, cx| {
                use gpui_kit::component::input::default_context_menu;
                use gpui_kit::component::native_menu::NativeMenu as ComponentMenu;
                let menu = ComponentMenu::new()
                    .menu(i18n::t("goto.menu"), Box::new(MenuGotoLine))
                    .separator();
                default_context_menu(menu, capabilities).show(position, window, cx);
            },
        ));
    });
}

impl AppView {
    /// ⌘/Ctrl+G：打开行号输入框（目标标签页 id 固定，期间切换标签不会跳错）
    pub(super) fn open_goto_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.active_tab().map(|t| t.id).unwrap_or(0);
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("goto.placeholder")));
        cx.subscribe_in(&input, window, |v, _, ev: &InputEvent, w, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                v.goto_apply(w, cx);
            }
        })
        .detach();
        self.dialog = Dialog::Goto(GotoForm {
            tab,
            input: input.clone(),
            err: None,
            loading: false,
        });
        let h = input.read(cx).focus_handle(cx);
        window.focus(&h, cx);
        cx.notify();
    }

    /// 校验输入并选中、滚动到目标行；失败时保留弹窗并显示原因
    pub(super) fn goto_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Dialog::Goto(f) = &self.dialog else {
            return;
        };
        if f.loading {
            return;
        }
        let (tab_id, raw) = (f.tab, f.input.read(cx).value().to_string());
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab_id) else {
            self.close_dialog();
            cx.notify();
            return;
        };
        let outcome = {
            let tab = &mut self.tabs[ti];
            if tab.is_log() {
                match raw_line_number(&raw) {
                    Ok(n) => {
                        let min = tab.store.dropped + 1;
                        let max = tab.store.dropped + tab.store.lines.len() as u64;
                        if n >= min && n <= max {
                            goto_list_line(tab, &raw)
                        } else if can_load_uncached(tab) {
                            let _ = tab.cmd_tx.send(Cmd::LoadLine(n));
                            return self.goto_loading(cx);
                        } else {
                            Err(GotoError::OutOfRange(min, max))
                        }
                    }
                    Err(e) => Err(e),
                }
            } else if let Some(code) = tab.code.as_ref() {
                if code.editing {
                    let Some(ed) = code.editor.clone() else {
                        return self.goto_fail(GotoError::NotAvailable, cx);
                    };
                    let text = ed.read(cx).value();
                    goto_editor_line(ed, &text, &raw)
                } else if code.lang == Some(crate::code::Lang::Markdown)
                    && code.text.len() as u64 <= crate::code::MAX_PREVIEW_BYTES
                {
                    Err(GotoError::NotAvailable)
                } else {
                    goto_list_line(tab, &raw)
                }
            } else if let Some(doc) = tab.csv.as_ref() {
                match doc.pane {
                    crate::csv::CsvPane::Code => {
                        let Some(ed) = doc.code_editor.clone() else {
                            return self.goto_fail(GotoError::NotAvailable, cx);
                        };
                        let text = ed.read(cx).value();
                        goto_editor_line(ed, &text, &raw)
                    }
                    crate::csv::CsvPane::Table => {
                        let total = doc.rows.len();
                        match parse_line_number(&raw, 0, total) {
                            Ok(src) => {
                                let src = src as usize;
                                match csv_visible_index(doc.visible_rows(), src) {
                                    Some(vix) => Ok(GotoOutcome::Csv { src, vix }),
                                    None => Err(GotoError::Hidden),
                                }
                            }
                            Err(e) => Err(e),
                        }
                    }
                }
            } else {
                Err(GotoError::NotAvailable)
            }
        };
        let outcome = match outcome {
            Ok(v) => v,
            Err(e) => return self.goto_fail(e, cx),
        };
        let mut restore_root = true;
        match outcome {
            GotoOutcome::List { real, pos } => {
                if let Some(tab) = self.tabs.get_mut(ti) {
                    tab.sel_anchor = Some(real as usize);
                    tab.sel_focus = Some(real as usize);
                    tab.follow = false;
                }
                self.rows_cache.invalidate();
                self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
                self.list.scroll_to_item(pos, ScrollStrategy::Center);
                self.start_row_flash(tab_id, real, cx);
            }
            GotoOutcome::Editor {
                editor,
                line,
                range,
            } => {
                let pos = gpui_kit::base::input::Position::new(line, 0);
                editor.update(cx, |s, cx| s.set_cursor_position(pos, window, cx));
                let h = editor.read(cx).focus_handle(cx);
                window.focus(&h, cx);
                self.start_editor_flash(tab_id, line, editor, range, cx);
                restore_root = false;
            }
            GotoOutcome::Csv { src, vix } => {
                let cols = self.tabs[ti]
                    .csv
                    .as_ref()
                    .map(|d| d.visible_columns())
                    .unwrap_or_default();
                let prev = self
                    .csv_ui
                    .get(&tab_id)
                    .and_then(|u| u.cursor)
                    .map(|c| c.col);
                let col = prev
                    .filter(|c| cols.contains(c))
                    .or_else(|| cols.first().copied())
                    .unwrap_or(0);
                let cell = CsvCell { row: src, col };
                let ui = self.csv_ui.entry(tab_id).or_default();
                ui.anchor = Some(cell);
                ui.cursor = Some(cell);
                ui.editing = None;
                ui.prev_cell = None;
                ui.list.scroll_to_item(vix, ScrollStrategy::Center);
                self.start_row_flash(tab_id, src as u32, cx);
            }
        }
        self.dialog = Dialog::None;
        if restore_root {
            let h = self.focus_handle.clone();
            window.focus(&h, cx);
        }
        cx.notify();
    }

    fn goto_loading(&mut self, cx: &mut Context<Self>) {
        if let Dialog::Goto(f) = &mut self.dialog {
            f.loading = true;
            f.err = None;
        }
        cx.notify();
    }

    /// 文件未缓存行读取完成后执行跳转(在 view 渲染前调用,需要 window/cx)
    pub(super) fn apply_pending_goto(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, target)) = self.pending_goto_jump.take() else {
            return;
        };
        if !matches!(&self.dialog, Dialog::Goto(f) if f.tab == tab_id) {
            return;
        }
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab_id) else {
            self.close_dialog();
            cx.notify();
            return;
        };
        if ti != self.active {
            return;
        }
        let base = self.tabs[ti].store.dropped;
        let real = target
            .checked_sub(1)
            .and_then(|v| v.checked_sub(base))
            .and_then(|v| u32::try_from(v).ok());
        let pos = real.and_then(|r| self.tabs[ti].row_index(r));
        let Some((real, pos)) = real.zip(pos) else {
            if let Dialog::Goto(f) = &mut self.dialog {
                f.loading = false;
                f.err = Some(i18n::t("goto.hidden").to_string());
            }
            cx.notify();
            return;
        };
        if let Some(tab) = self.tabs.get_mut(ti) {
            tab.sel_anchor = Some(real as usize);
            tab.sel_focus = Some(real as usize);
            tab.follow = false;
        }
        self.rows_cache.invalidate();
        self.suppress_follow_until = Some(Instant::now() + Duration::from_millis(300));
        self.list.scroll_to_item(pos, ScrollStrategy::Center);
        self.dialog = Dialog::None;
        self.start_row_flash(tab_id, real, cx);
        let h = self.focus_handle.clone();
        window.focus(&h, cx);
        cx.notify();
    }

    fn goto_fail(&mut self, e: GotoError, cx: &mut Context<Self>) {
        if let Dialog::Goto(f) = &mut self.dialog {
            f.loading = false;
            f.err = Some(e.text());
        }
        cx.notify();
    }

    pub(super) fn render_goto_dialog(&self, cx: &mut Context<Self>) -> AnyElement {
        let light = !cx.theme().mode.is_dark();
        let pal = theme::palette(light);
        let ui_font = self.ui_font(cx);
        let Dialog::Goto(f) = &self.dialog else {
            return div().into_any_element();
        };
        let range = (!f.loading)
            .then(|| self.tabs.iter().find(|t| t.id == f.tab))
            .flatten()
            .and_then(|t| {
                let (min, max) = if t.is_log() {
                    (
                        t.store.dropped + 1,
                        t.store.dropped + t.store.lines.len() as u64,
                    )
                } else if let Some(code) = t.code.as_ref() {
                    let n = if code.editing {
                        code.editor
                            .as_ref()
                            .map(|e| editor_line_count(&e.read(cx).value()) as u64)
                    } else if code.lang == Some(crate::code::Lang::Markdown)
                        && code.text.len() as u64 <= crate::code::MAX_PREVIEW_BYTES
                    {
                        None
                    } else {
                        Some(t.store.lines.len() as u64)
                    }?;
                    (1, n)
                } else if let Some(doc) = t.csv.as_ref() {
                    let n = match doc.pane {
                        crate::csv::CsvPane::Table => doc.rows.len() as u64,
                        crate::csv::CsvPane::Code => {
                            editor_line_count(&doc.code_editor.as_ref()?.read(cx).value()) as u64
                        }
                    };
                    (1, n)
                } else {
                    return None;
                };
                (max > 0).then(|| {
                    i18n::tf(
                        "goto.range",
                        &[("min", min.to_string()), ("max", max.to_string())],
                    )
                })
            });
        let header = dlg_header(
            i18n::t("goto.title"),
            pal,
            cx.listener(|v, _e, w, cx| {
                v.close_dialog();
                let h = v.focus_handle.clone();
                w.focus(&h, cx);
                cx.notify();
            }),
        );
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(14.0))
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("goto.label")),
            )
            .child(Input::new(&f.input).small());
        if f.loading {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(i18n::t("goto.loading")),
            );
        } else if let Some(range) = range {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(11.0)))
                    .text_color(theme::hex(pal.text3))
                    .child(range),
            );
        }
        if let Some(err) = &f.err {
            body = body.child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.error))
                    .child(err.clone()),
            );
        }
        let footer = div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme::hex(pal.split))
            .child(
                dlg_btn("goto-cancel", i18n::t("common.cancel"), false, pal).on_click(cx.listener(
                    |v, _e, w, cx| {
                        v.close_dialog();
                        let h = v.focus_handle.clone();
                        w.focus(&h, cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                dlg_btn("goto-ok", i18n::t("goto.jump"), true, pal)
                    .on_click(cx.listener(|v, _e, window, cx| v.goto_apply(window, cx))),
            );
        dlg_shell_w("dlg-goto", 360.0, header, body, footer, pal, ui_font)
    }
}

/// 仅解析行号数字本身，不检查当前缓存范围
fn raw_line_number(raw: &str) -> Result<u64, GotoError> {
    let s = raw.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(GotoError::Invalid);
    }
    let n = s.parse::<u64>().map_err(|_| GotoError::Invalid)?;
    if n == 0 {
        return Err(GotoError::Invalid);
    }
    Ok(n)
}

/// 是否可按行号从源文件读取未缓存窗口
fn can_load_uncached(tab: &Tab) -> bool {
    !tab.stream
        && !tab.no_follow
        && tab.timeline.is_none()
        && matches!(
            tab.params,
            Some(SourceParams::Local { .. } | SourceParams::Ssh { .. } | SourceParams::Http { .. })
        )
}

/// CSV 源行下标 → 当前过滤下的可见行下标;被过滤隐藏时返回 None
fn csv_visible_index(visible: &[usize], src: usize) -> Option<usize> {
    visible.iter().position(|&r| r == src)
}

/// 日志 / 只读代码列表:按 store 行下标定位,折叠组自动展开
fn goto_list_line(tab: &mut Tab, raw: &str) -> Result<GotoOutcome, GotoError> {
    match parse_line_number(raw, tab.store.dropped, tab.store.lines.len()) {
        Ok(real) => match tab.row_index(real) {
            Some(pos) => Ok(GotoOutcome::List { real, pos }),
            None => Err(GotoError::Hidden),
        },
        Err(e) => Err(e),
    }
}

/// 编辑器文本:校验行号、换算字节区间
fn goto_editor_line(
    editor: Entity<EditorState>,
    text: &str,
    raw: &str,
) -> Result<GotoOutcome, GotoError> {
    let total = editor_line_count(text);
    let line_no = parse_line_number(raw, 0, total)? as usize + 1;
    let range = editor_line_range(text, line_no).ok_or(GotoError::Invalid)?;
    Ok(GotoOutcome::Editor {
        editor,
        line: (line_no - 1) as u32,
        range,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_display_line_numbers_with_dropped_offset() {
        assert_eq!(parse_line_number(" 1 ", 0, 10), Ok(0));
        assert_eq!(parse_line_number("10", 0, 10), Ok(9));
        assert_eq!(parse_line_number("101", 100, 50), Ok(0));
        assert_eq!(parse_line_number("150", 100, 50), Ok(49));
    }

    #[test]
    fn csv_maps_source_row_to_visible_index() {
        let visible = [0usize, 2, 5];
        assert_eq!(csv_visible_index(&visible, 0), Some(0));
        assert_eq!(csv_visible_index(&visible, 5), Some(2));
        assert_eq!(csv_visible_index(&visible, 3), None);
        assert_eq!(csv_visible_index(&[], 0), None);
    }

    #[test]
    fn rejects_invalid_empty_and_out_of_range_numbers() {
        assert_eq!(parse_line_number("abc", 0, 10), Err(GotoError::Invalid));
        assert_eq!(parse_line_number("-1", 0, 10), Err(GotoError::Invalid));
        assert_eq!(parse_line_number("", 0, 10), Err(GotoError::Invalid));
        assert_eq!(parse_line_number("1", 0, 0), Err(GotoError::Empty));
        assert_eq!(
            parse_line_number("0", 0, 10),
            Err(GotoError::OutOfRange(1, 10))
        );
        assert_eq!(
            parse_line_number("11", 0, 10),
            Err(GotoError::OutOfRange(1, 10))
        );
        assert_eq!(
            parse_line_number("100", 100, 50),
            Err(GotoError::OutOfRange(101, 150))
        );
    }
}
