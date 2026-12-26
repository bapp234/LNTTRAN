use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    // Physical screen coordinates (DPI-aware)
    pub region_x: i32,
    pub region_y: i32,
    pub region_w: i32,
    pub region_h: i32,

    pub overlay_x: i32,
    pub overlay_y: i32,
    pub overlay_w: i32,
    pub overlay_h: i32,

    pub pill_x: i32,
    pub pill_y: i32,

    // Behavior
    pub display_mode: String, // "movie" | "layout"
    pub engine: String,       // "local_ocr" | "gemini_vision"
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub target_lang: String,
    pub scan_interval_ms: u64,
    pub hide_region_when_locked: bool,
    pub lock_overlay: bool,
    pub strip_timestamps: bool,

    // Decor
    pub bg_style: String,     // "none" | "dark" | "solid"
    pub bg_opacity: u8,       // 0..100
    pub text_color_rgb: u32,  // 0xRRGGBB
    pub font_size: f32,       // 16..52
    pub stroke_cinema: bool,
    pub show_original: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            region_x: 280,
            region_y: 720,
            region_w: 840,
            region_h: 130,

            overlay_x: 260,
            overlay_y: 570,
            overlay_w: 880,
            overlay_h: 130,

            pill_x: 36,
            pill_y: 80,

            display_mode: "movie".to_string(),
            engine: "local_ocr".to_string(),
            gemini_api_key: String::new(),
            gemini_model: "gemini-2.5-flash-lite".to_string(),
            target_lang: "vi".to_string(),
            scan_interval_ms: 75,
            hide_region_when_locked: false,
            lock_overlay: false,
            strip_timestamps: true,

            bg_style: "dark".to_string(),
            bg_opacity: 75,
            text_color_rgb: 0xFFFFFF,
            font_size: 26.0,
            stroke_cinema: true,
            show_original: false,
        }
    }
}

impl AppSettings {
    pub fn exe_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn settings_path() -> PathBuf {
        Self::exe_dir().join("settings.json")
    }

    pub fn models_dir() -> PathBuf {
        Self::exe_dir().join("models")
    }

    pub fn load() -> Self {
        let path = Self::settings_path();
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(parsed) = serde_json::from_str::<Self>(&raw) {
                return parsed;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(Self::settings_path(), json);
        }
    }
}
