// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! timeline 相关

use super::*;

impl AppView {
    /// 时间线标签:排空各来源的消息,把新行按时间有序并入共享行存储
    ///
    /// 返回 `(新增行数, 是否需要全量重建派生视图)`。两种情况下行下标会整体位移,
    /// 不能沿用「只在尾部追加」的增量维护:迟到行插到中间,或某个源重载/被环形丢弃。
    pub(super) fn drain_timeline(
        &mut self,
        ti: usize,
        host_prompts: &mut Vec<(u64, crate::session::HostKeyInfo)>,
        auth_prompts: &mut Vec<PendingAuth>,
    ) -> (usize, bool) {
        let tab = &mut self.tabs[ti];
        let Tab {
            timeline,
            engine,
            col_engine,
            store,
            dictionary: tab_dictionary,
            ..
        } = tab;
        let Some(members) = timeline.as_mut() else {
            return (0, false);
        };
        let mut grew = 0usize;
        let mut resync = false;
        for (k, member) in members.iter_mut().enumerate() {
            let src = k as u8;
            while let Ok(m) = member.msg_rx.try_recv() {
                match m {
                    Msg::Append {
                        data,
                        offset,
                        size,
                        at,
                    } => {
                        let dropped_before = store.dropped;
                        let len_before = store.len();
                        member.bytes = offset;
                        member.total = size;
                        member.err = None;
                        member.note = None;
                        member.done = false;
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, at, src);
                        if !block.is_empty() {
                            let pos = store.insert_block(block, spans);
                            if pos < len_before {
                                resync = true;
                            }
                        }
                        grew += store.len().saturating_sub(len_before);
                        if store.dropped != dropped_before {
                            resync = true;
                        }
                    }
                    Msg::Replace { data, offset, size } => {
                        member.stamp.reset(Some(member.anchor_ms));
                        member.prev_level = crate::level::NONE;
                        member.splitter.clear();
                        member.bytes = offset;
                        member.total = size;
                        member.loading = None;
                        member.err = None;
                        member.no_follow = false;
                        member.done = true;
                        // 该源的历史整体替换:先抽掉旧行,再按新内容并入
                        store.retain_src(src);
                        let (block, spans) =
                            parse_member_block(member, engine, col_engine, &data, None, src);
                        if !block.is_empty() {
                            store.insert_block(block, spans);
                        }
                        resync = true;
                    }
                    Msg::Truncated { size } => {
                        member.total = size;
                        member.done = false;
                        store.insert_separator(i18n::t("banner.rotation"));
                        resync = true;
                    }
                    Msg::Partial { loaded, total } => member.loading = Some((loaded, total)),
                    Msg::Complete => member.loading = None,
                    Msg::NoFollow => {
                        member.no_follow = true;
                        member.done = true;
                    }
                    Msg::EncodingDetected { name } => member.encoding = name,
                    Msg::Map { key, pairs } => {
                        let dict = tab_dictionary.entry((src, key)).or_default();
                        dict.clear();
                        dict.extend(pairs);
                    }
                    Msg::Exited { code, retry_in } => {
                        let note = match (code, retry_in) {
                            (Some(c), Some(s)) => i18n::tf(
                                "command.retry.after_exit",
                                &[("code", c.to_string()), ("secs", s.to_string())],
                            ),
                            (Some(c), None) => {
                                i18n::tf("command.exited.code", &[("code", c.to_string())])
                            }
                            (None, Some(s)) => {
                                i18n::tf("command.retry.after_end", &[("secs", s.to_string())])
                            }
                            (None, None) => i18n::t("command.exited").to_string(),
                        };
                        let bad = code.is_some_and(|c| c != 0) || retry_in.is_some();
                        member.note = Some((note, bad));
                        member.done = true;
                    }
                    Msg::Error { msg, fatal } => {
                        member.err = Some(msg);
                        if fatal {
                            member.done = true;
                        }
                    }
                    Msg::HostKeyPrompt(info) => host_prompts.push((member.id, info)),
                    Msg::AuthPrompt(info, responder) => auth_prompts.push(PendingAuth {
                        tab: Some(member.id),
                        info,
                        responder,
                    }),
                }
            }
        }
        (grew, resync)
    }
}
