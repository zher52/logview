// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 配置导入导出与命令查找目录

use super::*;

impl AppView {
    // ---- 设置页:本机命令查找目录 ----

    /// 选择若干目录加入命令查找列表(优先于进程 PATH 与登录 shell PATH)
    pub(super) fn command_path_add(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            this.update(cx, |v, cx| {
                let mut changed = false;
                for p in paths {
                    if !p.is_dir() {
                        continue;
                    }
                    let Some(s) = p.to_str() else { continue };
                    let s = s.trim();
                    if s.is_empty() || v.settings.command_path_dirs.iter().any(|d| d == s) {
                        continue;
                    }
                    v.settings.command_path_dirs.push(s.to_string());
                    changed = true;
                }
                if changed {
                    crate::program::set_extra_dirs(&v.settings.command_path_dirs);
                    v.schedule_save(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(super) fn command_path_remove(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.settings.command_path_dirs.len() {
            return;
        }
        self.settings.command_path_dirs.remove(i);
        crate::program::set_extra_dirs(&self.settings.command_path_dirs);
        self.schedule_save(cx);
        cx.notify();
    }
    /// 导出分析配置为 JSON(与导入同一格式:配置数组)
    pub(super) fn export_configs(&mut self, cx: &mut Context<Self>) {
        let json = serde_json::to_string_pretty(&self.settings.configs).unwrap_or_default();
        let dir = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some("logview-configs.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let msg = match std::fs::write(&path, &json) {
                Ok(()) => i18n::tf("configs.exported", &[("path", path.display().to_string())]),
                Err(e) => i18n::tf("configs.export_failed", &[("e", e.to_string())]),
            };
            this.update(cx, |v, cx| {
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// 导入分析配置 JSON:整体替换配置列表,并立即重分析全部标签
    pub(super) fn import_configs(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(p) = paths.first() else { return };
            let (cfg, msg) = match std::fs::read_to_string(p) {
                Ok(txt) => match serde_json::from_str::<Vec<LevelConfig>>(&txt) {
                    Ok(list) if !list.is_empty() => {
                        let n = list.len();
                        (
                            Some(list),
                            i18n::tf("configs.imported", &[("n", n.to_string())]),
                        )
                    }
                    _ => (None, i18n::t("configs.import_invalid").to_string()),
                },
                Err(e) => (
                    None,
                    i18n::tf("configs.import_failed", &[("e", e.to_string())]),
                ),
            };
            this.update(cx, |v, cx| {
                if let Some(cfgs) = cfg {
                    v.settings.configs = cfgs;
                    v.settings_apply(true, cx);
                }
                if let Some(d) = v.settings_panel.as_mut() {
                    d.cfg_notice = Some(msg);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    /// 切换设置分类(清空搜索,回到分类浏览)
    /// 点击左侧导航:清空搜索并跳转到目标分类(瀑布流滚过去,不再切页)
    pub(super) fn set_settings_tab(
        &mut self,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.settings_panel.as_ref().map(|d| d.search.clone());
        if let Some(d) = self.settings_panel.as_mut() {
            d.tab = i;
            d.pending_jump = Some(i);
            d.active_section = i;
        }
        if let Some(s) = search {
            s.update(cx, |s, cx| s.set_value(String::new(), window, cx));
        }
        cx.notify();
    }
}
