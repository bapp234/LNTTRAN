use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, RgbaImage};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

pub struct WinOcr {
    language_tag: String,
}

impl WinOcr {
    pub fn init() -> Result<Self, String> {
        let lang_tag = Self::detect_language()?;
        Ok(Self {
            language_tag: lang_tag,
        })
    }

    pub fn language_tag(&self) -> &str {
        &self.language_tag
    }

    fn detect_language() -> Result<String, String> {
        for tag in ["en-US", "en-GB", "en"] {
            if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(tag)) {
                if OcrEngine::IsLanguageSupported(&lang).unwrap_or(false)
                    && OcrEngine::TryCreateFromLanguage(&lang).is_ok()
                {
                    return Ok(tag.to_string());
                }
            }
        }
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("Windows OCR unavailable (install English language pack): {e}"))?;
        let tag = engine
            .RecognizerLanguage()
            .and_then(|l| l.LanguageTag())
            .map(|s| s.to_string())
            .unwrap_or_else(|_| "user-profile".to_string());
        Ok(tag)
    }

    fn create_engine(&self) -> Result<OcrEngine, String> {
        if self.language_tag != "user-profile" {
            if let Ok(lang) = Language::CreateLanguage(&HSTRING::from(&self.language_tag)) {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) {
                    return Ok(engine);
                }
            }
        }
        OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|e| format!("Failed to create WinRT OcrEngine: {e}"))
    }

    /// Dual-pass OCR with outline-aware hardsub extraction and quality scoring:
    /// isolates bright white/yellow/cyan subtitle glyphs surrounded by dark outline/shadow,
    /// compares quality against upscaled RGB when needed, and strips player timestamps/garbage.
    pub fn recognize_bytes(
        &self,
        img_bytes: &[u8],
        high_contrast_first: bool,
    ) -> Result<String, String> {
        let decoded = image::load_from_memory(img_bytes)
            .map_err(|e| format!("Invalid image payload: {e}"))?;

        let upscaled = Self::prepare_upscaled(&decoded);
        let (outlined, ink_pixels) = Self::extract_outlined_subtitle(&upscaled);
        let total_pixels = (upscaled.width() as usize) * (upscaled.height() as usize);

        // Fast empty-frame gate: skip WinRT OCR entirely (~1ms) if no bright outlined ink exists
        if !high_contrast_first && total_pixels > 0 && (ink_pixels * 1000) < total_pixels {
            // Very rare fallback check only if image has strong dark text on bright banner
            if !Self::has_dark_on_light_text(&upscaled) {
                return Ok(String::new());
            }
        }

        let engine = self.create_engine()?;

        let outlined_raw = if ink_pixels >= 12 {
            Self::run_engine_raw(&engine, &outlined)?
        } else {
            Vec::new()
        };
        let outlined_clean = clean_subtitle_text(&outlined_raw);
        let outlined_score = quality_score(&outlined_clean);

        // Fast single-pass exit (~20-35ms) whenever outlined hardsub is clean
        if !outlined_clean.is_empty() && (outlined_score >= 0.72 || high_contrast_first) {
            return Ok(outlined_clean);
        }

        // Only run RGB fallback when outlined pass had weak/empty output
        if ink_pixels < 12 && !Self::has_dark_on_light_text(&upscaled) {
            return Ok(outlined_clean);
        }

        let rgb_raw = Self::run_engine_raw(&engine, &upscaled)?;
        let rgb_clean = clean_subtitle_text(&rgb_raw);
        let rgb_score = quality_score(&rgb_clean);

        if outlined_clean.is_empty() && rgb_clean.is_empty() {
            return Ok(String::new());
        }
        if outlined_score >= rgb_score && !outlined_clean.is_empty() {
            Ok(outlined_clean)
        } else {
            Ok(rgb_clean)
        }
    }

    fn has_dark_on_light_text(src: &RgbaImage) -> bool {
        let mut very_bright = 0usize;
        let mut very_dark = 0usize;
        let mut sampled = 0usize;
        for (idx, px) in src.pixels().enumerate() {
            if idx % 8 != 0 {
                continue;
            }
            sampled += 1;
            let [r, g, b, _] = px.0;
            let lum = (r as u16 * 77 + g as u16 * 150 + b as u16 * 29) >> 8;
            if lum >= 205 {
                very_bright += 1;
            } else if lum <= 55 {
                very_dark += 1;
            }
        }
        sampled > 0 && (very_bright * 100 / sampled) >= 35 && (very_dark * 100 / sampled) >= 2
    }

    fn prepare_upscaled(img: &DynamicImage) -> RgbaImage {
        let (w, h) = img.dimensions();
        // Moderate upscale keeps glyph height ideal (~36-50px) while cutting WinRT work by ~2.5x
        let scale = if h < 65 {
            2.0_f32
        } else if h < 110 {
            1.5_f32
        } else {
            1.0_f32
        };

        let target_w = ((w as f32) * scale).round().clamp(16.0, 1400.0) as u32;
        let target_h = ((h as f32) * scale).round().clamp(16.0, 420.0) as u32;

        let resized = if (scale - 1.0).abs() > 0.05 {
            img.resize_exact(target_w, target_h, FilterType::Triangle)
                .to_rgba8()
        } else {
            img.to_rgba8()
        };

        let pad = 10u32;
        let mut padded = RgbaImage::from_pixel(
            resized.width() + pad * 2,
            resized.height() + pad * 2,
            image::Rgba([0, 0, 0, 255]),
        );
        image::imageops::overlay(&mut padded, &resized, pad as i64, pad as i64);
        padded
    }

    /// Extracts white/yellow/cyan subtitle strokes that sit near a dark outline/shadow,
    /// eliminating bright clouds, skies, or moving anime backgrounds behind the text.
    fn extract_outlined_subtitle(src: &RgbaImage) -> (RgbaImage, usize) {
        let (w, h) = src.dimensions();
        let wu = w as usize;
        let hu = h as usize;
        let len = wu * hu;

        let mut is_dark = vec![false; len];
        let mut is_bright_ink = vec![false; len];

        for y in 0..hu {
            let row = y * wu;
            for x in 0..wu {
                let [r, g, b, _] = src.get_pixel(x as u32, y as u32).0;
                let lum = (0.299 * r as f32) + (0.587 * g as f32) + (0.114 * b as f32);
                if lum <= 98.0 {
                    is_dark[row + x] = true;
                }
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let is_white = lum >= 195.0 && (max_c - min_c) <= 58;
                let is_yellow = r >= 190 && g >= 180 && b <= 130;
                let is_cyan = g >= 190 && b >= 190 && r <= 135;
                if is_white || is_yellow || is_cyan {
                    is_bright_ink[row + x] = true;
                }
            }
        }

        // Separable dilation of dark outline mask (radius 6px on upscaled image)
        let radius = 6usize;
        let mut horiz_dark = vec![false; len];
        for y in 0..hu {
            let row = y * wu;
            let mut count = 0usize;
            for x in 0..wu {
                let add_x = x + radius;
                if add_x < wu && is_dark[row + add_x] {
                    count += 1;
                }
                if x == 0 {
                    for init_x in 0..=radius.min(wu - 1) {
                        if is_dark[row + init_x] {
                            count += 1;
                        }
                    }
                    // Avoid double counting x+radius on x==0
                    if radius < wu && is_dark[row + radius] {
                        count -= 1;
                    }
                }
                if x > radius && is_dark[row + x - radius - 1] {
                    count -= 1;
                }
                horiz_dark[row + x] = count > 0;
            }
        }

        let mut near_dark = vec![false; len];
        for x in 0..wu {
            let mut count = 0usize;
            for y in 0..hu {
                if y == 0 {
                    for init_y in 0..=radius.min(hu - 1) {
                        if horiz_dark[init_y * wu + x] {
                            count += 1;
                        }
                    }
                } else {
                    let add_y = y + radius;
                    if add_y < hu && horiz_dark[add_y * wu + x] {
                        count += 1;
                    }
                    if y > radius && horiz_dark[(y - radius - 1) * wu + x] {
                        count -= 1;
                    }
                }
                near_dark[y * wu + x] = count > 0;
            }
        }

        let mut out = RgbaImage::new(w, h);
        let mut ink_count = 0usize;
        for y in 0..hu {
            let row = y * wu;
            for x in 0..wu {
                let idx = row + x;
                let v = if is_bright_ink[idx] && near_dark[idx] {
                    ink_count += 1;
                    0u8
                } else {
                    255u8
                };
                out.put_pixel(x as u32, y as u32, image::Rgba([v, v, v, 255]));
            }
        }
        (out, ink_count)
    }

    fn run_engine_raw(engine: &OcrEngine, rgba: &RgbaImage) -> Result<Vec<String>, String> {
        let (w, h) = rgba.dimensions();
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for px in rgba.pixels() {
            let [r, g, b, _a] = px.0;
            bgra.push(b);
            bgra.push(g);
            bgra.push(r);
            bgra.push(255u8);
        }

        let writer = DataWriter::new().map_err(|e| format!("DataWriter::new failed: {e}"))?;
        writer
            .WriteBytes(&bgra)
            .map_err(|e| format!("DataWriter::WriteBytes failed: {e}"))?;
        let buffer = writer
            .DetachBuffer()
            .map_err(|e| format!("DataWriter::DetachBuffer failed: {e}"))?;

        let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            w as i32,
            h as i32,
            BitmapAlphaMode::Premultiplied,
        )
        .map_err(|e| format!("SoftwareBitmap creation failed: {e}"))?;

        let result = engine
            .RecognizeAsync(&bitmap)
            .map_err(|e| format!("RecognizeAsync failed: {e}"))?
            .get()
            .map_err(|e| format!("RecognizeAsync await failed: {e}"))?;

        let lines = result
            .Lines()
            .map_err(|e| format!("OCR Lines() failed: {e}"))?;

        let mut raw_lines: Vec<String> = Vec::new();
        for line in lines {
            let raw = line.Text().map(|s| s.to_string()).unwrap_or_default();
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                raw_lines.push(trimmed.to_string());
            }
        }
        Ok(raw_lines)
    }
}

