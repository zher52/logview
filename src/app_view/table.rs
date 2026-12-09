// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! table 相关

use super::*;

impl AppView {
    /// 是否按日志表格渲染(表头 + 时间戳剥离 + 列过滤)。判定见 `shows_table`。
    pub(super) fn is_table_view(&self) -> bool {
        self.tabs
            .get(self.active.min(self.tabs.len().saturating_sub(1)))
            .is_some_and(shows_table)
    }
    /// 当前标签页的列清单(表格视图)。经典模式返回 None(沿用既有常量布局)。
    ///
    /// 与 row_sizes 的 gutter 计算、表头渲染共用,列宽取设置里的持久化值。
    pub(super) fn table_cols(&self) -> Option<(Vec<ColumnSpec>, f32)> {
        if !self.is_table_view() {
            return None;
        }
        let t = self
            .tabs
            .get(self.active.min(self.tabs.len().saturating_sub(1)))?;
        let is_timeline = t.timeline.as_ref().is_some_and(|m| !m.is_empty());
        let show_ts = shows_time_column(t, self.settings.show_timestamps);
        let mut cols = Vec::new();
        // 左右内边距 + 已累计的列宽(消息列 flex 不计)
        let mut gutter = 24.0f32;
        let hidden = &t.hidden_cols;
        let mut push = |spec: ColumnSpec, w: f32, gutter: &mut f32| {
            // 标签页手动隐藏的列直接略过(消息列不可隐藏,见 col_hidden)
            if col_hidden(spec.key.as_deref(), hidden) {
                return;
            }
            if spec.width > 0.0 {
                *gutter += w;
            }
            cols.push(spec);
        };
        let def_el = crate::columns::Ellipsis::default();
        if t.follow_level && t.params.is_some() && t.is_log() {
            push(
                ColumnSpec {
                    width: FOLD_W,
                    // 折叠列是行内功能图标,不可隐藏,故无 key(不参与列显隐过滤)
                    key: None,
                    title: None,
                    filter: false,
                    ellipsis: def_el,
                },
                FOLD_W,
                &mut gutter,
            );
        }
        if is_timeline {
            push(
                ColumnSpec {
                    width: SRC_W,
                    key: Some("src".into()),
                    title: Some(SharedString::from(i18n::t("table.col.src"))),
                    filter: true,
                    ellipsis: def_el,
                },
                SRC_W,
                &mut gutter,
            );
        }
        if show_ts {
            // 日期列宽度按"该日志实际显示的时间格式长度"动态计算,不用固定值:
            // 到毫秒的 logcat 与只有日期的 syslog 所需宽度差一倍。
            let w = self
                .col_width_setting("time")
                .unwrap_or_else(|| self.time_col_width(t));
            push(
                ColumnSpec {
                    width: w,
                    key: Some("time".into()),
                    title: Some(SharedString::from(i18n::t("table.col.time"))),
                    filter: true,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        if self.settings.show_line_numbers {
            let w = self.col_width("line", LINE_W);
            push(
                ColumnSpec {
                    width: w,
                    key: Some("line".into()),
                    title: Some(SharedString::from(i18n::t("table.col.line"))),
                    filter: false,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        {
            // 级别列宽度按当前设置(级别名 + 徽标内边距)算,不写死 46
            let w = self
                .col_width_setting("level")
                .unwrap_or_else(|| self.level_col_width());
            push(
                ColumnSpec {
                    width: w,
                    key: Some("level".into()),
                    title: Some(SharedString::from(i18n::t("configs.level"))),
                    filter: true,
                    ellipsis: def_el,
                },
                w,
                &mut gutter,
            );
        }
        // 扩展列:列序号即启用列表下标;被删除/关闭的配置自然不出现
        for (idx, id) in t.enabled_cols.iter().enumerate() {
            if !t.col_engine.has_col(idx as u8) {
                continue;
            }
            let name = self
                .settings
                .column_configs
                .iter()
                .find(|c| &c.id == id)
                .map(|c| i18n::td(&c.name))
                .unwrap_or_else(|| id.clone());
            // 宽度优先级:命令预设覆盖 > 列配置值 > 内置默认
            let cfg = self.settings.column_configs.iter().find(|c| &c.id == id);
            let ov = t.preset_column_overrides.iter().find(|o| &o.key == id);
            let w = ov
                .map(|o| o.width)
                .filter(|v| *v > 0.0)
                .or_else(|| self.col_width_setting(id))
                .or_else(|| cfg.map(|c| c.width).filter(|v| *v > 0.0))
                .unwrap_or(EXT_W);
            let ellipsis = ov
                .and_then(|o| o.ellipsis)
                .or_else(|| cfg.map(|c| c.ellipsis))
                .unwrap_or(def_el);
            push(
                ColumnSpec {
                    width: w.clamp(Self::col_min_w(), 800.0),
                    key: Some(id.clone()),
                    title: Some(SharedString::from(name)),
                    filter: true,
                    ellipsis,
                },
                w.clamp(Self::col_min_w(), 800.0),
                &mut gutter,
            );
        }
        // 消息列占据剩余全部区域;是否换行由系统设置(自动换行开关)决定
        push(
            ColumnSpec {
                width: 0.0,
                key: Some("message".into()),
                title: Some(SharedString::from(i18n::t("table.col.message"))),
                filter: true,
                ellipsis: def_el,
            },
            0.0,
            &mut gutter,
        );
        Some((cols, gutter))
    }
    /// 列宽:设置持久化值优先,缺省回落内置默认
    pub(super) fn col_width(&self, key: &str, default: f32) -> f32 {
        self.col_width_setting(key).unwrap_or(default)
    }
    /// 列宽下限(随字号缩放):字号调大后列太窄会连一个字符都放不下
    pub(super) fn col_min_w() -> f32 {
        theme::log_scaled(32.0).max(24.0)
    }
    /// 用户手动拖拽过的列宽(没拖过则为 None,交给动态计算)
    pub(super) fn col_width_setting(&self, key: &str) -> Option<f32> {
        self.settings
            .table_col_widths
            .get(key)
            .copied()
            .filter(|w| *w >= Self::col_min_w())
            .map(|w| w.min(800.0))
    }
    /// 日志区等宽字体的单字符宽度(px),随日志字号缩放。
    ///
    /// 基准:13pt 等宽数字/字母约 7.2px。所有按字符数估算列宽的地方都必须
    /// 用它,否则用户改字号后列宽估算全错(窄了截断、宽了浪费)。
    pub(super) fn log_char_w() -> f32 {
        theme::log_scaled(7.2)
    }
    /// 时间列宽度:按该标签实际会出现的时间文本长度估算。
    ///
    /// 表格视图显示 `YYYY-MM-DD HH:MM:SS.mmm` 共 23 字符;若日志精度不到毫秒
    /// (如 syslog 只有 `HH:MM:SS`),实际文本更短,宽度也可相应收窄。
    pub(super) fn time_col_width(&self, t: &Tab) -> f32 {
        use crate::timestamps::Precision;
        // 取该标签见到的最高精度(推算值按 Fraction,保守按毫秒算)
        let prec = t
            .store
            .lines
            .iter()
            .find(|l| l.level != SEP && l.ts_end != crate::timestamps::TS_END_NONE)
            .map(|l| l.ts_prec)
            .unwrap_or(Precision::Fraction);
        if !shows_table(t) {
            // 经典视图是紧凑的 `HH:MM:SS.mmm`,沿用原宽度
            return TS_W;
        }
        let chars = match prec {
            Precision::Date => 10,     // YYYY-MM-DD
            Precision::Minute => 16,   // YYYY-MM-DD HH:MM
            Precision::Second => 19,   // YYYY-MM-DD HH:MM:SS
            Precision::Fraction => 23, // + .mmm
        };
        // 按当前日志字号算字符宽,再留少量内边距
        (chars as f32 * Self::log_char_w() + theme::log_scaled(14.0))
            .clamp(theme::log_scaled(70.0), theme::log_scaled(240.0))
    }
    /// 级别列宽度:按当前级别名里最长的一个(含徽标内边距)计算
    pub(super) fn level_col_width(&self) -> f32 {
        let names = crate::level::level_names();
        let max_chars = names
            .iter()
            .map(|n| n.chars().filter(|c| c.is_ascii()).count())
            .max()
            .unwrap_or(5);
        // 徽标字号略小于正文(log_scaled(10.0)),按比例折算字符宽
        let badge_cw = theme::log_scaled(7.2) * (10.0 / 13.0);
        (max_chars as f32 * badge_cw + theme::log_scaled(24.0))
            .clamp(theme::log_scaled(38.0), theme::log_scaled(130.0))
    }
    /// 消息列的显示投影起点(剥离行首时间戳原文的字节偏移;不剥离时为 0)
    ///
    /// **必须同时满足「表格视图」与「时间列正在显示」**:只剥离不显示会让
    /// 时间戳从界面上彻底消失(消息列裁掉、时间列又不存在),等于丢数据。
    pub(super) fn message_offset(table: bool, show_ts: bool, line: &crate::lines::Line) -> usize {
        if table && show_ts && line.ts_end != crate::timestamps::TS_END_NONE {
            line.ts_end as usize
        } else {
            0
        }
    }
}
