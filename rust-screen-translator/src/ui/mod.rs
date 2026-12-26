pub mod gdiplus;
pub mod overlays;
pub mod settings;

use crate::cache::{are_similar, FuzzyCache};
use crate::capture::ScreenCapturer;
use crate::config::AppSettings;
use crate::ocr_engine::{merge_for_movie_mode, LocalOcrEngine};
use crate::translate::TranslatorClient;
use gdiplus::GdiplusGuard;
use overlays::{
    create_floating_pill_window, create_overlay_window, create_region_window, init_global_state,
    lock_state, render_floating_pill, render_overlay_window, render_region_window,
    set_click_through, show_window_no_activate, LayoutLine, OverlayContent, SharedUiState,
};
use settings::{create_settings_window, sync_controls};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, IsWindowVisible, LoadIconW, LoadImageW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow, SetWindowPos, ShowWindow,
    TrackPopupMenu, TranslateMessage, HICON, HWND_TOPMOST, IDI_APPLICATION, IMAGE_ICON,
    LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE, SW_HIDE, SW_SHOW,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP, WM_HOTKEY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
};

pub const WM_APP_ACTION: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_REDRAW_REGION: u32 = WM_APP + 10;
pub const WM_APP_REDRAW_OVERLAY: u32 = WM_APP + 11;
pub const WM_APP_REDRAW_PILL: u32 = WM_APP + 12;
pub const WM_APP_SYNC_SETTINGS_UI: u32 = WM_APP + 13;

const HK_TOGGLE_RUN: i32 = 9001;
const HK_LOCK_REGION: i32 = 9002;
const HK_LOCK_OVERLAY: i32 = 9003;
const HK_HIDE_OVERLAY: i32 = 9004;

const MENU_TOGGLE_RUN: usize = 3001;
const MENU_SHOW_PILL: usize = 3002;
const MENU_SHOW_SETTINGS: usize = 3003;
const MENU_HIDE_TO_TRAY: usize = 3004;
const MENU_LOCK_REGION: usize = 3005;
const MENU_LOCK_OVERLAY: usize = 3006;
const MENU_EXIT: usize = 3009;

// Lock-free atomic HWNDs & hit-test flags: completely eliminates any possibility of Mutex deadlock!
static CTRL_HWND: AtomicIsize = AtomicIsize::new(0);
static REGION_HWND: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_HWND: AtomicIsize = AtomicIsize::new(0);
static PILL_HWND: AtomicIsize = AtomicIsize::new(0);
static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);

pub static REGION_LOCKED_ATOMIC: AtomicBool = AtomicBool::new(false);
pub static OVERLAY_LOCKED_ATOMIC: AtomicBool = AtomicBool::new(false);

static WORKER_RESET_DIFF: AtomicBool = AtomicBool::new(false);
static WORKER_CLEAR_CACHE: AtomicBool = AtomicBool::new(false);
static WORKER_SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[repr(usize)]
#[derive(Debug, Clone, Copy)]
pub enum UiAction {
    ToggleRunning = 1,
    ToggleLockRegion = 2,
    ToggleLockOverlay = 3,
    ToggleOverlayVis = 4,
    AlignOverlayOnRegion = 5,
    ToggleSettings = 6,
    ShowFloatingPill = 7,
    HideToTrayOnly = 8,
    ShowContextMenu = 9,
    RedrawAll = 10,
    ResetDiff = 11,
    ClearCache = 12,
    ExitApp = 13,
}

impl UiAction {
    fn from_usize(v: usize) -> Option<Self> {
        match v {
            1 => Some(Self::ToggleRunning),
            2 => Some(Self::ToggleLockRegion),
            3 => Some(Self::ToggleLockOverlay),
            4 => Some(Self::ToggleOverlayVis),
            5 => Some(Self::AlignOverlayOnRegion),
            6 => Some(Self::ToggleSettings),
            7 => Some(Self::ShowFloatingPill),
            8 => Some(Self::HideToTrayOnly),
            9 => Some(Self::ShowContextMenu),
            10 => Some(Self::RedrawAll),
            11 => Some(Self::ResetDiff),
            12 => Some(Self::ClearCache),
            13 => Some(Self::ExitApp),
            _ => None,
        }
    }
}

fn atomic_hwnd(a: &AtomicIsize) -> HWND {
    HWND(a.load(Ordering::Relaxed) as *mut _)
}

