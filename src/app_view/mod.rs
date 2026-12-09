// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! GPUI 版主视图:标签栏 + 工具栏 + 日志区(虚拟滚动)+ 状态栏
//!
//! 视图管线:隐藏级别/过滤检索 → `Tab.view`(可见行索引);检索高亮 → 按行计算区间。
//! 追加时增量维护 view/matched;检索与级别变化时全量重建。

use crate::ansi::{AnsiColor, AnsiSpan};
use crate::command::{self, CommandPlan, CommandPreset, PresetField};
use gpui_kit::base::input::{Editor, EditorState, InputHighlighter, InputHighlighterFactory};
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
    div, point, px, svg, AppContext as _, Bounds, ClickEvent, Context, CursorStyle, Div, ElementId,
    Entity, ExternalPaths, FocusHandle, Focusable as _, HighlightStyle, Hsla, ImageSource,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Render, ScrollHandle, ScrollStrategy, SharedString,
    SharedUri, Size, Stateful, StatefulInteractiveElement as _, Styled as _, TextRun,
    UnderlineStyle, Window,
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

mod cmd;
mod code_encoding;
mod cols_menu_1;
mod cols_menu_2;
mod cols_menu_3;
mod columns_editor_1;
mod columns_editor_2;
mod csv_ops_1;
mod csv_ops_2;
mod csv_ops_3;
mod csv_render_1;
mod csv_render_2;
mod csv_render_3;
mod csv_render_4;
mod csv_render_5;
mod dlg_conn_1;
mod dlg_conn_2;
mod dlg_conn_3;
mod dlg_timeline_1;
mod dlg_timeline_2;
mod handle_key;
mod lifecycle_1;
mod lifecycle_2;
mod menu_config;
mod open_paths;
mod poll_1;
mod poll_2;
mod preset_1;
mod preset_2;
mod render_code_view;
mod render_rows;
mod render_status_bar;
mod render_title_bar;
mod render_toolbar;
mod render_toolbar_banner;
mod render_toolbar_chip;
mod row_widths;
use render_code_view::*;
use render_toolbar_banner::*;
use render_toolbar_chip::*;
mod selection;
mod settings_core_1;
mod settings_core_2;
mod settings_panel;
mod ssh_1;
mod ssh_2;
mod tab_config;
mod tab_open;
mod tab_view;
mod table;
#[cfg(test)]
mod tests;
mod timeline_1;
mod timeline_2;
mod toggles;
mod types_1;
mod types_2;
mod types_3;
mod types_4;
mod types_5;
mod types_6;
mod types_7;
mod update;
mod url;
mod view;
mod welcome_render;
pub(crate) use types_1::*;
use types_2::*;
use types_3::*;
pub(crate) use types_4::*;
use types_5::*;
use types_6::*;
use types_7::*;
