// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 正则代码框:把正则源码切成词法片段,生成带颜色的文本装饰
//!
//! 设置页「匹配规则」的正则输入框用多行输入框(Textarea)承载,布局、光标、
//! 选择、滚动都由输入框自己负责;本模块只回答"哪个字节区间用什么颜色",
//! 以 `TextDecoration` 交给输入框渲染,因此不会干扰编辑行为。

use crate::theme;
use gpui_kit::base::input::TextDecoration;
use gpui_kit::HighlightStyle;
use std::ops::Range;
/// 正则词法类别(决定取哪一档颜色)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RxTok {
    /// 普通字面量(保持默认文本色)
    Literal,
    /// 字符集转义:\d \w \s \b \p{L} 等
    Escape,
    /// 转义字面量:\. \n \t \x41 \\ 等
    EscapeLit,
    /// 字符类 [...] (含方括号与内部内容)
    Class,
    /// 分组括号与 (?…) 前缀
    Group,
    /// 量词:* + ? {n,m} 及其惰性后缀
    Quant,
    /// 分支:|
    Alt,
    /// 锚点:^ $
    Anchor,
    /// 其他标点:.
    Punct,
}

mod decorations;
mod shell;
#[cfg(test)]
mod tests;
mod tokenize;
pub(crate) use decorations::*;
pub(crate) use shell::*;
pub(crate) use tokenize::*;
