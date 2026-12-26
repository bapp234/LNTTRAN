#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cache;
mod ocr;
mod translate;

use cache::FuzzyCache;
use ocr::WinOcr;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use translate::{create_http_agent, translate_text, TranslateConfig};

const BIND_ADDR: &str = "127.0.0.1:47891";
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

struct AppState {
    ocr: WinOcr,
    http_agent: ureq::Agent,
    cache: Mutex<FuzzyCache>,
    recent_lines: Mutex<VecDeque<String>>,
    log_file: Mutex<Option<File>>,
    shutdown: AtomicBool,
}

impl AppState {
    fn log(&self, msg: &str) {
        if let Ok(mut guard) = self.log_file.lock() {
            if let Some(f) = guard.as_mut() {
                let _ = writeln!(f, "{msg}");
                let _ = f.flush();
            }
        }
    }
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    ocr_language: String,
    cached_lines: usize,
}

#[derive(Serialize)]
struct OcrTranslateResponse {
    ok: bool,
    source: String,
    translated: String,
    cached: bool,
    engine: String,
    ocr_ms: u128,
    translate_ms: u128,
}

#[derive(Deserialize)]
struct CachePutRequest {
    source: String,
    translated: String,
}

#[derive(Deserialize)]
struct TranslateOnlyRequest {
    text: String,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    target_lang: Option<String>,
    #[serde(default)]
    gemini_api_key: Option<String>,
    #[serde(default)]
    gemini_model: Option<String>,
}

fn main() {
    let log_file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(exe_sibling_path("helper.log"))
        .ok();

    let server = match Server::http(BIND_ADDR) {
        Ok(s) => s,
        Err(_) => {
            // Another instance is already running on 127.0.0.1:47891 — exit silently
            std::process::exit(0);
        }
    };

    let ocr = match WinOcr::init() {
        Ok(o) => o,
        Err(e) => {
            if let Some(mut f) = log_file {
                let _ = writeln!(f, "[ERROR] {e}");
            }
            std::process::exit(1);
        }
    };

    let cache_path = exe_sibling_path("sub_cache.json");
    let cache = FuzzyCache::load(cache_path.clone());
    let cached_count = cache.len();
    let lang = ocr.language_tag().to_string();

    let state = Arc::new(AppState {
        ocr,
        http_agent: create_http_agent(),
        cache: Mutex::new(cache),
        recent_lines: Mutex::new(VecDeque::with_capacity(6)),
        log_file: Mutex::new(log_file),
        shutdown: AtomicBool::new(false),
    });

    state.log(&format!(
        "[START] Sub Translator Helper v{} | http://{BIND_ADDR} | OCR={lang} | cache={cached_count}",
        env!("CARGO_PKG_VERSION")
    ));

    loop {
        if state.shutdown.load(Ordering::Relaxed) {
            break;
        }
        match server.recv_timeout(Duration::from_millis(350)) {
            Ok(Some(request)) => {
                let state_ref = Arc::clone(&state);
                thread::spawn(move || {
                    handle_request(request, state_ref);
                });
            }
            Ok(None) => continue,
            Err(_) => break,
        }
    }

    if let Ok(mut c) = state.cache.lock() {
        c.flush();
    }
    state.log("[STOP] Helper shutdown cleanly.");
}

fn exe_sibling_path(filename: &str) -> PathBuf {
    let mut dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    dir.push(filename);
    dir
}

fn is_allowed_origin(req: &Request) -> bool {
    for h in req.headers() {
        if h.field.as_str().as_str().eq_ignore_ascii_case("Origin") {
            let val = h.value.as_str();
            return val.starts_with("chrome-extension://")
                || val.starts_with("http://127.0.0.1")
                || val.starts_with("http://localhost");
        }
    }
    true
}

fn get_header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers()
        .iter()
        .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn json_response(status: u16, body: String) -> Response<std::io::Cursor<Vec<u8>>> {
    let mut resp = Response::from_string(body).with_status_code(StatusCode(status));
    if let Ok(h) = Header::from_bytes("Content-Type", "application/json; charset=utf-8") {
        resp.add_header(h);
    }
    if let Ok(h) = Header::from_bytes("Access-Control-Allow-Origin", "*") {
        resp.add_header(h);
    }
    if let Ok(h) = Header::from_bytes(
        "Access-Control-Allow-Headers",
        "Content-Type, X-Translate-Mode, X-Engine, X-Target-Lang, X-Gemini-Key, X-Gemini-Model, X-High-Contrast",
    ) {
        resp.add_header(h);
    }
    if let Ok(h) = Header::from_bytes("Access-Control-Allow-Methods", "GET, POST, OPTIONS") {
        resp.add_header(h);
    }
    resp
}

