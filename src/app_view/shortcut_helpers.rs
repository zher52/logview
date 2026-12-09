// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 快捷键描述辅助

use super::*;

/// 从按键事件生成规格字符串(如 "secondary+shift+k");无修饰键或只按修饰键返回 None
pub(super) fn keystroke_spec(ks: &Keystroke, secondary: bool) -> Option<String> {
    let key = ks.key.to_ascii_lowercase();
    if key.is_empty() || MODIFIER_KEYS.contains(&key.as_str()) {
        return None;
    }
    let m = &ks.modifiers;
    let mut parts: Vec<&str> = Vec::new();
    if secondary {
        parts.push("secondary");
    }
    if m.control && !secondary {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    if m.shift {
        parts.push("shift");
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("{}+{}", parts.join("+"), key))
}
/// 规格 → 展示文本(macOS 用符号,其他平台用 Ctrl/Alt/Shift)
pub(super) fn shortcut_label(spec: &str) -> String {
    let mac = cfg!(target_os = "macos");
    spec.split('+')
        .filter(|t| !t.is_empty())
        .map(|t| match t {
            "secondary" => if mac { "⌘" } else { "Ctrl" }.to_string(),
            "ctrl" => if mac { "⌃" } else { "Ctrl" }.to_string(),
            "alt" => if mac { "⌥" } else { "Alt" }.to_string(),
            "shift" => if mac { "⇧" } else { "Shift" }.to_string(),
            k => k.to_ascii_uppercase(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}
/// 规格 → 键帽序列(设置页展示)
pub(super) fn shortcut_caps(spec: &str, pal: &'static Palette) -> AnyElement {
    let mac = cfg!(target_os = "macos");
    let mut row = div().flex().items_center().gap(px(4.0));
    for tok in spec.split('+').filter(|t| !t.is_empty()) {
        let label = match tok {
            "secondary" => if mac { "⌘" } else { "Ctrl" }.to_string(),
            "ctrl" => if mac { "⌃" } else { "Ctrl" }.to_string(),
            "alt" => if mac { "⌥" } else { "Alt" }.to_string(),
            "shift" => if mac { "⇧" } else { "Shift" }.to_string(),
            k => k.to_ascii_uppercase(),
        };
        row = row.child(keycap(&label, pal));
    }
    row.into_any_element()
}
/// 键帽(快捷键展示用,不可点击)
pub(super) fn keycap(text: &str, pal: &'static Palette) -> AnyElement {
    div()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(theme::hex(pal.border))
        .bg(theme::hex(pal.bg_input))
        .text_size(px(theme::scaled(10.5)))
        .text_color(theme::hex(pal.text2))
        .child(text.to_string())
        .into_any_element()
}
