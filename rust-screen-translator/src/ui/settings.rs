use crate::ui::overlays::lock_state;
use crate::ui::{load_app_icon, post_ui_action, UiAction, WM_APP_SYNC_SETTINGS_UI};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE, FW_BOLD, FW_NORMAL, HBRUSH, HDC, HFONT,
    OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{TBM_SETPOS, TBM_SETRANGE, TBS_AUTOTICKS, TRACKBAR_CLASSW};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetDlgItem, GetWindowTextW, LoadCursorW, RegisterClassW,
    SendMessageW, SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX,
    BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
    EN_CHANGE, ES_AUTOHSCROLL, ES_PASSWORD, HMENU, ICON_BIG, ICON_SMALL, IDC_ARROW, SW_HIDE,
    SW_SHOW, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_HSCROLL, WM_SETFONT, WM_SETICON,
    WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

const TBM_GETPOS: u32 = 0x0400;

const ID_BTN_RUN: i32 = 101;
const ID_BTN_LOCK_REGION: i32 = 102;
const ID_BTN_LOCK_OVERLAY: i32 = 103;
const ID_BTN_ALIGN: i32 = 104;
const ID_CBO_MODE: i32 = 105;
const ID_CBO_ENGINE: i32 = 106;
const ID_TXT_GEMINI_KEY: i32 = 107;
const ID_BTN_BG_NONE: i32 = 108;
const ID_BTN_BG_DARK: i32 = 109;
const ID_BTN_BG_SOLID: i32 = 110;
const ID_SLD_OPACITY: i32 = 111;
const ID_BTN_COL_WHITE: i32 = 112;
const ID_BTN_COL_YELLOW: i32 = 113;
const ID_BTN_COL_CYAN: i32 = 114;
const ID_BTN_COL_GREEN: i32 = 115;
const ID_SLD_FONT: i32 = 116;
const ID_CHK_CINEMA: i32 = 117;
const ID_CHK_ORIGINAL: i32 = 118;
const ID_CHK_HIDE_BORDER: i32 = 119;
const ID_CHK_STRIP_TIME: i32 = 120;
const ID_BTN_TO_PILL: i32 = 121;
const ID_BTN_TO_TRAY: i32 = 122;
const ID_BTN_CLEAR_CACHE: i32 = 123;
const ID_LBL_STATUS: i32 = 201;
const ID_LBL_OPACITY: i32 = 202;
const ID_LBL_FONT: i32 = 203;

static mut BG_BRUSH: HBRUSH = HBRUSH(std::ptr::null_mut());
static mut UI_FONT: HFONT = HFONT(std::ptr::null_mut());
static mut UI_FONT_BOLD: HFONT = HFONT(std::ptr::null_mut());
static mut SYNCING_CONTROLS: bool = false;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn create_settings_window() -> HWND {
    unsafe {
        BG_BRUSH = CreateSolidBrush(COLORREF(0x0021120B)); // #0B1221 in BGR
        UI_FONT = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        );
        UI_FONT_BOLD = CreateFontW(
            -13,
            0,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        );

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let icon_big = load_app_icon(32);
        let icon_small = load_app_icon(16);

        let cls = w!("LntTranSettingsWin");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst.into(),
            hIcon: icon_big,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: BG_BRUSH,
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            Default::default(),
            cls,
            w!("LNTTRAN — Series LNT"),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            120,
            100,
            356,
            548,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default();

        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon_big.0 as isize));
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon_small.0 as isize));

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );

        build_controls(hwnd, hinst.into());
        sync_controls(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOW);
        hwnd
    }
}

unsafe fn add_ctrl(
    parent: HWND,
    hinst: windows::Win32::Foundation::HINSTANCE,
    class: PCWSTR,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
    bold: bool,
) -> HWND {
    let wide = to_wide(text);
    let ctrl = CreateWindowExW(
        windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(ex_style),
        class,
        PCWSTR(wide.as_ptr()),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | style),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as isize as *mut _),
        hinst,
        None,
    )
    .unwrap_or_default();
    let f = if bold { UI_FONT_BOLD } else { UI_FONT };
    SendMessageW(ctrl, WM_SETFONT, WPARAM(f.0 as usize), LPARAM(1));
    ctrl
}

