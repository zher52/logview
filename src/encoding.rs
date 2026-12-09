// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 字符编码:编码清单、名称解析与流式解码(worker 侧把原始字节转成 UTF-8)
//!
//! 自动识别顺序:BOM → 严格 UTF-8 校验(命中则直通,零转换)→ chardetng 猜测
//! (映射到支持清单,猜测不出时兜底 Windows-1252)。自动识别失效时由 UI 显式
//! 指定编码并重建 worker。每个来源持有一个 [`StreamDecoder`],时间线聚合时
//! 各来源的编码互不影响。

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{CoderResult, Decoder, Encoding as RsEncoding, WINDOWS_1252};

/// 单块解码用的栈上搬运缓冲(避免按输入长度放大输出预留)
const WALK_BUF: usize = 8 * 1024;
/// 自动识别的采样上限:到达即判定;小于此量的流由 worker 在流结束/首载完成时
/// 调 [`StreamDecoder::finish_sampling`] 收口并取回缓冲内容
const SAMPLE_MAX: usize = 16 * 1024;

/// 支持显式选择的编码(UTF-8 是缺省直通,不在此列)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoding {
    Gb18030,
    Big5,
    ShiftJis,
    EucJp,
    EucKr,
    Windows1252,
    Windows1251,
    Koi8R,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    /// 菜单顺序:中文用户优先 GB18030,俄语用户 Windows-1251/KOI8-R 在后
    pub const ALL: &'static [Encoding] = &[
        Encoding::Gb18030,
        Encoding::Big5,
        Encoding::ShiftJis,
        Encoding::EucJp,
        Encoding::EucKr,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Windows1252,
        Encoding::Windows1251,
        Encoding::Koi8R,
    ];

    /// 规范名(展示与参数传递用,与 WHATWG 名称一致)
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Gb18030 => "GB18030",
            Encoding::Big5 => "Big5",
            Encoding::ShiftJis => "Shift_JIS",
            Encoding::EucJp => "EUC-JP",
            Encoding::EucKr => "EUC-KR",
            Encoding::Windows1252 => "Windows-1252",
            Encoding::Windows1251 => "Windows-1251",
            Encoding::Koi8R => "KOI8-R",
            Encoding::Utf16Le => "UTF-16LE",
            Encoding::Utf16Be => "UTF-16BE",
        }
    }

    /// 按名称解析(大小写不敏感,接受常见别名)
    pub fn parse(s: &str) -> Option<Encoding> {
        let lower = s.trim().to_ascii_lowercase();
        Some(match lower.as_str() {
            "gb18030" | "gbk" | "gb2312" => Encoding::Gb18030,
            "big5" | "big5-hkscs" => Encoding::Big5,
            "shift_jis" | "sjis" | "cp932" | "windows-31j" => Encoding::ShiftJis,
            "euc-jp" | "eucjp" => Encoding::EucJp,
            "euc-kr" | "euckr" | "cp949" => Encoding::EucKr,
            "windows-1252" | "cp1252" | "latin1" | "iso-8859-1" => Encoding::Windows1252,
            "windows-1251" | "cp1251" => Encoding::Windows1251,
            "koi8-r" => Encoding::Koi8R,
            "utf-16le" | "utf-16" | "utf16le" => Encoding::Utf16Le,
            "utf-16be" | "utf16be" => Encoding::Utf16Be,
            _ => return None,
        })
    }

    fn rs(self) -> &'static RsEncoding {
        RsEncoding::for_label(self.name().as_bytes()).unwrap_or(WINDOWS_1252)
    }
}

