// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 预设选择器与字段行

use super::*;

/// 预设选择器左列:过滤框 + 可滚动预设列表 + 管理入口。
/// 「自定义」恒在顶部;预设按 收藏 → 热度 排序,收藏项带 ★,右键可收藏/禁用。
pub(super) fn preset_picker(
    cx: &Context<AppView>,
    presets: &[CommandPreset],
    local: bool,
    fields: &CmdFields,
    pal: &'static Palette,
    on_pick: impl Fn(&mut AppView, Option<String>, &mut Window, &mut Context<AppView>) + Clone + 'static,
) -> AnyElement {
    let query = fields.filter.read(cx).value().trim().to_lowercase();
    // 名称按当前语言的反查译文匹配,预设 id 也可作为关键词
    let list: Vec<&CommandPreset> = command::picker_presets(presets, local)
        .into_iter()
        .filter(|p| {
            query.is_empty()
                || i18n::td(&p.name).to_lowercase().contains(&query)
                || p.id.to_lowercase().contains(&query)
        })
        .collect();
    let ent = cx.entity();

    // 单行:★ 占位(14px)保证名称对齐;选中高亮,悬停变色
    let row_el = |cx: &Context<AppView>,
                  id: SharedString,
                  name: &str,
                  favorite: bool,
                  selected: bool,
                  on_click: PresetRowClick,
                  menu: Option<PresetRowMenu>|
     -> AnyElement {
        let row = div()
            .id(id)
            .cursor(CursorStyle::PointingHand)
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(4.0))
            .text_size(px(theme::scaled(12.0)))
            .bg(if selected {
                theme::hex(pal.bg_selected)
            } else {
                gpui_kit::transparent_black()
            })
            .text_color(if selected {
                theme::hex(pal.text1)
            } else {
                theme::hex(pal.text2)
            })
            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
            .child(
                div()
                    .w(px(14.0))
                    .flex_shrink_0()
                    .flex()
                    .justify_center()
                    .child(if favorite {
                        svg()
                            .path("icons/star.svg")
                            .w(px(12.0))
                            .h(px(12.0))
                            .flex_shrink_0()
                            .text_color(theme::hex(pal.warning))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name.to_string()),
            )
            .on_click(cx.listener(move |v, _e, w, cx| on_click(v, w, cx)));
        // context_menu 会包一层元素,不能回赋给 row,按有无菜单分别收尾
        if let Some(menu) = menu {
            row.context_menu(move |m, w, cx| menu(m, w, cx))
                .into_any_element()
        } else {
            row.into_any_element()
        }
    };

    let mut rows: Vec<AnyElement> = vec![row_el(
        cx,
        SharedString::from(format!("cmd-pick-{local}-custom")),
        i18n::t("configs.custom_tag"),
        false,
        fields.preset.is_none(),
        Box::new({
            let f = on_pick.clone();
            move |v, w, cx| f(v, None, w, cx)
        }),
        None,
    )];
    for p in &list {
        let id = p.id.clone();
        let fav = p.favorite;
        // 菜单闭包要求 'static:每行克隆一份 Entity 句柄进闭包
        let ent_menu = ent.clone();
        let name = i18n::td(&p.name).to_string();
        rows.push(row_el(
            cx,
            SharedString::from(format!("cmd-pick-{local}-{}", p.id)),
            &name,
            fav,
            fields.preset.as_deref() == Some(p.id.as_str()),
            Box::new({
                let f = on_pick.clone();
                let id = id.clone();
                move |v, w, cx| f(v, Some(id.clone()), w, cx)
            }),
            Some(Box::new(move |menu, _w, _cx| {
                menu.item(
                    PopupMenuItem::new(if fav {
                        i18n::t("presets.unfavorite")
                    } else {
                        i18n::t("presets.favorite")
                    })
                    .on_click({
                        let ent = ent_menu.clone();
                        let id = id.clone();
                        move |_, _, cx| {
                            ent.update(cx, |v, cx| v.preset_toggle_favorite(&id, cx));
                        }
                    }),
                )
                .item(
                    PopupMenuItem::new(if fav {
                        i18n::t("presets.disable")
                    } else {
                        i18n::t("presets.enable")
                    })
                    .on_click({
                        let ent = ent_menu.clone();
                        let id = id.clone();
                        move |_, _, cx| {
                            ent.update(cx, |v, cx| v.preset_toggle_disabled(&id, cx));
                        }
                    }),
                )
            })),
        ));
    }
    if list.is_empty() {
        rows.push(
            div()
                .px(px(8.0))
                .py(px(5.0))
                .text_size(px(theme::scaled(11.5)))
                .text_color(theme::hex(pal.text3))
                .child(i18n::t("presets.picker_empty"))
                .into_any_element(),
        );
    }

    div()
        .w(px(184.0))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(8.0))
        // 靠 flex 行的默认 stretch 撑满对面列的高度,底部「管理预设」才能沉底
        .self_stretch()
        .px(px(12.0))
        .py(px(14.0))
        .border_r_1()
        .border_color(theme::hex(pal.split))
        .bg(theme::hex(pal.bg_bar))
        .child(Input::new(&fields.filter).small())
        .child(
            div()
                .id(SharedString::from(format!("preset-picker-{local}")))
                .track_scroll(&fields.picker_scroll)
                .max_h(px(theme::scaled(PRESET_PICKER_MAX_H)))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .overflow_y_scroll()
                .children(rows),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .items_end()
                .child(
                    div()
                        .id(SharedString::from(format!("preset-manage-{local}")))
                        .cursor(CursorStyle::PointingHand)
                        .text_size(px(theme::scaled(11.5)))
                        .text_color(theme::hex(pal.text3))
                        .hover(|s| s.text_color(theme::hex(pal.text1)))
                        .child(i18n::t("presets.manage"))
                        .on_click(cx.listener(|v, _e, w, cx| {
                            v.open_settings_tab(None, w, cx);
                            v.settings_goto(SETTINGS_PRESET_PAGE);
                        })),
                )
                .into_any_element(),
        )
        .into_any_element()
}
/// 命令表单右列行(字段/自定义命令 + 运行预览 + 自动重试 + 提示)
pub(super) fn command_field_rows(
    cx: &Context<AppView>,
    presets: &[CommandPreset],
    local: bool,
    fields: &CmdFields,
    pal: &'static Palette,
    hint: &'static str,
    on_restart: impl Fn(&mut AppView) + 'static,
) -> Vec<AnyElement> {
    fn label(text: &str, pal: &'static Palette) -> AnyElement {
        div()
            .w(px(88.0))
            .flex_shrink_0()
            .text_right()
            .text_size(px(theme::scaled(12.0)))
            .text_color(theme::hex(pal.text2))
            .child(text.to_string())
            .into_any_element()
    }

    let mut rows: Vec<AnyElement> = Vec::new();
    let selected = fields
        .preset
        .as_deref()
        .and_then(|id| command::find_for(presets, local, id));
    match selected {
        None => {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(i18n::t("source.command"), pal))
                    .child(div().flex_1().child(Input::new(&fields.text).small()))
                    .into_any_element(),
            );
        }
        Some(p) => {
            for (f, e) in &fields.inputs {
                let key = f.key.clone();
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(label(&i18n::td(&f.label), pal))
                    .child(div().flex_1().child(Input::new(e).small()));
                if local && f.suggest.is_some() {
                    let k = key.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("cmd-suggest-{local}-{key}")))
                            .cursor(CursorStyle::PointingHand)
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(theme::hex(pal.border))
                            .text_size(px(theme::scaled(11.5)))
                            .text_color(theme::hex(pal.text2))
                            .hover(|s| s.bg(theme::hex(pal.fill_hover)))
                            .child(i18n::t("suggest.open"))
                            .on_click(
                                cx.listener(move |v, _e, w, cx| v.suggest_open(k.clone(), w, cx)),
                            ),
                    );
                }
                rows.push(row.into_any_element());
                // 候选面板贴在所属字段下方
                if let Some(panel) = fields.suggest.as_ref().filter(|s| s.key == key) {
                    rows.push(suggest_panel(cx, panel, pal));
                }
            }
            let mut values = BTreeMap::new();
            for (f, e) in &fields.inputs {
                values.insert(f.key.clone(), e.read(cx).value().to_string());
            }
            if let Ok(plan) = command::plan(p, &values) {
                rows.push(
                    div()
                        .pl(px(96.0))
                        .text_size(px(theme::scaled(11.0)))
                        .text_color(theme::hex(pal.text3))
                        .child(i18n::tf(
                            "command.will_run",
                            &[("cmd", command::display(&plan.argv))],
                        ))
                        .into_any_element(),
                );
            }
        }
    }

    rows.push(
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(88.0)).flex_shrink_0())
            .child(
                switch_el(
                    if local {
                        "cmd-restart"
                    } else {
                        "ssh-cmd-restart"
                    },
                    fields.restart,
                    pal,
                )
                .on_click(cx.listener(move |v, _e, _w, _cx| on_restart(v))),
            )
            .child(
                div()
                    .text_size(px(theme::scaled(12.0)))
                    .text_color(theme::hex(pal.text2))
                    .child(i18n::t("command.restart_hint")),
            )
            .into_any_element(),
    );
    rows.push(
        div()
            .pl(px(96.0))
            .text_size(px(theme::scaled(11.0)))
            .text_color(theme::hex(pal.text3))
            .child(hint)
            .into_any_element(),
    );
    rows
}
