// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行存储:字节流 → 行(UTF-8 断字安全)、级别/时间标注、计数、行数上限
//!
//! 时间线合并视图复用同一套切分与标注逻辑:切分按源独立(残行不串源),
//! 标注(级别继承、时间戳继承)也按源独立,合并只发生在 `insert_block`。

use crate::ansi::{self, AnsiSpan};
use crate::level::{Engine, LEVEL_COUNT, NONE, SEP};
use crate::timestamps::{Stamper, TS_END_NONE};
/// `at`/`ts` 的哨兵值:表示「无时间」(真实 Unix 毫秒不会取到 i64::MIN)
pub const NONE_TS: i64 = i64::MIN;
/// 行的扩展列提取结果:`(列序号, start, end)`,列序号是标签启用列表的下标,
/// start/end 相对行文本的字节偏移;按列序号升序,未命中的列不出现
pub type FieldSpans = Box<[(u8, u32, u32)]>;
#[derive(Clone)]
pub struct Line {
    /// 已剥离 ANSI 控制序列的纯文本(Box<str> 比 String 少 8B 头)
    pub text: Box<str>,
    /// 行内 ANSI 样式区间(相对 `text` 的字节偏移);无样式时为空
    pub ansi: Box<[AnsiSpan]>,
    pub level: u8,
    /// 「无级别跟随上一条已知级别」的有效级别:无级别行取前一条已知级别,
    /// 分隔行(SEP)与文件开头的无级别行保持 NONE。展示/筛选/计数按此项取值。
    pub inherit: u8,
    /// 该行的本地接收时间(Unix 毫秒);历史加载的行无法得知输出时间,为 `NONE_TS`
    pub at: i64,
    /// 排序/过滤用的时间(Unix 毫秒):行内时间戳优先,否则继承同源上一条或锚点;
    /// 无值时为 `NONE_TS`(排序键恰好最小,等价于排在最前)
    pub ts: i64,
    /// `ts` 是否为推算值(非本行原文时间)
    pub est: bool,
    /// 来源序号(合并视图用于着色与回溯;单源视图恒为 0)
    pub src: u8,
    /// 行内时间戳原文的结束字节偏移(表格视图剥离消息列前缀用);
    /// 无可剥离时间戳时为 `TS_END_NONE`
    pub ts_end: u32,
    /// 行内时间戳的精度层级(渲染时间列时按此显示,不编造原文没有的精度);
    /// 编码见 [`crate::timestamps::Precision`]
    pub ts_prec: crate::timestamps::Precision,
    /// 时间戳各段是否来自原文(非原文的段是推算补的,渲染时淡显)
    pub ts_fact: crate::timestamps::FactParts,
}
impl Line {
    /// 排序/过滤用时间;`NONE_TS` 转成 None
    pub fn ts_ms(&self) -> Option<i64> {
        (self.ts != NONE_TS).then_some(self.ts)
    }

    /// 本地接收时间;`NONE_TS` 转成 None
    pub fn at_ms(&self) -> Option<i64> {
        (self.at != NONE_TS).then_some(self.at)
    }
}
/// 字节流切行器:跨批次保留未完成的行(每个日志源一个)
#[derive(Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
}
impl LineSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 切出本批所有完整行(已去掉 `\r`);剩下的残行留到下一批
    pub fn push(&mut self, data: &[u8]) -> Vec<String> {
        if data.is_empty() {
            return Vec::new();
        }
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut start = 0usize;
        for (i, &b) in self.buf.iter().enumerate() {
            if b == b'\n' {
                let mut text = String::from_utf8_lossy(&self.buf[start..i]).into_owned();
                if text.ends_with('\r') {
                    text.pop();
                }
                out.push(text);
                start = i + 1;
            }
        }
        self.buf.drain(..start);
        out
    }

    /// 丢弃残行(清屏/重置时)
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// 取出尚未成行的残留字节(标签被并入时间线时转交给成员的切行器)
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buf)
    }

    /// 接上别处来的残留字节(与 `take` 配对使用)
    pub fn adopt(&mut self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            self.buf.extend_from_slice(&bytes);
        }
    }
}
/// 给一行做标注:ANSI 剥离、级别判定与继承、时间戳(含继承)计算、扩展列提取
///
/// `prev`:同一日志源上一条已知级别(跨批次/跨块维持,保证续行继承不受其他源干扰)。
/// 返回 `(行, 扩展列提取结果)`;未启用扩展列时提取结果为空(零分配)。
pub fn annotate(
    text: String,
    engine: &Engine,
    cols: &crate::columns::Engine,
    stamp: Option<&mut Stamper>,
    at: Option<i64>,
    src: u8,
    prev: &mut u8,
) -> (Line, FieldSpans) {
    let (text, ansi) = match ansi::parse(&text) {
        Some(parsed) => (parsed.text, parsed.spans.into_boxed_slice()),
        None => (text, Box::default()),
    };
    let level = engine.eval(&text);
    let inherit = if level == SEP {
        *prev = NONE;
        SEP
    } else if level == NONE {
        *prev
    } else {
        *prev = level;
        level
    };
    let (ts, est, ts_end, ts_prec, ts_fact) = match stamp {
        Some(st) => {
            if at.is_some() {
                // 实时读到的批次:接收时间作为「本行没有可继承值」时的兜底
                st.set_fallback(at);
            }
            let stamp = st.stamp_end(&text);
            (stamp.ms, stamp.est, stamp.end, stamp.precision, stamp.fact)
        }
        None => (
            NONE_TS,
            false,
            TS_END_NONE,
            crate::timestamps::Precision::Fraction,
            crate::timestamps::FactParts::none(),
        ),
    };
    let mut spans = Vec::new();
    cols.extract(&text, &mut spans);
    let line = Line {
        text: text.into_boxed_str(),
        ansi,
        level,
        inherit,
        at: at.unwrap_or(NONE_TS),
        ts,
        est,
        src,
        ts_end,
        ts_prec,
        ts_fact,
    };
    (line, spans.into_boxed_slice())
}
/// 合并排序键:时间优先,同毫秒按来源号;分隔行永远排在最后(轮换提示贴着当前末尾)
fn sort_key(l: &Line) -> (i64, u8) {
    if l.level == SEP {
        (i64::MAX, u8::MAX)
    } else {
        // 无时间的哨兵值恰为 i64::MIN,天然排在最前
        (l.ts, l.src)
    }
}

mod store;
#[cfg(test)]
mod tests;
mod time_fmt;
pub(crate) use store::*;
pub(crate) use time_fmt::*;
