// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令/SSH/URL 打开对话框

use super::*;

impl AppView {
    /// 打开 SSH 连接配置弹窗
    pub(super) fn open_ssh_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = SshForm::new(window, cx);
        self.dialog = Dialog::Ssh(form);
    }
    /// 打开 URL 输入弹窗
    pub(super) fn open_url_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = UrlForm::new(window, cx);
        self.dialog = Dialog::Url(form);
    }
    /// 打开本机命令弹窗
    pub(super) fn open_cmd_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = Dialog::Cmd(CmdForm {
            fields: CmdFields::new(window, cx),
            err: None,
        });
    }
    pub(super) fn cmd_set_preset(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presets = self.settings.command_presets.clone();
        if let Dialog::Cmd(f) = &mut self.dialog {
            f.fields.preset = id;
            f.fields.inputs =
                build_preset_inputs(&presets, true, f.fields.preset.as_deref(), window, cx);
            f.fields.reset_suggest();
            f.err = None;
        }
    }
    pub(super) fn cmd_toggle_restart(&mut self) {
        if let Dialog::Cmd(f) = &mut self.dialog {
            f.fields.restart = !f.fields.restart;
        }
    }
    /// 收藏/取消收藏预设(选择器右键菜单与设置页共用;随设置防抖落盘)
    pub(super) fn preset_toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.favorite = !p.favorite;
            self.schedule_save(cx);
            cx.notify();
        }
    }
    /// 禁用/启用预设:禁用后从选择器隐藏,设置页可恢复(最近打开引用不受影响)
    pub(super) fn preset_toggle_disabled(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.disabled = !p.disabled;
            self.schedule_save(cx);
            cx.notify();
        }
    }
    /// 成功提交一次预设命令:热度 +1(随设置防抖落盘,驱动选择器排序)
    pub(super) fn preset_bump_heat(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.cmd_fields_state().and_then(|f| f.preset.clone()) else {
            return;
        };
        if let Some(p) = self
            .settings
            .command_presets
            .iter_mut()
            .find(|p| p.id == id)
        {
            p.use_count = p.use_count.saturating_add(1);
            self.schedule_save(cx);
        }
    }
    /// 当前命令表单(本机弹窗或 SSH 命令模式)的字段状态
    pub(super) fn cmd_fields_state(&self) -> Option<&CmdFields> {
        match &self.dialog {
            Dialog::Cmd(f) => Some(&f.fields),
            Dialog::Ssh(f) => Some(&f.cmd),
            _ => None,
        }
    }
    pub(super) fn cmd_fields_state_mut(&mut self) -> Option<&mut CmdFields> {
        match &mut self.dialog {
            Dialog::Cmd(f) => Some(&mut f.fields),
            Dialog::Ssh(f) => Some(&mut f.cmd),
            _ => None,
        }
    }
    pub(super) fn cmd_set_err(&mut self, e: String) {
        match &mut self.dialog {
            Dialog::Cmd(f) => f.err = Some(e),
            Dialog::Ssh(f) => f.err = Some(e),
            _ => {}
        }
    }
    /// 命令表单 → 一个或多个来源:多选候选(每个值一个来源)时展开
    pub(super) fn cmd_items(
        &self,
        fields: &CmdFields,
        local: bool,
        target: ExecTarget,
        cx: &Context<Self>,
    ) -> Result<Vec<(SourceParams, String)>, String> {
        let presets = &self.settings.command_presets;
        // 已应用的多选:字段文本仍是当时的拼接结果才认(用户改过就按单值处理)
        let (key, names) = &fields.picked;
        if names.len() >= 2 && !key.is_empty() {
            if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == *key) {
                let text = e.read(cx).value().to_string();
                if text.trim() == names.join(command::MULTI_SEP) {
                    let id = fields
                        .preset
                        .clone()
                        .ok_or_else(|| i18n::t("error.command.preset_missing").to_string())?;
                    let p = command::find_for(presets, local, &id)
                        .ok_or_else(|| i18n::t("error.command.preset_missing").to_string())?;
                    let mut out = Vec::with_capacity(names.len());
                    for name in names {
                        let mut values = BTreeMap::new();
                        for (f, e) in &fields.inputs {
                            values.insert(f.key.clone(), e.read(cx).value().to_string());
                        }
                        values.insert(key.clone(), name.clone());
                        let plan = command::plan(p, &values)?;
                        out.push((
                            SourceParams::Command {
                                target: target.clone(),
                                argv: plan.argv,
                                preset: Some(p.id.clone()),
                                values,
                                restart: fields.restart,
                                raw: false,
                            },
                            format!("{} · {}", i18n::td(&p.name), name),
                        ));
                    }
                    return Ok(out);
                }
            }
        }
        // 含通配但还没在面板里「匹配」过:不猜,让用户先选
        if let Some((_, e)) = fields
            .inputs
            .iter()
            .find(|(f, _)| f.suggest.as_ref().is_some_and(|s| s.multi))
        {
            if command::has_glob(&e.read(cx).value()) {
                return Err(i18n::t("suggest.need_match").to_string());
            }
        }
        Ok(vec![(
            command_params(fields, presets, local, target, cx)?,
            String::new(),
        )])
    }
    /// 打开一组来源:单个走原有路径;多个(如多包 logcat)合并到一个时间线
    pub(super) fn open_sources(
        &mut self,
        mut items: Vec<(SourceParams, String)>,
        remember: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            let (params, _) = items.remove(0);
            self.open_or_append(params, remember);
            return;
        }
        let ti = if self
            .tabs
            .get(self.active)
            .is_some_and(|t| t.timeline.is_some())
        {
            self.active
        } else {
            self.add_timeline_tab(window, cx);
            self.active
        };
        for (params, label) in items {
            self.add_timeline_member(ti, params, Some(label));
        }
        self.dialog = Dialog::None;
        cx.notify();
    }
    /// 提交本机命令:与打开文件一致,优先占用当前空白标签页
    ///
    /// 包名多选(每个值一个来源)时合并成一个时间线,而不是各自新开标签。
    pub(super) fn cmd_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = {
            let Dialog::Cmd(f) = &self.dialog else {
                return;
            };
            match self.cmd_items(&f.fields, true, ExecTarget::Local, cx) {
                Ok(v) => v,
                Err(e) => {
                    if let Dialog::Cmd(f) = &mut self.dialog {
                        f.err = Some(e);
                    }
                    return;
                }
            }
        };
        // 选中预设才算一次有效使用,热度 +1 驱动选择器排序
        self.preset_bump_heat(cx);
        self.open_sources(items, false, window, cx);
    }
    /// 打开一个源:欢迎页与时间线页把源放到当前标签里,其余情况新开标签
    pub(super) fn open_or_append(&mut self, params: SourceParams, remember: bool) {
        let target = self.active;
        if self
            .tabs
            .get(target)
            .is_some_and(|t| t.welcome || t.timeline.is_some())
        {
            self.open_in_tab(target, params, remember);
            self.dialog = Dialog::None;
        } else {
            self.open_source(params, remember);
        }
    }
    pub(super) fn ssh_set_mode(&mut self, i: usize) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.mode = i;
            f.err = None;
        }
    }
    pub(super) fn ssh_cmd_set_preset(
        &mut self,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let presets = self.settings.command_presets.clone();
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.cmd.preset = id;
            f.cmd.inputs =
                build_preset_inputs(&presets, false, f.cmd.preset.as_deref(), window, cx);
            f.cmd.reset_suggest();
            f.err = None;
        }
    }
    pub(super) fn ssh_cmd_toggle_restart(&mut self) {
        if let Dialog::Ssh(f) = &mut self.dialog {
            f.cmd.restart = !f.cmd.restart;
        }
    }
}
