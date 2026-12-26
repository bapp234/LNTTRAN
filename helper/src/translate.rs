use serde_json::{json, Value};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct TranslateConfig {
    pub engine: String, // "auto" | "google" | "gemini"
    pub target_lang: String,
    pub gemini_api_key: Option<String>,
    pub gemini_model: String,
    pub recent_context: Vec<String>,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            engine: "auto".to_string(),
            target_lang: "vi".to_string(),
            gemini_api_key: None,
            gemini_model: "gemini-2.5-flash-lite".to_string(),
            recent_context: Vec::new(),
        }
    }
}

pub fn create_http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(8))
        .build()
}

pub fn translate_text(
    agent: &ureq::Agent,
    text: &str,
    cfg: &TranslateConfig,
) -> Result<(String, &'static str), String> {

    if cfg.engine == "gemini" {
        if let Some(key) = cfg.gemini_api_key.as_deref().filter(|k| !k.trim().is_empty()) {
            if let Ok(res) = translate_gemini(agent, text, key, &cfg.gemini_model, &cfg.target_lang, &cfg.recent_context) {
                return Ok((res, "gemini"));
            }
        }
    }

    // Parallel race: fire Google GTX and Google clients5 simultaneously and take fastest response!
    if let Ok(pair) = race_fast_google(agent, text, &cfg.target_lang) {
        return Ok(pair);
    }

    // Fallback 3: Gemini if key provided even in auto mode
    if let Some(key) = cfg.gemini_api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        if let Ok(res) = translate_gemini(agent, text, key, &cfg.gemini_model, &cfg.target_lang, &cfg.recent_context) {
            return Ok((res, "gemini"));
        }
    }

    // Fallback 4: MyMemory public endpoint
    if let Ok(res) = translate_mymemory(agent, text, &cfg.target_lang) {
        return Ok((res, "mymemory"));
    }

    Err("All translation endpoints failed".to_string())
}

fn race_fast_google(
    agent: &ureq::Agent,
    text: &str,
    tl: &str,
) -> Result<(String, &'static str), String> {
    let (tx, rx) = mpsc::channel::<Result<(String, &'static str), String>>();

    let a1 = agent.clone();
    let t1 = text.to_string();
    let l1 = tl.to_string();
    let tx1 = tx.clone();
    thread::spawn(move || {
        let res = translate_google_gtx(&a1, &t1, &l1).map(|s| (s, "google-gtx"));
        let _ = tx1.send(res);
    });

    let a2 = agent.clone();
    let t2 = text.to_string();
    let l2 = tl.to_string();
    thread::spawn(move || {
        let res = translate_google_clients5(&a2, &t2, &l2).map(|s| (s, "google-c5"));
        let _ = tx.send(res);
    });

    let mut last_err = String::from("Race timed out");
    for _ in 0..2 {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(pair)) => return Ok(pair),
            Ok(Err(e)) => last_err = e,
            Err(_) => break,
        }
    }
    Err(last_err)
}

fn translate_google_gtx(agent: &ureq::Agent, text: &str, tl: &str) -> Result<String, String> {
    let encoded = urlencoding::encode(text);
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={tl}&dt=t&q={encoded}"
    );
    let resp: Value = agent
        .get(&url)
        .set("User-Agent", "Mozilla/5.0")
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;

    let mut out = String::new();
    if let Some(arr) = resp.get(0).and_then(|v| v.as_array()) {
        for seg in arr {
            if let Some(part) = seg.get(0).and_then(|v| v.as_str()) {
                out.push_str(part);
            }
        }
    }
    let trimmed = out.trim().to_string();
    if trimmed.is_empty() {
        return Err("Empty gtx response".to_string());
    }
    Ok(trimmed)
}

fn translate_google_clients5(agent: &ureq::Agent, text: &str, tl: &str) -> Result<String, String> {
    let encoded = urlencoding::encode(text);
    let url = format!(
        "https://clients5.google.com/translate_a/t?client=dict-chrome-ex&sl=auto&tl={tl}&q={encoded}"
    );
    let resp: Value = agent
        .get(&url)
        .set("User-Agent", "Mozilla/5.0")
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;

    // Format can be [["translated", "en"]] or ["translated"]
    let extracted = resp
        .get(0)
        .and_then(|v| {
            v.as_str()
                .map(|s| s.to_string())
                .or_else(|| v.get(0).and_then(|s| s.as_str()).map(|s| s.to_string()))
        })
        .unwrap_or_default();

    let trimmed = extracted.trim().to_string();
    if trimmed.is_empty() {
        return Err("Empty clients5 response".to_string());
    }
    Ok(trimmed)
}

fn translate_mymemory(agent: &ureq::Agent, text: &str, tl: &str) -> Result<String, String> {
    let encoded = urlencoding::encode(text);
    let url = format!("https://api.mymemory.translated.net/get?q={encoded}&langpair=en|{tl}");
    let resp: Value = agent
        .get(&url)
        .call()
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;

    let translated = resp
        .pointer("/responseData/translatedText")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if translated.is_empty() {
        return Err("Empty mymemory response".to_string());
    }
    Ok(translated)
}

fn translate_gemini(
    agent: &ureq::Agent,
    text: &str,
    api_key: &str,
    model: &str,
    tl: &str,
    context: &[String],
) -> Result<String, String> {
    let model_name = if model.trim().is_empty() {
        "gemini-2.5-flash-lite"
    } else {
        model.trim()
    };
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model_name}:generateContent?key={api_key}"
    );

    let ctx_block = if context.is_empty() {
        String::new()
    } else {
        format!("Previous lines for context:\n{}\n\n", context.join("\n"))
    };

    let prompt = format!(
        "Translate the following movie/show subtitle into natural, concise {tl} dialogue. \
         Output ONLY the translated subtitle text with no quotes, no explanations, no markdown.\n\n\
         {ctx_block}Subtitle:\n{text}"
    );

    let payload = json!({
        "contents": [{ "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "temperature": 0.2,
            "maxOutputTokens": 120
        }
    });

    let resp: Value = agent
        .post(&url)
        .send_json(payload)
        .map_err(|e| e.to_string())?
        .into_json()
        .map_err(|e| e.to_string())?;

    let out = resp
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if out.is_empty() {
        return Err("Empty Gemini response".to_string());
    }
    Ok(out)
}
