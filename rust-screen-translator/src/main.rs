#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cache;
mod capture;
mod config;
mod ocr_engine;
mod translate;
mod ui;

use config::AppSettings;
use ocr_engine::{merge_for_movie_mode, LocalOcrEngine};
use std::io::Write;
use std::time::Instant;
use translate::TranslatorClient;

fn install_panic_logger() {
    std::panic::set_hook(Box::new(|info| {
        let log_path = AppSettings::exe_dir().join("lnttran_error.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
        {
            let _ = writeln!(f, "[PANIC] {info}");
        }
    }));
}

fn main() {
    install_panic_logger();
    let args: Vec<String> = std::env::args().collect();

    if let Some(pos) = args.iter().position(|a| a == "--test-image") {
        if let Some(img_path) = args.get(pos + 1) {
            let layout_mode = args.iter().any(|a| a == "--layout");
            let out_path = args
                .iter()
                .position(|a| a == "--out")
                .and_then(|i| args.get(i + 1))
                .cloned();
            let report = run_cli_test(img_path, layout_mode);
            if let Some(p) = out_path {
                let _ = std::fs::write(p, &report);
            } else {
                println!("{report}");
            }
            return;
        }
    }

    let auto_start = args.iter().any(|a| a == "--autostart");
    ui::run_gui_app(auto_start);
}

fn run_cli_test(img_path: &str, layout_mode: bool) -> String {
    let mut out = String::new();
    let t_init = Instant::now();
    let mut ocr = match LocalOcrEngine::init(&AppSettings::models_dir()) {
        Ok(e) => e,
        Err(e) => return format!("INIT ERROR: {e}\n"),
    };
    out.push_str(&format!(
        "PP-OCRv5 init: {}ms (models: {})\n",
        t_init.elapsed().as_millis(),
        AppSettings::models_dir().display()
    ));

    let img = match image::open(img_path) {
        Ok(i) => i.to_rgb8(),
        Err(e) => return format!("OPEN IMAGE ERROR: {e}\n"),
    };

    let t_ocr = Instant::now();
    let blocks = match ocr.recognize(&img, true) {
        Ok(b) => b,
        Err(e) => return format!("OCR ERROR: {e}\n"),
    };
    let ocr_ms = t_ocr.elapsed().as_millis();
    out.push_str(&format!("Detected {} lines in {}ms:\n", blocks.len(), ocr_ms));

    for (i, b) in blocks.iter().enumerate() {
        out.push_str(&format!(
            "  [{}] (x={:.2}, y={:.2}, w={:.2}, h={:.2}, score={:.2}) \"{}\"\n",
            i + 1,
            b.norm_x,
            b.norm_y,
            b.norm_w,
            b.norm_h,
            b.score,
            b.text
        ));
    }

    let tr = TranslatorClient::new();
    let t_tr = Instant::now();
    if layout_mode {
        let texts: Vec<String> = blocks.iter().map(|b| b.text.clone()).collect();
        match tr.translate_lines_batch(&texts, "vi") {
            Ok((lines, eng)) => {
                out.push_str(&format!(
                    "Layout Batch Translate ({}ms via {}):\n",
                    t_tr.elapsed().as_millis(),
                    eng
                ));
                for (i, line) in lines.iter().enumerate() {
                    out.push_str(&format!("  [{}] => \"{}\"\n", i + 1, line));
                }
            }
            Err(e) => out.push_str(&format!("TRANSLATE ERROR: {e}\n")),
        }
    } else {
        let merged = merge_for_movie_mode(&blocks);
        out.push_str(&format!("Merged Movie Line: \"{}\"\n", merged));
        match tr.translate_fast(&merged, "vi") {
            Ok((vi, eng)) => {
                out.push_str(&format!(
                    "Translate ({}ms via {}): \"{}\"\n",
                    t_tr.elapsed().as_millis(),
                    eng,
                    vi
                ));
            }
            Err(e) => out.push_str(&format!("TRANSLATE ERROR: {e}\n")),
        }
    }

    out
}
