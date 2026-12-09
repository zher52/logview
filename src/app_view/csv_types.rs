// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! CSV 视图状态类型

use super::*;

/// CSV 单元格坐标(源行下标, 源列下标)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct CsvCell {
    pub(super) row: usize,
    pub(super) col: usize,
}
/// CSV 列宽拖拽状态(按列 id 记宽度,不落盘)
#[derive(Clone)]
pub(super) struct CsvResize {
    pub(super) tab: u64,
    pub(super) col: crate::csv::ColumnId,
    pub(super) start_x: f32,
    pub(super) start_w: f32,
}
/// CSV 表格的列几何:每帧只算一次,行渲染与列宽拖拽共用
pub(super) struct CsvLayout {
    /// (列 id, 源列下标, 宽度, 起始 x)
    pub(super) cols: Vec<(crate::csv::ColumnId, usize, f32, f32)>,
    /// 行号列宽度(未显示为 0)
    pub(super) row_num_w: f32,
    /// 内容总宽(行号列 + 全部可见列)
    pub(super) total_w: f32,
    /// 单行高(不换行时)
    pub(super) row_h: f32,
    /// 表头高
    pub(super) header_h: f32,
    /// 单元格字号
    pub(super) font: f32,
}
/// CSV 文档视图的每标签临时界面状态(选区/就地编辑/列过滤弹层,均不落盘)
/// 状态栏操作反馈的类型(决定展示条件与文案)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CsvHint {
    /// 新增行被当前筛选隐藏(只在筛选仍生效时展示)
    RowHidden,
    /// 该单元格含换行 / 制表符,只能在代码面板编辑(始终展示)
    CodePaneOnly,
}
impl CsvHint {
    /// 提示文案(中文为源文案,渲染端经 `i18n::td` 按当前语言取词)
    pub(super) fn text(self) -> &'static str {
        match self {
            CsvHint::RowHidden => i18n::t("csv.hint.row_hidden"),
            CsvHint::CodePaneOnly => i18n::t("csv.hint.code_pane_only"),
        }
    }
}
/// 就地编辑会话的输入框:普通单元格用单行输入框,含换行 / 制表符的单元格用多行输入框。
///
/// GPUI 的单行输入会把 `\n`/`\r`/`\t` 直接删掉(gpui-base `input/base/state.rs` 的单行
/// 归一化),这类单元格只能用 `TextareaState` 编辑,否则一提交就丢换行。
#[derive(Clone)]
pub(super) enum CsvEditor {
    Line(Entity<InputState>),
    Multi(Entity<TextareaState>),
}
impl CsvEditor {
    /// 是否多行输入框(决定 Enter 语义:多行框的 Shift+Enter 是格内换行)
    pub(super) fn is_multi(&self) -> bool {
        matches!(self, CsvEditor::Multi(_))
    }
    /// 实体 id(判断失焦的输入框是不是仍是当前编辑框)
    pub(super) fn entity_id(&self) -> EntityId {
        match self {
            CsvEditor::Line(e) => e.entity_id(),
            CsvEditor::Multi(e) => e.entity_id(),
        }
    }
    /// 当前文本
    pub(super) fn value(&self, cx: &App) -> String {
        match self {
            CsvEditor::Line(e) => e.read(cx).value().to_string(),
            CsvEditor::Multi(e) => e.read(cx).value().to_string(),
        }
    }
    /// 文本长度(字符数):为 0 表示「直接键入进入编辑」还没敲过字
    pub(super) fn text_len(&self, cx: &App) -> usize {
        match self {
            CsvEditor::Line(e) => e.read(cx).text().len_chars(),
            CsvEditor::Multi(e) => e.read(cx).text().len_chars(),
        }
    }
    /// 焦点句柄(提交 / 重建输入框时用来交还 / 移交焦点)
    pub(super) fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            CsvEditor::Line(e) => e.read(cx).focus_handle(cx),
            CsvEditor::Multi(e) => e.read(cx).focus_handle(cx),
        }
    }
    /// 换成另一个单元格的内容(连续编辑复用同一个输入框,焦点不离开)
    pub(super) fn set_value(&self, value: String, window: &mut Window, cx: &mut App) {
        match self {
            CsvEditor::Line(e) => e.update(cx, |s, cx| s.set_value(value, window, cx)),
            CsvEditor::Multi(e) => e.update(cx, |s, cx| s.set_value(value, window, cx)),
        }
    }
    /// 全选(直接键入进入编辑时预选原文,实现「整格替换」)
    pub(super) fn select_all(&self, window: &mut Window, cx: &mut App) {
        match self {
            CsvEditor::Line(e) => e.update(cx, |s, cx| s.select_all(window, cx)),
            CsvEditor::Multi(e) => e.update(cx, |s, cx| s.select_all(window, cx)),
        }
    }
    /// 光标落到末尾(从左侧 / 上方进入编辑时沿用原行为)
    pub(super) fn caret_to_end(&self, cx: &mut App) {
        match self {
            CsvEditor::Line(e) => e.update(cx, |s, cx| {
                let n = s.text().len();
                s.set_selected_range(n..n, cx);
            }),
            CsvEditor::Multi(e) => e.update(cx, |s, cx| {
                let n = s.text().len();
                s.set_selected_range(n..n, cx);
            }),
        }
    }
}
pub(super) struct CsvUi {
    /// 矩形选区起点(与 `cursor` 合成矩形范围)
    pub(super) anchor: Option<CsvCell>,
    /// 当前单元格(键盘导航与粘贴锚点)
    pub(super) cursor: Option<CsvCell>,
    /// 就地编辑中的单元格与输入框
    pub(super) editing: Option<(CsvCell, CsvEditor)>,
    /// 打开的列过滤弹层(列 id, 弹出位置)
    pub(super) filter: Option<(crate::csv::ColumnId, f32, f32)>,
    /// 列显隐下拉的弹出位置
    pub(super) cols_menu: Option<(f32, f32)>,
    /// 分隔符下拉的弹出位置
    pub(super) delim_menu: Option<(f32, f32)>,
    /// 过滤弹层里的输入框(关闭即丢弃)
    pub(super) filter_input: Option<Entity<InputState>>,
    /// 过滤弹层里的匹配开关(正则 / 区分大小写)
    pub(super) filter_regex: bool,
    pub(super) filter_cs: bool,
    /// 纵向虚拟列表滚动句柄
    pub(super) list: VirtualListScrollHandle,
    /// 横向滚动句柄(表头与网格共用,保证左右同步)
    pub(super) h: ScrollHandle,
    /// 行尺寸缓存签名(可见行数/换行/字号/列宽总和/模型代数)
    pub(super) sig: u64,
    /// 缓存的虚拟列表行尺寸
    pub(super) sizes: Option<std::rc::Rc<Vec<Size<Pixels>>>>,
    /// 数值列标记(按列下标,含隐藏列;与 `sizes` 同批计算、同批失效)
    pub(super) numeric: Option<std::rc::Rc<Vec<bool>>>,
    /// 本帧的列几何(行渲染与列宽拖拽共用,每帧只算一次)
    pub(super) layout: Option<std::rc::Rc<CsvLayout>>,
    /// 右键菜单弹出位置
    pub(super) ctx: Option<(f32, f32)>,
    /// 最近一次单元格点击位置(⌘F 打开列过滤时用)
    pub(super) last: Option<(f32, f32)>,
    /// 移动前的单元格(判断新输入框光标该放行首还是行尾)
    pub(super) prev_cell: Option<CsvCell>,
    /// 待确认的破坏性操作(删除多行 / 删除有数据的列)
    pub(super) confirm: Option<CsvConfirm>,
    /// 列重命名:目标列下标与输入框
    pub(super) rename: Option<(usize, Entity<InputState>)>,
    /// 操作反馈(如新增行被当前筛选隐藏),显示在状态栏
    pub(super) hint: Option<CsvHint>,
    /// 已关闭打开告警条(编码/二进制)
    pub(super) note_dismissed: bool,
}
/// CSV 表格里需要二次确认的操作
pub(super) enum CsvConfirm {
    /// 删除若干行(按 id)
    DeleteRows(Vec<crate::csv::RowId>),
    /// 删除某列(模型下标)
    DeleteColumn(usize),
}
impl Default for CsvUi {
    fn default() -> Self {
        CsvUi {
            anchor: None,
            cursor: None,
            prev_cell: None,
            editing: None,
            filter: None,
            cols_menu: None,
            delim_menu: None,
            filter_input: None,
            filter_regex: false,
            filter_cs: false,
            list: VirtualListScrollHandle::new(),
            h: ScrollHandle::new(),
            sig: 0,
            sizes: None,
            numeric: None,
            layout: None,
            ctx: None,
            last: None,
            confirm: None,
            rename: None,
            hint: None,
            note_dismissed: false,
        }
    }
}
