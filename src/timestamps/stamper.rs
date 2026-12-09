// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 逐行时间戳推导:原文优先、继承同源上一条、锚点兜底

use super::*;

/// 时间戳推导状态(每个日志源一份)
#[derive(Clone)]
pub struct Stamper {
    engine: Arc<Engine>,
    /// 缺日期时用的基准日期(本地文件取 mtime,实时源取打开时刻)
    anchor: NaiveDate,
    /// 缺时区时假定的本地偏移(秒)
    offset: i32,
    /// 同源上一条已知时间戳
    prev: Option<i64>,
    /// 完全没有可继承值时的兜底(锚点时刻)
    fallback: Option<i64>,
    /// 是否允许按锚点推算缺年/缺日期(见 `Settings::infer_dates`)。
    /// 关闭时:原文没有年份或日期的行解析失败 → 该行无时间,不编造。
    infer_dates: bool,
}
impl Stamper {
    pub fn new(engine: Arc<Engine>, anchor_ms: Option<i64>, offset_secs: i32) -> Self {
        let anchor_ms = anchor_ms.filter(|v| *v > 0);
        let anchor = anchor_ms
            .map(|ms| local_date(ms, offset_secs))
            .unwrap_or_else(|| local_date(now_ms(), offset_secs));
        Self {
            engine,
            anchor,
            offset: offset_secs,
            prev: None,
            fallback: anchor_ms,
            infer_dates: true,
        }
    }
    /// 关闭日期推算(缺年/缺日期不再用锚点补齐);链式写法便于构造处使用
    pub fn without_date_inference(mut self) -> Self {
        self.infer_dates = false;
        self
    }
    /// 重新定位(历史加载 / 跳到末尾后,不能沿用旧序列的时间)
    pub fn reset(&mut self, anchor_ms: Option<i64>) {
        self.prev = None;
        if let Some(ms) = anchor_ms.filter(|v| *v > 0) {
            self.anchor = local_date(ms, self.offset);
            self.fallback = Some(ms);
        }
    }
    /// 设置「无继承值时的兜底时间」(实时批次用接收时间,历史加载不传)
    pub fn set_fallback(&mut self, ms: Option<i64>) {
        self.fallback = ms.filter(|v| *v > 0);
    }
    /// 给一行取时间:返回 `(Unix 毫秒, 是否为推算值)`(生产路径走 `stamp_end`)
    ///
    /// 原文有可识别时间 → 精确值;否则继承同源上一条 → 兜底 → None
    #[cfg(test)]
    pub fn stamp(&mut self, text: &str) -> Option<(i64, bool)> {
        if let Some((p, _)) = self.parse_span(text) {
            self.prev = Some(p.ms);
            return Some((p.ms, false));
        }
        let inherited = self.prev.or(self.fallback);
        if let Some(ms) = inherited {
            self.prev = Some(ms);
        }
        inherited.map(|ms| (ms, true))
    }
    /// 给一行取时间并给出时间戳原文的结束偏移(表格视图剥离前缀用)
    ///
    /// 返回 `(Unix 毫秒, 是否为推算值, 时间戳结束字节偏移)`;
    /// 推算值与完全无时间时偏移为 [`TS_END_NONE`](不剥离)。
    pub fn stamp_end(&mut self, text: &str) -> Stamp {
        if let Some((p, end)) = self.parse_span(text) {
            self.prev = Some(p.ms);
            return Stamp {
                ms: p.ms,
                est: false,
                end: end as u32,
                precision: p.precision,
                fact: p.fact,
            };
        }
        let inherited = self.prev.or(self.fallback);
        if let Some(ms) = inherited {
            self.prev = Some(ms);
        }
        match inherited {
            // 推算值:没有原文时间戳,精度按继承链上升(用上一行的层级即可)
            Some(ms) => Stamp {
                ms,
                est: true,
                end: TS_END_NONE,
                precision: Precision::Fraction,
                fact: FactParts::none(),
            },
            None => Stamp {
                ms: crate::lines::NONE_TS,
                est: false,
                end: TS_END_NONE,
                precision: Precision::Fraction,
                fact: FactParts::none(),
            },
        }
    }
    /// 行内时间戳解析:返回 `(解析结果, 结束字节偏移)`(偏移相对整行)
    pub(super) fn parse_span(&self, text: &str) -> Option<(Parsed, usize)> {
        if self.engine.is_empty() {
            return None;
        }
        let head = head_of_line(text);
        let bytes = head.as_bytes();
        for s in 0..bytes.len() {
            let c = bytes[s];
            let candidate = c.is_ascii_digit() || is_month_initial(c);
            if !candidate {
                continue;
            }
            if s > 0 {
                let prev = bytes[s - 1];
                // 词边界;`dur=12:34:56`、`1.2.3.4:80` 这类不是时间
                if !is_boundary(prev) || matches!(prev, b'=' | b'.' | b':' | b'/' | b'+' | b'-') {
                    continue;
                }
            }
            for f in &self.engine.formats {
                if let Some((p, end)) = self.parse_one(&head[s..], f) {
                    return Some((p, s + end));
                }
            }
        }
        None
    }
    fn parse_one(&self, sub: &str, f: &CompiledFormat) -> Option<(Parsed, usize)> {
        let m = f.re.find(sub)?;
        if !rest_ok(&sub[m.end()..]) {
            return None;
        }
        let mut c = ChronoParsed::new();
        if chrono_parse(&mut c, m.as_str(), StrftimeItems::new(&f.fmt)).is_err() {
            // 日志里毫秒分隔符有时是逗号(`09:30:01,500`),chrono 只认点号
            let fixed = comma_to_dot(m.as_str())?;
            c = ChronoParsed::new();
            chrono_parse(&mut c, &fixed, StrftimeItems::new(&f.fmt)).ok()?;
        }
        // syslog 这类没有年份:用锚点年份补齐(之后按「不晚于锚点太多」回退一年)
        // 缺年份(syslog 类):按锚点补当年。关闭日期推算时视为解析失败
        // (无从得知年份,编造会让人误信时间)
        let year_from_anchor = c.year.is_none() && c.month.is_some() && c.day.is_some();
        if year_from_anchor {
            if !self.infer_dates {
                return None;
            }
            c.year = Some(self.anchor.year());
        }
        let has_date = c.year.is_some() && c.month.is_some() && c.day.is_some();
        // 精度按「匹配到的原文」判定,而不是格式串:同一条格式(如 `%H:%M:%S%.f`)
        // 可能匹配到带/不带毫秒的两种原文,按原文才准确。
        let precision = precision_of(m.as_str(), has_date);
        // 各段来源:原文匹配文本里没有的段就是推算补的。注意 `has_date` 是补齐
        // 之后的结果,不能用来判断"原文是否有日期",所以这里看 year_from_anchor。
        let fact = {
            let mut f = FactParts::default();
            if !year_from_anchor {
                f.insert(FactParts::YEAR);
            }
            // 月日:原文里有日期(即使年份是补的,syslog 的 `Aug 17` 月日是原文)
            if c.month.is_some() && c.day.is_some() && (year_from_anchor || has_date) {
                f.insert(FactParts::MONTH_DAY);
            }
            if precision != Precision::Date {
                f.insert(FactParts::TIME);
            }
            if precision == Precision::Fraction {
                f.insert(FactParts::FRACTION);
            }
            f
        };
        let time = c.to_naive_time().ok()?;
        // 无日期(只有时刻):按锚点补当天。关闭推算时视为解析失败
        let date = if has_date {
            c.to_naive_date().ok()?
        } else {
            if !self.infer_dates {
                return None;
            }
            self.anchor
        };
        // 格式串以字面 `Z` 结尾(如 `%Y-%m-%dT%H:%M:%SZ`):chrono 不把它当时区,这里按 UTC 处理
        let utc_z = f.fmt.ends_with('Z') && !f.fmt.ends_with("%Z");
        let has_tz = c.offset.is_some() || utc_z;
        // chrono::format::Parsed 的 offset 已经是「秒」
        let off = if utc_z {
            0
        } else {
            c.offset.unwrap_or(self.offset)
        };
        let mut ms = date.and_time(time).and_utc().timestamp_millis() - off as i64 * 1000;
        if year_from_anchor {
            let anchor_start = self
                .anchor
                .and_hms_opt(0, 0, 0)?
                .and_utc()
                .timestamp_millis()
                - self.offset as i64 * 1000;
            if ms > anchor_start + DAY_MS {
                if let Some(d) = date.with_year(self.anchor.year() - 1) {
                    ms = d.and_time(time).and_utc().timestamp_millis() - off as i64 * 1000;
                }
            }
        }
        if !has_date {
            ms = self.roll_forward(ms);
        }
        Some((
            Parsed {
                ms,
                has_date,
                has_tz,
                precision,
                fact,
            },
            m.end(),
        ))
    }
    /// 跨午夜:同源下一条比上一条早半天以上,按次日处理
    pub(super) fn roll_forward(&self, mut ms: i64) -> i64 {
        if let Some(prev) = self.prev {
            while ms < prev - ROLLOVER_MS {
                ms += DAY_MS;
            }
        }
        ms
    }
}
