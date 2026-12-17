// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 zher52

//! Windows 主窗口边框缩放的兜底。
//!
//! 应用使用自绘标题栏(`TitleBar::window_options()` → `appears_transparent = true`),
//! gpui-pre-windows 0.3.14 会走 `hide_title_bar` 分支: `WM_NCCALCSIZE` 只把客户区
//! 上边界还原到窗口顶部, `WM_NCHITTEST` 也只在上边补了约 8px 的缩放带
//! (见其 `events.rs` 的 `handle_hit_test_msg`)。左右与下边仅剩 `DefWindowProcW`
//! 的 1px 默认边缘, 实际拖不到, 表现就是「只能调高度、不能调宽度」。
//!
//! 官方 `gpui_platform_windows` 0.3.0(gpui-kit 1.0 起的后端)行为相同:
//! `handle_hit_test_msg` 的 `hide_title_bar` 分支依旧只处理上边缘
//! (HTTOP / HTTOPLEFT / HTTOPRIGHT), 左右与下边未修。
//!
//! 这里在主窗口创建后子类化窗口过程, 按当前 DPI 为左/右/下三边补上缩放命中带;
//! 上边(含两个上角)仍交给 GPUI 自己的逻辑, 其余消息原样转回旧窗口过程。
//! 上游 gpui 修复后本文件可整体删除。

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, GetWindowLongW, GetWindowRect, IsZoomed, SetWindowLongPtrW, GWLP_WNDPROC,
    GWL_STYLE, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT, SM_CXPADDEDBORDER,
    SM_CXSIZEFRAME, SM_CYSIZEFRAME, WM_NCHITTEST, WNDPROC, WS_THICKFRAME,
};

/// 被替换前的窗口过程(仅主窗口一个, 创建一次)。
static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

/// 在主窗口上安装边框命中补丁; 重复调用无副作用。
pub(crate) fn install(window: &Window) {
    if PREV_WNDPROC.load(Ordering::Acquire) != 0 {
        return;
    }
    // 注意: `Window` 自带的 `window_handle()` 返回 `AnyWindowHandle`,
    // 这里要用 raw-window-handle 的实现取原生 HWND。
    let Ok(handle) = <Window as HasWindowHandle>::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(win32.hwnd.get() as *mut _);
    let prev = unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_WNDPROC,
            window_proc as *const () as usize as isize,
        )
    };
    if prev != 0 {
        PREV_WNDPROC.store(prev, Ordering::Release);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        if let Some(hit) = unsafe { resize_hit(hwnd, lparam) } {
            return LRESULT(hit as isize);
        }
    }

    let prev: WNDPROC = unsafe { std::mem::transmute(PREV_WNDPROC.load(Ordering::Acquire)) };
    unsafe { CallWindowProcW(prev, hwnd, msg, wparam, lparam) }
}

/// 左/右/下三边的缩放命中; 该点应由 GPUI 处理时返回 `None`。
///
/// `WM_NCHITTEST` 的 lparam 是屏幕坐标的 x/y 打包值, 直接与窗口矩形比较,
/// 避免再受客户区坐标(左右仍有系统边框)的干扰。
unsafe fn resize_hit(hwnd: HWND, lparam: LPARAM) -> Option<u32> {
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    // 最大化与全屏(全屏会去掉 WS_THICKFRAME)不参与边框缩放
    if style & WS_THICKFRAME.0 == 0 || unsafe { IsZoomed(hwnd) }.as_bool() {
        return None;
    }

    let mut rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rect) }.ok()?;

    let dpi = unsafe { GetDpiForWindow(hwnd) };
    let padding = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
    let frame_x = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) } + padding;
    let frame_y = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) } + padding;
    if frame_x <= 0 || frame_y <= 0 {
        return None;
    }

    let packed = lparam.0 as usize as u32;
    let x = (packed & 0xFFFF) as u16 as i16 as i32;
    let y = ((packed >> 16) & 0xFFFF) as u16 as i16 as i32;

    // 上边(含上角)交给 GPUI 自己的命中测试, 避免与它已有的缩放带重叠
    if y < rect.top + frame_y {
        return None;
    }
    if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
        return None;
    }

    let left = x < rect.left + frame_x;
    let right = x >= rect.right - frame_x;
    let bottom = y >= rect.bottom - frame_y;

    match (left, right, bottom) {
        (true, _, true) => Some(HTBOTTOMLEFT),
        (_, true, true) => Some(HTBOTTOMRIGHT),
        (true, _, _) => Some(HTLEFT),
        (_, true, _) => Some(HTRIGHT),
        (_, _, true) => Some(HTBOTTOM),
        _ => None,
    }
}
