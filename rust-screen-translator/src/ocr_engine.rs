use image::RgbImage;
use rapidocr_core::config::{InferenceOptions, LimitType, PipelineConfig};
use rapidocr_core::model::{ModelCache, ModelDownloadMode, PPOCRV5_EN_MOBILE};
use rapidocr_core::RapidOcr;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct OcrBlock {
    pub text: String,
    pub score: f32,
    /// Normalized coordinates [0.0..1.0] inside the captured region
    pub norm_x: f32,
    pub norm_y: f32,
    pub norm_w: f32,
    pub norm_h: f32,
}

pub struct LocalOcrEngine {
    runner: RapidOcr,
}

impl LocalOcrEngine {
    /// Initializes PP-OCRv5 English Mobile ONNX (det + rec, no cls overhead).
    /// Auto-downloads & SHA-256 verifies missing models (~14MB) into `models_dir` on first run.
    pub fn init(models_dir: &Path) -> Result<Self, String> {
        let cache = ModelCache::new(models_dir);
        let pipeline = PipelineConfig::new(true, false, true);
        cache
            .ensure_model_set_for_pipeline(&PPOCRV5_EN_MOBILE, pipeline, ModelDownloadMode::Missing)
            .map_err(|e| format!("Failed to prepare PP-OCRv5 models: {e:#}"))?;

        let mut cfg = cache.config_for(&PPOCRV5_EN_MOBILE);
        cfg.pipeline = pipeline;
        cfg.cls = None;
        cfg.text_score = 0.45;
        cfg.width_height_ratio = -1.0; // don't pad wide subtitle strips into tall squares
        if let Some(det) = cfg.det.as_mut() {
            det.limit_type = LimitType::Max;
            det.limit_side_len = 576;
        }
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 3))
            .unwrap_or(2);
        // Keep CPU memory arena DISABLED so dynamic subtitle crop widths NEVER leak/ratchet RAM!
        cfg.inference = InferenceOptions::new()
            .with_intra_threads(threads)
            .with_cpu_mem_arena(false);

        let runner = RapidOcr::new(cfg)
            .map_err(|e| format!("Failed to initialize RapidOcr ONNX engine: {e:#}"))?;

        Ok(Self { runner })
    }

    /// Runs PP-OCRv5 neural OCR and returns detected lines sorted top-to-bottom, left-to-right
    /// with exact normalized bounding boxes for layout-preserving rendering.
    pub fn recognize(&mut self, img: &RgbImage, strip_timestamps: bool) -> Result<Vec<OcrBlock>, String> {
        let img_w = img.width().max(1) as f32;
        let img_h = img.height().max(1) as f32;

        let output = self
            .runner
            .run_image(img)
            .map_err(|e| format!("RapidOcr inference failed: {e:#}"))?;

        let mut blocks: Vec<OcrBlock> = Vec::with_capacity(output.lines.len());
        for line in output.lines {
            let cleaned = sanitize_line(&line.text, strip_timestamps);
            if cleaned.is_empty() {
                continue;
            }
            let pts = line.bbox.points;
            let min_x = pts.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min).clamp(0.0, img_w);
            let max_x = pts.iter().map(|p| p[0]).fold(0.0_f32, f32::max).clamp(min_x, img_w);
            let min_y = pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min).clamp(0.0, img_h);
            let max_y = pts.iter().map(|p| p[1]).fold(0.0_f32, f32::max).clamp(min_y, img_h);

            blocks.push(OcrBlock {
                text: cleaned,
                score: line.score,
                norm_x: min_x / img_w,
                norm_y: min_y / img_h,
                norm_w: ((max_x - min_x) / img_w).max(0.02),
                norm_h: ((max_y - min_y) / img_h).max(0.03),
            });
        }

        // Sort into natural reading order (top-to-bottom, then left-to-right for same visual row)
        blocks.sort_by(|a, b| {
            let same_row = (a.norm_y - b.norm_y).abs() < (a.norm_h.min(b.norm_h) * 0.55);
            if same_row {
                a.norm_x.total_cmp(&b.norm_x)
            } else {
                a.norm_y.total_cmp(&b.norm_y)
            }
        });

        // Merge horizontally adjacent segments that belong to the exact same visual row
        Ok(merge_same_row_blocks(blocks))
    }
}

fn merge_same_row_blocks(blocks: Vec<OcrBlock>) -> Vec<OcrBlock> {
    let mut merged: Vec<OcrBlock> = Vec::with_capacity(blocks.len());
    for blk in blocks {
        if let Some(prev) = merged.last_mut() {
            let prev_cy = prev.norm_y + prev.norm_h * 0.5;
            let cur_cy = blk.norm_y + blk.norm_h * 0.5;
            let row_tol = prev.norm_h.max(blk.norm_h) * 0.45;
            let horiz_gap = blk.norm_x - (prev.norm_x + prev.norm_w);

            if (prev_cy - cur_cy).abs() <= row_tol && horiz_gap >= -0.06 && horiz_gap <= 0.14 {
                prev.text.push(' ');
                prev.text.push_str(&blk.text);
                let new_right = (prev.norm_x + prev.norm_w).max(blk.norm_x + blk.norm_w);
                let new_top = prev.norm_y.min(blk.norm_y);
                let new_bottom = (prev.norm_y + prev.norm_h).max(blk.norm_y + blk.norm_h);
                prev.norm_x = prev.norm_x.min(blk.norm_x);
                prev.norm_y = new_top;
                prev.norm_w = new_right - prev.norm_x;
                prev.norm_h = new_bottom - new_top;
                prev.score = prev.score.min(blk.score);
                continue;
            }
        }
        merged.push(blk);
    }
    merged
}

pub fn merge_for_movie_mode(blocks: &[OcrBlock]) -> String {
    let mut out = String::new();
    for blk in blocks {
        let t = blk.text.trim();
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
    out
}

fn is_timestamp_token(tok: &str) -> bool {
    let t = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if t.len() < 4 || t.len() > 8 {
        return false;
    }
    let sep = t.find(':').or_else(|| t.find('.'));
    let Some(pos) = sep else { return false };
    let left = &t[..pos];
    let right = &t[pos + 1..];
    if left.is_empty() || left.len() > 2 || !left.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if right.len() == 2 && right.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    if let Some(pos2) = right.find(':') {
        let m = &right[..pos2];
        let s = &right[pos2 + 1..];
        return m.len() == 2 && s.len() == 2 && m.chars().all(|c| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit());
    }
    false
}

pub fn sanitize_line(raw: &str, strip_timestamps: bool) -> String {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.is_empty() {
        return String::new();
    }

    let kept: Vec<&str> = if strip_timestamps {
        tokens
            .into_iter()
            .filter(|t| !is_timestamp_token(t))
            .collect()
    } else {
        tokens
    };

    let joined = kept.join(" ").trim().to_string();
    let alpha = joined.chars().filter(|c| c.is_alphabetic()).count();
    if alpha < 2 {
        return String::new();
    }
    joined
}