/// Detects player timestamps like `00:29`, `21:57`, `00.271`, `00-36`, `1:05:22`.
fn is_timestamp_token(tok: &str) -> bool {
    let t = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if t.len() < 4 || t.len() > 8 {
        return false;
    }
    let sep_pos = t.find(':').or_else(|| t.find('.')).or_else(|| t.find('-'));
    let Some(pos) = sep_pos else {
        return false;
    };
    let left = &t[..pos];
    let right = &t[pos + 1..];
    if left.is_empty() || left.len() > 2 || !left.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    // Handle `00:29`, `00.271`, or `1:05:22`
    if (2..=3).contains(&right.len()) && right.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if let Some(pos2) = right.find(':') {
        let mid = &right[..pos2];
        let sec = &right[pos2 + 1..];
        return mid.len() == 2
            && sec.len() == 2
            && mid.chars().all(|c| c.is_ascii_digit())
            && sec.chars().all(|c| c.is_ascii_digit());
    }
    false
}

/// Strips trailing/inline video player control-bar text (timestamps like `] 00:33 1 21:57 — ...`)
/// and non-ASCII OCR hallucinations.
fn sanitize_line(line: &str) -> String {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    // If a timestamp appears on this line, trim the player-control tail starting from the
    // token right before the timestamp (e.g. `] 00:33 1 21:57 lisaki-sensei` or `E 21:57`).
    let mut cut_at = tokens.len();
    for (i, tok) in tokens.iter().enumerate() {
        if is_timestamp_token(tok) {
            let mut start = i;
            if start > 0 {
                let prev = tokens[start - 1];
                let prev_clean = prev.trim_matches(|c: char| !c.is_ascii_alphanumeric());
                // Short icon-artifact before timestamp: `]`, `ro`, `E`, `|`, `1`, `[`
                if prev.len() <= 2
                    || prev_clean.is_empty()
                    || prev_clean.chars().all(|c| c.is_ascii_digit())
                {
                    start -= 1;
                }
            }
            cut_at = start;
            break;
        }
    }

    let kept = &tokens[..cut_at];
    if kept.is_empty() {
        return String::new();
    }

    let mut cleaned_tokens: Vec<String> = Vec::with_capacity(kept.len());
    for tok in kept {
        // Drop isolated OCR icon junk tokens (`]`, `[`, `|`, `Æ`, `*`)
        if tok.chars().all(|c| matches!(c, ']' | '[' | '|' | '{' | '}' | '~' | '*' | '^' | '=' | '_'))
        {
            continue;
        }
        // Keep standard English ASCII punctuation & alphanumeric characters
        let s: String = tok
            .chars()
            .filter(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(
                        c,
                        '\'' | '"' | ',' | '.' | '!' | '?' | '-' | ':' | ';' | '(' | ')' | '/' | '%' | '&'
                    )
            })
            .collect();
        if !s.is_empty() {
            cleaned_tokens.push(s);
        }
    }

    cleaned_tokens.join(" ")
}