fn handle_request(req: Request, state: Arc<AppState>) {
    if req.method() == &Method::Options {
        let _ = req.respond(json_response(204, String::new()));
        return;
    }

    if !is_allowed_origin(&req) {
        let _ = req.respond(json_response(403, r#"{"ok":false,"error":"Forbidden origin"}"#.into()));
        return;
    }

    let url = req.url().split('?').next().unwrap_or("/").to_string();
    match (req.method(), url.as_str()) {
        (&Method::Get, "/health") => {
            let cached_lines = state.cache.lock().map(|c| c.len()).unwrap_or(0);
            let body = serde_json::to_string(&HealthResponse {
                ok: true,
                version: env!("CARGO_PKG_VERSION"),
                ocr_language: state.ocr.language_tag().to_string(),
                cached_lines,
            })
            .unwrap_or_else(|_| r#"{"ok":true}"#.into());
            let _ = req.respond(json_response(200, body));
        }
        (&Method::Post, "/shutdown") => {
            state.shutdown.store(true, Ordering::Relaxed);
            let _ = req.respond(json_response(200, r#"{"ok":true,"stopping":true}"#.into()));
        }
        (&Method::Post, "/cache/clear") => {
            if let Ok(mut c) = state.cache.lock() {
                c.clear();
            }
            state.log("[CACHE] Cleared.");
            let _ = req.respond(json_response(200, r#"{"ok":true}"#.into()));
        }
        (&Method::Post, "/cache/put") => {
            handle_cache_put(req, state);
        }
        (&Method::Post, "/ocr-translate") => {
            handle_ocr_translate(req, state);
        }
        (&Method::Post, "/translate") => {
            handle_translate_only(req, state);
        }
        _ => {
            let _ = req.respond(json_response(404, r#"{"ok":false,"error":"Not found"}"#.into()));
        }
    }
}

fn handle_cache_put(mut req: Request, state: Arc<AppState>) {
    let mut body_str = String::new();
    if req
        .as_reader()
        .take(32 * 1024)
        .read_to_string(&mut body_str)
        .is_err()
    {
        let _ = req.respond(json_response(400, r#"{"ok":false}"#.into()));
        return;
    }
    if let Ok(payload) = serde_json::from_str::<CachePutRequest>(&body_str) {
        if let Ok(mut cache) = state.cache.lock() {
            cache.insert(&payload.source, &payload.translated);
        }
    }
    let _ = req.respond(json_response(200, r#"{"ok":true}"#.into()));
}

fn handle_ocr_translate(mut req: Request, state: Arc<AppState>) {
    let translate_mode = get_header(&req, "X-Translate-Mode")
        .unwrap_or("helper")
        .to_string();
    let engine = get_header(&req, "X-Engine").unwrap_or("auto").to_string();
    let target_lang = get_header(&req, "X-Target-Lang").unwrap_or("vi").to_string();
    let gemini_key = get_header(&req, "X-Gemini-Key")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let gemini_model = get_header(&req, "X-Gemini-Model")
        .unwrap_or("gemini-2.5-flash-lite")
        .to_string();
    let high_contrast = get_header(&req, "X-High-Contrast")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    if let Some(len) = req.body_length() {
        if len > MAX_BODY_BYTES {
            let _ = req.respond(json_response(413, r#"{"ok":false,"error":"Image too large"}"#.into()));
            return;
        }
    }

    let mut img_bytes = Vec::new();
    if let Err(e) = std::io::Read::take(req.as_reader(), MAX_BODY_BYTES as u64)
        .read_to_end(&mut img_bytes)
    {
        let _ = req.respond(json_response(
            400,
            format!(r#"{{"ok":false,"error":"Read failed: {}"}}"#, e),
        ));
        return;
    }

    let t_ocr = Instant::now();
    let source = match state.ocr.recognize_bytes(&img_bytes, high_contrast) {
        Ok(s) => s,
        Err(e) => {
            let _ = req.respond(json_response(
                500,
                serde_json::json!({ "ok": false, "error": e }).to_string(),
            ));
            return;
        }
    };
    let ocr_ms = t_ocr.elapsed().as_millis();

    if source.is_empty() {
        let resp = OcrTranslateResponse {
            ok: true,
            source: String::new(),
            translated: String::new(),
            cached: false,
            engine: "none".to_string(),
            ocr_ms,
            translate_ms: 0,
        };
        let _ = req.respond(json_response(200, serde_json::to_string(&resp).unwrap()));
        return;
    }

    if let Ok(cache) = state.cache.lock() {
        if let Some(hit) = cache.get(&source) {
            let resp = OcrTranslateResponse {
                ok: true,
                source: source.clone(),
                translated: hit.clone(),
                cached: true,
                engine: "cache".to_string(),
                ocr_ms,
                translate_ms: 0,
            };
            let _ = req.respond(json_response(200, serde_json::to_string(&resp).unwrap()));
            return;
        }
    }

    if translate_mode == "ocr-only" {
        let resp = OcrTranslateResponse {
            ok: true,
            source,
            translated: String::new(),
            cached: false,
            engine: "ocr-only".to_string(),
            ocr_ms,
            translate_ms: 0,
        };
        let _ = req.respond(json_response(200, serde_json::to_string(&resp).unwrap()));
        return;
    }

    let recent_context: Vec<String> = state
        .recent_lines
        .lock()
        .map(|q| q.iter().cloned().collect())
        .unwrap_or_default();

    let cfg = TranslateConfig {
        engine,
        target_lang,
        gemini_api_key: gemini_key,
        gemini_model,
        recent_context,
    };

    let t_tr = Instant::now();
    let (translated, used_engine) = match translate_text(&state.http_agent, &source, &cfg) {
        Ok(pair) => pair,
        Err(e) => {
            state.log(&format!("[WARN] Translate failed for {:?}: {e}", source));
            (source.clone(), "fallback-raw")
        }
    };
    let translate_ms = t_tr.elapsed().as_millis();

    if used_engine != "fallback-raw" {
        if let Ok(mut cache) = state.cache.lock() {
            cache.insert(&source, &translated);
        }
        if let Ok(mut recent) = state.recent_lines.lock() {
            if recent.back().map(|s| s.as_str()) != Some(source.as_str()) {
                recent.push_back(source.clone());
                if recent.len() > 4 {
                    recent.pop_front();
                }
            }
        }
    }

    state.log(&format!(
        "[{ocr_ms}ms OCR | {translate_ms}ms {used_engine}] {} => {}",
        source.replace('\n', " / "),
        translated.replace('\n', " / ")
    ));

    let resp = OcrTranslateResponse {
        ok: true,
        source,
        translated,
        cached: false,
        engine: used_engine.to_string(),
        ocr_ms,
        translate_ms,
    };
    let _ = req.respond(json_response(200, serde_json::to_string(&resp).unwrap()));
}

fn handle_translate_only(mut req: Request, state: Arc<AppState>) {
    let mut body_str = String::new();
    if let Err(e) = std::io::Read::take(req.as_reader(), 64 * 1024).read_to_string(&mut body_str) {
        let _ = req.respond(json_response(400, format!(r#"{{"ok":false,"error":"{e}"}}"#)));
        return;
    }

    let payload: TranslateOnlyRequest = match serde_json::from_str(&body_str) {
        Ok(p) => p,
        Err(e) => {
            let _ = req.respond(json_response(
                400,
                serde_json::json!({ "ok": false, "error": format!("Invalid JSON: {e}") }).to_string(),
            ));
            return;
        }
    };

    let source = payload.text.trim().to_string();
    if source.is_empty() {
        let _ = req.respond(json_response(
            200,
            r#"{"ok":true,"source":"","translated":"","cached":false,"engine":"none"}"#.into(),
        ));
        return;
    }

    if let Ok(cache) = state.cache.lock() {
        if let Some(hit) = cache.get(&source) {
            let _ = req.respond(json_response(
                200,
                serde_json::json!({
                    "ok": true,
                    "source": source,
                    "translated": hit,
                    "cached": true,
                    "engine": "cache"
                })
                .to_string(),
            ));
            return;
        }
    }

    let recent_context: Vec<String> = state
        .recent_lines
        .lock()
        .map(|q| q.iter().cloned().collect())
        .unwrap_or_default();

    let cfg = TranslateConfig {
        engine: payload.engine.unwrap_or_else(|| "auto".to_string()),
        target_lang: payload.target_lang.unwrap_or_else(|| "vi".to_string()),
        gemini_api_key: payload.gemini_api_key,
        gemini_model: payload
            .gemini_model
            .unwrap_or_else(|| "gemini-2.5-flash-lite".to_string()),
        recent_context,
    };

    match translate_text(&state.http_agent, &source, &cfg) {
        Ok((translated, eng)) => {
            if let Ok(mut cache) = state.cache.lock() {
                cache.insert(&source, &translated);
            }
            let _ = req.respond(json_response(
                200,
                serde_json::json!({
                    "ok": true,
                    "source": source,
                    "translated": translated,
                    "cached": false,
                    "engine": eng
                })
                .to_string(),
            ));
        }
        Err(e) => {
            let _ = req.respond(json_response(
                502,
                serde_json::json!({ "ok": false, "error": e }).to_string(),
            ));
        }
    }
}
