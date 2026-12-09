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
pub(super) struct CsvUi {
    /// 矩形选区起点(与 `cursor` 合成矩形范围)
    pub(super) anchor: Option<CsvCell>,
    /// 当前单元格(键盘导航与粘贴锚点)
    pub(super) cursor: Option<CsvCell>,
    /// 就地编辑中的单元格与输入框
    pub(super) editing: Option<(CsvCell, Entity<InputState>)>,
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
    pub(super) hint: Option<String>,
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
