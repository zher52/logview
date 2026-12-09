// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 命令预设辅助

use super::*;

pub(super) fn command_plan(settings: &Settings, params: &SourceParams) -> Option<CommandPlan> {
    let SourceParams::Command {
        argv,
        preset,
        values,
        raw,
        ..
    } = params
    else {
        return None;
    };
    match preset
        .as_ref()
        .and_then(|id| command::find(&settings.command_presets, id))
    {
        Some(p) => command::plan(p, values).ok(),
        None => Some(CommandPlan {
            argv: argv.clone(),
            resolve: Vec::new(),
            maps: Vec::new(),
            raw: *raw,
        }),
    }
}
/// 参数对应的钥匙串 key:SSH 命令复用主机凭据(与文件源同一个条目)
pub(super) fn key_of_params(p: &SourceParams) -> Option<String> {
    secrets::key_of(p).or_else(|| match p {
        SourceParams::Command {
            target: ExecTarget::Ssh {
                host, port, user, ..
            },
            ..
        } => Some(secrets::ssh_key(user, host, *port)),
        _ => None,
    })
}
/// 命令表单 → 源参数
pub(super) fn command_params(
    fields: &CmdFields,
    presets: &[CommandPreset],
    local: bool,
    target: ExecTarget,
    cx: &Context<AppView>,
) -> Result<SourceParams, String> {
    let restart = fields.restart;
    let Some(id) = fields.preset.as_deref() else {
        let text = fields.text.read(cx).value().trim().to_string();
        if text.is_empty() {
            return Err(i18n::t("validation.command_required").into());
        }
        let argv = if local {
            command::split_argv(&text)?
        } else {
            vec![text]
        };
        if argv.is_empty() {
            return Err(i18n::t("validation.command_required").into());
        }
        return Ok(SourceParams::Command {
            target,
            argv,
            preset: None,
            values: BTreeMap::new(),
            restart,
            raw: !local,
        });
    };
    let p = command::find_for(presets, local, id).ok_or(i18n::t("error.command.preset_missing"))?;
    let mut values = BTreeMap::new();
    for (f, e) in &fields.inputs {
        values.insert(f.key.clone(), e.read(cx).value().to_string());
    }
    let plan = command::plan(p, &values)?;
    Ok(SourceParams::Command {
        target,
        argv: plan.argv,
        preset: Some(p.id.clone()),
        values,
        restart,
        raw: false,
    })
}
/// 选择器行的点击回调(点击 = 选中该行,None = 自定义)
pub(super) type PresetRowClick =
    Box<dyn Fn(&mut AppView, &mut Window, &mut Context<AppView>) + 'static>;
/// 选择器行的右键菜单构造(context_menu 闭包签名)
pub(super) type PresetRowMenu =
    Box<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static>;