/// 小样本(≤4KiB)下 chardetng 不可靠:用「零替换解码」做结构校验缩小候选。
/// 用 `last=false` 解码以容忍流中截断的悬挂首字节;返回所有候选名。
fn cjk_candidates(body: &[u8]) -> Vec<&'static str> {
    const CANDIDATES: [&RsEncoding; 5] = [
        encoding_rs::GB18030,
        encoding_rs::BIG5,
        encoding_rs::SHIFT_JIS,
        encoding_rs::EUC_JP,
        encoding_rs::EUC_KR,
    ];
    let mut valid: Vec<&'static str> = Vec::new();
    for enc in CANDIDATES {
        let mut dec = enc.new_decoder();
        let mut out = String::new();
        let mut buf = String::with_capacity(body.len() + 8);
        let mut src = body;
        let mut any_errors = false;
        loop {
            let (result, read, had_errors) = dec.decode_to_string(src, &mut buf, false);
            out.push_str(&buf);
            buf.clear();
            src = &src[read..];
            any_errors |= had_errors;
            match result {
                CoderResult::InputEmpty => break,
                CoderResult::OutputFull => continue,
            }
        }
        // 至少解出两个非 ASCII 字符才像 CJK 文本(纯 ASCII 已在前面拦截)
        if !any_errors && out.chars().filter(|ch| !ch.is_ascii()).count() >= 2 {
            valid.push(enc.name());
        }
    }
    valid
}

/// 采样流首字节判定编码;返回 (规范名, 流首需跳过的 BOM 字节数)
fn detect(sample: &[u8]) -> (&'static str, usize) {
    if sample.starts_with(&[0xFF, 0xFE]) {
        return ("UTF-16LE", 2);
    }
    if sample.starts_with(&[0xFE, 0xFF]) {
        return ("UTF-16BE", 2);
    }
    // UTF-8 BOM:主体合法则直通(跳过 BOM),否则按主体交给探测器
    let body = sample
        .strip_prefix(&[0xEF, 0xBB, 0xBF][..])
        .unwrap_or(sample);
    let bom_len = sample.len() - body.len();
    if std::str::from_utf8(body).is_ok() {
        return ("UTF-8", bom_len);
    }
    // chardetng 1.0 把两个隐式开关改为显式枚举:ISO-2022-JP 沿用 0.1.x 的默认(允许),
    // UTF-8 猜测与旧版 `guess(None, true)` 等价
    let mut d = EncodingDetector::new(Iso2022JpDetection::Allow);
    d.feed(body, true);
    let guess = Encoding::parse(d.guess(None, Utf8Detection::Allow).name())
        .map(|e| e.name())
        .unwrap_or("Windows-1252");
    // 小样本(≤4KiB)chardetng 不可靠:结构校验唯一命中才覆盖猜测;
    // 猜测落到兜底(Windows-1252 = 无信心)而 CJK 候选存在时,按 GB18030 优先兜底
    // (中文优先的应用定位;识别错误的场景由 UI 的手动切换兜住)
    if body.len() <= 4096 {
        let cands = cjk_candidates(body);
        if cands.len() == 1 {
            return (cands[0], bom_len);
        }
        if cands.contains(&guess) {
            return (guess, bom_len);
        }
        if guess == "Windows-1252" && !cands.is_empty() {
            return ("GB18030", bom_len);
        }
    }
    (guess, bom_len)
}

/// 流式解码器:worker 持有,把来源的原始字节推成 UTF-8 字节流。
///
/// - 自动模式先采样流首 ≤16KiB 判定编码,判定前暂存字节(输出为空),
///   worker 在流结束/首载完成时调 [`StreamDecoder::finish_sampling`] 收口取回;
/// - 显式 UTF-8 直通(仅剥流首 BOM,零转换);
/// - 其余经 encoding_rs 解码,跨块保留不完整的多字节序列。
pub struct StreamDecoder {
    /// None = UTF-8 直通
    inner: Option<Decoder>,
    /// 直通模式下待剥的 UTF-8 BOM(仅流首一次)
    bom_pending: bool,
    /// 自动识别采样缓冲(判定后清空)
    sample: Vec<u8>,
    /// 编码已判定(显式指定时构造即判定)
    resolved: bool,
    /// 判定出的规范名(UI 展示用);None = 尚未判定
    name: Option<&'static str>,
}

