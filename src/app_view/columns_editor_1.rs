// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! columns_editor 相关

use super::*;

impl AppView {
    /// 切换当前标签的表格/经典视图
    ///
    /// 只在「真实日志标签」上翻转(代码/JSON 文本标签没有表格概念,不响应);
    /// 注意翻转是双向的——不能用 `is_table_view()` 做前置判断,那样切到经典后
    /// 判定随之为假,按钮就再也点不动了。
    pub(super) fn toggle_table_view(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.active_tab_mut() else {
            return;
        };
        // 文本标签(代码/JSON)豁免:没有日志源就没有表格可言
        if t.params.is_none() || t.is_code() {
            return;
        }
        t.table = !t.table;
        t.heights.clear();
        t.heights_w = 0.0;
        self.rows_cache.invalidate();
        cx.notify();
    }
    // —— 设置页:扩展列配置编辑 ——

    /// 用设置里选中列的内容重建编辑输入框
    pub(super) fn col_editor_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        let cur = self
            .settings
            .column_configs
            .get(d.col_sel)
            .cloned()
            .unwrap_or(crate::columns::ColumnConfig {
                id: String::new(),
                name: String::new(),
                regex: String::new(),
                enabled: true,
                width: 0.0,
                ellipsis: crate::columns::Ellipsis::default(),
            });
        let (name, regex) = (cur.name.clone(), cur.regex.clone());
        d.col_name
            .update(cx, |st, cx| st.set_value(name, window, cx));
        d.col_regex
            .update(cx, |st, cx| st.set_value(regex, window, cx));
        let width = if cur.width > 0.0 {
            format!("{}", cur.width.round() as i64)
        } else {
            String::new()
        };
        d.col_width
            .update(cx, |st, cx| st.set_value(width, window, cx));
        d.col_ellipsis = cur.ellipsis;
        d.col_err = None;
        d.col_notice = None;
    }
    pub(super) fn select_column(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        d.col_sel = i;
        d.col_editing = true;
        self.col_editor_reload(window, cx);
    }
    pub(super) fn add_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = format!(
            "col-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        self.settings
            .column_configs
            .push(crate::columns::ColumnConfig {
                id: id.clone(),
                name: i18n::t("columns.new_name").to_string(),
                regex: String::new(),
                enabled: true,
                width: 0.0,
                ellipsis: crate::columns::Ellipsis::default(),
            });
        let i = self.settings.column_configs.len() - 1;
        self.settings_apply(true, cx);
        let Some(d) = self.settings_panel.as_mut() else {
            return;
        };
        d.col_sel = i;
        d.col_editing = true;
        self.col_editor_reload(window, cx);
        cx.notify();
    }
    /// 请求删除某扩展列(按 id,不依赖当前选中项):无预设引用直接删,有引用进入
    /// 行内二次确认。此前按 `col_sel` 取列,与用户实际点击的行可能不一致,确认框
    /// 会出现在上次选中行上。
    pub(super) fn del_column(&mut self, id: &str, cx: &mut Context<Self>) {
        let used = self
            .settings
            .command_presets
            .iter()
            .filter(|p| p.column_config_ids.iter().any(|x| x == id))
            .count();
        if used > 0 {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_del_confirm = Some(id.to_string());
            }
        } else if let Some(sel) = self.settings.column_configs.iter().position(|c| c.id == id) {
            self.remove_column(sel, cx);
        }
        cx.notify();
    }
    /// 取消删除确认
    pub(super) fn cancel_del_column(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_del_confirm = None;
        }
        cx.notify();
    }
    /// 确认删除:按确认态里记下的列 id 删除(与点击行一致)
    pub(super) fn confirm_del_column(&mut self, cx: &mut Context<Self>) {
        let id = self
            .settings_panel
            .as_ref()
            .and_then(|d| d.col_del_confirm.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_del_confirm = None;
        }
        if let Some(id) = id {
            if let Some(sel) = self.settings.column_configs.iter().position(|c| c.id == id) {
                self.remove_column(sel, cx);
            }
        }
        cx.notify();
    }
    /// 恢复内置扩展列:按 id 补回缺失的内置列(PID / TID / Tag / 包名)。
    ///
    /// 与 `store::load` 的补齐逻辑一致,但作用于当前会话(不必重启);
    /// 已存在的内置列保留用户改动,不覆盖。返回补回的列数。
    pub(super) fn reset_builtin_columns(&mut self, cx: &mut Context<Self>) {
        let added = crate::columns::restore_builtin(&mut self.settings.column_configs);
        self.settings_apply(true, cx);
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_notice = Some(if added > 0 {
                i18n::tf("columns.builtin_restored", &[("n", added.to_string())])
            } else {
                i18n::t("columns.builtin_all_present").to_string()
            });
        }
        cx.notify();
    }
    /// 真正移除某下标列:同时清理各预设对它的引用并标记已自定义(防内置预设回灌)
    pub(super) fn remove_column(&mut self, sel: usize, cx: &mut Context<Self>) {
        let Some(c) = self.settings.column_configs.get(sel) else {
            return;
        };
        let id = c.id.clone();
        self.settings.column_configs.remove(sel);
        crate::command::strip_column_ref(&mut self.settings.command_presets, &id);
        let n = self.settings.column_configs.len();
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_sel = sel.min(n.saturating_sub(1));
            // 删空后退出编辑态,编辑表单随之隐藏
            if n == 0 {
                d.col_editing = false;
            }
        }
        self.settings_apply(true, cx);
        cx.notify();
    }
    /// 保存选中列的名称与正则(正则非法时红字提示,不落盘)
    pub(super) fn save_column(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.settings_panel.as_ref() else {
            return;
        };
        let sel = d.col_sel;
        let name = d.col_name.read(cx).value().trim().to_string();
        let regex = d.col_regex.read(cx).value().trim().to_string();
        if name.is_empty() {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_err = Some(i18n::t("columns.name_required").to_string());
            }
            return;
        }
        if let Err(e) = crate::columns::validate_regex(&regex) {
            if let Some(d) = self.settings_panel.as_mut() {
                d.col_err = Some(i18n::tf("columns.regex_bad", &[("e", e)]));
            }
            return;
        }
        if let Some(c) = self.settings.column_configs.get_mut(sel) {
            c.name = name;
            c.regex = regex;
        }
        if let Some(d) = self.settings_panel.as_mut() {
            d.col_err = None;
        }
        self.settings_apply(true, cx);
        cx.notify();
    }
    pub(super) fn toggle_column_enabled(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(c) = self.settings.column_configs.get_mut(i) {
            c.enabled = !c.enabled;
            self.settings_apply(true, cx);
            cx.notify();
        }
    }
}
