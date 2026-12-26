use base64::Engine;
use image::RgbImage;
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[derive(Clone)]
pub struct TranslatorClient {
    agent: ureq::Agent,
}

impl TranslatorClient {
    pub fn new() -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(2))
            .timeout_read(Duration::from_secs(4))
            .build();
        Self { agent }
    }

    /// Translates a single text line using Parallel Race (google-gtx vs google-c5) + fallback.
    pub fn translate_fast(&self, text: &str, target_lang: &str) -> Result<(String, &'static str), String> {
        let (tx, rx) = mpsc::channel::<Result<(String, &'static str), String>>();

        let a1 = self.agent.clone();
        let t1 = text.to_string();
        let l1 = target_lang.to_string();
        let tx1 = tx.clone();
        thread::spawn(move || {
            let _ = tx1.send(translate_gtx(&a1, &t1, &l1).map(|s| (s, "google-gtx")));
        });

        let a2 = self.agent.clone();
        let t2 = text.to_string();
        let l2 = target_lang.to_string();
        thread::spawn(move || {
            let _ = tx.send(translate_clients5(&a2, &t2, &l2).map(|s| (s, "google-c5")));
        });

        for _ in 0..2 {
            if let Ok(Ok(pair)) = rx.recv_timeout(Duration::from_secs(3)) {
                return Ok(pair);
            }
        }

        if let Ok(mm) = translate_mymemory(&self.agent, text, target_lang) {
            return Ok((mm, "mymemory"));
        }
        Err("All fast translation endpoints failed".to_string())
    }

    /// Batch translates multiple layout lines in ONE single fast request while preserving line alignment!
    pub fn translate_lines_batch(
        &self,
        lines: &[String],
        target_lang: &str,
    ) -> Result<(Vec<String>, &'static str), String> {
        if lines.is_empty() {
            return Ok((Vec::new(), "none"));
        }
        if lines.len() == 1 {
            let (tr, eng) = self.translate_fast(&lines[0], target_lang)?;
            return Ok((vec![tr], eng));
        }

        let joined = lines.join("\n");
        let (translated, eng) = self.translate_fast(&joined, target_lang)?;
        let parts: Vec<String> = translated.lines().map(|s| s.trim().to_string()).collect();

        if parts.len() == lines.len() {
            return Ok((parts, eng));
        }

        // Fallback: translate lines concurrently if newline count drifted
        let handles: Vec<_> = lines
            .iter()
            .map(|line| {
                let cli = self.clone();
                let txt = line.clone();
                let tl = target_lang.to_string();
                thread::spawn(move || {
                    cli.translate_fast(&txt, &tl)
                        .map(|(s, _)| s)
                        .unwrap_or(txt)
                })
            })
            .collect();

        let results = handles
            .into_iter()
            .map(|h| h.join().unwrap_or_default())
            .collect();
        Ok((results, eng))
    }

    /// 1-step Gemini Vision API (user enters own API key):
    /// Reads ANY anime/movie font (including dimmed Muse subs) & translates directly into natural target language!
    pub fn gemini_vision_translate(
        &self,
        img: &RgbImage,
        api_key: &str,
        model: &str,
        target_lang: &str,
        preserve_lines: bool,
    ) -> Result<String, String> {
        if api_key.trim().is_empty() {
            return Err("Chưa nhập Gemini API Key".to_string());
        }

        let mut jpg_buf = Cursor::new(Vec::new());
        img.write_to(&mut jpg_buf, image::ImageFormat::Jpeg)
            .map_err(|e| format!("JPEG encode failed: {e}"))?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(jpg_buf.into_inner());

        let m = if model.trim().is_empty() {
            "gemini-2.5-flash-lite"
        } else {
            model.trim()
        };
        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{m}:generateContent?key={}",
            api_key.trim()
        );

        let prompt = if preserve_lines {
            format!(
                "Read all visible text lines in this image (ignore video player timestamps like 6:00 or progress bars). \
                 Translate each line into natural {target_lang}, keeping the exact same number of lines separated by newlines. \
                 If there is no readable dialogue/text, output NONE. Output ONLY the translated text."
            )
        } else {
            format!(
                "Read the movie/anime subtitle in this image (ignore video player timestamps like 6:00, progress bars, or watermarks). \
                 Translate it into natural, concise {target_lang} movie dialogue. \
                 If there is no subtitle, output NONE. Output ONLY the translated text with no quotes or markdown."
            )
        };

        let payload = json!({
            "contents": [{
                "parts": [
                    { "text": prompt },
                    { "inline_data": { "mime_type": "image/jpeg", "data": b64 } }
                ]
            }],
            "generationConfig": {
                "temperature": 0.15,
                "maxOutputTokens": 220
            }
        });

        let resp: Value = self
            .agent
            .post(&url)
            .send_json(payload)
            .map_err(|e| format!("Gemini Vision request failed: {e}"))?
            .into_json()
            .map_err(|e| format!("Gemini Vision JSON parse failed: {e}"))?;

        let text = resp
            .pointer("/candidates/0/content/parts/0/text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if text.eq_ignore_ascii_case("NONE") || text.is_empty() {
            return Ok(String::new());
        }
        Ok(text)
    }
}

fn translate_gtx(agent: &ureq::Agent, text: &str, tl: &str) -> Result<String, String> {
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
        return Err("Empty gtx".to_string());
    }
    Ok(trimmed)
}

fn translate_clients5(agent: &ureq::Agent, text: &str, tl: &str) -> Result<String, String> {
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
        return Err("Empty c5".to_string());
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

    let tr = resp
        .pointer("/responseData/translatedText")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tr.is_empty() {
        return Err("Empty mymemory".to_string());
    }
    Ok(tr)
}