unsafe fn build_controls(parent: HWND, hinst: windows::Win32::Foundation::HINSTANCE) {
    let mut y = 10;

    // Brand + live status header
    add_ctrl(
        parent,
        hinst,
        w!("STATIC"),
        "LNTTRAN • Series LNT Real-Time Translator",
        0,
        0,
        14,
        y,
        312,
        18,
        0,
        true,
    );
    y += 18;
    add_ctrl(
        parent,
        hinst,
        w!("STATIC"),
        "Đang khởi tạo PP-OCRv5...",
        0,
        0,
        14,
        y,
        312,
        18,
        ID_LBL_STATUS,
        false,
    );
    y += 24;

    // Hero Start/Stop button
    add_ctrl(
        parent,
        hinst,
        w!("BUTTON"),
        "▶  BẮT ĐẦU DỊCH REAL-TIME  (Alt+S)",
        BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
        0,
        14,
        y,
        312,
        34,
        ID_BTN_RUN,
        true,
    );
    y += 42;

    // Quick region / overlay row
    add_ctrl(parent, hinst, w!("BUTTON"), "Khóa vùng (Alt+R)", BS_PUSHBUTTON as u32, 0, 14, y, 100, 27, ID_BTN_LOCK_REGION, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Khóa sub (Alt+L)", BS_PUSHBUTTON as u32, 0, 120, y, 100, 27, ID_BTN_LOCK_OVERLAY, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Đè lên vùng", BS_PUSHBUTTON as u32, 0, 226, y, 100, 27, ID_BTN_ALIGN, false);
    y += 36;

    // Display mode
    add_ctrl(parent, hinst, w!("STATIC"), "Chế độ hiển thị:", 0, 0, 14, y, 110, 18, 0, true);
    let cbo_mode = add_ctrl(
        parent,
        hinst,
        w!("COMBOBOX"),
        "",
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
        0,
        125,
        y - 3,
        201,
        110,
        ID_CBO_MODE,
        false,
    );
    for item in ["Phụ đề phim (1 khối mượt)", "Giữ đúng bố cục (Đa dòng)"] {
        let w = to_wide(item);
        SendMessageW(cbo_mode, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    y += 30;

    // Engine selector
    add_ctrl(parent, hinst, w!("STATIC"), "Bộ đọc OCR/AI:", 0, 0, 14, y, 110, 18, 0, true);
    let cbo_eng = add_ctrl(
        parent,
        hinst,
        w!("COMBOBOX"),
        "",
        CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
        0,
        125,
        y - 3,
        201,
        110,
        ID_CBO_ENGINE,
        false,
    );
    for item in ["Local PP-OCRv5 (0đ • 0 cooldown)", "Gemini Vision API (Tự nhập Key)"] {
        let w = to_wide(item);
        SendMessageW(cbo_eng, CB_ADDSTRING, WPARAM(0), LPARAM(w.as_ptr() as isize));
    }
    y += 30;

    // Gemini API Key
    add_ctrl(parent, hinst, w!("STATIC"), "Gemini Key:", 0, 0, 14, y, 110, 18, 0, false);
    add_ctrl(
        parent,
        hinst,
        w!("EDIT"),
        "",
        ES_PASSWORD as u32 | ES_AUTOHSCROLL as u32 | WS_BORDER.0 | WS_TABSTOP.0,
        WS_EX_CLIENTEDGE.0,
        125,
        y - 2,
        201,
        22,
        ID_TXT_GEMINI_KEY,
        false,
    );
    y += 32;

    // Decor: Background style
    add_ctrl(parent, hinst, w!("STATIC"), "Decor nền phụ đề:", 0, 0, 14, y, 140, 18, 0, true);
    add_ctrl(parent, hinst, w!("STATIC"), "75%", 0, 0, 286, y, 40, 18, ID_LBL_OPACITY, true);
    y += 20;
    add_ctrl(parent, hinst, w!("BUTTON"), "Tắt nền (0%)", BS_PUSHBUTTON as u32, 0, 14, y, 100, 26, ID_BTN_BG_NONE, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Mờ tối", BS_PUSHBUTTON as u32, 0, 120, y, 100, 26, ID_BTN_BG_DARK, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Che cứng", BS_PUSHBUTTON as u32, 0, 226, y, 100, 26, ID_BTN_BG_SOLID, false);
    y += 30;

    let sld_op = add_ctrl(parent, hinst, TRACKBAR_CLASSW, "", TBS_AUTOTICKS, 0, 14, y, 312, 26, ID_SLD_OPACITY, false);
    SendMessageW(sld_op, TBM_SETRANGE, WPARAM(1), LPARAM((100 << 16) as isize));
    y += 30;

    // Decor: Text Color + Font Size
    add_ctrl(parent, hinst, w!("STATIC"), "Màu chữ:", 0, 0, 14, y + 3, 62, 18, 0, true);
    add_ctrl(parent, hinst, w!("BUTTON"), "Trắng", BS_PUSHBUTTON as u32, 0, 78, y, 58, 24, ID_BTN_COL_WHITE, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Vàng", BS_PUSHBUTTON as u32, 0, 141, y, 58, 24, ID_BTN_COL_YELLOW, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Cyan", BS_PUSHBUTTON as u32, 0, 204, y, 58, 24, ID_BTN_COL_CYAN, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Xanh", BS_PUSHBUTTON as u32, 0, 267, y, 59, 24, ID_BTN_COL_GREEN, false);
    y += 32;

    add_ctrl(parent, hinst, w!("STATIC"), "Cỡ chữ sub Việt:", 0, 0, 14, y, 140, 18, 0, true);
    add_ctrl(parent, hinst, w!("STATIC"), "26px", 0, 0, 286, y, 40, 18, ID_LBL_FONT, true);
    y += 20;
    let sld_font = add_ctrl(parent, hinst, TRACKBAR_CLASSW, "", TBS_AUTOTICKS, 0, 14, y, 312, 26, ID_SLD_FONT, false);
    SendMessageW(sld_font, TBM_SETRANGE, WPARAM(1), LPARAM((16 | (48 << 16)) as isize));
    y += 30;

    // Checkboxes
    add_ctrl(parent, hinst, w!("BUTTON"), "Viền chữ đậm rạp (siêu rõ khi tắt nền)", BS_AUTOCHECKBOX as u32, 0, 14, y, 312, 20, ID_CHK_CINEMA, false);
    y += 22;
    add_ctrl(parent, hinst, w!("BUTTON"), "Hiện kèm dòng gốc tiếng Anh bên dưới", BS_AUTOCHECKBOX as u32, 0, 14, y, 312, 20, ID_CHK_ORIGINAL, false);
    y += 22;
    add_ctrl(parent, hinst, w!("BUTTON"), "Ẩn hoàn toàn viền khung quét khi khóa", BS_AUTOCHECKBOX as u32, 0, 14, y, 312, 20, ID_CHK_HIDE_BORDER, false);
    y += 22;
    add_ctrl(parent, hinst, w!("BUTTON"), "Lọc bỏ đồng hồ player (6:00 / 21:57)", BS_AUTOCHECKBOX as u32, 0, 14, y, 312, 20, ID_CHK_STRIP_TIME, false);
    y += 28;

    // Footer: Floating Mini-Pill / System Tray / Clear Cache
    add_ctrl(parent, hinst, w!("BUTTON"), "● Treo nút nhỏ", BS_PUSHBUTTON as u32, 0, 14, y, 102, 29, ID_BTN_TO_PILL, true);
    add_ctrl(parent, hinst, w!("BUTTON"), "▾ Ẩn khay", BS_PUSHBUTTON as u32, 0, 121, y, 96, 29, ID_BTN_TO_TRAY, false);
    add_ctrl(parent, hinst, w!("BUTTON"), "Xóa Cache (0)", BS_PUSHBUTTON as u32, 0, 222, y, 104, 29, ID_BTN_CLEAR_CACHE, false);
}

pub fn sync_controls(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    let (settings, running, region_locked, status, cache_count) = {
        let st = lock_state();
        (
            st.settings.clone(),
            st.is_running,
            st.region_locked,
            st.status_text.clone(),
            st.cache_count,
        )
    };

    unsafe {
        SYNCING_CONTROLS = true;
        set_item_text(hwnd, ID_LBL_STATUS, &status);
        set_item_text(
            hwnd,
            ID_BTN_RUN,
            if running {
                "⏹  ĐANG DỊCH REAL-TIME — Dừng (Alt+S)"
            } else {
                "▶  BẮT ĐẦU DỊCH REAL-TIME  (Alt+S)"
            },
        );
        set_item_text(
            hwnd,
            ID_BTN_LOCK_REGION,
            if region_locked { "Mở vùng (Alt+R)" } else { "Khóa vùng (Alt+R)" },
        );
        set_item_text(
            hwnd,
            ID_BTN_LOCK_OVERLAY,
            if settings.lock_overlay { "Mở sub (Alt+L)" } else { "Khóa sub (Alt+L)" },
        );
        set_item_text(hwnd, ID_BTN_CLEAR_CACHE, &format!("Xóa Cache ({cache_count})"));

        if let Ok(c) = GetDlgItem(hwnd, ID_CBO_MODE) {
            let idx = if settings.display_mode == "layout" { 1 } else { 0 };
            SendMessageW(c, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
        }
        if let Ok(c) = GetDlgItem(hwnd, ID_CBO_ENGINE) {
            let idx = if settings.engine == "gemini_vision" { 1 } else { 0 };
            SendMessageW(c, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
        }

        if let Ok(edit) = GetDlgItem(hwnd, ID_TXT_GEMINI_KEY) {
            let cur = read_window_text(edit);
            if cur != settings.gemini_api_key {
                set_item_text(hwnd, ID_TXT_GEMINI_KEY, &settings.gemini_api_key);
            }
        }

        let op = if settings.bg_style == "none" { 0 } else { settings.bg_opacity as isize };
        if let Ok(s) = GetDlgItem(hwnd, ID_SLD_OPACITY) {
            SendMessageW(s, TBM_SETPOS, WPARAM(1), LPARAM(op));
        }
        set_item_text(hwnd, ID_LBL_OPACITY, &format!("{op}%"));

        let fsz = (settings.font_size as isize).clamp(16, 48);
        if let Ok(s) = GetDlgItem(hwnd, ID_SLD_FONT) {
            SendMessageW(s, TBM_SETPOS, WPARAM(1), LPARAM(fsz));
        }
        set_item_text(hwnd, ID_LBL_FONT, &format!("{fsz}px"));

        set_check(hwnd, ID_CHK_CINEMA, settings.stroke_cinema);
        set_check(hwnd, ID_CHK_ORIGINAL, settings.show_original);
        set_check(hwnd, ID_CHK_HIDE_BORDER, settings.hide_region_when_locked);
        set_check(hwnd, ID_CHK_STRIP_TIME, settings.strip_timestamps);
        SYNCING_CONTROLS = false;
    }
}

unsafe fn set_item_text(parent: HWND, id: i32, text: &str) {
    if let Ok(ctrl) = GetDlgItem(parent, id) {
        let w = to_wide(text);
        let _ = SetWindowTextW(ctrl, PCWSTR(w.as_ptr()));
    }
}

unsafe fn set_check(parent: HWND, id: i32, checked: bool) {
    if let Ok(ctrl) = GetDlgItem(parent, id) {
        SendMessageW(ctrl, BM_SETCHECK, WPARAM(if checked { 1 } else { 0 }), LPARAM(0));
    }
}

unsafe fn is_checked(parent: HWND, id: i32) -> bool {
    GetDlgItem(parent, id)
        .map(|c| SendMessageW(c, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1)
        .unwrap_or(false)
}

unsafe fn read_window_text(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..len as usize])
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut _);
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00F1E8E2));
            return LRESULT(BG_BRUSH.0 as isize);
        }
        WM_APP_SYNC_SETTINGS_UI => {
            sync_controls(hwnd);
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            post_ui_action(UiAction::ShowFloatingPill);
            return LRESULT(0);
        }
        WM_HSCROLL => {
            if SYNCING_CONTROLS {
                return LRESULT(0);
            }
            let op = GetDlgItem(hwnd, ID_SLD_OPACITY)
                .map(|s| SendMessageW(s, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as u8)
                .unwrap_or(75);
            let fsz = GetDlgItem(hwnd, ID_SLD_FONT)
                .map(|s| SendMessageW(s, TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as f32)
                .unwrap_or(26.0);

            {
                let mut st = lock_state();
                st.settings.bg_opacity = op;
                st.settings.bg_style = if op == 0 {
                    "none".to_string()
                } else if st.settings.bg_style == "none" {
                    "dark".to_string()
                } else {
                    st.settings.bg_style.clone()
                };
                st.settings.font_size = fsz;
                st.settings.save();
            }
            set_item_text(hwnd, ID_LBL_OPACITY, &format!("{op}%"));
            set_item_text(hwnd, ID_LBL_FONT, &format!("{}px", fsz as i32));
            post_ui_action(UiAction::RedrawAll);
            return LRESULT(0);
        }
        WM_COMMAND => {
            if SYNCING_CONTROLS {
                return LRESULT(0);
            }
            let id = (wparam.0 & 0xFFFF) as i32;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;

            match id {
                ID_BTN_RUN => post_ui_action(UiAction::ToggleRunning),
                ID_BTN_LOCK_REGION => post_ui_action(UiAction::ToggleLockRegion),
                ID_BTN_LOCK_OVERLAY => post_ui_action(UiAction::ToggleLockOverlay),
                ID_BTN_ALIGN => post_ui_action(UiAction::AlignOverlayOnRegion),
                ID_BTN_TO_PILL => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    post_ui_action(UiAction::ShowFloatingPill);
                }
                ID_BTN_TO_TRAY => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    post_ui_action(UiAction::HideToTrayOnly);
                }
                ID_BTN_CLEAR_CACHE => post_ui_action(UiAction::ClearCache),
                ID_BTN_BG_NONE => {
                    {
                        let mut st = lock_state();
                        st.settings.bg_style = "none".to_string();
                        st.settings.bg_opacity = 0;
                        st.settings.save();
                    }
                    sync_controls(hwnd);
                    post_ui_action(UiAction::RedrawAll);
                }
                ID_BTN_BG_DARK => {
                    {
                        let mut st = lock_state();
                        st.settings.bg_style = "dark".to_string();
                        if st.settings.bg_opacity < 20 {
                            st.settings.bg_opacity = 75;
                        }
                        st.settings.save();
                    }
                    sync_controls(hwnd);
                    post_ui_action(UiAction::RedrawAll);
                }
                ID_BTN_BG_SOLID => {
                    {
                        let mut st = lock_state();
                        st.settings.bg_style = "solid".to_string();
                        st.settings.bg_opacity = 96;
                        st.settings.save();
                    }
                    sync_controls(hwnd);
                    post_ui_action(UiAction::RedrawAll);
                }
                ID_BTN_COL_WHITE | ID_BTN_COL_YELLOW | ID_BTN_COL_CYAN | ID_BTN_COL_GREEN => {
                    let rgb = match id {
                        ID_BTN_COL_YELLOW => 0xFDE047,
                        ID_BTN_COL_CYAN => 0x67E8F9,
                        ID_BTN_COL_GREEN => 0x86EFAC,
                        _ => 0xFFFFFF,
                    };
                    {
                        let mut st = lock_state();
                        st.settings.text_color_rgb = rgb;
                        st.settings.save();
                    }
                    post_ui_action(UiAction::RedrawAll);
                }
                ID_CBO_MODE if code == CBN_SELCHANGE => {
                    if let Ok(c) = GetDlgItem(hwnd, ID_CBO_MODE) {
                        let idx = SendMessageW(c, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                        let mut st = lock_state();
                        st.settings.display_mode = if idx == 1 { "layout" } else { "movie" }.to_string();
                        st.settings.save();
                    }
                    post_ui_action(UiAction::ResetDiff);
                    post_ui_action(UiAction::RedrawAll);
                }
                ID_CBO_ENGINE if code == CBN_SELCHANGE => {
                    if let Ok(c) = GetDlgItem(hwnd, ID_CBO_ENGINE) {
                        let idx = SendMessageW(c, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
                        let mut st = lock_state();
                        st.settings.engine = if idx == 1 { "gemini_vision" } else { "local_ocr" }.to_string();
                        st.settings.save();
                    }
                    post_ui_action(UiAction::ResetDiff);
                }
                ID_TXT_GEMINI_KEY if code == EN_CHANGE => {
                    if let Ok(edit) = GetDlgItem(hwnd, ID_TXT_GEMINI_KEY) {
                        let key = read_window_text(edit);
                        let mut st = lock_state();
                        st.settings.gemini_api_key = key.trim().to_string();
                        st.settings.save();
                    }
                }
                ID_CHK_CINEMA | ID_CHK_ORIGINAL | ID_CHK_HIDE_BORDER | ID_CHK_STRIP_TIME => {
                    {
                        let mut st = lock_state();
                        st.settings.stroke_cinema = is_checked(hwnd, ID_CHK_CINEMA);
                        st.settings.show_original = is_checked(hwnd, ID_CHK_ORIGINAL);
                        st.settings.hide_region_when_locked = is_checked(hwnd, ID_CHK_HIDE_BORDER);
                        st.settings.strip_timestamps = is_checked(hwnd, ID_CHK_STRIP_TIME);
                        st.settings.save();
                    }
                    post_ui_action(UiAction::RedrawAll);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
