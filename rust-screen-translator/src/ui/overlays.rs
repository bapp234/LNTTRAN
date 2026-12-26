use crate::config::AppSettings;
use crate::ui::gdiplus::{argb, argb_from_rgb, LayeredCanvas};
use crate::ui::{
    post_ui_action, UiAction, OVERLAY_LOCKED_ATOMIC, REGION_LOCKED_ATOMIC, WM_APP_REDRAW_OVERLAY,
    WM_APP_REDRAW_PILL, WM_APP_REDRAW_REGION,
};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetWindowLongPtrW, GetWindowRect, LoadCursorW,
    RegisterClassW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWL_EXSTYLE, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT,
    HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, WDA_EXCLUDEFROMCAPTURE, WM_EXITSIZEMOVE, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_RBUTTONUP, WM_SIZE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Debug, Clone)]
pub struct LayoutLine {
    pub translated: String,
    pub norm_x: f32,
    pub norm_y: f32,
    pub norm_w: f32,
    pub norm_h: f32,
}

#[derive(Debug, Clone)]
pub enum OverlayContent {
    Empty,
    Single {
        translated: String,
        original: String,
    },
    Layout(Vec<LayoutLine>),
}

pub struct SharedUiState {
    pub settings: AppSettings,
    pub is_running: bool,
    pub region_locked: bool,
    pub overlay_hidden: bool,
    pub status_text: String,
    pub last_en: String,
    pub last_vi: String,
    pub cache_count: usize,
    pub overlay_content: OverlayContent,
}

static GLOBAL_STATE: std::sync::OnceLock<Arc<Mutex<SharedUiState>>> = std::sync::OnceLock::new();

pub fn init_global_state(state: Arc<Mutex<SharedUiState>>) {
    let _ = GLOBAL_STATE.set(state);
}

pub fn shared_state() -> &'static Arc<Mutex<SharedUiState>> {
    GLOBAL_STATE.get().expect("GLOBAL_STATE not initialized")
}

pub fn lock_state() -> MutexGuard<'static, SharedUiState> {
    shared_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn set_click_through(hwnd: HWND, click_through: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if click_through {
            ex |= WS_EX_TRANSPARENT.0 as isize;
        } else {
            ex &= !(WS_EX_TRANSPARENT.0 as isize);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn create_region_window(x: i32, y: i32, w: i32, h: i32) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("LntTranRegionWin");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(region_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls,
            w!("LNTTRAN Region"),
            WS_POPUP,
            x,
            y,
            w.max(120),
            h.max(46),
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        render_region_window(hwnd);
        hwnd
    }
}

pub fn render_region_window(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let (locked, hide_locked) = {
        let st = lock_state();
        (st.region_locked, st.settings.hide_region_when_locked)
    };
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let w = (rect.right - rect.left).max(40);
    let h = (rect.bottom - rect.top).max(30);
    let Some(canvas) = LayeredCanvas::new(w, h) else {
        return;
    };

    if !(locked && hide_locked) {
        let alpha_fill = if locked { 2 } else { 18 };
        let alpha_stroke = if locked { 60 } else { 235 };
        canvas.fill_rounded_rect(
            2.0,
            2.0,
            (w - 4) as f32,
            (h - 4) as f32,
            6.0,
            argb(alpha_fill, 56, 189, 248),
        );
        canvas.draw_rounded_rect(
            2.0,
            2.0,
            (w - 4) as f32,
            (h - 4) as f32,
            6.0,
            argb(alpha_stroke, 56, 189, 248),
            2.2,
            true,
        );

        if !locked {
            canvas.fill_rounded_rect(4.0, 4.0, 224.0, 20.0, 4.0, argb(225, 2, 132, 199));
            canvas.draw_outlined_text(
                "LNTTRAN • Vùng quét (kéo / chỉnh)",
                8.0,
                4.0,
                218.0,
                20.0,
                11.0,
                true,
                argb(255, 255, 255, 255),
                0,
                0.0,
                false,
                true,
            );
            let grip = argb(255, 56, 189, 248);
            canvas.fill_rounded_rect(1.0, 1.0, 9.0, 9.0, 2.0, grip);
            canvas.fill_rounded_rect((w - 10) as f32, 1.0, 9.0, 9.0, 2.0, grip);
            canvas.fill_rounded_rect(1.0, (h - 10) as f32, 9.0, 9.0, 2.0, grip);
            canvas.fill_rounded_rect((w - 10) as f32, (h - 10) as f32, 9.0, 9.0, 2.0, grip);
        }
    }

    canvas.commit(hwnd, rect.left, rect.top);
}

unsafe extern "system" fn region_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            // Lock-free atomic check (runs 100+ times/sec on mouse move — zero contention!)
            if REGION_LOCKED_ATOMIC.load(Ordering::Relaxed) {
                return LRESULT(HTCLIENT as isize);
            }
            return hit_test_resizable(hwnd, lparam);
        }
        WM_SIZE | WM_APP_REDRAW_REGION => {
            render_region_window(hwnd);
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            {
                let mut st = lock_state();
                st.settings.region_x = r.left;
                st.settings.region_y = r.top;
                st.settings.region_w = (r.right - r.left).max(120);
                st.settings.region_h = (r.bottom - r.top).max(46);
                st.settings.save();
            }
            render_region_window(hwnd);
            post_ui_action(UiAction::ResetDiff);
            return LRESULT(0);
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn create_overlay_window(x: i32, y: i32, w: i32, h: i32) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("LntTranOverlayWin");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls,
            w!("LNTTRAN Overlay"),
            WS_POPUP,
            x,
            y,
            w.max(220),
            h.max(60),
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        render_overlay_window(hwnd);
        hwnd
    }
}

