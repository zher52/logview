// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! 跳转到行后的目标行闪烁动画

use super::*;

const FLASH_MS: u64 = 1200;
const CYCLE_MS: u64 = 400;
const ON_MS: u64 = 200;
/// 峰值混合比例:保留文字可读性,同时足以一眼定位
pub(super) const FLASH_STRENGTH: f32 = 0.55;

/// 1200ms 内两次脉冲,每次 200ms 线性衰减;其余时间完全透明
pub(super) fn flash_alpha(elapsed: Duration) -> f32 {
    let ms = elapsed.as_millis() as u64;
    if ms >= FLASH_MS {
        return 0.0;
    }
    let phase = ms % CYCLE_MS;
    if phase >= ON_MS {
        return 0.0;
    }
    1.0 - phase as f32 / ON_MS as f32
}

/// 把强调色按比例混入行底色;透明底色直接返回半透明强调色,由底层背景透出
pub(super) fn mix_hsla(base: Hsla, tint: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    if base.a <= 0.0 {
        return tint.opacity(t);
    }
    gpui_kit::hsla(
        base.h + (tint.h - base.h) * t,
        base.s + (tint.s - base.s) * t,
        base.l + (tint.l - base.l) * t,
        1.0,
    )
}

/// 编辑器文本的总行数(末尾换行也算一个空行,与编辑器行号一致)
pub(super) fn editor_line_count(text: &str) -> usize {
    text.split('\n').count().max(1)
}

/// 1 起行号对应的 UTF-8 字节区间(不含换行符)
pub(super) fn editor_line_range(text: &str, line_no: usize) -> Option<std::ops::Range<usize>> {
    if line_no == 0 {
        return None;
    }
    let mut start = 0usize;
    for (idx, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        if idx + 1 == line_no {
            return Some(start..end);
        }
        start = end + 1;
    }
    None
}

fn flash_color(cx: &mut Context<AppView>, alpha: f32) -> Hsla {
    let pal = theme::palette(!cx.theme().mode.is_dark());
    theme::hex(pal.primary).opacity(alpha * FLASH_STRENGTH)
}

impl AppView {
    /// 开始目标行闪烁(日志 / 只读代码 / CSV 表格的行渲染)
    pub(super) fn start_row_flash(&mut self, tab: u64, line: u32, cx: &mut Context<Self>) {
        self.begin_flash(
            RowFlash {
                tab,
                line,
                started: Instant::now(),
                editor: None,
            },
            cx,
        );
    }

    /// 开始编辑器内目标行闪烁(代码编辑态 / CSV 代码面板)
    pub(super) fn start_editor_flash(
        &mut self,
        tab: u64,
        line: u32,
        editor: Entity<EditorState>,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let color = flash_color(cx, 1.0);
        let deco = editor.update(cx, |s, cx| {
            s.create_range_decorations_collection(
                vec![RangeDecoration::new(range.clone())
                    .with_style(RangeDecorationStyle::Fill)
                    .with_color(color)],
                cx,
            )
        });
        self.begin_flash(
            RowFlash {
                tab,
                line,
                started: Instant::now(),
                editor: Some(FlashEditor { range, deco }),
            },
            cx,
        );
    }

    fn begin_flash(&mut self, flash: RowFlash, cx: &mut Context<Self>) {
        // 连续跳转:先清掉上一次编辑器装饰,旧任务凭代数退出
        if let Some(old) = self.row_flash.take() {
            if let Some(ed) = old.editor {
                ed.deco.clear(cx);
            }
        }
        self.flash_gen = self.flash_gen.wrapping_add(1);
        let generation = self.flash_gen;
        self.row_flash = Some(flash);
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let keep = this
                .update(cx, |v, cx| {
                    if v.flash_gen != generation {
                        return false;
                    }
                    let Some(f) = v.row_flash.as_ref() else {
                        return false;
                    };
                    let elapsed = f.started.elapsed();
                    let editor = f.editor.clone();
                    if elapsed >= Duration::from_millis(FLASH_MS) {
                        if let Some(ed) = editor {
                            ed.deco.clear(cx);
                        }
                        v.row_flash = None;
                        cx.notify();
                        return false;
                    }
                    if let Some(ed) = editor {
                        let color = flash_color(cx, flash_alpha(elapsed));
                        ed.deco.set(
                            vec![RangeDecoration::new(ed.range.clone())
                                .with_style(RangeDecorationStyle::Fill)
                                .with_color(color)],
                            cx,
                        );
                    }
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flashes_twice_then_stops() {
        let a = |ms| flash_alpha(Duration::from_millis(ms));
        assert_eq!(a(0), 1.0);
        assert!((a(100) - 0.5).abs() < 1e-6);
        assert_eq!(a(200), 0.0);
        assert_eq!(a(300), 0.0);
        assert_eq!(a(600), 1.0);
        assert!((a(700) - 0.5).abs() < 1e-6);
        assert_eq!(a(800), 0.0);
        assert_eq!(a(1200), 0.0);
        assert_eq!(a(10_000), 0.0);
    }

    #[test]
    fn mix_preserves_opaque_base_and_tints_transparent_base() {
        let black = theme::hex("#000000");
        let white = theme::hex("#ffffff");
        let m = mix_hsla(black, white, 0.5);
        assert!((m.l - 0.5).abs() < 1e-5);
        assert_eq!(m.a, 1.0);
        let t = mix_hsla(gpui_kit::transparent_black(), white, 0.25);
        assert!((t.a - 0.25).abs() < 1e-5);
    }

    #[test]
    fn editor_lines_and_ranges() {
        let text = "alpha\nbeta\n";
        assert_eq!(editor_line_count(text), 3);
        assert_eq!(editor_line_range(text, 1), Some(0..5));
        assert_eq!(editor_line_range(text, 2), Some(6..10));
        assert_eq!(editor_line_range(text, 3), Some(11..11));
        assert_eq!(editor_line_range(text, 4), None);
        assert_eq!(editor_line_range(text, 0), None);
    }
}
