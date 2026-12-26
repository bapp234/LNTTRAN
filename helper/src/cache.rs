use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheEntry {
    pub normalized: String,
    pub original: String,
    pub translated: String,
}

pub struct FuzzyCache {
    exact: HashMap<String, String>,
    entries: Vec<CacheEntry>,
    path: PathBuf,
    dirty_count: usize,
}

impl FuzzyCache {
    pub fn load(path: PathBuf) -> Self {
        let mut exact = HashMap::new();
        let mut entries = Vec::new();

        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(loaded) = serde_json::from_str::<Vec<CacheEntry>>(&content) {
                for e in loaded {
                    exact.insert(e.normalized.clone(), e.translated.clone());
                    entries.push(e);
                }
            }
        }

        Self {
            exact,
            entries,
            path,
            dirty_count: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.exact.clear();
        self.entries.clear();
        self.dirty_count = 0;
        let _ = fs::remove_file(&self.path);
    }

    /// Looks up exact match first, then fuzzy match (Dice similarity >= 0.88)
    /// so minor 1-2 char OCR fluctuations on seek/replay hit cache in <1ms.
    pub fn get(&self, source_text: &str) -> Option<String> {
        let norm = normalize_key(source_text);
        if norm.is_empty() {
            return None;
        }
        if let Some(hit) = self.exact.get(&norm) {
            return Some(hit.clone());
        }

        // Only fuzzy-match strings with enough length to avoid false positives on short exclamations
        if norm.len() < 8 {
            return None;
        }

        let norm_len = norm.len();
        let mut best_score = 0.0f32;
        let mut best_val: Option<&str> = None;

        let threshold = if norm_len >= 24 { 0.82 } else { 0.88 };
        for entry in self.entries.iter().rev().take(4000) {
            let e_len = entry.normalized.len();
            if e_len < 8 {
                continue;
            }
            let len_diff = norm_len.abs_diff(e_len);
            if (len_diff as f32) / (norm_len.max(e_len) as f32) > 0.25 {
                continue;
            }
            let score = dice_similarity(&norm, &entry.normalized);
            if score >= threshold && score > best_score {
                best_score = score;
                best_val = Some(&entry.translated);
                if score >= 0.95 {
                    break;
                }
            }
        }

        best_val.map(|s| s.to_string())
    }

    pub fn insert(&mut self, original: &str, translated: &str) {
        let norm = normalize_key(original);
        if norm.is_empty() || translated.trim().is_empty() {
            return;
        }

        if let Some(existing) = self.exact.get_mut(&norm) {
            *existing = translated.to_string();
            return;
        }

        self.exact.insert(norm.clone(), translated.to_string());
        self.entries.push(CacheEntry {
            normalized: norm,
            original: original.to_string(),
            translated: translated.to_string(),
        });

        // Cap memory/disk growth at 10,000 recent lines
        if self.entries.len() > 10_000 {
            let removed = self.entries.remove(0);
            self.exact.remove(&removed.normalized);
        }

        self.dirty_count += 1;
        if self.dirty_count >= 5 {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        if let Ok(json) = serde_json::to_string(&self.entries) {
            let _ = fs::write(&self.path, json);
            self.dirty_count = 0;
        }
    }
}

pub fn normalize_key(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = true;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn dice_similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    let ab: Vec<char> = a.chars().collect();
    let bb: Vec<char> = b.chars().collect();
    if ab.len() < 2 || bb.len() < 2 {
        return 0.0;
    }

    let mut counts: HashMap<(char, char), i32> = HashMap::with_capacity(ab.len());
    for pair in ab.windows(2) {
        *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
    }

    let mut overlap = 0usize;
    for pair in bb.windows(2) {
        if let Some(c) = counts.get_mut(&(pair[0], pair[1])) {
            if *c > 0 {
                *c -= 1;
                overlap += 1;
            }
        }
    }

    (2.0 * overlap as f32) / ((ab.len() - 1 + bb.len() - 1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_cache_handles_minor_ocr_typos() {
        let mut path = std::env::temp_dir();
        path.push("sub_translator_test_cache.json");
        let _ = fs::remove_file(&path);

        let mut cache = FuzzyCache::load(path.clone());
        cache.insert("We have to protect the city!", "Chúng ta phải bảo vệ thành phố!");

        // Exact match
        assert_eq!(
            cache.get("We have to protect the city!").as_deref(),
            Some("Chúng ta phải bảo vệ thành phố!")
        );
        // Minor OCR typo (missing '!' and 1 char glitch)
        assert_eq!(
            cache.get("We have to prolect the city").as_deref(),
            Some("Chúng ta phải bảo vệ thành phố!")
        );
        // Different sentence should miss
        assert_eq!(cache.get("Let's retreat right now"), None);

        let _ = fs::remove_file(&path);
    }
}