/// Cleans OCR artifacts, removes player control-bar leaks, rejects gibberish,
/// and merges wrapped 2-line movie subtitles into coherent text.
pub fn clean_subtitle_text(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }

    let mut out = String::new();
    for raw_line in lines {
        let cleaned = sanitize_line(raw_line);
        let t = cleaned.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            if t.starts_with('-') {
                out.push('\n');
            } else {
                out.push(' ');
            }
        }
        out.push_str(t);
    }

    let collapsed = out
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");

    if collapsed.is_empty() {
        return String::new();
    }

    let alpha_count = collapsed.chars().filter(|c| c.is_ascii_alphabetic()).count();
    let total_non_ws = collapsed.chars().filter(|c| !c.is_whitespace()).count();
    if alpha_count < 2 || total_non_ws == 0 {
        return String::new();
    }
    if (alpha_count as f32) / (total_non_ws as f32) < 0.55 {
        return String::new();
    }

    // Reject merged gibberish blobs with no spaces (e.g. "starslit{skvaandlallucamdolislsiqh")
    let words: Vec<&str> = collapsed.split_whitespace().collect();
    let max_word_len = words
        .iter()
        .map(|w| w.chars().filter(|c| c.is_ascii_alphabetic()).count())
        .max()
        .unwrap_or(0);
    if max_word_len > 22 && words.len() <= 2 {
        return String::new();
    }

    // Require at least one vowel in English subtitles (rejects consonant-only noise)
    let has_vowel = collapsed
        .chars()
        .any(|c| matches!(c.to_ascii_lowercase(), 'a' | 'e' | 'i' | 'o' | 'u' | 'y'));
    if !has_vowel {
        return String::new();
    }

    collapsed
}

