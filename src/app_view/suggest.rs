// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令补全面板

use super::*;

impl AppView {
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
}