impl StreamDecoder {
    /// `choice`:None = 自动识别;Some("utf-8") = 强制 UTF-8 直通;其余按 [`Encoding::parse`]
    pub fn new(choice: Option<&str>) -> Self {
        match choice.and_then(Encoding::parse) {
            Some(enc) => Self {
                inner: Some(enc.rs().new_decoder()),
                bom_pending: false,
                sample: Vec::new(),
                resolved: true,
                name: Some(enc.name()),
            },
            None if choice.is_some_and(|c| c.eq_ignore_ascii_case("utf-8")) => Self {
                inner: None,
                bom_pending: true,
                sample: Vec::new(),
                resolved: true,
                name: Some("UTF-8"),
            },
            None => Self {
                inner: None,
                bom_pending: false,
                sample: Vec::new(),
                resolved: false,
                name: None,
            },
        }
    }

    /// 是否仍在采样(尚未输出任何内容);仅测试用于断言判定时机
    #[cfg(test)]
    pub fn is_sampling(&self) -> bool {
        !self.resolved
    }

    /// 已判定的编码名;None = 尚未判定
    pub fn encoding_name(&self) -> Option<&'static str> {
        self.name
    }

    /// 收口采样(流结束或首载完成):返回缓冲字节的解码结果;
    /// 缓冲为空则保持采样(等真实数据到来再判定)
    pub fn finish_sampling(&mut self) -> Vec<u8> {
        if !self.resolved {
            if self.sample.is_empty() {
                return Vec::new();
            }
            self.resolve();
        }
        if self.sample.is_empty() {
            return Vec::new();
        }
        let first = std::mem::take(&mut self.sample);
        self.decode_one(&first, false)
    }

    fn resolve(&mut self) {
        self.resolved = true;
        let (name, bom_len) = detect(&self.sample);
        self.name = Some(name);
        self.inner = if name == "UTF-8" && bom_len == 0 {
            None // 无 BOM 的合法 UTF-8:直通
        } else {
            let enc = RsEncoding::for_label(name.as_bytes()).unwrap_or(WINDOWS_1252);
            Some(enc.new_decoder_with_bom_removal())
        };
        if bom_len > 0 {
            // BOM 字节已由解码语义处理,不再进解码器
            self.sample.drain(..bom_len);
        }
    }

    /// 推入原始字节,返回 UTF-8 字节(采样未完成时返回空)。
    /// `eof` 表示流到此结束,用于冲刷解码器残余字节。
    pub fn push(&mut self, raw: &[u8], eof: bool) -> Vec<u8> {
        if !self.resolved {
            let room = SAMPLE_MAX.saturating_sub(self.sample.len());
            let consumed = if eof { raw.len() } else { room.min(raw.len()) };
            self.sample.extend_from_slice(&raw[..consumed]);
            if !eof && self.sample.len() < SAMPLE_MAX {
                return Vec::new();
            }
            self.resolve();
            let first = std::mem::take(&mut self.sample);
            let mut out = self.decode_one(&first, false);
            out.extend_from_slice(&self.decode_one(&raw[consumed..], eof));
            return out;
        }
        self.decode_one(raw, eof)
    }

    fn decode_one(&mut self, raw: &[u8], last: bool) -> Vec<u8> {
        match self.inner.as_mut() {
            None => {
                // 直通:剥流首 UTF-8 BOM
                let mut body = raw;
                if self.bom_pending {
                    if body.starts_with(&[0xEF, 0xBB, 0xBF]) {
                        body = &body[3..];
                    }
                    if !body.is_empty() {
                        self.bom_pending = false;
                    }
                }
                body.to_vec()
            }
            Some(dec) => decode_chunk(dec, raw, last),
        }
    }
}

