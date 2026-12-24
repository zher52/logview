// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 单元测试

use super::fold::{build_rows, fold_line_hash};
use super::{
    ansi_row_highlights, bar_update_deadline, bottom_distance, browse_start_dir, col_hidden,
    elide_path, estimate_row_height, http_auth_label, is_auth_error, log_copy_text,
    looks_rate_limited, merge_row_highlights, pick_chip_style, remote_join, remote_parent,
    retry_minutes, update_failure_text, validate_ssh, validate_url_addr, version_newer, ChipStyle,
    FoldMark, Release, Row, RowKind, UpdateState,
};
use super::{shows_table, shows_time_column, AppView, CodeDoc, SharedEngines, Tab};
use crate::ansi::{AnsiColor, AnsiSpan, AnsiStyle};
use crate::i18n;
use crate::links::{Link, LinkKind};
use gpui_kit::px;
use std::collections::HashMap;
use std::time::{Duration, Instant};
include!("tests_part1.rs");
include!("tests_part2.rs");
