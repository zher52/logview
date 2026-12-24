// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! GPUI 版主视图:标签栏 + 工具栏 + 日志区(虚拟滚动)+ 状态栏
//!
//! 视图管线:隐藏级别/过滤检索 → `Tab.view`(可见行索引);检索高亮 → 按行计算区间。
//! 追加时增量维护 view/matched;检索与级别变化时全量重建。

use crate::ansi::{AnsiColor, AnsiSpan};
use crate::command::{self, CommandPlan, CommandPreset, PresetField};
use gpui_kit::base::input::{
    Editor, EditorState, InputHighlighter, InputHighlighterFactory, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle,
};
use gpui_kit::base::ElementExt as _;
use gpui_kit::base::SelectableText;
use gpui_kit::component::button::Button;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::input::{
    Input, InputContentType, InputEvent, InputState, NumberInput, Textarea, TextareaState,
};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::text::TextView;
use gpui_kit::component::Colorize;
use gpui_kit::component::{
    v_virtual_list, ActiveTheme as _, Disableable as _, Sizable as _, TitleBar,
    VirtualListScrollHandle,
};
use gpui_kit::{
    div, point, px, svg, App, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, Div,
    ElementId, Entity, EntityId, ExternalPaths, FocusHandle, Focusable as _, HighlightStyle, Hsla,
    ImageSource, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Render, ScrollHandle,
    ScrollStrategy, SharedString, SharedUri, Size, Stateful, StatefulInteractiveElement as _,
    Styled as _, TextAlign, TextRun, UnderlineStyle, Window,
};
use gpui_kit::{AnyElement, ClipboardItem, PathPromptOptions};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
// 注意:外部 `csv` crate 只在本仓库的 `crate::csv` 模块内使用,这里以本地模块为准
use crate::csv;
use crate::i18n;
use crate::level::{level_names, Engine, LevelConfig, LEVEL_COUNT, SEP};
use crate::lines::{LineSplitter, LineStore};
use crate::links::{self, LinkKind};
use crate::search::{self, Matcher, SearchState};
use crate::secrets::{self, Secret};
use crate::session::{AuthPromptInfo, RemoteEntry};
use crate::source::{ExecTarget, JumpHost, SourceParams, SshAuth, SshProxy};
use crate::store::{self, Recent, Settings};
use crate::tail;
use crate::tail::{Cmd, Msg};
use crate::theme::{self, Palette};
use crate::timestamps::{Engine as TsEngine, Stamper, TimestampConfig};

mod appearance;
mod cmd;
mod code_encoding;
mod col_editor_render;
mod col_filter;
mod col_menu;
mod col_menu_render;
mod col_vis_menu;
mod columns_editor;
mod command_helpers;
mod config_io;
mod consts;
mod credentials;
mod csv_clipboard;
mod csv_doc;
mod csv_edit;
mod csv_grid;
mod csv_keys;
mod csv_layout;
mod csv_menus;
mod csv_menus_render;
mod csv_options;
mod csv_pane;
mod csv_rows_cols;
mod csv_toolbar;
mod csv_types;
mod dialog_types;
mod dlg_auth;
mod dlg_conn;
mod dlg_timeline;
mod dlg_url;
mod dlg_widgets;
mod fold;
mod fold_render;
mod follow;
mod form_types;
mod goto_line;
mod handle_key;
mod input_widgets;
mod menu;
mod menu_config;
mod misc_helpers;
mod new;
mod open_sources;
mod poll;
mod preset_picker;
mod presets;
mod recents;
mod render_code_view;
mod render_rows;
mod render_ssh;
mod render_ssh_browse;
mod render_status_bar;
mod render_timeline;
mod render_title_bar;
mod render_toolbar;
mod render_toolbar_banner;
mod render_toolbar_chip;
mod row_flash;
mod row_helpers;
mod row_sizes;
mod row_widths;
mod search_groups;
mod selection;
mod settings_apply;
mod settings_dialog;
mod settings_panel;
mod settings_rules;
mod settings_timestamps;
mod settings_widgets;
mod shortcut_helpers;
mod ssh_auth;
mod ssh_browse;
mod ssh_helpers;
mod ssh_import;
mod ssh_retry;
mod state;
mod suggest;
mod suggest_panel;
mod tab_config;
mod tab_open;
mod tab_view;
mod table;
mod tabs;
#[cfg(test)]
mod tests;
mod timeline;
mod timeline_time;
mod timeline_widgets;
mod toggles;
mod update;
mod update_helpers;
mod url;
mod view;
mod welcome_render;
use command_helpers::*;
use consts::*;
use csv_layout::*;
use csv_types::*;
use dialog_types::*;
use dlg_widgets::*;
use form_types::*;
use goto_line::install_editor_goto_menu;
use input_widgets::*;
pub(crate) use menu::*;
use misc_helpers::*;
use preset_picker::*;
use render_code_view::*;
use render_toolbar_banner::*;
use render_toolbar_chip::*;
use row_helpers::*;
use settings_widgets::*;
use shortcut_helpers::*;
use ssh_helpers::*;
pub(crate) use state::*;
use suggest_panel::*;
use timeline_widgets::*;
use update_helpers::*;