pub fn render_overlay_window(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let (settings, content, hidden) = {
        let st = lock_state();
        (
            st.settings.clone(),
            st.overlay_content.clone(),
            st.overlay_hidden,
        )
    };

    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let w = (rect.right - rect.left).max(60);
    let h = (rect.bottom - rect.top).max(40);
    let Some(canvas) = LayeredCanvas::new(w, h) else {
        return;
    };

    if hidden {
        canvas.commit(hwnd, rect.left, rect.top);
        return;
    }

    let locked = settings.lock_overlay;
    if !locked {
        canvas.fill_rounded_rect(
            1.0,
            1.0,
            (w - 2) as f32,
            (h - 2) as f32,
            8.0,
            argb(10, 16, 185, 129),
        );
        canvas.draw_rounded_rect(
            1.5,
            1.5,
            (w - 3) as f32,
            (h - 3) as f32,
            8.0,
            argb(170, 52, 211, 153),
            1.6,
            true,
        );
        canvas.fill_rounded_rect(4.0, 4.0, 248.0, 18.0, 4.0, argb(215, 5, 150, 105));
        canvas.draw_outlined_text(
            "LNTTRAN • Vị trí sub Việt (Alt+L khóa)",
            8.0,
            4.0,
            242.0,
            18.0,
            10.5,
            true,
            argb(255, 255, 255, 255),
            0,
            0.0,
            false,
            true,
        );
    }

    let bg_alpha: u8 = if settings.bg_style == "none" {
        0
    } else if settings.bg_style == "solid" {
        ((settings.bg_opacity.max(92) as f32) * 2.55) as u8
    } else {
        ((settings.bg_opacity as f32) * 2.55) as u8
    };
    let bg_color = argb(bg_alpha, 8, 10, 14);
    let text_color = argb_from_rgb(255, settings.text_color_rgb);
    let outline_w = if settings.stroke_cinema { 5.2 } else { 2.2 };
    let outline_color = argb(245, 0, 0, 0);

    match content {
        OverlayContent::Empty => {
            if !locked {
                let sample = if settings.display_mode == "layout" {
                    "Chế độ Giữ Đúng Bố Cục (Đa dòng)\nMỗi dòng dịch sẽ xếp đúng vị trí hàng gốc!"
                } else {
                    "LNTTRAN — Kéo đặt vị trí & chỉnh nền thoải mái!"
                };
                draw_single_subtitle(
                    &canvas,
                    w as f32,
                    h as f32,
                    sample,
                    if settings.show_original { "Sample English hardsub" } else { "" },
                    settings.font_size,
                    bg_color,
                    text_color,
                    outline_color,
                    outline_w,
                );
            }
        }
        OverlayContent::Single {
            translated,
            original,
        } => {
            let orig = if settings.show_original {
                original.as_str()
            } else {
                ""
            };
            draw_single_subtitle(
                &canvas,
                w as f32,
                h as f32,
                &translated,
                orig,
                settings.font_size,
                bg_color,
                text_color,
                outline_color,
                outline_w,
            );
        }
        OverlayContent::Layout(lines) => {
            let wf = w as f32;
            let hf = h as f32;
            for line in lines {
                let lx = (line.norm_x * wf).max(4.0);
                let ly = (line.norm_y * hf).max(2.0);
                let lh = (line.norm_h * hf).max(20.0);
                let lw = (wf - lx - 6.0).max(line.norm_w * wf).max(80.0);
                let auto_font = (lh * 0.72).clamp(13.0, settings.font_size.max(18.0));

                if bg_alpha > 2 {
                    canvas.fill_rounded_rect(
                        (lx - 4.0).max(2.0),
                        (ly - 2.0).max(1.0),
                        (lw + 8.0).min(wf - 4.0),
                        lh + 4.0,
                        6.0,
                        bg_color,
                    );
                }
                canvas.draw_outlined_text(
                    &line.translated,
                    lx,
                    ly,
                    lw,
                    lh + 6.0,
                    auto_font,
                    true,
                    text_color,
                    outline_color,
                    (outline_w * 0.8).max(2.2),
                    false,
                    true,
                );
            }
        }
    }

    canvas.commit(hwnd, rect.left, rect.top);
}

