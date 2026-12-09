// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 行存储:字节并入、排序、过滤与环形上限

use super::*;

pub struct LineStore {
    pub lines: Vec<Line>,
    /// 按原始级别计数(关闭「跟随上一条已知级别」时使用)
    pub counts: [u64; 7],
    /// 按有效级别计数(开启跟随时使用,无级别行计入前一条已知级别)
    pub follow_counts: [u64; 7],
    /// 按来源的级别计数(时间线关闭某些来源时按参与来源汇总)
    pub(super) src_counts: Vec<[u64; 7]>,
    /// 按来源的有效级别计数(跟随模式)
    pub(super) src_follow: Vec<[u64; 7]>,
    pub max_lines: usize,
    /// 单标签字节预算(纯文本累计,0 = 不限):宽行日志的内存上限,超出后从头丢弃
    pub max_bytes: u64,
    /// 当前行文本总字节数(与 text_bytes 预算比较用)
    pub(super) text_bytes: u64,
    pub bytes_loaded: u64,
    pub total_size: u64,
    pub dropped: u64,
    /// 扩展列提取结果,与 `lines` 平行(同一操作序列同步增删);
    /// 未启用扩展列的标签恒为空 Vec,零额外分配
    pub fields: Vec<FieldSpans>,
    pub(super) splitter: LineSplitter,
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
    pub(super) fn rebuild_src_counts(&mut self) {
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
    pub(super) fn bump_src(&mut self, src: u8, level: u8, inherit: u8) {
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