/// 把 UTF-8 文本按指定编码编码为字节(保存回写用)
///
/// `name` 为空/未知时按 UTF-8;`bom` 为真时前置 UTF-8 BOM(仅对 UTF-8 有意义)。
/// 编码无法表示的字符由 encoding_rs 替换为数值引用。
pub fn encode_bytes(name: &str, text: &str, bom: bool) -> Vec<u8> {
    let mut out = if bom {
        vec![0xEF, 0xBB, 0xBF]
    } else {
        Vec::new()
    };
    match Encoding::parse(name) {
        Some(enc) => {
            let (cow, _, _) = enc.rs().encode(text);
            out.extend_from_slice(&cow);
        }
        None => out.extend_from_slice(text.as_bytes()),
    }
    out
}

/// 目标编码里第一个无法表示的字符在 `text` 中的**字符下标**(UTF-8 字符计数)。
///
/// 供 CSV 文档保存前校验:无法表示时中止保存并定位到具体单元格,
/// 而不是像 [`encode_bytes`] 那样静默替换成数值引用。
pub fn first_unencodable(name: &str, text: &str) -> Option<usize> {
    // UTF-8(或缺省/未知名)不在 Encoding 清单里,parse 返回 None 即「都能表示」
    let enc = Encoding::parse(name)?;
    for (i, ch) in text.chars().enumerate() {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        let (_, _, had_errors) = enc.rs().encode(s);
        if had_errors {
            return Some(i);
        }
    }
    None
}

