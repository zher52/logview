// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! tab_view 相关

use super::*;

impl Tab {
    /// 本标签页的文档视图类型(日志 / 代码 / CSV)
    pub(super) fn view(&self) -> DocView {
        if self.csv.is_some() {
            DocView::Csv
        } else if self.code.is_some() {
            DocView::Code
        } else {
            DocView::Log
        }
    }
    /// 日志标签页(既不是代码也不是 CSV 文档)
    pub(super) fn is_log(&self) -> bool {
        self.csv.is_none() && self.code.is_none()
    }
    /// 代码/配置文件标签页
    pub(super) fn is_code(&self) -> bool {
        self.code.is_some()
    }
    /// CSV/TSV 文档标签页
    pub(super) fn is_csv(&self) -> bool {
        self.csv.is_some()
    }
    pub fn csv_doc(&self) -> Option<&crate::csv::CsvDoc> {
        self.csv.as_deref()
    }
    pub fn csv_doc_mut(&mut self) -> Option<&mut crate::csv::CsvDoc> {
        self.csv.as_deref_mut()
    }
    /// CSV/TSV 文档标签页:表格 + 代码双面板,不启动 worker
    #[allow(clippy::too_many_arguments)]
    pub(super) fn csv_file(
        settings: &Settings,
        path: &str,
        text: String,
        bytes: Option<Vec<u8>>,
        encoding: &'static str,
        bom: bool,
        truncated: bool,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Tab {
        let mut t = Tab::blank(settings, rev, shared);
        t.welcome = false;
        t.title_id = None;
        t.title = std::path::Path::new(path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
        t.follow = false;
        t.no_follow = true;
        // CSV 有独立的表格渲染,不走日志的表格视图开关
        t.table = false;
        let prefer_tab = crate::csv::Delimiter::for_path(path) == Some(crate::csv::Delimiter::Tab);
        let doc = crate::csv::CsvDoc::load(
            std::path::PathBuf::from(path),
            crate::csv::CsvLoad {
                text,
                bytes,
                encoding,
                bom,
                delimiter: crate::csv::Delimiter::parse(&settings.csv.delimiter),
                header: crate::csv::HeaderMode::parse(&settings.csv.header),
                max_rows: settings.csv.max_rows.max(1),
                prefer_tab,
                truncated,
            },
        );
        t.csv = Some(Box::new(doc));
        // 记录磁盘指纹,用于保存前的外部修改检测
        if let Some(d) = t.csv_doc_mut() {
            let (mtime, len) = crate::csv::disk_state(&d.path);
            d.disk = crate::csv::DiskState { mtime, len };
        }
        t
    }
    /// 可识别为 CSV/TSV 文档时构造文档标签;否则返回 None(交给日志路径)
    ///
    /// 字节上限(设置 `csv.max_mb`)超出后截断读取并转为只读。
    pub(super) fn try_csv_tab(
        settings: &Settings,
        path: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) -> Option<Tab> {
        if !crate::csv::is_csv_path(path) {
            return None;
        }
        let meta = std::fs::metadata(path).ok()?;
        let max_bytes = settings.csv.max_mb.max(1) << 20;
        let (bytes, truncated) = if meta.len() > max_bytes {
            use std::io::Read as _;
            let f = std::fs::File::open(path).ok()?;
            let mut buf = Vec::with_capacity(max_bytes as usize);
            f.take(max_bytes).read_to_end(&mut buf).ok()?;
            (buf, true)
        } else {
            (std::fs::read(path).ok()?, false)
        };
        let mut dec = crate::encoding::StreamDecoder::new(None);
        let decoded = dec.push(&bytes, true);
        let encoding = dec.encoding_name().unwrap_or("UTF-8");
        let bom = bytes.starts_with(&[0xEF, 0xBB, 0xBF]);
        // 解码/二进制守卫失败也**不能**掉回日志视图(用户报过的 bug):
        // 按 UTF-8 lossy 打开,并把原因作为打开告警显示在 CSV 视图里。
        // 只有文件根本读不出来(metadata/read 失败)才返回 None,由日志路径报打开错误。
        let (text, mut note) = match String::from_utf8(decoded) {
            Ok(t) => (t, None),
            Err(e) => (
                String::from_utf8_lossy(e.as_bytes()).into_owned(),
                Some(i18n::tf(
                    "csv.open.decode_failed",
                    &[("enc", encoding.to_string())],
                )),
            ),
        };
        if Self::looks_binary(&text) {
            note = Some(i18n::t("csv.open.binary_like").to_string());
        }
        let mut t = Tab::csv_file(
            settings,
            path,
            text,
            Some(bytes),
            encoding,
            bom,
            truncated,
            rev,
            shared,
        );
        if let Some(msg) = note {
            if let Some(d) = t.csv_doc_mut() {
                d.issues.push(crate::csv::CsvIssue {
                    line: 0,
                    kind: crate::csv::CsvIssueKind::Open(msg),
                });
            }
        }
        Some(t)
    }
    pub(super) fn compile_search(&mut self) {
        let st = SearchState {
            query: self.query.clone(),
            regex: self.regex,
            case_sensitive: self.case_sensitive,
        };
        match search::compile(&st) {
            Ok(m) => {
                self.matcher = m;
                self.match_err = None;
            }
            Err(e) => {
                self.matcher = None;
                self.match_err = Some(e);
            }
        }
        self.rebuild_matched();
        self.rebuild_view();
    }
    pub(super) fn rebuild_matched(&mut self) {
        self.matched.clear();
        let Some(m) = &self.matcher else { return };
        for (i, line) in self.store.lines.iter().enumerate() {
            if m.matches(&line.text) && self.member_on(line.src) {
                self.matched.push(i as u32);
            }
        }
    }
    pub(super) fn rebuild_view(&mut self) {
        self.view.clear();
        self.view.reserve(self.store.lines.len());
        for i in 0..self.store.lines.len() {
            if self.passes(i) {
                self.view.push(i as u32);
            }
        }
        self.rebuild_rows();
        self.view_gen = self.view_gen.wrapping_add(1);
    }
    /// 尾部新增行的增量维护(匹配集 / 可见行 / 虚拟行)
    ///
    /// 只在「新行追加在末尾」时可用:时间线合并把迟到行插到中间、
    /// 环形丢弃让下标整体前移,这两种情况必须走全量重建。
    pub(super) fn incremental_grow(&mut self, from: usize) {
        let n = self.store.len();
        let folding = self.folding();
        for i in from..n {
            let (hit, visible) = {
                let line = &self.store.lines[i];
                (
                    // 关掉的来源既不出现在视图里,也不进入检索命中集
                    self.matcher.as_ref().is_some_and(|m| m.matches(&line.text))
                        && self.member_on(line.src),
                    self.passes(i),
                )
            };
            if hit {
                self.matched.push(i as u32);
            }
            if visible {
                self.view.push(i as u32);
                if folding {
                    // 末组可能被延长,消息处理完后统一重建
                    self.rows_dirty = true;
                }
            }
        }
    }
    /// 行在界面上的级别:开启跟随时无级别行沿用上一条已知级别
    pub(super) fn display_level(&self, line: &crate::lines::Line) -> u8 {
        if self.follow_level {
            line.inherit
        } else {
            line.level
        }
    }
    /// 级别 chips 的计数口径与显示一致
    pub(super) fn counts(&self) -> [u64; 7] {
        // 时间线里关掉的来源不参与计数
        if let Some(members) = &self.timeline {
            if members.iter().any(|m| !m.enabled) {
                let on: Vec<bool> = members.iter().map(|m| m.enabled).collect();
                return self.store.counts_of(&on, self.follow_level);
            }
        }
        if self.follow_level {
            self.store.follow_counts
        } else {
            self.store.counts
        }
    }
    /// 多行记录折叠只依赖「跟随上一条已知级别」;默认状态由设置决定
    pub(super) fn folding(&self) -> bool {
        self.follow_level
    }
    /// 虚拟列表行数:折叠关闭时不物化 rows,行数即视图长度
    pub(super) fn row_count(&self) -> usize {
        if self.rows.is_empty() {
            self.view.len()
        } else {
            self.rows.len()
        }
    }
    /// 虚拟列表第 pos 行对应的(真实行号, 折叠标记);折叠关闭时直接取视图
    pub(super) fn row_at(&self, pos: usize) -> Option<(u32, Option<FoldMark>)> {
        if self.rows.is_empty() {
            self.view.get(pos).map(|&line| (line, None))
        } else {
            self.rows.get(pos).map(|r| (r.line, r.fold))
        }
    }
    /// 第 pos 行对应的真实行号
    pub(super) fn row_line(&self, pos: usize) -> Option<u32> {
        if self.rows.is_empty() {
            self.view.get(pos).copied()
        } else {
            self.rows.get(pos).map(|r| r.line)
        }
    }
    pub(super) fn group_expanded(&self, start: u32) -> bool {
        self.fold_state
            .get(&start)
            .copied()
            .unwrap_or(!self.fold_default)
    }
    /// 由可见行构造虚拟列表行;多行记录(两条有级别行之间的连续无级别行)
    /// 超过保留行数时,把折叠图标挂在其前一行的行首
    pub(super) fn rebuild_rows(&mut self) {
        if !self.folding() {
            // 折叠关闭:行序与视图一致,不再重复物化一份 rows
            self.rows.clear();
            self.rows.shrink_to_fit();
            self.rows_dirty = false;
            return;
        }
        let levels = &self.store.lines;
        let rows = build_rows(
            &self.view,
            |i| levels[i as usize].level,
            |i| levels[i as usize].inherit,
            self.folding(),
            self.fold_default,
            self.fold_lines,
            &self.fold_state,
        );
        self.rows = rows;
        self.rows_dirty = false;
    }
    /// 设置变更后同步展示参数;跟随时会改变级别口径,需要重建可见行
    pub(super) fn apply_display_settings(
        &mut self,
        follow: bool,
        fold_default: bool,
        fold_lines: usize,
    ) {
        if self.follow_level == follow
            && self.fold_default == fold_default
            && self.fold_lines == fold_lines
        {
            return;
        }
        let level_changed = self.follow_level != follow;
        self.follow_level = follow;
        self.fold_default = fold_default;
        self.fold_lines = fold_lines;
        // 默认状态/保留行数变化后,让所有折叠组回到新的默认值
        self.fold_state.clear();
        self.heights.clear();
        self.heights_w = 0.0;
        if level_changed {
            self.rebuild_view();
        } else {
            self.rebuild_rows();
            self.view_gen = self.view_gen.wrapping_add(1);
        }
    }
    /// 某日志行在虚拟列表中的位置;被折叠隐藏时先展开所在组再定位
    pub(super) fn row_index(&mut self, real: u32) -> Option<usize> {
        let direct = if self.rows.is_empty() {
            self.view.iter().position(|&l| l == real)
        } else {
            self.rows.iter().position(|r| r.line == real)
        };
        if let Some(p) = direct {
            return Some(p);
        }
        if !self.folding() || self.store.lines.get(real as usize)?.level != crate::level::NONE {
            return None;
        }
        let vi = self.view.iter().position(|&l| l == real)?;
        let mut first = vi;
        while first > 0
            && self.store.lines[self.view[first - 1] as usize].level == crate::level::NONE
        {
            first -= 1;
        }
        if first == vi {
            return None;
        }
        let start = self.view[first];
        if self.group_expanded(start) {
            return None;
        }
        self.fold_state.insert(start, true);
        self.rebuild_rows();
        self.rows.iter().position(|r| r.line == real)
    }
    /// 时间线来源是否参与合并视图(非时间线标签恒为 true)
    pub(super) fn member_on(&self, src: u8) -> bool {
        match &self.timeline {
            Some(m) => m.get(src as usize).is_none_or(|s| s.enabled),
            None => true,
        }
    }
    /// 行是否可见:分隔行恒显;隐藏级别、时间区间、检索过滤与表格列过滤叠加
    pub(super) fn passes(&self, i: usize) -> bool {
        let line = &self.store.lines[i];
        // 时间线来源开关:关闭的来源暂不参与合并视图(数据仍在)
        if !self.member_on(line.src) {
            return false;
        }
        if line.level == SEP {
            return true;
        }
        let level = self.display_level(line);
        let l = level as usize;
        if l < LEVEL_COUNT && self.hidden[l] {
            return false;
        }
        // 时间过滤:行内时间与继承时间都参与,口径与合并排序一致
        if self.time_from.is_some() || self.time_to.is_some() {
            let Some(ts) = line.ts_ms() else { return false };
            if self.time_from.is_some_and(|lo| ts < lo) {
                return false;
            }
            if self.time_to.is_some_and(|hi| ts > hi) {
                return false;
            }
        }
        if self.filter_mode && !self.matcher.as_ref().is_none_or(|m| m.matches(&line.text)) {
            return false;
        }
        // 消息列过滤:表格视图按剥离时间戳后的显示文本判定(所见即所滤),
        // 经典视图按完整原文;两种视图下均生效,切换视图不会让过滤悄悄失效
        if let Some(f) = &self.msg_filter {
            let off = if line.ts_end != crate::timestamps::TS_END_NONE {
                line.ts_end as usize
            } else {
                0
            };
            // passes 定义在 Tab 上,口径与 AppView::is_table_view 一致
            let table = shows_table(self);
            let target = if table {
                &line.text[off..]
            } else {
                line.text.as_ref()
            };
            if !f.matcher.matches(target) {
                return false;
            }
        }
        // 扩展列值过滤(排除语义:勾掉的值与可选的无值行被隐藏)
        for (id, f) in &self.col_filters {
            if !f.active() {
                continue;
            }
            let idx = match self.enabled_cols.iter().position(|c| c == id) {
                Some(i) => i as u8,
                None => return !f.hide_missing,
            };
            let shown = self.store.fields.get(i).and_then(|spans| {
                spans.iter().find(|(c, _, _)| *c == idx).map(|(_, s, e)| {
                    let raw = &line.text[*s as usize..*e as usize];
                    // 字典列:映射后的显示值参与过滤(如按包名筛)
                    self.dictionary
                        .get(&(line.src, id.clone()))
                        .and_then(|m| m.get(raw))
                        .cloned()
                        .unwrap_or_else(|| raw.to_string())
                })
            });
            match shown {
                Some(v) => {
                    if f.hidden.contains(&v) {
                        return false;
                    }
                }
                None => {
                    if f.hide_missing {
                        return false;
                    }
                }
            }
        }
        true
    }
    /// 本标签页启用的配置数量
    /// 切换本标签页的一项分析配置(不影响设置里的全局默认值)
    pub(super) fn toggle_config(
        &mut self,
        configs: &[LevelConfig],
        id: &str,
        rev: u64,
        shared: &mut SharedEngines,
    ) {
        if let Some(pos) = self.enabled_ids.iter().position(|x| x == id) {
            self.enabled_ids.remove(pos);
        } else {
            self.enabled_ids.push(id.to_string());
        }
        self.recompile_with(rev, configs, shared);
        self.heights.clear();
        self.heights_w = 0.0;
        self.relevel = Some(0);
    }
    /// 用共享缓存重建本标签的级别引擎(设置变更/开关配置后调用)
    pub(super) fn recompile_with(
        &mut self,
        rev: u64,
        configs: &[LevelConfig],
        shared: &mut SharedEngines,
    ) {
        shared.set_rev(rev);
        let prefer = self.prefer_ids();
        self.engine = shared.level_engine(configs, &self.enabled_ids, &prefer);
    }
    pub(super) fn prefer_ids(&self) -> Vec<String> {
        prefer_for(&self.enabled_ids)
    }
    /// 时间格式配置变更后重建引擎,并按各来源的继承链重算所有行的 `ts`
    ///
    /// 继承链逐源推进(合并视图里各源仍保持自身顺序),重算后的状态写回
    /// 标签/成员,后续实时行继续沿用最后一条已知时间。
    pub(super) fn restamp(&mut self, ts: Arc<TsEngine>) {
        self.ts = ts;
        let offset = crate::timestamps::local_offset_secs();
        let mut chains: Vec<Stamper> = match &self.timeline {
            Some(members) => members
                .iter()
                .map(|m| {
                    apply_infer_dates(
                        Stamper::new(self.ts.clone(), Some(m.anchor_ms), offset),
                        self.infer_dates,
                    )
                })
                .collect(),
            None => vec![apply_infer_dates(
                Stamper::new(self.ts.clone(), Some(self.anchor_ms), offset),
                self.infer_dates,
            )],
        };
        for line in &mut self.store.lines {
            if line.level == SEP {
                continue;
            }
            let Some(st) = chains.get_mut(line.src as usize) else {
                continue;
            };
            let stamp = st.stamp_end(&line.text);
            line.ts = stamp.ms;
            line.est = stamp.est;
            line.ts_end = stamp.end;
            line.ts_prec = stamp.precision;
        }
        if let Some(members) = &mut self.timeline {
            for (k, m) in members.iter_mut().enumerate() {
                if let Some(st) = chains.get(k) {
                    m.stamp = st.clone();
                }
            }
        } else if let Some(st) = chains.into_iter().next() {
            self.stamp = st;
        }
        self.heights.clear();
        self.heights_w = 0.0;
        self.rebuild_view();
    }
    pub(super) fn enabled_count(&self) -> usize {
        self.enabled_ids.len()
    }
    /// 设置里的配置列表变化后,按 id 对齐本标签页的启用集合
    /// 扩展列配置变更后收敛启用集并重编译(同 reconcile_configs 语义)
    pub(super) fn reconcile_cols(&mut self, configs: &[crate::columns::ColumnConfig]) {
        let ids: Vec<&str> = configs.iter().map(|c| c.id.as_str()).collect();
        self.enabled_cols.retain(|id| ids.contains(&id.as_str()));
        // 新增的配置使用设置里的默认启用值(已见过的配置保持标签页自己的选择)
        for c in configs {
            if !self.known_col_ids.iter().any(|k| k == &c.id) && c.enabled {
                self.enabled_cols.push(c.id.clone());
            }
        }
        self.known_col_ids = configs.iter().map(|c| c.id.clone()).collect();
        self.recompile_cols(configs);
        self.relevel = Some(0);
    }
    pub(super) fn reconcile_configs(
        &mut self,
        configs: &[LevelConfig],
        rev: u64,
        shared: &mut SharedEngines,
    ) {
        let ids: Vec<&str> = configs.iter().map(|c| c.id.as_str()).collect();
        self.enabled_ids.retain(|id| ids.contains(&id.as_str()));
        // 新增的配置使用设置里的默认启用值(已见过的配置保持标签页自己的选择)
        for c in configs {
            if !self.known_ids.iter().any(|k| k == &c.id) && c.enabled {
                self.enabled_ids.push(c.id.clone());
            }
        }
        self.known_ids = configs.iter().map(|c| c.id.clone()).collect();
        self.recompile_with(rev, configs, shared);
        self.relevel = Some(0);
    }
    pub(super) fn set_wrap(&mut self, on: bool) {
        if self.wrap != on {
            self.wrap = on;
            self.heights.clear();
            self.heights_w = 0.0;
            self.view_gen = self.view_gen.wrapping_add(1);
        }
    }
}
