// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 代码页编辑与编码切换

use super::*;

impl AppView {
    /// 代码视图:只读 ⇄ 编辑(首次进入时用当前文本创建多行编辑器)
    pub(super) fn toggle_code_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ni = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ni) else {
            return;
        };
        let Some(d) = t.code.as_mut() else { return };
        if d.editor.is_none() {
            let lang = d.lang;
            let text = d.text.clone();
            let light = !cx.theme().mode.is_dark();
            let palette = crate::code::CodePalette::from_theme(theme::palette(light));
            let ed = cx.new(|cx| EditorState::new(window, cx));
            install_editor_goto_menu(&ed, cx);
            ed.update(cx, |s, cx| {
                if let Some(lang) = lang {
                    // 语言名只用于状态展示;真正的着色由下面的 highlighter 提供
                    s.set_highlighter(lang.label(), cx);
                    let factory: InputHighlighterFactory = std::rc::Rc::new(move |_name: &str| {
                        Some(Box::new(crate::code::CodeHighlighter::new(lang, palette))
                            as Box<dyn InputHighlighter>)
                    });
                    s.set_highlighter_factory(factory, cx);
                }
                s.set_value(text.clone(), window, cx);
            });
            d.editor = Some(ed);
        }
        d.editing = !d.editing;
        let (editing, ed) = (d.editing, d.editor.clone());
        if editing {
            if let Some(ed) = ed {
                let h = ed.read(cx).focus_handle(cx);
                window.focus(&h, cx);
            }
        } else {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }
    /// 保存代码视图到磁盘,并刷新只读渲染的行缓存
    pub(super) fn save_code(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let ni = self.active.min(self.tabs.len().saturating_sub(1));
        let Some(t) = self.tabs.get_mut(ni) else {
            return;
        };
        let Some(ed) = t.code.as_ref().and_then(|d| d.editor.clone()) else {
            return;
        };
        let text = ed.read(cx).value().to_string();
        let (path, encoding, bom, lang) = match t.code.as_ref() {
            Some(d) => (d.path.clone(), d.encoding, d.bom, d.lang),
            None => return,
        };
        // 按文件原编码回写(UTF-8 直写;非 UTF-8 用 encoding_rs 编码,不可表示字符替换)
        let payload = crate::encoding::encode_bytes(encoding, &text, bom);
        match std::fs::write(&path, &payload) {
            Ok(()) => {
                if let Some(d) = t.code.as_mut() {
                    d.text = text.clone();
                    d.spans = lang
                        .map(|l| crate::code::doc_spans(l, &text))
                        .unwrap_or_default();
                }
                t.err = None;
                t.store.clear();
                t.store.push_bytes(
                    text.as_bytes(),
                    &crate::code::no_level_engine(),
                    &Tab::no_cols(),
                    None,
                    None,
                    0,
                );
                t.rebuild_view();
                t.rebuild_matched();
                self.rows_cache.invalidate();
            }
            Err(e) => t.err = Some(i18n::tf("error.save_failed", &[("e", e.to_string())])),
        }
        cx.notify();
    }
    /// 单源日志标签切换编码:重建 worker 从头加载(worker 侧按新编码解码)
    pub(super) fn switch_source_encoding(
        &mut self,
        ti: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        if t.encoding_choice == choice {
            return;
        }
        let Some(params) = t.params.clone() else {
            return;
        };
        let plan = command_plan(&self.settings, &params);
        // 显式停掉旧 worker(编码在 worker 内解码,必须重启)
        let _ = t.cmd_tx.send(Cmd::Stop);
        let (cmd_tx, msg_rx) = tail::spawn(
            params,
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            choice.clone(),
        );
        t.cmd_tx = cmd_tx;
        t.msg_rx = msg_rx;
        t.encoding_choice = choice;
        t.encoding = None;
        t.store.clear();
        t.stamp.reset(None);
        t.err = None;
        t.exit_note = None;
        t.no_follow = false;
        t.loading = None;
        t.tail_banner = None;
        t.pending_tail_banner = false;
        t.pending_new = 0;
        t.follow = true;
        t.fold_state.clear();
        t.heights.clear();
        t.heights_w = 0.0;
        t.match_cursor = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.drag_rows = None;
        t.rebuild_matched();
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }
    /// 时间线成员切换编码:重建该源 worker,抽掉该源旧行等新数据并入
    pub(super) fn switch_member_encoding(
        &mut self,
        ti: usize,
        k: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        let Some(members) = t.timeline.as_mut() else {
            return;
        };
        let Some(member) = members.get_mut(k) else {
            return;
        };
        if member.encoding_choice == choice {
            return;
        }
        let params = member.params.clone();
        let plan = command_plan(&self.settings, &params);
        let _ = member.cmd_tx.send(Cmd::Stop);
        let (cmd_tx, msg_rx) = tail::spawn(
            params,
            plan,
            self.settings.poll_ms,
            self.settings.initial_mb << 20,
            self.settings.tail_mb << 20,
            choice.clone(),
        );
        member.cmd_tx = cmd_tx;
        member.msg_rx = msg_rx;
        member.encoding_choice = choice;
        member.encoding = None;
        member.bytes = 0;
        member.total = 0;
        member.loading = None;
        member.err = None;
        member.note = None;
        member.no_follow = false;
        member.done = false;
        member.stamp.reset(Some(member.anchor_ms));
        member.prev_level = crate::level::NONE;
        member.splitter.clear();
        // 该源旧行抽掉,新 worker 数据到位后重新并入
        let src = k as u8;
        t.store.retain_src(src);
        t.fold_state.clear();
        t.heights.clear();
        t.heights_w = 0.0;
        t.match_cursor = 0;
        t.sel_anchor = None;
        t.sel_focus = None;
        t.drag_rows = None;
        t.rebuild_matched();
        t.rebuild_view();
        self.rows_cache.invalidate();
        cx.notify();
    }
    /// 代码标签切换编码:按指定编码重读文件,重建文本/着色/行存储(退出编辑态)
    pub(super) fn switch_code_encoding(
        &mut self,
        ti: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let (path, lang, current) = {
            let Some(t) = self.tabs.get(ti) else {
                return;
            };
            let Some(d) = t.code.as_ref() else {
                return;
            };
            (d.path.clone(), d.lang, d.encoding_choice.clone())
        };
        if current == choice {
            return;
        }
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                if let Some(t) = self.tabs.get_mut(ti) {
                    t.err = Some(i18n::tf("error.file_read", &[("e", e.to_string())]));
                }
                cx.notify();
                return;
            }
        };
        let mut dec = crate::encoding::StreamDecoder::new(choice.as_deref());
        let decoded = dec.push(&bytes, true);
        // 解码器输出恒为合法 UTF-8(无效序列已替换)
        let Ok(text) = String::from_utf8(decoded) else {
            return;
        };
        if let Some(t) = self.tabs.get_mut(ti) {
            let Some(d) = t.code.as_mut() else {
                return;
            };
            d.encoding = dec.encoding_name().unwrap_or("UTF-8");
            d.bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
            d.text = text.clone();
            d.spans = lang
                .map(|l| crate::code::doc_spans(l, &text))
                .unwrap_or_default();
            d.editor = None; // 切换编码退出编辑态,避免编辑器内容与磁盘不一致
            d.editing = false;
            d.encoding_choice = choice.clone();
            t.encoding_choice = choice;
            t.err = None;
            t.store.clear();
            t.store.push_bytes(
                d.text.as_bytes(),
                &crate::code::no_level_engine(),
                &Tab::no_cols(),
                None,
                None,
                0,
            );
            t.rebuild_view();
            t.rebuild_matched();
            self.rows_cache.invalidate();
        }
        cx.notify();
    }
    /// CSV 文档切换编码:按新编码重新读取磁盘内容并按当前分隔符/表头重建模型
    pub(super) fn switch_csv_encoding(
        &mut self,
        ti: usize,
        choice: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.csv_reload_text(ti, choice, false, cx);
    }
}