/// 逐段搬运解码:decode_to_utf8 的输出缓冲固定,InputEmpty/OutputFull 循环消费;
/// 无效序列已在内部替换为 U+FFFD(返回值末位标记有过替换)
fn decode_chunk(dec: &mut Decoder, raw: &[u8], last: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len() + 8);
    let mut buf = [0u8; WALK_BUF];
    let mut src = raw;
    loop {
        let (result, read, written, _) = dec.decode_to_utf8(src, &mut buf, last);
        out.extend_from_slice(&buf[..written]);
        src = &src[read..];
        match result {
            CoderResult::InputEmpty => break,
            CoderResult::OutputFull => continue,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc_bytes(label: &str, text: &str) -> Vec<u8> {
        let enc = RsEncoding::for_label(label.as_bytes()).unwrap();
        let (cow, _, _) = enc.encode(text);
        cow.into_owned()
    }

    #[test]
    fn parse_accepts_common_aliases() {
        assert_eq!(Encoding::parse("gbk"), Some(Encoding::Gb18030));
        assert_eq!(Encoding::parse("CP932"), Some(Encoding::ShiftJis));
        assert_eq!(Encoding::parse("latin1"), Some(Encoding::Windows1252));
        assert_eq!(Encoding::parse("utf-8"), None);
        assert_eq!(Encoding::parse("nope"), None);
    }

    #[test]
    fn explicit_utf8_passthrough_and_bom_strip() {
        let mut d = StreamDecoder::new(Some("utf-8"));
        assert_eq!(d.encoding_name(), Some("UTF-8"));
        let out = d.push("\u{feff}hello".as_bytes(), false);
        assert_eq!(out, b"hello");
        let out = d.push(" 世界".as_bytes(), true);
        assert_eq!(out, " 世界".as_bytes());
    }

    #[test]
    fn auto_detects_strict_utf8() {
        let mut d = StreamDecoder::new(None);
        assert!(d.is_sampling());
        let out = d.push("plain ascii log line\n".as_bytes(), false);
        assert!(out.is_empty(), "采样未满 16KiB 前不输出");
        let out = d.finish_sampling();
        assert_eq!(String::from_utf8_lossy(&out), "plain ascii log line\n");
        assert_eq!(d.encoding_name(), Some("UTF-8"));
        let out = d.push("more\n".as_bytes(), false);
        assert_eq!(out, b"more\n");
    }

    #[test]
    fn sampling_completes_on_full_sample() {
        let mut d = StreamDecoder::new(None);
        // 一次推入超过 16KiB 的合法 UTF-8:采样应立即完成并吐出字节
        let big = "x".repeat(SAMPLE_MAX + 100).into_bytes();
        let out = d.push(&big, false);
        assert_eq!(out.len(), big.len());
        assert!(!d.is_sampling());
    }

    #[test]
    fn auto_detects_gb18030_across_chunk_boundary() {
        let raw = enc_bytes(
            "gb18030",
            "第一行日志\n第二行日志\n第三行日志\n第四行日志\n",
        );
        let (head, tail) = raw.split_at(7); // 切在多字节序列中间
        let mut d = StreamDecoder::new(None);
        let out = d.push(head, false);
        assert!(out.is_empty(), "采样未完成");
        let head_out = d.finish_sampling();
        let tail_out = d.push(tail, true);
        let text = String::from_utf8(head_out).unwrap() + &String::from_utf8(tail_out).unwrap();
        assert_eq!(text, "第一行日志\n第二行日志\n第三行日志\n第四行日志\n");
        assert_eq!(d.encoding_name(), Some("GB18030"));
    }

    #[test]
    fn explicit_gbk_decodes_without_sampling() {
        let raw = enc_bytes("gbk", "中文内容\n");
        let mut d = StreamDecoder::new(Some("GBK"));
        let out = d.push(&raw, true);
        assert_eq!(String::from_utf8_lossy(&out), "中文内容\n");
        assert_eq!(d.encoding_name(), Some("GB18030"));
    }

    #[test]
    fn auto_detects_utf16le_bom() {
        // 注意:encoding_rs 的 encode() 对 UTF-16 按 WHATWG 规范退化为 UTF-8,
        // 这里手工构造 UTF-16LE 字节
        let mut raw: Vec<u8> = vec![0xFF, 0xFE]; // BOM
        for ch in "日志内容\n".chars() {
            raw.extend_from_slice(&(ch as u16).to_le_bytes());
        }
        let mut d = StreamDecoder::new(None);
        let out = d.push(&raw, false);
        assert!(out.is_empty(), "小样本等收口");
        let out = d.finish_sampling();
        assert_eq!(String::from_utf8_lossy(&out), "日志内容\n");
        assert_eq!(d.encoding_name(), Some("UTF-16LE"));
    }

    #[test]
    fn auto_detects_big5_on_large_sample() {
        // 采样 ≥16KiB 在 push 时即判定
        let raw = enc_bytes("big5", "中文日誌記錄。\n".repeat(3000).as_str());
        assert!(raw.len() > SAMPLE_MAX);
        let mut d = StreamDecoder::new(None);
        let out = d.push(&raw, false);
        assert!(!out.is_empty());
        assert_eq!(d.encoding_name(), Some("Big5"));
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("中文日誌記錄"), "识别失败: {text:?}");
    }

    #[test]
    fn auto_detects_windows1251() {
        let raw = enc_bytes(
            "windows-1251",
            "Сообщение из журнала\n".repeat(200).as_str(),
        );
        let mut d = StreamDecoder::new(None);
        let out = d.push(&raw, true);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Сообщение"), "识别失败: {text:?}");
        assert_eq!(d.encoding_name(), Some("Windows-1251"));
    }

    #[test]
    fn finish_with_empty_sample_stays_sampling() {
        let mut d = StreamDecoder::new(None);
        d.finish_sampling();
        assert!(d.is_sampling());
        // 后续数据到来仍走采样判定
        let out = d.push(enc_bytes("big5", "中文\n").as_slice(), false);
        assert!(out.is_empty());
        d.finish_sampling();
        assert!(d.encoding_name().is_some());
    }

    #[test]
    fn eof_flush_replaces_truncated_tail() {
        let raw = enc_bytes("shift_jis", "日本語のログ\n"); // 无换行结尾的截断模拟
        let mut d = StreamDecoder::new(Some("shift_jis"));
        let (head, _) = raw.split_at(raw.len() - 1); // 故意截断尾字节
        let out = d.push(head, false);
        let out2 = d.push(&[], true);
        let text = String::from_utf8_lossy(&out).to_string() + &String::from_utf8_lossy(&out2);
        assert!(text.starts_with("日本語のログ"), "冲刷失败: {text:?}");
    }
}