/// Scores cleaned English subtitle text in [0.0, 1.0] to choose between dual OCR passes.
fn quality_score(text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return 0.0;
    }

    let mut clean_words = 0usize;
    for w in &words {
        let letters = w.chars().filter(|c| c.is_ascii_alphabetic()).count();
        let digits = w.chars().filter(|c| c.is_ascii_digit()).count();
        let weird = w
            .chars()
            .filter(|c| {
                !c.is_ascii_alphabetic()
                    && !matches!(c, '\'' | ',' | '.' | '!' | '?' | '-' | '"' | ':' | ';')
            })
            .count();
        if letters > 0 && weird == 0 && digits == 0 && letters <= 16 {
            clean_words += 1;
        }
    }

    let word_ratio = (clean_words as f32) / (words.len() as f32);
    let len_bonus = (text.len().min(30) as f32) / 30.0 * 0.15;
    (word_ratio * 0.85 + len_bonus).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::clean_subtitle_text;

    #[test]
    fn merges_wrapped_lines_and_keeps_dialogue_split() {
        let wrapped = vec!["We have to stop".to_string(), "the monster now!".to_string()];
        assert_eq!(clean_subtitle_text(&wrapped), "We have to stop the monster now!");

        let dialogue = vec!["- Are you ready?".to_string(), "- Always!".to_string()];
        assert_eq!(clean_subtitle_text(&dialogue), "- Are you ready?\n- Always!");
    }

    #[test]
    fn strips_jw_player_timestamps_and_controlbar_leaks() {
        assert_eq!(
            clean_subtitle_text(&vec!["Pranks are forbidden, okay? E 21:57".to_string()]),
            "Pranks are forbidden, okay?"
        );
        assert_eq!(
            clean_subtitle_text(&vec![
                "I sit alone in my room and stare at the star-lit sky. ] 00:33 1 21:57 — lisaki-sensei".to_string()
            ]),
            "I sit alone in my room and stare at the star-lit sky."
        );
        assert_eq!(
            clean_subtitle_text(&vec!["ro 00:29 1 21:57 lisaki-sensei".to_string()]),
            ""
        );
    }

    #[test]
    fn rejects_ocr_noise_and_gibberish() {
        assert_eq!(clean_subtitle_text(&vec!["| . ~".to_string()]), "");
        assert_eq!(clean_subtitle_text(&vec!["a".to_string()]), "");
        assert_eq!(
            clean_subtitle_text(&vec!["starslit{skvaandlallücamdolislsiqh.".to_string()]),
            ""
        );
    }
}
