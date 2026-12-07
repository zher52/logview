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

pub struct LineStore {
    pub lines: Vec<Line>,
    /// 按原始级别计数(关闭「跟随上一条已知级别」时使用)
    pub counts: [u64; 7],
    /// 按有效级别计数(开启跟随时使用,无级别行计入前一条已知级别)
    pub follow_counts: [u64; 7],
    /// 按来源的级别计数(时间线关闭某些来源时按参与来源汇总)
    src_counts: Vec<[u64; 7]>,
    /// 按来源的有效级别计数(跟随模式)
    src_follow: Vec<[u64; 7]>,
    pub max_lines: usize,
    /// 单标签字节预算(纯文本累计,0 = 不限):宽行日志的内存上限,超出后从头丢弃
    pub max_bytes: u64,
    /// 当前行文本总字节数(与 text_bytes 预算比较用)
    text_bytes: u64,
    pub bytes_loaded: u64,
    pub total_size: u64,
    pub dropped: u64,
    /// 扩展列提取结果,与 `lines` 平行(同一操作序列同步增删);
    /// 未启用扩展列的标签恒为空 Vec,零额外分配
    pub fields: Vec<FieldSpans>,
    splitter: LineSplitter,
}

impl LineStore {
    pub fn new(max_lines: usize) -> Self {
        Self {
            lines: Vec::new(),
            counts: [0; 7],
            follow_counts: [0; 7],
            src_counts: Vec::new(),
            src_follow: Vec::new(),
            max_lines,
            max_bytes: 0,
            text_bytes: 0,
            bytes_loaded: 0,
            total_size: 0,
            dropped: 0,
            fields: Vec::new(),
            splitter: LineSplitter::new(),
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.counts = [0; 7];
        self.follow_counts = [0; 7];
        self.src_counts.clear();
        self.src_follow.clear();
        self.fields.clear();
        self.splitter.clear();
        self.text_bytes = 0;
        self.bytes_loaded = 0;
        self.dropped = 0;
    }

    /// 追加字节流。按 \n 分行(UTF-8 续字节 ≥0x80,不会与 0x0A 冲突,天然断字安全)
    ///
    /// `at`:这一批行的接收时间(Unix 毫秒)。跟随读取时由 worker 逐块打点;
    /// 历史加载(启动时头部预读、加载全部、跳到末尾)传 None —— 那些行的时间不可知,
    /// 显示成"当前时间"会误导。`stamp` 提供行内时间戳解析与继承链。
    pub fn push_bytes(
        &mut self,
        data: &[u8],
        engine: &Engine,
        cols: &crate::columns::Engine,
        at: Option<i64>,
        stamp: Option<&mut Stamper>,
        src: u8,
    ) -> usize {
        let texts = self.splitter.push(data);
        if texts.is_empty() {
            self.bytes_loaded += data.len() as u64;
            return 0;
        }
        // 上一条已知级别:取末行的有效级别(无级别行已带着继承结果,分隔行为 NONE)
        let start = self.lines.len();
        let mut prev = self.last_level();
        let mut stamp = stamp;
        for text in texts {
            let (line, fields) =
                annotate(text, engine, cols, stamp.as_deref_mut(), at, src, &mut prev);
            self.counts[line.level as usize] += 1;
            self.follow_counts[line.inherit as usize] += 1;
            self.bump_src(line.src, line.level, line.inherit);
            self.text_bytes += line.text.len() as u64;
            self.lines.push(line);
            self.fields.push(fields);
        }
        let added = self.lines.len() - start;
        self.bytes_loaded += data.len() as u64;
        self.enforce_cap();
        added
    }

    /// 取出尚未成行的残留字节(标签被并入时间线时转交给成员的切行器)
    pub fn take_partial(&mut self) -> Vec<u8> {
        self.splitter.take()
    }

    /// 末行对应的「上一条已知级别」(新批次/重判定/块插入后都要从这里重新接上)
    pub fn last_level(&self) -> u8 {
        self.lines
            .last()
            .map(|l| match l.level {
                SEP => NONE,
                NONE => l.inherit,
                l => l,
            })
            .unwrap_or(NONE)
    }

    /// 把一批已标注的行按 (时间, 来源) 有序并入(时间线合并用)
    ///
    /// `spans` 与 `block` 一一对应,随行同位置并入。返回插入起点;
    /// 等于原长度表示追加在末尾(调用方可走增量维护),
    /// 小于原长度表示历史行插到了中间(行下标整体位移,调用方需全量重建派生视图)。
    pub fn insert_block(&mut self, block: Vec<Line>, spans: Vec<FieldSpans>) -> usize {
        if block.is_empty() {
            return self.lines.len();
        }
        debug_assert!(spans.is_empty() || spans.len() == block.len());
        // 未带提取结果的调用方(测试/无扩展列)按全空处理
        let spans = if spans.len() == block.len() {
            spans
        } else {
            vec![Box::default(); block.len()]
        };
        // 块内先按时间稳定排序(同一时刻保留源内原始顺序);行与提取结果一起排
        let mut block: Vec<(Line, FieldSpans)> = block.into_iter().zip(spans).collect();
        block.sort_by_key(|(l, _)| l.ts);
        let len = self.lines.len();
        if len == 0 || sort_key(&self.lines[len - 1]) <= sort_key(&block[0].0) {
            self.lines.extend(block.into_iter().map(|(l, f)| {
                self.fields.push(f);
                l
            }));
            self.recount();
            self.enforce_cap();
            return len;
        }
        // 中间插入:切出行与提取结果的后缀,与块归并后接回
        let start = self
            .lines
            .partition_point(|l| sort_key(l) <= sort_key(&block[0].0));
        let rest = self.lines.split_off(start);
        let rest_fields = self.fields.split_off(start);
        let mut tail = rest.into_iter().zip(rest_fields).peekable();
        let mut add = block.into_iter().peekable();
        loop {
            let take_tail = match (tail.peek(), add.peek()) {
                (Some((t, _)), Some((b, _))) => sort_key(t) <= sort_key(b),
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            let (l, f) = if take_tail {
                tail.next().unwrap()
            } else {
                add.next().unwrap()
            };
            self.fields.push(f);
            self.lines.push(l);
        }
        self.recount();
        self.enforce_cap();
        start
    }

    /// 接管另一个标签的一批行:先把来源号改成 `src`,再按时间有序并入
    ///
    /// 聚合已打开标签时用(行与 worker 直接搬过来,不重新读取来源)。
    pub fn adopt_block(&mut self, block: Vec<Line>, spans: Vec<FieldSpans>, src: u8) -> usize {
        let mut block = block;
        for l in &mut block {
            l.src = src;
        }
        self.insert_block(block, spans)
    }

    /// 丢掉某个来源的全部行(该源重新加载历史时用)
    pub fn retain_src(&mut self, src: u8) {
        let mut kept = Vec::with_capacity(self.lines.len());
        for (l, f) in self.lines.drain(..).zip(self.fields.drain(..)) {
            if l.src != src {
                kept.push((l, f));
            }
        }
        self.fields.reserve(kept.len());
        self.lines.reserve(kept.len());
        for (l, f) in kept {
            self.fields.push(f);
            self.lines.push(l);
        }
        self.recount();
    }

    /// 移除一个来源并重排剩余来源的序号(时间线里删掉一个成员时用)
    pub fn remove_source(&mut self, src: u8) {
        let mut kept = Vec::with_capacity(self.lines.len());
        for (l, f) in self.lines.drain(..).zip(self.fields.drain(..)) {
            if l.src != src {
                kept.push((l, f));
            }
        }
        self.fields.reserve(kept.len());
        self.lines.reserve(kept.len());
        for (mut l, f) in kept {
            if l.src != u8::MAX && l.src > src {
                l.src -= 1;
            }
            self.fields.push(f);
            self.lines.push(l);
        }
        self.recount();
    }

    /// 整体替换(跳到末尾 / 加载全部起点 / 单源重置)
    pub fn reset_with(
        &mut self,
        data: &[u8],
        offset: u64,
        engine: &Engine,
        cols: &crate::columns::Engine,
        stamp: Option<&mut Stamper>,
    ) {
        self.clear();
        self.push_bytes(data, engine, cols, None, stamp, 0);
        self.bytes_loaded = offset;
    }

    fn recount(&mut self) {
        self.counts = [0; 7];
        self.follow_counts = [0; 7];
        self.text_bytes = 0;
        for l in &self.lines {
            if (l.level as usize) < LEVEL_COUNT {
                self.counts[l.level as usize] += 1;
            }
            if (l.inherit as usize) < LEVEL_COUNT {
                self.follow_counts[l.inherit as usize] += 1;
            }
            self.text_bytes += l.text.len() as u64;
        }
        self.rebuild_src_counts();
    }

    /// 按来源重建级别计数(整体并入/删除来源/重判定后调用)
    fn rebuild_src_counts(&mut self) {
        self.src_counts.clear();
        self.src_follow.clear();
        // 先挪出来,避免同时借用行数组与计数表
        let lines = std::mem::take(&mut self.lines);
        for l in &lines {
            if l.src == u8::MAX {
                continue;
            }
            let src = l.src as usize;
            if self.src_counts.len() <= src {
                self.src_counts.resize(src + 1, [0; 7]);
                self.src_follow.resize(src + 1, [0; 7]);
            }
            if (l.level as usize) < LEVEL_COUNT {
                self.src_counts[src][l.level as usize] += 1;
            }
            if (l.inherit as usize) < LEVEL_COUNT {
                self.src_follow[src][l.inherit as usize] += 1;
            }
        }
        self.lines = lines;
    }

    /// 单行按来源计数 +1
    fn bump_src(&mut self, src: u8, level: u8, inherit: u8) {
        if src == u8::MAX {
            return;
        }
        let i = src as usize;
        if self.src_counts.len() <= i {
            self.src_counts.resize(i + 1, [0; 7]);
            self.src_follow.resize(i + 1, [0; 7]);
        }
        if (level as usize) < LEVEL_COUNT {
            self.src_counts[i][level as usize] += 1;
        }
        if (inherit as usize) < LEVEL_COUNT {
            self.src_follow[i][inherit as usize] += 1;
        }
    }

    /// 只统计参与中的来源(`on[i] == false` 的来源不计,缺省视为参与)
    pub fn counts_of(&self, on: &[bool], follow: bool) -> [u64; 7] {
        let table = if follow {
            &self.src_follow
        } else {
            &self.src_counts
        };
        let mut out = [0u64; 7];
        for (i, c) in table.iter().enumerate() {
            if !on.get(i).copied().unwrap_or(true) {
                continue;
            }
            for (k, v) in c.iter().enumerate() {
                out[k] += *v;
            }
        }
        out
    }

    fn enforce_cap(&mut self) {
        // 丢弃前缀行数:行数上限 + 字节预算(至少保留 1 行,单行超长不由这里处理)
        let mut cut = self.lines.len().saturating_sub(self.max_lines);
        if self.max_bytes > 0 && self.text_bytes > self.max_bytes {
            let mut over = self.text_bytes - self.max_bytes;
            let n = self.lines.len();
            while over > 0 && cut + 1 < n {
                over = over.saturating_sub(self.lines[cut].text.len() as u64);
                cut += 1;
            }
        }
        if cut == 0 {
            return;
        }
        self.fields.drain(..cut);
        for l in self.lines.drain(..cut) {
            self.text_bytes = self.text_bytes.saturating_sub(l.text.len() as u64);
            if (l.level as usize) < 7 {
                self.counts[l.level as usize] = self.counts[l.level as usize].saturating_sub(1);
            }
            if (l.inherit as usize) < 7 {
                self.follow_counts[l.inherit as usize] =
                    self.follow_counts[l.inherit as usize].saturating_sub(1);
            }
            let s = l.src as usize;
            if s != u8::MAX as usize {
                if (l.level as usize) < LEVEL_COUNT && s < self.src_counts.len() {
                    self.src_counts[s][l.level as usize] =
                        self.src_counts[s][l.level as usize].saturating_sub(1);
                }
                if (l.inherit as usize) < LEVEL_COUNT && s < self.src_follow.len() {
                    self.src_follow[s][l.inherit as usize] =
                        self.src_follow[s][l.inherit as usize].saturating_sub(1);
                }
            }
            self.dropped += 1;
        }
    }

    pub fn set_total(&mut self, size: u64) {
        self.total_size = size;
    }

    /// 插入分隔行(轮换提示),level = SEP,不参与计数
    pub fn insert_separator(&mut self, text: &str) {
        self.text_bytes += text.len() as u64;
        self.lines.push(Line {
            text: text.to_owned().into_boxed_str(),
            ansi: Box::default(),
            level: SEP,
            inherit: SEP,
            at: NONE_TS,
            ts: NONE_TS,
            est: false,
            src: u8::MAX,
            ts_end: TS_END_NONE,
            ts_prec: crate::timestamps::Precision::Fraction,
            ts_fact: crate::timestamps::FactParts::none(),
        });
        self.fields.push(Box::default());
        self.enforce_cap();
    }

    /// 全量重新判定级别并重提取扩展列(配置变更时,分帧调用由 App 驱动)
    pub fn relevel_range(
        &mut self,
        engine: &Engine,
        cols: &crate::columns::Engine,
        start: usize,
        end: usize,
    ) -> usize {
        let end = end.min(self.lines.len());
        // 从区间前一行取已知级别(分隔行之后重新开始,与 annotate 一致)
        let mut prev = start
            .checked_sub(1)
            .and_then(|i| self.lines.get(i))
            .map(|l| match l.level {
                SEP => NONE,
                NONE => l.inherit,
                l => l,
            })
            .unwrap_or(NONE);
        // 合并视图里不同来源的行交错:级别继承只在同一来源内延续,
        // 否则 A 源的堆栈续行会继承 B 源的级别
        let mut prev_src = start
            .checked_sub(1)
            .and_then(|i| self.lines.get(i))
            .map(|l| l.src)
            .unwrap_or(u8::MAX);
        for l in &mut self.lines[start..end] {
            if l.src != prev_src {
                prev = NONE;
                prev_src = l.src;
            }
            if l.level == SEP {
                l.inherit = SEP;
                prev = NONE;
                continue;
            }
            let nl = engine.eval(&l.text);
            if nl != l.level {
                self.counts[l.level as usize] = self.counts[l.level as usize].saturating_sub(1);
                self.counts[nl as usize] += 1;
                l.level = nl;
            }
            let inherit = if nl == NONE {
                prev
            } else {
                prev = nl;
                nl
            };
            if inherit != l.inherit {
                if (l.inherit as usize) < 7 {
                    self.follow_counts[l.inherit as usize] =
                        self.follow_counts[l.inherit as usize].saturating_sub(1);
                }
                if (inherit as usize) < 7 {
                    self.follow_counts[inherit as usize] += 1;
                }
                l.inherit = inherit;
            }
        }
        // 同帧重提取扩展列(列配置/启用集变化时与新引擎对齐);行文本不变,直接覆盖
        if !cols.is_empty() {
            let mut buf: Vec<(u8, u32, u32)> = Vec::new();
            for i in start..end {
                cols.extract(&self.lines[i].text, &mut buf);
                self.fields[i] = buf.to_vec().into_boxed_slice();
            }
        }
        self.rebuild_src_counts();
        end
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// 行存储常驻内存估算:结构体数组 + 每行文本 + 样式区间 + 扩展列提取
    /// (不含派生视图与分配器开销)
    pub fn heap_bytes(&self) -> usize {
        let mut total = self.lines.capacity() * std::mem::size_of::<Line>();
        for (l, f) in self.lines.iter().zip(self.fields.iter()) {
            total += l.text.len();
            total += l.ansi.len() * std::mem::size_of::<AnsiSpan>();
            total += f.len() * 12;
        }
        total
    }
}

/// 本地时区偏移(秒)。每帧取一次即可,避免逐行查询时区(DST 切换也能跟上)
pub fn local_offset_secs() -> i32 {
    crate::timestamps::local_offset_secs()
}

/// 把时间格式化为本地 `HH:MM:SS.mmm`;offset_secs 为 `local_offset_secs()` 的结果
pub fn fmt_local_time(ms: i64, offset_secs: i32) -> String {
    match chrono::DateTime::from_timestamp_millis(ms + offset_secs as i64 * 1000) {
        Some(dt) => dt.format("%H:%M:%S%.3f").to_string(),
        None => String::new(),
    }
}

/// 格式化结果的"推断段"区间:返回 (文本, 推断部分的字节范围列表)。
///
/// 界面据此把推算出来的部分淡显,与原文部分区分开——这是"事实 vs 推断"的
/// 直接证据:看起来完整的时间戳里,哪些数字是日志真有的、哪些是补的。
pub fn fmt_time_with_facts(
    ms: i64,
    offset_secs: i32,
    prec: crate::timestamps::Precision,
    fact: crate::timestamps::FactParts,
) -> (String, Vec<std::ops::Range<usize>>) {
    use crate::timestamps::{FactParts, Precision};
    let text = fmt_local_time_by_precision(ms, offset_secs, prec);
    if text.is_empty() {
        return (text, Vec::new());
    }
    // 逐段比对:哪一段不在原文里,就记为推断区间。
    // 分段与 fmt_local_time_by_precision 的输出格式严格对应。
    let mut inferred = Vec::new();
    let mut pos = 0usize;
    let mut mark = |seg: &str, from_fact: bool, pos: &mut usize| {
        if !from_fact {
            inferred.push(*pos..*pos + seg.len());
        }
        *pos += seg.len();
    };
    // 按精度拆段(段边界与 fmt_local_time_by_precision 的输出严格对应):
    match prec {
        Precision::Date => {
            // `YYYY-MM-DD`
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos); // 分隔符视为中性
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
        }
        Precision::Minute => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..16], fact.has(FactParts::TIME), &mut pos);
        }
        Precision::Second => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..19], fact.has(FactParts::TIME), &mut pos);
        }
        Precision::Fraction => {
            mark(&text[0..4], fact.has(FactParts::YEAR), &mut pos);
            mark(&text[4..5], true, &mut pos);
            mark(&text[5..7], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[7..8], true, &mut pos);
            mark(&text[8..10], fact.has(FactParts::MONTH_DAY), &mut pos);
            mark(&text[10..11], true, &mut pos);
            mark(&text[11..19], fact.has(FactParts::TIME), &mut pos);
            // `.mmm` 毫秒段
            if text.len() >= 23 {
                mark(&text[19..20], true, &mut pos);
                mark(&text[20..23], fact.has(FactParts::FRACTION), &mut pos);
            }
        }
    }
    // 未被任何段覆盖的尾部(理论上不该有)不算推断
    (text, inferred)
}

