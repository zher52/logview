// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! cmd 相关

use super::*;

impl AppView {
    /// 最近打开:先尝试钥匙串回填;凭据缺失则弹表单预填,避免直接认证失败
    pub(super) fn welcome_open_recent(
        &mut self,
        ti: usize,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 打开记录属于其他操作,顺手退出清除确认态
        self.recents_confirm = false;
        let Some(r) = self.settings.recents.get(idx).cloned() else {
            return;
        };
        let mut params = r.params;
        if let Some(msg) = self.fill_from_keyring(&mut params) {
            self.prompt_credentials(params, msg, window, cx);
            return;
        }
        if self
            .tabs
            .get(ti)
            .is_some_and(|t| t.welcome || t.timeline.is_some())
        {
            self.open_in_tab(ti, params, false);
        } else {
            self.open_source(params, false);
        }
    }
    /// 凭据缺失/钥匙串不可用:打开对应表单并预填非敏感字段
    pub(super) fn prompt_credentials(
        &mut self,
        params: SourceParams,
        msg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match params {
            SourceParams::Ssh {
                host,
                port,
                user,
                auth,
                proxy,
                path,
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                form.path.update(cx, |s, cx| s.set_value(path, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Http {
                url,
                auth,
                user,
                header_name,
                ..
            } => {
                let mut form = UrlForm::new(window, cx);
                form.url.update(cx, |s, cx| s.set_value(url, window, cx));
                form.auth = match auth {
                    crate::source::HttpAuthKind::None => 0,
                    crate::source::HttpAuthKind::Basic => 1,
                    crate::source::HttpAuthKind::Bearer => 2,
                    crate::source::HttpAuthKind::ApiKey => 3,
                    crate::source::HttpAuthKind::Header => 4,
                };
                if let Some(u) = user {
                    form.user.update(cx, |s, cx| s.set_value(u, window, cx));
                }
                if let Some(n) = header_name {
                    form.header_name
                        .update(cx, |s, cx| s.set_value(n, window, cx));
                }
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Url(form);
            }
            SourceParams::Command {
                target:
                    ExecTarget::Ssh {
                        host,
                        port,
                        user,
                        auth,
                        proxy,
                    },
                argv,
                preset,
                values,
                raw,
                ..
            } => {
                let mut form = SshForm::new(window, cx);
                form.host.update(cx, |s, cx| s.set_value(host, window, cx));
                form.port
                    .update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
                form.user.update(cx, |s, cx| s.set_value(user, window, cx));
                fill_form_auth(&mut form, &auth, window, cx);
                fill_form_proxy(&mut form, &proxy, window, cx);
                form.mode = 1;
                fill_command_fields(
                    &self.settings.command_presets,
                    false,
                    &preset,
                    &values,
                    &argv,
                    raw,
                    &mut form.cmd,
                    window,
                    cx,
                );
                form.remember = secrets::available();
                form.err = Some(msg);
                self.dialog = Dialog::Ssh(form);
            }
            SourceParams::Command { .. } | SourceParams::Local { .. } => return,
        }
        self.cred_notice = None;
    }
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
    /// 打开候选值面板:候选命令在后台执行,结果经 channel 回到 `drain_suggest`
    pub(super) fn suggest_open(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 候选命令固定在本机执行(如 adb),SSH 命令模式不提供入口
        if !matches!(self.dialog, Dialog::Cmd(_)) {
            return;
        }
        let presets = self.settings.command_presets.clone();
        let Some(fields) = self.cmd_fields_state() else {
            return;
        };
        let mut values = BTreeMap::new();
        for (f, e) in &fields.inputs {
            values.insert(f.key.clone(), e.read(cx).value().to_string());
        }
        let Some(p) = fields
            .preset
            .as_deref()
            .and_then(|id| command::find_for(&presets, true, id))
        else {
            return;
        };
        let Some(spec) = p
            .fields
            .iter()
            .find(|f| f.key == key)
            .and_then(|f| f.suggest.clone())
        else {
            return;
        };
        let argv = match command::suggest_argv(&spec, &values) {
            Ok(a) => a,
            Err(e) => {
                self.cmd_set_err(e);
                return;
            }
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let strip = spec.strip_prefix.clone();
        let spawned = std::thread::Builder::new()
            .name("logview-suggest".into())
            .spawn(move || {
                let out = crate::source::capture_local(&argv);
                let _ = tx.send(out.map(|s| command::parse_candidates(&s, &strip)));
            });
        let (rx, err) = match spawned {
            Ok(_) => (Some(rx), None),
            Err(_) => (None, Some(i18n::t("error.thread_spawn").to_string())),
        };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(i18n::t("suggest.filter")));
        query.update(cx, |s, cx| s.focus(window, cx));
        let panel = SuggestPanel {
            key,
            query,
            options: Vec::new(),
            picked: Vec::new(),
            multi: spec.multi,
            loading: err.is_none(),
            err,
            rx,
        };
        if let Some(fields) = self.cmd_fields_state_mut() {
            fields.suggest = Some(panel);
        }
        cx.notify();
    }
    /// 取回候选命令结果(poll 里无阻塞读取)
    pub(super) fn drain_suggest(&mut self) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_mut() else {
            return;
        };
        let Some(rx) = panel.rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(options)) => {
                panel.options = options;
                panel.err = None;
                panel.loading = false;
            }
            Ok(Err(e)) => {
                panel.err = Some(e);
                panel.loading = false;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {
                panel.rx = Some(rx);
            }
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                panel.err = Some(i18n::t("suggest.error").to_string());
                panel.loading = false;
            }
        }
    }
    /// 点选候选:多选切换勾选,单选直接回填并收起面板
    pub(super) fn suggest_pick(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let (multi, key) = match fields.suggest.as_ref() {
            Some(p) => (p.multi, p.key.clone()),
            None => return,
        };
        if multi {
            if let Some(panel) = fields.suggest.as_mut() {
                if let Some(i) = panel.picked.iter().position(|s| s == &name) {
                    panel.picked.remove(i);
                } else {
                    panel.picked.push(name);
                }
            }
            return;
        }
        if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == key) {
            e.update(cx, |s, cx| s.set_value(name, window, cx));
        }
        fields.picked = (String::new(), Vec::new());
        fields.suggest = None;
    }
    /// 用过滤框里的通配一次性选中所有匹配(超过上限则要求缩小范围)
    pub(super) fn suggest_match(&mut self, cx: &mut Context<Self>) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_mut() else {
            return;
        };
        let q = panel.query.read(cx).value().to_string();
        if !command::has_glob(&q) {
            return;
        }
        let hits: Vec<String> = command::filter_candidates(&panel.options, &q)
            .into_iter()
            .cloned()
            .collect();
        if hits.is_empty() {
            panel.err = Some(i18n::t("suggest.empty").to_string());
            return;
        }
        if hits.len() > SUGGEST_MAX {
            panel.err = Some(i18n::tf(
                "suggest.too_many",
                &[
                    ("n", hits.len().to_string()),
                    ("max", SUGGEST_MAX.to_string()),
                ],
            ));
            return;
        }
        panel.err = None;
        panel.picked = hits;
        cx.notify();
    }
    /// 应用多选:回填字段文本,并记下提交时展开用的值
    pub(super) fn suggest_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.cmd_fields_state_mut() else {
            return;
        };
        let Some(panel) = fields.suggest.as_ref() else {
            return;
        };
        if panel.picked.is_empty() {
            return;
        }
        let key = panel.key.clone();
        let picked = panel.picked.clone();
        let text = if picked.len() == 1 {
            picked[0].clone()
        } else {
            picked.join(command::MULTI_SEP)
        };
        if let Some((_, e)) = fields.inputs.iter().find(|(f, _)| f.key == key) {
            e.update(cx, |s, cx| s.set_value(text, window, cx));
        }
        fields.picked = (key, picked);
        fields.suggest = None;
        cx.notify();
    }
    pub(super) fn suggest_close(&mut self) {
        if let Some(fields) = self.cmd_fields_state_mut() {
            fields.suggest = None;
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