#[allow(clippy::too_many_arguments)]
fn draw_single_subtitle(
    canvas: &LayeredCanvas,
    w: f32,
    h: f32,
    translated: &str,
    original: &str,
    font_size: f32,
    bg_color: u32,
    text_color: u32,
    outline_color: u32,
    outline_w: f32,
) {
    let pad_x = 12.0;
    let pad_y = 22.0_f32.min(h * 0.16);
    let box_x = pad_x;
    let box_y = pad_y;
    let box_w = (w - pad_x * 2.0).max(40.0);
    let box_h = (h - pad_y - 8.0).max(32.0);

    if (bg_color >> 24) > 2 {
        canvas.fill_rounded_rect(box_x, box_y, box_w, box_h, 10.0, bg_color);
        canvas.draw_rounded_rect(box_x, box_y, box_w, box_h, 10.0, argb(36, 255, 255, 255), 1.0, false);
    }

    if original.is_empty() {
        canvas.draw_outlined_text(
            translated,
            box_x + 8.0,
            box_y + 4.0,
            box_w - 16.0,
            box_h - 8.0,
            font_size,
            true,
            text_color,
            outline_color,
            outline_w,
            true,
            true,
        );
    } else {
        let vi_h = box_h * 0.68;
        canvas.draw_outlined_text(
            translated,
            box_x + 8.0,
            box_y + 3.0,
            box_w - 16.0,
            vi_h,
            font_size,
            true,
            text_color,
            outline_color,
            outline_w,
            true,
            true,
        );
        canvas.draw_outlined_text(
            original,
            box_x + 8.0,
            box_y + vi_h,
            box_w - 16.0,
            box_h - vi_h - 3.0,
            (font_size * 0.52).clamp(11.0, 16.0),
            false,
            argb(235, 203, 213, 225),
            argb(220, 0, 0, 0),
            2.0,
            true,
            true,
        );
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            if OVERLAY_LOCKED_ATOMIC.load(Ordering::Relaxed) {
                return LRESULT(HTCLIENT as isize);
            }
            return hit_test_resizable(hwnd, lparam);
        }
        WM_SIZE | WM_APP_REDRAW_OVERLAY => {
            render_overlay_window(hwnd);
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            {
                let mut st = lock_state();
                st.settings.overlay_x = r.left;
                st.settings.overlay_y = r.top;
                st.settings.overlay_w = (r.right - r.left).max(220);
                st.settings.overlay_h = (r.bottom - r.top).max(60);
                st.settings.save();
            }
            render_overlay_window(hwnd);
            return LRESULT(0);
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// =========================================================================
// Floating Mini-Pill Window ([ ● LNTTRAN | ⚙ ]) hanging cleanly on screen
// =========================================================================
const PILL_W: i32 = 128;
const PILL_H: i32 = 36;
const PILL_GEAR_X: i32 = 90;

struct PillDrag {
    active: bool,
    moved: bool,
    start_cursor: POINT,
    start_win: POINT,
    click_x: i32,
}

static PILL_DRAG: Mutex<PillDrag> = Mutex::new(PillDrag {
    active: false,
    moved: false,
    start_cursor: POINT { x: 0, y: 0 },
    start_win: POINT { x: 0, y: 0 },
    click_x: 0,
});

pub fn create_floating_pill_window(x: i32, y: i32) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("LntTranFloatingPill");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            cls,
            w!("LNTTRAN Pill"),
            WS_POPUP,
            x,
            y,
            PILL_W,
            PILL_H,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        render_floating_pill(hwnd);
        hwnd
    }
}

