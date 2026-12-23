// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 文档生命周期与保存

use super::*;

impl AppView {
    /// 重新读取 CSV 文件并按 `choice` 解码重建模型(None = 自动检测);
    /// `force` 为真时即便编码未变也重读(「重新加载」用)
    pub(super) fn csv_reload_text(
        &mut self,
        ti: usize,
        choice: Option<String>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let (path, current) = match self.tabs.get(ti).and_then(|t| t.csv_doc()) {
            Some(d) => (d.path.clone(), d.encoding_choice.clone()),
            None => return,
        };
        if !force && current == choice {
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
        let name = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        let header = crate::csv::HeaderMode::parse(&self.settings.csv.header);
        let max_rows = self.settings.csv.max_rows.max(1);
        let Some(t) = self.tabs.get_mut(ti) else {
            return;
        };
        let res = match t.csv_doc_mut() {
            Some(d) => d.reload(text, Some(bytes), name, bom, header, max_rows, d.truncated),
            None => return,
        };
        match res {
            Ok(()) => {
                if let Some(d) = t.csv_doc_mut() {
                    d.encoding_choice = choice.clone();
                }
                t.encoding_choice = choice;
                t.err = None;
                self.rows_cache.invalidate();
            }
            Err(e) => {
                let (line, msg) = match e.split_once('|') {
                    Some((l, m)) => (l.to_string(), m.to_string()),
                    None => (String::new(), e.clone()),
                };
                t.err = Some(i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]));
            }
        }
        cx.notify();
    }
    /// 「覆盖确认」里的重新加载:丢弃本地改动,按当前编码重读磁盘
    pub(super) fn csv_reload_tab(
        &mut self,
        tab: u64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab) else {
            return;
        };
        let choice = match self.tabs.get(ti).and_then(|t| t.csv_doc()) {
            Some(d) => d.encoding_choice.clone(),
            None => return,
        };
        self.confirm_overwrite = false;
        self.csv_close_ask = None;
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.editing = None;
            u.confirm = None;
            u.rename = None;
            u.hint = None;
            u.sizes = None;
        }
        self.csv_reload_text(ti, choice, true, cx);
    }
    /// 关闭确认:保存后关闭标签
    pub(super) fn csv_save_then_close(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.csv_save(window, cx);
        let clean = self.csv_doc_of(id).is_some_and(|d| !d.dirty) && !self.confirm_overwrite;
        if clean {
            if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                self.csv_close_ask = None;
                self.close_tab(i, window, cx);
                return;
            }
        }
        cx.notify();
    }
    /// 关闭确认:放弃修改并关闭标签
    pub(super) fn csv_close_discard(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.csv_close_ask = None;
        // 先清掉脏标记:否则 close_tab 的「有未保存修改」判定会立刻再次弹出确认条,
        // 「放弃修改」看起来像没生效(改动随标签关闭一起丢弃,无需保留撤销栈)
        if let Some(d) = self.csv_doc_of_mut(id) {
            d.dirty = false;
        }
        match self.tabs.iter().position(|t| t.id == id) {
            Some(i) => self.close_tab(i, window, cx),
            None => cx.notify(),
        }
    }
    // —— CSV/TSV 文档视图:状态与编辑 ——

    /// CSV 标签的界面状态(不存在则新建)
    pub(super) fn csv_ui_mut(&mut self, tab: u64) -> &mut CsvUi {
        self.csv_ui.entry(tab).or_default()
    }
    /// 当前激活标签若是 CSV 文档,返回(标签下标, 标签 id)
    pub(super) fn active_csv(&self) -> Option<(usize, u64)> {
        let ti = self.active.min(self.tabs.len().saturating_sub(1));
        let t = self.tabs.get(ti)?;
        t.csv.is_some().then_some((ti, t.id))
    }
    /// 按标签 id 取 CSV 文档(只读)
    pub(super) fn csv_doc_of(&self, tab: u64) -> Option<&crate::csv::CsvDoc> {
        self.tabs.iter().find(|t| t.id == tab)?.csv_doc()
    }
    /// 按标签 id 取 CSV 文档(可变)
    pub(super) fn csv_doc_of_mut(&mut self, tab: u64) -> Option<&mut crate::csv::CsvDoc> {
        self.tabs.iter_mut().find(|t| t.id == tab)?.csv_doc_mut()
    }
    /// CSV 文档的错误提示写入(标签级 err,状态栏/横幅展示)
    pub(super) fn csv_set_err(&mut self, tab: u64, msg: Option<String>) {
        if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
            t.err = msg;
        }
    }
    /// 模型或列宽变化后让行尺寸与数值列缓存一起失效
    pub(super) fn csv_touch(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(u) = self.csv_ui.get_mut(&tab) {
            u.sizes = None;
            u.numeric = None;
        }
        cx.notify();
    }
    /// 文档是否处于可编辑态(编辑开关已打开且未被上限截断)
    pub(super) fn csv_editable(&self, tab: u64) -> bool {
        self.csv_doc_of(tab)
            .is_some_and(|d| d.editing && !d.truncated)
    }
    /// 在一次结构性编辑后收口:结束单元格会话、失效缓存
    pub(super) fn csv_after_edit(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.end_cell_session();
        }
        self.csv_touch(tab, cx);
    }
    /// 只读/编辑开关(截断时不可切)
    pub(super) fn csv_toggle_edit(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        let mut on = false;
        if let Some(d) = self.csv_doc_of_mut(tab) {
            if d.truncated {
                return;
            }
            d.editing = !d.editing;
            on = d.editing;
        }
        // 退出编辑态:丢弃就地编辑与会话
        if !on {
            if let Some(u) = self.csv_ui.get_mut(&tab) {
                u.editing = None;
                // 退出编辑:行高缓存失效(编辑中的行曾被临时加高)
                u.sizes = None;
            }
            if let Some(d) = self.csv_doc_of_mut(tab) {
                d.end_cell_session();
            }
        }
        cx.notify();
    }
    /// 表格 / 代码面板切换;切回表格时先把代码缓冲解析进模型
    pub(super) fn csv_set_pane(
        &mut self,
        pane: crate::csv::CsvPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        match pane {
            crate::csv::CsvPane::Table => {
                let buf = self
                    .csv_doc_of(tab)
                    .filter(|d| d.pane == crate::csv::CsvPane::Code)
                    .and_then(|d| d.code_editor.as_ref())
                    .map(|e| e.read(cx).value().to_string());
                if let Some(text) = buf {
                    let res = match self.csv_doc_of_mut(tab) {
                        Some(d) => d.replace_from_text(&text),
                        None => return,
                    };
                    if let Err(e) = res {
                        let (line, msg) = split_parse_error(&e);
                        let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                        self.csv_set_err(tab, Some(text));
                        cx.notify();
                        // 解析失败:留在代码面板
                        return;
                    }
                }
                if let Some(d) = self.csv_doc_of_mut(tab) {
                    d.pane = crate::csv::CsvPane::Table;
                }
                self.csv_touch(tab, cx);
            }
            crate::csv::CsvPane::Code => {
                if self
                    .csv_doc_of(tab)
                    .is_some_and(|d| d.pane != crate::csv::CsvPane::Code)
                {
                    let text = self
                        .csv_doc_of(tab)
                        .map(|d| d.editor_text())
                        .unwrap_or_default();
                    let ed = match self.csv_doc_of(tab).and_then(|d| d.code_editor.clone()) {
                        Some(ed) => {
                            ed.update(cx, |s, cx| s.set_value(text, window, cx));
                            ed
                        }
                        None => {
                            let ed = cx.new(|cx| EditorState::new(window, cx));
                            install_editor_goto_menu(&ed, cx);
                            ed.update(cx, |s, cx| s.set_value(text, window, cx));
                            ed
                        }
                    };
                    if let Some(d) = self.csv_doc_of_mut(tab) {
                        d.code_editor = Some(ed);
                        d.pane = crate::csv::CsvPane::Code;
                    }
                }
                cx.notify();
            }
        }
    }
    /// 撤销表格编辑
    pub(super) fn csv_undo(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.undo();
        }
        self.csv_after_edit(tab, cx);
    }
    /// 重做表格编辑
    pub(super) fn csv_redo(&mut self, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        if !self.csv_editable(tab) {
            return;
        }
        if let Some(d) = self.csv_doc_of_mut(tab) {
            d.redo();
        }
        self.csv_after_edit(tab, cx);
    }
    /// 保存失败的用户可读文案
    pub(super) fn csv_save_error_text(e: &crate::csv::SaveError) -> String {
        match e {
            crate::csv::SaveError::Unencodable { row, col, encoding } => i18n::tf(
                "csv.save_unencodable",
                &[
                    ("row", (row + 1).to_string()),
                    ("col", (col + 1).to_string()),
                    ("enc", encoding.clone()),
                ],
            ),
            crate::csv::SaveError::Io(m) => i18n::tf("error.save_failed", &[("e", m.clone())]),
        }
    }
    /// 保存 CSV 文档:磁盘上已被外部改动时先确认
    pub(super) fn csv_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, tab)) = self.active_csv() else {
            return;
        };
        // 代码面板:先把缓冲解析进模型(失败则只报错,不落盘)
        let buf = self
            .csv_doc_of(tab)
            .filter(|d| d.pane == crate::csv::CsvPane::Code)
            .and_then(|d| d.code_editor.as_ref())
            .map(|e| e.read(cx).value().to_string());
        if let Some(text) = buf {
            let res = match self.csv_doc_of_mut(tab) {
                Some(d) => d.replace_from_text(&text),
                None => return,
            };
            if let Err(e) = res {
                let (line, msg) = split_parse_error(&e);
                let text = i18n::tf("csv.parse_error", &[("line", line), ("msg", msg)]);
                self.csv_set_err(tab, Some(text));
                cx.notify();
                return;
            }
        }
        if self
            .csv_doc_of(tab)
            .is_some_and(|d| d.externally_modified())
            && !self.confirm_overwrite
        {
            self.confirm_overwrite = true;
            cx.notify();
            return;
        }
        self.confirm_overwrite = false;
        let res = match self.csv_doc_of_mut(tab) {
            Some(d) => {
                d.end_cell_session();
                d.save()
            }
            None => return,
        };
        match res {
            Ok(()) => {
                self.csv_set_err(tab, None);
                // 代码面板同步为保存后的文本(序列化结果)
                if let Some(d) = self.csv_doc_of_mut(tab) {
                    if let Some(ed) = d.code_editor.clone() {
                        let text = d.editor_text();
                        ed.update(cx, |s, cx| s.set_value(text, window, cx));
                    }
                }
                self.csv_touch(tab, cx);
            }
            Err(e) => {
                let text = Self::csv_save_error_text(&e);
                self.csv_set_err(tab, Some(text));
                cx.notify();
            }
        }
    }
    /// 覆盖写确认按钮(保存前发现磁盘被外部改动)
    pub(super) fn csv_save_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_overwrite = false;
        self.csv_save(window, cx);
    }
}