pub fn load_app_icon(size: i32) -> HICON {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        if let Ok(handle) = LoadImageW(
            hinst,
            PCWSTR(1 as *const u16),
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        ) {
            if !handle.0.is_null() {
                return HICON(handle.0);
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

/// Lock-free message posting to the UI controller window.
pub fn post_ui_action(action: UiAction) {
    let ctrl = atomic_hwnd(&CTRL_HWND);
    if !ctrl.0.is_null() {
        unsafe {
            let _ = PostMessageW(ctrl, WM_APP_ACTION, WPARAM(action as usize), LPARAM(0));
        }
    }
}

/// Lock-free UI refresh notification (NEVER locks SharedUiState!).
/// Only redraws Settings/Pill when visible to avoid unnecessary GDI churn on every subtitle line.
fn notify_overlay_updated(update_settings_status: bool) {
    let ov_h = atomic_hwnd(&OVERLAY_HWND);
    unsafe {
        if !ov_h.0.is_null() {
            let _ = PostMessageW(ov_h, WM_APP_REDRAW_OVERLAY, WPARAM(0), LPARAM(0));
        }
        if update_settings_status {
            let set_h = atomic_hwnd(&SETTINGS_HWND);
            if !set_h.0.is_null() && IsWindowVisible(set_h).as_bool() {
                let _ = PostMessageW(set_h, WM_APP_SYNC_SETTINGS_UI, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub fn run_gui_app(auto_start_test: bool) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _gdip = GdiplusGuard::start();

    let settings = AppSettings::load();
    OVERLAY_LOCKED_ATOMIC.store(settings.lock_overlay, Ordering::Relaxed);
    REGION_LOCKED_ATOMIC.store(false, Ordering::Relaxed);

    let state = Arc::new(Mutex::new(SharedUiState {
        settings: settings.clone(),
        is_running: false,
        region_locked: false,
        overlay_hidden: false,
        status_text: "Đang nạp model PP-OCRv5 (~12MB)...".to_string(),
        last_en: String::new(),
        last_vi: String::new(),
        cache_count: 0,
        overlay_content: OverlayContent::Empty,
    }));
    init_global_state(Arc::clone(&state));

    let ctrl_hwnd = create_controller_window();
    CTRL_HWND.store(ctrl_hwnd.0 as isize, Ordering::Relaxed);

    let region_hwnd = create_region_window(
        settings.region_x,
        settings.region_y,
        settings.region_w,
        settings.region_h,
    );
    REGION_HWND.store(region_hwnd.0 as isize, Ordering::Relaxed);

    let overlay_hwnd = create_overlay_window(
        settings.overlay_x,
        settings.overlay_y,
        settings.overlay_w,
        settings.overlay_h,
    );
    OVERLAY_HWND.store(overlay_hwnd.0 as isize, Ordering::Relaxed);

    let pill_hwnd = create_floating_pill_window(settings.pill_x, settings.pill_y);
    PILL_HWND.store(pill_hwnd.0 as isize, Ordering::Relaxed);

    let settings_hwnd = create_settings_window();
    SETTINGS_HWND.store(settings_hwnd.0 as isize, Ordering::Relaxed);

    set_click_through(overlay_hwnd, settings.lock_overlay);
    add_tray_icon(ctrl_hwnd);
    register_hotkeys(ctrl_hwnd);

    let worker_state = Arc::clone(&state);
    thread::spawn(move || {
        run_realtime_worker(worker_state);
    });

    if auto_start_test {
        post_ui_action(UiAction::ToggleRunning);
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    WORKER_SHUTDOWN.store(true, Ordering::Relaxed);
    unregister_hotkeys(ctrl_hwnd);
    remove_tray_icon(ctrl_hwnd);
}

fn create_controller_window() -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cls = w!("LntTranControllerHidden");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(controller_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);
        CreateWindowExW(
            Default::default(),
            cls,
            w!("LntCtrl"),
            Default::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            hinst,
            None,
        )
        .unwrap_or_default()
    }
}

fn register_hotkeys(hwnd: HWND) {
    unsafe {
        let mods = HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_NOREPEAT.0);
        let _ = RegisterHotKey(hwnd, HK_TOGGLE_RUN, mods, 0x53); // Alt+S
        let _ = RegisterHotKey(hwnd, HK_LOCK_REGION, mods, 0x52); // Alt+R
        let _ = RegisterHotKey(hwnd, HK_LOCK_OVERLAY, mods, 0x4C); // Alt+L
        let _ = RegisterHotKey(hwnd, HK_HIDE_OVERLAY, mods, 0x44); // Alt+D
    }
}

fn unregister_hotkeys(hwnd: HWND) {
    unsafe {
        let _ = UnregisterHotKey(hwnd, HK_TOGGLE_RUN);
        let _ = UnregisterHotKey(hwnd, HK_LOCK_REGION);
        let _ = UnregisterHotKey(hwnd, HK_LOCK_OVERLAY);
        let _ = UnregisterHotKey(hwnd, HK_HIDE_OVERLAY);
    }
}

fn add_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: load_app_icon(16),
            ..Default::default()
        };
        let tip: Vec<u16> = "LNTTRAN • Series LNT Real-Time Translator"
            .encode_utf16()
            .collect();
        for (dst, &src) in nid.szTip.iter_mut().zip(tip.iter()) {
            *dst = src;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe fn show_popup_menu(ctrl_hwnd: HWND) {
    let (running, r_lock, o_lock) = {
        let st = lock_state();
        (st.is_running, st.region_locked, st.settings.lock_overlay)
    };
    let Ok(menu) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_TOGGLE_RUN,
        if running {
            w!("⏹ Dừng LNTTRAN (Alt+S)")
        } else {
            w!("▶ Bắt đầu LNTTRAN (Alt+S)")
        },
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_LOCK_REGION,
        if r_lock {
            w!("🔓 Mở khóa khung quét (Alt+R)")
        } else {
            w!("🔒 Khóa khung quét (Alt+R)")
        },
    );
    let _ = AppendMenuW(
        menu,
        MF_STRING,
        MENU_LOCK_OVERLAY,
        if o_lock {
            w!("🔓 Mở kéo vị trí sub (Alt+L)")
        } else {
            w!("🔒 Khóa vị trí sub (Alt+L)")
        },
    );
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW_PILL, w!("● Hiện nút tròn treo nổi"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_SHOW_SETTINGS, w!("⚙ Mở Cài đặt LNTTRAN"));
    let _ = AppendMenuW(menu, MF_STRING, MENU_HIDE_TO_TRAY, w!("▾ Ẩn hẳn vào khay hệ thống"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT, w!("✖ Thoát hoàn toàn"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(ctrl_hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        ctrl_hwnd,
        None,
    );
    let _ = DestroyMenu(menu);

    match cmd.0 as usize {
        MENU_TOGGLE_RUN => handle_ui_action(UiAction::ToggleRunning),
        MENU_LOCK_REGION => handle_ui_action(UiAction::ToggleLockRegion),
        MENU_LOCK_OVERLAY => handle_ui_action(UiAction::ToggleLockOverlay),
        MENU_SHOW_PILL => handle_ui_action(UiAction::ShowFloatingPill),
        MENU_SHOW_SETTINGS => {
            let sh = atomic_hwnd(&SETTINGS_HWND);
            let _ = ShowWindow(sh, SW_SHOW);
            let _ = SetForegroundWindow(sh);
            sync_controls(sh);
        }
        MENU_HIDE_TO_TRAY => handle_ui_action(UiAction::HideToTrayOnly),
        MENU_EXIT => handle_ui_action(UiAction::ExitApp),
        _ => {}
    }
}

fn handle_ui_action(action: UiAction) {
    let ctrl_h = atomic_hwnd(&CTRL_HWND);
    let reg_h = atomic_hwnd(&REGION_HWND);
    let ov_h = atomic_hwnd(&OVERLAY_HWND);
    let pill_h = atomic_hwnd(&PILL_HWND);
    let set_h = atomic_hwnd(&SETTINGS_HWND);

    match action {
        UiAction::ToggleRunning => {
            let now_running = {
                let mut st = lock_state();
                st.is_running = !st.is_running;
                if st.is_running {
                    st.region_locked = true;
                    st.settings.lock_overlay = true;
                    st.settings.save();
                } else {
                    st.overlay_content = OverlayContent::Empty;
                }
                st.is_running
            };
            if now_running {
                REGION_LOCKED_ATOMIC.store(true, Ordering::Relaxed);
                OVERLAY_LOCKED_ATOMIC.store(true, Ordering::Relaxed);
                set_click_through(reg_h, true);
                set_click_through(ov_h, true);
                WORKER_RESET_DIFF.store(true, Ordering::Relaxed);
            }
            render_region_window(reg_h);
            render_overlay_window(ov_h);
            render_floating_pill(pill_h);
            sync_controls(set_h);
        }
        UiAction::ToggleLockRegion => {
            let locked = {
                let mut st = lock_state();
                st.region_locked = !st.region_locked;
                st.region_locked
            };
            REGION_LOCKED_ATOMIC.store(locked, Ordering::Relaxed);
            set_click_through(reg_h, locked);
            render_region_window(reg_h);
            sync_controls(set_h);
        }
        UiAction::ToggleLockOverlay => {
            let locked = {
                let mut st = lock_state();
                st.settings.lock_overlay = !st.settings.lock_overlay;
                st.settings.save();
                st.settings.lock_overlay
            };
            OVERLAY_LOCKED_ATOMIC.store(locked, Ordering::Relaxed);
            set_click_through(ov_h, locked);
            render_overlay_window(ov_h);
            sync_controls(set_h);
        }
        UiAction::ToggleOverlayVis => {
            {
                let mut st = lock_state();
                st.overlay_hidden = !st.overlay_hidden;
            }
            render_overlay_window(ov_h);
        }
        UiAction::AlignOverlayOnRegion => {
            let (rx, ry, rw, rh) = {
                let mut st = lock_state();
                let rx = (st.settings.region_x - 10).max(0);
                let ry = (st.settings.region_y - 4).max(0);
                let rw = st.settings.region_w + 20;
                let rh = (st.settings.region_h + 8).max(60);
                st.settings.overlay_x = rx;
                st.settings.overlay_y = ry;
                st.settings.overlay_w = rw;
                st.settings.overlay_h = rh;
                st.settings.save();
                (rx, ry, rw, rh)
            };
            unsafe {
                let _ = SetWindowPos(ov_h, HWND_TOPMOST, rx, ry, rw, rh, SWP_NOACTIVATE);
            }
            render_overlay_window(ov_h);
        }
        UiAction::ToggleSettings => unsafe {
            if IsWindowVisible(set_h).as_bool() {
                let _ = ShowWindow(set_h, SW_HIDE);
            } else {
                let _ = ShowWindow(set_h, SW_SHOW);
                let _ = SetForegroundWindow(set_h);
                sync_controls(set_h);
            }
        },
        UiAction::ShowFloatingPill => {
            show_window_no_activate(pill_h, true);
            render_floating_pill(pill_h);
        }
        UiAction::HideToTrayOnly => unsafe {
            let _ = ShowWindow(set_h, SW_HIDE);
            show_window_no_activate(pill_h, false);
        },
        UiAction::ShowContextMenu => unsafe {
            show_popup_menu(ctrl_h);
        },
        UiAction::RedrawAll => {
            render_region_window(reg_h);
            render_overlay_window(ov_h);
            render_floating_pill(pill_h);
        }
        UiAction::ResetDiff => {
            WORKER_RESET_DIFF.store(true, Ordering::Relaxed);
        }
        UiAction::ClearCache => {
            WORKER_CLEAR_CACHE.store(true, Ordering::Relaxed);
        }
        UiAction::ExitApp => unsafe {
            WORKER_SHUTDOWN.store(true, Ordering::Relaxed);
            let _ = DestroyWindow(reg_h);
            let _ = DestroyWindow(ov_h);
            let _ = DestroyWindow(pill_h);
            let _ = DestroyWindow(set_h);
            PostQuitMessage(0);
        },
    }
}

unsafe extern "system" fn controller_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_ACTION => {
            if let Some(act) = UiAction::from_usize(wparam.0) {
                handle_ui_action(act);
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            match wparam.0 as i32 {
                HK_TOGGLE_RUN => handle_ui_action(UiAction::ToggleRunning),
                HK_LOCK_REGION => handle_ui_action(UiAction::ToggleLockRegion),
                HK_LOCK_OVERLAY => handle_ui_action(UiAction::ToggleLockOverlay),
                HK_HIDE_OVERLAY => handle_ui_action(UiAction::ToggleOverlayVis),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_APP_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                show_popup_menu(hwnd);
            } else if ev == WM_LBUTTONDBLCLK || ev == WM_LBUTTONUP {
                handle_ui_action(UiAction::ShowFloatingPill);
                handle_ui_action(UiAction::ToggleSettings);
            }
            return LRESULT(0);
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_realtime_worker(state: Arc<Mutex<SharedUiState>>) {
    let cache_path = AppSettings::exe_dir().join("lnttran_cache.json");
    let mut cache = FuzzyCache::load(cache_path);
    let translator = TranslatorClient::new();
    let mut capturer = ScreenCapturer::new();

    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.cache_count = cache.len();
    }

    let mut local_ocr = match LocalOcrEngine::init(&AppSettings::models_dir()) {
        Ok(engine) => {
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status_text = format!("Sẵn sàng • PP-OCRv5 ONNX • Cache: {}", cache.len());
            }
            Some(engine)
        }
        Err(err) => {
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status_text = format!("Lỗi tải model: {}", err.chars().take(48).collect::<String>());
            }
            None
        }
    };
    notify_overlay_updated(true);

    let mut last_signature = String::new();
    let mut empty_streak = 0u32;
    let mut last_ocr_tick = Instant::now();

    while !WORKER_SHUTDOWN.load(Ordering::Relaxed) {
        if WORKER_CLEAR_CACHE.swap(false, Ordering::Relaxed) {
            cache.clear();
            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.cache_count = 0;
                st.status_text = "Đã xóa cache dịch!".to_string();
            }
            notify_overlay_updated(true);
        }

        let (running, settings) = {
            let st = state.lock().unwrap_or_else(|e| e.into_inner());
            (st.is_running, st.settings.clone())
        };

        if !running {
            last_signature.clear();
            empty_streak = 0;
            capturer.reset_diff();
            thread::sleep(Duration::from_millis(70));
            continue;
        }

        let force_flag = WORKER_RESET_DIFF.swap(false, Ordering::Relaxed);
        let interval = settings.scan_interval_ms.clamp(55, 350);

        // Heartbeat recovery: when currently showing blank, force a periodic re-check every 650ms
        // so it can NEVER get stuck blank after text reappears!
        let heartbeat_due = last_signature.is_empty() && last_ocr_tick.elapsed() >= Duration::from_millis(650);
        let force = force_flag || heartbeat_due;

        let rx = settings.region_x + 4;
        let ry = settings.region_y + 4;
        let rw = (settings.region_w - 8).max(32);
        let rh = (settings.region_h - 8).max(24);

        let Some((changed, has_edges)) = capturer.capture_and_analyze(rx, ry, rw, rh, force) else {
            thread::sleep(Duration::from_millis(interval));
            continue;
        };

        // Fast ~0.1ms empty-scene gate: if no sharp text edges exist in the box, clear cleanly & skip ONNX!
        if !has_edges {
            if !last_signature.is_empty() {
                empty_streak += 1;
                if empty_streak >= 2 {
                    last_signature.clear();
                    empty_streak = 0;
                    {
                        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                        st.overlay_content = OverlayContent::Empty;
                    }
                    notify_overlay_updated(false);
                }
            }
            thread::sleep(Duration::from_millis(interval));
            continue;
        }

        if !changed {
            thread::sleep(Duration::from_millis(interval));
            continue;
        }

        let Some(img) = capturer.current_rgb_image() else {
            thread::sleep(Duration::from_millis(interval));
            continue;
        };
        last_ocr_tick = Instant::now();

        // Branch A: User-activated Gemini Vision API
        if settings.engine == "gemini_vision" {
            let sw = Instant::now();
            let preserve = settings.display_mode == "layout";
            match translator.gemini_vision_translate(
                &img,
                &settings.gemini_api_key,
                &settings.gemini_model,
                &settings.target_lang,
                preserve,
            ) {
                Ok(vi) => {
                    let ms = sw.elapsed().as_millis();
                    if vi.is_empty() {
                        empty_streak += 1;
                        if empty_streak >= 2 && !last_signature.is_empty() {
                            last_signature.clear();
                            {
                                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                                st.overlay_content = OverlayContent::Empty;
                            }
                            notify_overlay_updated(false);
                        }
                    } else {
                        empty_streak = 0;
                        last_signature = vi.clone();
                        {
                            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                            st.overlay_content = OverlayContent::Single {
                                translated: vi.clone(),
                                original: String::new(),
                            };
                            st.last_vi = vi;
                            st.status_text = format!("Gemini Vision: {ms}ms • 0 lỗi font");
                        }
                        notify_overlay_updated(true);
                    }
                }
                Err(e) => {
                    {
                        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                        st.status_text = format!("Gemini: {}", e.chars().take(46).collect::<String>());
                    }
                    notify_overlay_updated(true);
                }
            }
            thread::sleep(Duration::from_millis(interval.max(160)));
            continue;
        }

        // Branch B: Local PP-OCRv5 ONNX (0đ, 0 cooldown)
        let Some(ocr) = local_ocr.as_mut() else {
            thread::sleep(Duration::from_millis(250));
            continue;
        };

        let t_ocr = Instant::now();
        let blocks = match ocr.recognize(&img, settings.strip_timestamps) {
            Ok(b) => b,
            Err(_) => {
                thread::sleep(Duration::from_millis(interval));
                continue;
            }
        };
        let ocr_ms = t_ocr.elapsed().as_millis();

        if blocks.is_empty() {
            empty_streak += 1;
            if empty_streak >= 2 && !last_signature.is_empty() {
                last_signature.clear();
                {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.overlay_content = OverlayContent::Empty;
                }
                notify_overlay_updated(false);
            }
            thread::sleep(Duration::from_millis(interval));
            continue;
        }
        empty_streak = 0;

        if settings.display_mode == "layout" {
            let sig = blocks
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !force && are_similar(&sig, &last_signature, 0.90) {
                thread::sleep(Duration::from_millis(interval));
                continue;
            }
            last_signature = sig;

            let mut results: Vec<String> = vec![String::new(); blocks.len()];
            let mut missing_idx = Vec::new();
            let mut missing_texts = Vec::new();

            for (i, blk) in blocks.iter().enumerate() {
                if let Some(hit) = cache.get(&blk.text) {
                    results[i] = hit;
                } else {
                    missing_idx.push(i);
                    missing_texts.push(blk.text.clone());
                }
            }

            let t_tr = Instant::now();
            let mut used_eng = "cache";
            if !missing_texts.is_empty() {
                if let Ok((translated_batch, eng)) =
                    translator.translate_lines_batch(&missing_texts, &settings.target_lang)
                {
                    used_eng = eng;
                    for (idx, tr) in missing_idx.into_iter().zip(translated_batch.into_iter()) {
                        cache.insert(&blocks[idx].text, &tr);
                        results[idx] = tr;
                    }
                } else {
                    for idx in missing_idx {
                        results[idx] = blocks[idx].text.clone();
                    }
                }
            }
            let tr_ms = t_tr.elapsed().as_millis();

            let layout_lines: Vec<LayoutLine> = blocks
                .iter()
                .zip(results.into_iter())
                .map(|(b, tr)| LayoutLine {
                    translated: tr,
                    norm_x: b.norm_x,
                    norm_y: b.norm_y,
                    norm_w: b.norm_w,
                    norm_h: b.norm_h,
                })
                .collect();

            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.overlay_content = OverlayContent::Layout(layout_lines);
                st.cache_count = cache.len();
                st.status_text = format!(
                    "OCR: {ocr_ms}ms ({} dòng) • Dịch: {tr_ms}ms ({used_eng})",
                    blocks.len()
                );
            }
            notify_overlay_updated(true);
        } else {
            let merged = merge_for_movie_mode(&blocks);
            if merged.is_empty() {
                thread::sleep(Duration::from_millis(interval));
                continue;
            }
            if !force && are_similar(&merged, &last_signature, 0.87) {
                thread::sleep(Duration::from_millis(interval));
                continue;
            }
            last_signature = merged.clone();

            let t_tr = Instant::now();
            let (vi, eng) = if let Some(hit) = cache.get(&merged) {
                (hit, "cache")
            } else {
                match translator.translate_fast(&merged, &settings.target_lang) {
                    Ok((tr, e)) => {
                        cache.insert(&merged, &tr);
                        (tr, e)
                    }
                    Err(_) => (merged.clone(), "raw"),
                }
            };
            let tr_ms = t_tr.elapsed().as_millis();

            {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.overlay_content = OverlayContent::Single {
                    translated: vi.clone(),
                    original: merged.clone(),
                };
                st.last_en = merged;
                st.last_vi = vi;
                st.cache_count = cache.len();
                st.status_text = format!(
                    "OCR: {ocr_ms}ms • Dịch: {tr_ms}ms ({eng}) • Cache: {}",
                    cache.len()
                );
            }
            notify_overlay_updated(true);
        }

        thread::sleep(Duration::from_millis(interval));
    }

    cache.flush();
}