pub fn render_floating_pill(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let running = lock_state().is_running;
    let mut rect = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rect);
    }
    let Some(canvas) = LayeredCanvas::new(PILL_W, PILL_H) else {
        return;
    };

    let bg = if running {
        argb(232, 6, 78, 59)
    } else {
        argb(230, 11, 18, 33)
    };
    let border = if running {
        argb(240, 16, 185, 129)
    } else {
        argb(215, 56, 189, 248)
    };
    let dot = if running {
        argb(255, 52, 211, 153)
    } else {
        argb(255, 56, 189, 248)
    };

    canvas.fill_rounded_rect(1.0, 1.0, (PILL_W - 2) as f32, (PILL_H - 2) as f32, 17.0, bg);
    canvas.draw_rounded_rect(1.0, 1.0, (PILL_W - 2) as f32, (PILL_H - 2) as f32, 17.0, border, 1.7, false);

    // Status dot + LNTTRAN mini emblem
    canvas.fill_circle(15.0, (PILL_H as f32) * 0.5, 4.5, dot);
    canvas.draw_outlined_text(
        if running { "LNT • ON" } else { "LNTTRAN" },
        23.0,
        2.0,
        66.0,
        (PILL_H - 4) as f32,
        11.2,
        true,
        argb(255, 248, 250, 252),
        0,
        0.0,
        true,
        true,
    );

    // Divider + gear icon
    canvas.fill_rounded_rect((PILL_GEAR_X - 1) as f32, 8.0, 1.2, (PILL_H - 16) as f32, 1.0, argb(75, 255, 255, 255));
    canvas.draw_outlined_text(
        "⚙",
        (PILL_GEAR_X + 1) as f32,
        1.0,
        (PILL_W - PILL_GEAR_X - 4) as f32,
        (PILL_H - 2) as f32,
        15.0,
        false,
        argb(235, 226, 232, 240),
        0,
        0.0,
        true,
        true,
    );

    canvas.commit(hwnd, rect.left, rect.top);
}

unsafe extern "system" fn pill_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_REDRAW_PILL => {
            render_floating_pill(hwnd);
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let mut cur = POINT::default();
            let _ = GetCursorPos(&mut cur);
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let click_x = (lparam.0 & 0xFFFF) as i16 as i32;
            if let Ok(mut d) = PILL_DRAG.lock() {
                d.active = true;
                d.moved = false;
                d.start_cursor = cur;
                d.start_win = POINT { x: wr.left, y: wr.top };
                d.click_x = click_x;
            }
            SetCapture(hwnd);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let (should_move, nx, ny) = {
                if let Ok(mut d) = PILL_DRAG.lock() {
                    if d.active {
                        let mut cur = POINT::default();
                        let _ = GetCursorPos(&mut cur);
                        let dx = cur.x - d.start_cursor.x;
                        let dy = cur.y - d.start_cursor.y;
                        if dx.abs() > 4 || dy.abs() > 4 {
                            d.moved = true;
                        }
                        if d.moved {
                            (true, d.start_win.x + dx, d.start_win.y + dy)
                        } else {
                            (false, 0, 0)
                        }
                    } else {
                        (false, 0, 0)
                    }
                } else {
                    (false, 0, 0)
                }
            };
            if should_move {
                let _ = SetWindowPos(hwnd, HWND_TOPMOST, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                render_floating_pill(hwnd);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let (was_active, was_moved, click_x) = {
                if let Ok(mut d) = PILL_DRAG.lock() {
                    let res = (d.active, d.moved, d.click_x);
                    d.active = false;
                    res
                } else {
                    (false, false, 0)
                }
            };
            let _ = ReleaseCapture();
            if was_active {
                if was_moved {
                    let mut wr = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut wr);
                    {
                        let mut st = lock_state();
                        st.settings.pill_x = wr.left;
                        st.settings.pill_y = wr.top;
                        st.settings.save();
                    }
                } else if click_x >= PILL_GEAR_X {
                    post_ui_action(UiAction::ToggleSettings);
                } else {
                    post_ui_action(UiAction::ToggleRunning);
                }
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            post_ui_action(UiAction::ShowContextMenu);
            return LRESULT(0);
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn show_window_no_activate(hwnd: HWND, show: bool) {
    if hwnd.0.is_null() {
        return;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
    }
}

unsafe fn hit_test_resizable(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    let mut r = RECT::default();
    let _ = GetWindowRect(hwnd, &mut r);

    const B: i32 = 10;
    let left = x < r.left + B;
    let right = x >= r.right - B;
    let top = y < r.top + B;
    let bottom = y >= r.bottom - B;

    let hit = match (left, right, top, bottom) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, _, _, _) => HTLEFT,
        (_, true, _, _) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ => HTCAPTION,
    };
    LRESULT(hit as isize)
}