/// 按原文精度格式化本地时间(表格视图时间列用)。
///
/// 显示层级与日志原文一致:原文到毫秒就显示到毫秒并补足年月日,
/// 原文只到秒就不显示毫秒,原文只有日期就不补时刻——
/// 不编造原文没有的精度,避免把 `13:29` 显示成 `13:29:00.000`。
pub fn fmt_local_time_by_precision(
    ms: i64,
    offset_secs: i32,
    prec: crate::timestamps::Precision,
) -> String {
    use crate::timestamps::Precision;
    let Some(dt) = chrono::DateTime::from_timestamp_millis(ms + offset_secs as i64 * 1000) else {
        return String::new();
    };
    match prec {
        // 只有日期:原文没有时刻,补 `00:00:00` 会编造精度,只给日期
        Precision::Date => dt.format("%Y-%m-%d").to_string(),
        Precision::Minute => dt.format("%Y-%m-%d %H:%M").to_string(),
        Precision::Second => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        Precision::Fraction => dt.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
    }
}

#[cfg(test)]
pub(crate) fn test_engine() -> std::sync::Arc<crate::timestamps::Engine> {
    std::sync::Arc::new(crate::timestamps::Engine::compile(
        &crate::timestamps::builtin_configs(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::INFO;
    use crate::timestamps::Stamper;

    fn no_engine() -> Engine {
        crate::code::no_level_engine()
    }

    fn nc() -> crate::columns::Engine {
        crate::columns::Engine::compile(&[], &[])
    }

    fn plain_stamper() -> Stamper {
        Stamper::new(test_engine(), Some(1_700_000_000_000), 0)
    }

    #[test]
    fn stamps_only_the_batch_it_belongs_to() {
        // 跟随读到的行带上接收时间;历史加载(at=None)的行不编造时间
        let eng = no_engine();
        let mut st = LineStore::new(100);
        let mut stamp = plain_stamper();
        st.push_bytes(
            b"a\nb\n",
            &eng,
            &nc(),
            Some(1_700_000_000_000),
            Some(&mut stamp),
            0,
        );
        st.push_bytes(b"c\n", &eng, &nc(), None, Some(&mut stamp), 0);
        assert_eq!(st.lines[0].at_ms(), Some(1_700_000_000_000));
        assert_eq!(st.lines[1].at_ms(), Some(1_700_000_000_000));
        assert_eq!(st.lines[2].at_ms(), None);
        // reset_with / 分隔行一律不带接收时间
        st.reset_with(b"d\n", 0, &eng, &nc(), None);
        st.insert_separator(crate::i18n::t("banner.rotation_short"));
        assert_eq!(st.lines[0].at_ms(), None);
        assert_eq!(st.lines[1].at_ms(), None);
    }

    #[test]
    fn counts_of_only_sums_enabled_sources() {
        // 时间线来源开关:级别计数只汇总参与中的来源
        let cfg = crate::level::builtin_configs();
        let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
        let mut st = LineStore::new(100);
        st.push_bytes(b"ERROR a\nINFO b\n", &eng, &nc(), None, None, 0);
        st.push_bytes(b"ERROR c\n  stack\nWARN d\n", &eng, &nc(), None, None, 1);

        let all = st.counts_of(&[true, true], false);
        assert_eq!(all[crate::level::ERROR as usize], 2);
        assert_eq!(all[crate::level::INFO as usize], 1);
        assert_eq!(all[crate::level::WARN as usize], 1);

        let first = st.counts_of(&[true, false], false);
        assert_eq!(first[crate::level::ERROR as usize], 1);
        assert_eq!(first[crate::level::INFO as usize], 1);
        assert_eq!(first[crate::level::WARN as usize], 0);

        let second = st.counts_of(&[false, true], false);
        assert_eq!(second[crate::level::ERROR as usize], 1);
        assert_eq!(second[crate::level::WARN as usize], 1);
        // 跟随口径下,无级别续行计入同一来源上一条已知级别
        let follow = st.counts_of(&[false, true], true);
        assert_eq!(follow[crate::level::ERROR as usize], 2);
    }

    #[test]
    fn source_counts_survive_merge_and_retain() {
        // 整体并入 / 删除来源后,按来源计数仍然正确
        let cfg = crate::level::builtin_configs();
        let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
        let mut src = LineStore::new(100);
        src.push_bytes(b"ERROR a\nINFO b\n", &eng, &nc(), None, None, 0);
        let block = std::mem::take(&mut src.lines);
        let mut st = LineStore::new(100);
        st.adopt_block(block, Vec::new(), 1);
        let only1 = st.counts_of(&[false, true], false);
        assert_eq!(only1[crate::level::ERROR as usize], 1);
        assert_eq!(only1[crate::level::INFO as usize], 1);

        st.retain_src(1);
        assert!(st.counts_of(&[true, true], false).iter().all(|c| *c == 0));
    }

    #[test]
    fn unlevelled_lines_inherit_previous_level() {
        // 无级别续行沿用上一条已知级别;分隔行之后重新开始;文件开头没有可跟随的级别
        let cfg = crate::level::builtin_configs();
        let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
        let mut st = LineStore::new(100);
        st.push_bytes(
            b"ERROR boom\n  at a\n  at b\nINFO ok\n  detail\n",
            &eng,
            &nc(),
            None,
            None,
            0,
        );
        st.insert_separator("rotated");
        st.push_bytes(b"  orphan\n", &eng, &nc(), None, None, 0);

        let inh: Vec<u8> = st.lines.iter().map(|l| l.inherit).collect();
        assert_eq!(
            inh,
            vec![
                crate::level::ERROR,
                crate::level::ERROR,
                crate::level::ERROR,
                crate::level::INFO,
                crate::level::INFO,
                crate::level::SEP,
                crate::level::NONE,
            ]
        );
        assert_eq!(st.counts[crate::level::NONE as usize], 4);
        assert_eq!(st.follow_counts[crate::level::ERROR as usize], 3);
        assert_eq!(st.follow_counts[crate::level::INFO as usize], 2);

        // 重判定后继承链同步重算:只保留 INFO 规则,原 ERROR 行变为无级别
        let only_info = crate::level::LevelConfig {
            id: "test-info".into(),
            name: "test-info".into(),
            enabled: true,
            built_in: false,
            rules: vec![crate::level::Rule {
                auto: true,
                level: crate::level::INFO,
                regex: r"\b(INFO)\b".into(),
                flags: "".into(),
            }],
        };
        let eng2 = crate::level::Engine::compile_ids(&[only_info], &["test-info".to_string()]);
        let n = st.lines.len();
        st.relevel_range(&eng2, &nc(), 0, n);
        assert_eq!(st.follow_counts[crate::level::ERROR as usize], 0);
        assert_eq!(st.follow_counts[crate::level::INFO as usize], 2);
        assert_eq!(
            st.lines[0].inherit,
            crate::level::NONE,
            "开头没有已知级别可跟随"
        );
    }

    #[test]
    fn ansi_sequences_are_stripped_before_level_detection() {
        let cfg = crate::level::builtin_configs();
        let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
        let mut st = LineStore::new(10);
        st.push_bytes(b"\x1b[31mERROR\x1b[0m boom\n", &eng, &nc(), None, None, 0);

        assert_eq!(&*st.lines[0].text, "ERROR boom");
        assert_eq!(st.lines[0].level, crate::level::ERROR);
        assert_eq!(st.lines[0].ansi.len(), 1);
        assert_eq!(st.lines[0].ansi[0].start, 0);
        assert_eq!(st.lines[0].ansi[0].end, 5);
        assert_eq!(st.counts[crate::level::ERROR as usize], 1);
    }

    #[test]
    fn formats_local_time_with_millis() {
        let cst = 8 * 3600; // UTC+8
        assert_eq!(fmt_local_time(0, cst), "08:00:00.000");
        assert_eq!(fmt_local_time(1_700_000_000_123, cst), "06:13:20.123");
        assert_eq!(fmt_local_time(0, 0), "00:00:00.000");
    }

    #[test]
    fn merged_blocks_are_ordered_and_mid_insert_shifts_tail() {
        let mut st = LineStore::new(100);
        let mk = |ts: i64, text: &str, src: u8| Line {
            text: text.into(),
            ansi: Box::default(),
            level: NONE,
            inherit: NONE,
            at: NONE_TS,
            ts,
            est: false,
            src,
            ts_end: TS_END_NONE,
            ts_prec: crate::timestamps::Precision::Fraction,
            ts_fact: crate::timestamps::FactParts::none(),
        };
        // 源 0 先来两批
        assert_eq!(
            st.insert_block(vec![mk(10, "a", 0), mk(20, "b", 0)], Vec::new()),
            0
        );
        // 源 1 的行插到中间
        let pos = st.insert_block(vec![mk(15, "c", 1)], Vec::new());
        assert_eq!(pos, 1);
        let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["a", "c", "b"]);
        // 同一毫秒按来源号排,保证确定性
        st.insert_block(vec![mk(20, "d", 1)], Vec::new());
        let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["a", "c", "b", "d"]);
        assert_eq!(st.counts[NONE as usize], 4);
    }

    #[test]
    fn separators_stay_at_tail_and_survive_merging() {
        let mut st = LineStore::new(100);
        let line = |ts: i64, text: &str| Line {
            text: text.into(),
            ansi: Box::default(),
            level: NONE,
            inherit: NONE,
            at: NONE_TS,
            ts,
            est: false,
            src: 0,
            ts_end: TS_END_NONE,
            ts_prec: crate::timestamps::Precision::Fraction,
            ts_fact: crate::timestamps::FactParts::none(),
        };
        st.insert_block(vec![line(100, "a")], Vec::new());
        st.insert_separator("rotated");
        st.insert_block(vec![line(90, "late")], Vec::new());
        let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["late", "a", "rotated"]);
    }

    #[test]
    fn adopted_block_is_remapped_and_merged_by_time() {
        // 聚合:A 标签的行接管成源 1,与源 0 按时间交错,来源号全部改写
        let mut st = LineStore::new(100);
        let line = |ts: i64, text: &str, src: u8| Line {
            text: text.into(),
            ansi: Box::default(),
            level: NONE,
            inherit: NONE,
            at: NONE_TS,
            ts,
            est: false,
            src,
            ts_end: TS_END_NONE,
            ts_prec: crate::timestamps::Precision::Fraction,
            ts_fact: crate::timestamps::FactParts::none(),
        };
        st.adopt_block(vec![line(10, "a1", 0), line(30, "a2", 0)], Vec::new(), 0);
        st.adopt_block(vec![line(20, "b1", 9), line(25, "b2", 9)], Vec::new(), 1);
        let texts: Vec<&str> = st.lines.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["a1", "b1", "b2", "a2"]);
        assert!(st.lines.iter().all(|l| l.src <= 1));
        assert_eq!(st.counts[NONE as usize], 4);
    }

    #[test]
    fn retain_src_drops_only_that_source_and_recounts() {
        let mut st = LineStore::new(100);
        let line = |text: &str, src: u8| Line {
            text: text.into(),
            ansi: Box::default(),
            level: INFO,
            inherit: INFO,
            at: NONE_TS,
            ts: 1,
            est: false,
            src,
            ts_end: TS_END_NONE,
            ts_prec: crate::timestamps::Precision::Fraction,
            ts_fact: crate::timestamps::FactParts::none(),
        };
        st.insert_block(vec![line("a", 0), line("b", 1)], Vec::new());
        st.retain_src(1);
        assert_eq!(st.len(), 1);
        assert_eq!(st.counts[INFO as usize], 1);
    }

    #[test]
    fn two_sources_merge_by_time_without_mixing_inheritance() {
        // 两个来源交替追加:按时间并入,级别/时间继承各自独立
        let cfg = crate::level::builtin_configs();
        let eng = crate::level::Engine::compile_ids(&cfg, &["builtin-words".to_string()]);
        let mut st = LineStore::new(1000);
        let mut a = Stamper::new(test_engine(), Some(1_700_000_000_000), 0);
        let mut b = Stamper::new(test_engine(), Some(1_700_000_000_000), 0);
        let (mut pa, mut pb) = (NONE, NONE);

        let mut block_a: Vec<Line> = vec![
            annotate(
                "2026-11-25T09:30:03Z ERROR boom".to_string(),
                &eng,
                &nc(),
                Some(&mut a),
                None,
                0,
                &mut pa,
            )
            .0,
            annotate(
                "  at Foo.java:42".to_string(),
                &eng,
                &nc(),
                Some(&mut a),
                None,
                0,
                &mut pa,
            )
            .0,
        ];
        st.insert_block(std::mem::take(&mut block_a), Vec::new());

        let block_b = vec![
            annotate(
                "2026-11-25T09:30:01Z INFO started".to_string(),
                &eng,
                &nc(),
                Some(&mut b),
                None,
                1,
                &mut pb,
            )
            .0,
            annotate(
                "2026-11-25T09:30:05Z INFO ready".to_string(),
                &eng,
                &nc(),
                Some(&mut b),
                None,
                1,
                &mut pb,
            )
            .0,
        ];
        // 源 1 的历史整体晚到:插到源 0 的时间前面/中间
        assert_eq!(st.insert_block(block_b, Vec::new()), 0);

        let texts: Vec<(&str, u8)> = st.lines.iter().map(|l| (l.text.as_ref(), l.src)).collect();
        assert_eq!(texts[0].1, 1);
        assert_eq!(texts[1].0, "2026-11-25T09:30:03Z ERROR boom");
        assert_eq!(texts[2].0, "  at Foo.java:42");
        assert_eq!(texts[3].1, 1);
        // 续行的时间与级别都继承同一个来源
        assert_eq!(st.lines[2].ts, st.lines[1].ts);
        assert!(st.lines[2].est);
        assert_eq!(st.lines[2].inherit, crate::level::ERROR);
        assert_eq!(st.lines[3].level, crate::level::INFO);
    }

    #[test]
    fn line_struct_stays_slim() {
        // 内存优化的回归锚点:Line 64B,AnsiSpan 20B(打包样式)。
        //
        // 56B → 64B 的由来:新增 ts_prec(时间精度,1 字节)时原布局已恰好占满
        // 56B(8 的倍数),再加 1 字节即跳一档对齐。收益是表格时间列能按原文粒度
        // 显示(不编造毫秒),代价约 8B/行(20 万行 ≈ 1.6MB)。
        // 另:把 ts_prec 打包进 ts_end 的高位可回到 56B,但会让偏移读写处处做位运算,
        // 可读性代价大于这点收益,故不采用。若将来字段再涨,请一并复核该决定。
        assert_eq!(std::mem::size_of::<Line>(), 64);
        assert_eq!(std::mem::size_of::<crate::ansi::AnsiSpan>(), 20);
    }

    #[test]
    fn inferred_parts_are_marked_for_dimming() {
        use crate::timestamps::{FactParts, Precision};
        let cst = 8 * 3600;
        // 原文完整(年月日时分秒毫秒都有):无推断段,不淡显
        let (t, inf) = fmt_time_with_facts(
            1_700_000_000_123,
            cst,
            Precision::Fraction,
            FactParts::all_fact(),
        );
        assert_eq!(t, "2023-11-15 06:13:20.123");
        assert!(inf.is_empty(), "全部来自原文时不应有推断段");

        // syslog 类:月日是原文,年是推算 → 年的 4 个字符淡显
        let mut f = FactParts::default();
        f.insert(FactParts::MONTH_DAY);
        f.insert(FactParts::TIME);
        let (t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Second, f);
        assert_eq!(t, "2023-11-15 06:13:20");
        assert_eq!(inf, vec![0..4], "只有年份段是推断");

        // 只有时刻(日期全推算):年月日淡显,时刻保留原文色
        let mut f = FactParts::default();
        f.insert(FactParts::TIME);
        let (_t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Second, f);
        assert_eq!(inf, vec![0..4, 5..7, 8..10], "年月日三段为推断");

        // 到秒但原文无毫秒:不显示毫秒(无推断段在该位置)
        let (t, inf) = fmt_time_with_facts(
            1_700_000_000_000,
            cst,
            Precision::Second,
            FactParts::all_fact(),
        );
        assert_eq!(t, "2023-11-15 06:13:20");
        assert!(inf.is_empty());

        // 毫秒为推算(原文到秒,格式仍显示毫秒时):仅毫秒段淡显
        let mut f = FactParts::default();
        f.insert(FactParts::YEAR);
        f.insert(FactParts::MONTH_DAY);
        f.insert(FactParts::TIME);
        let (_t, inf) = fmt_time_with_facts(1_700_000_000_000, cst, Precision::Fraction, f);
        assert_eq!(inf, vec![20..23], "毫秒段为推断");
    }

    #[test]
    fn ts_end_marks_the_raw_timestamp_prefix() {
        // 表格视图剥离的依据:有行内时间戳时记录结束偏移,续行/无时间行不剥离
        let eng = no_engine();
        let mut st = LineStore::new(100);
        let mut stamp = plain_stamper();
        st.push_bytes(
            b"2026-11-25T09:30:01Z hello\nno stamp here\n",
            &eng,
            &nc(),
            None,
            Some(&mut stamp),
            0,
        );
        assert_eq!(st.lines[0].ts_end, 20);
        assert_eq!(st.lines[1].ts_end, crate::timestamps::TS_END_NONE);
        // 分隔行同样没有可剥离前缀
        st.insert_separator("rotated");
        assert_eq!(st.lines[2].ts_end, crate::timestamps::TS_END_NONE);
    }

    #[test]
    fn field_spans_stay_parallel_across_operations() {
        // 扩展列提取结果与行平行:追加、并入、环形丢弃、按源清理后都不错位
        let cfgs = vec![crate::columns::ColumnConfig {
            id: "pid".into(),
            name: "pid".into(),
            regex: r"pid=(?<v>\d+)".into(),
            enabled: true,
            width: 0.0,
            ellipsis: crate::columns::Ellipsis::default(),
        }];
        let cols = crate::columns::Engine::compile(&cfgs, &["pid".to_string()]);
        let eng = no_engine();
        let mut st = LineStore::new(100);
        st.push_bytes(b"pid=1 a\nplain\npid=2 b\n", &eng, &cols, None, None, 0);
        assert_eq!(st.fields.len(), 3);
        assert_eq!(st.fields[0].as_ref(), [(0u8, 4u32, 5u32)]);
        assert!(st.fields[1].is_empty());

        // 中间插入块:提取结果随行同位置并入(全部无时间时按原有顺序追加在尾部)
        let mut prev = NONE;
        let (l, f) = annotate(
            "pid=9 mid".to_string(),
            &eng,
            &cols,
            None,
            None,
            1,
            &mut prev,
        );
        st.insert_block(vec![l], vec![f]);
        let mid = st
            .lines
            .iter()
            .position(|l| l.text.as_ref() == "pid=9 mid")
            .unwrap();
        assert_eq!(st.fields[mid].as_ref(), [(0u8, 4u32, 5u32)]);
        assert_eq!(st.fields.len(), st.lines.len());

        // 环形丢弃:平行表同步缩短
        st.max_lines = 2;
        st.push_bytes(b"pid=3 c\n", &eng, &cols, None, None, 0);
        assert_eq!(st.fields.len(), st.lines.len());
        assert!(st.fields.iter().all(|f| f.len() == 1));

        // 按源清理:行与提取结果一起消失
        st.retain_src(0);
        assert_eq!(st.fields.len(), st.lines.len());
        st.clear();
        assert!(st.fields.is_empty());
    }

    #[test]
    fn byte_budget_drops_oldest_lines() {
        // 字节预算:纯文本累计超过上限时从头丢弃,至少保留最后一行
        let eng = no_engine();
        let mut st = LineStore::new(1000);
        st.max_bytes = 8;
        st.push_bytes(b"aaaa\nbbbb\ncccc\n", &eng, &nc(), None, None, 0);
        assert_eq!(st.len(), 2, "12B 文本超出 8B 预算,应从头丢弃到只剩 2 行");
        assert_eq!(st.dropped, 1);
        assert!(st.text_bytes <= 8);

        // 行数上限仍然同时生效
        st.max_bytes = 0;
        st.max_lines = 1;
        st.push_bytes(b"dddd\n", &eng, &nc(), None, None, 0);
        assert!(st.len() <= 1);
    }

    #[test]
    fn heap_bytes_tracks_lines_and_text() {
        let eng = no_engine();
        let mut st = LineStore::new(100);
        assert_eq!(st.heap_bytes(), 0);
        st.push_bytes(b"hello\n", &eng, &nc(), None, None, 0);
        let expect = std::mem::size_of::<Line>() * st.lines.capacity() + 5;
        assert_eq!(st.heap_bytes(), expect);
    }

    #[test]
    fn splitter_partial_transfer_keeps_tail() {
        // 标签被并入时间线:未成行的尾巴要交给新成员的切行器,不能丢
        let mut a = LineSplitter::new();
        assert_eq!(a.push(b"done\nhalf"), vec!["done".to_string()]);
        let rest = a.take();
        assert_eq!(rest, b"half".to_vec());
        assert!(a.push(b"x").is_empty());
        let mut b = LineSplitter::new();
        b.adopt(rest);
        assert_eq!(b.push(b"-more\n"), vec!["half-more".to_string()]);
    }

    #[test]
    fn splitter_keeps_partial_line_across_batches() {
        let mut sp = LineSplitter::new();
        assert!(sp.push(b"abc").is_empty());
        let v = sp.push(b"def\nxy");
        assert_eq!(v, vec!["abcdef".to_string()]);
        assert_eq!(sp.push(b"z\n"), vec!["xyz".to_string()]);
    }
}
