use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    normalized: String,
    translated: String,
}

pub struct FuzzyCache {
    exact: HashMap<String, String>,
    entries: Vec<CacheEntry>,
    path: PathBuf,
    dirty: usize,
}

impl FuzzyCache {
    pub fn load(path: PathBuf) -> Self {
        let mut exact = HashMap::new();
        let mut entries = Vec::new();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(list) = serde_json::from_str::<Vec<CacheEntry>>(&raw) {
                for e in list {
                    exact.insert(e.normalized.clone(), e.translated.clone());
                    entries.push(e);
                }
            }
        }
        Self {
            exact,
            entries,
            path,
            dirty: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn clear(&mut self) {
        self.exact.clear();
        self.entries.clear();
        self.dirty = 0;
        let _ = fs::remove_file(&self.path);
    }

    pub fn get(&self, source: &str) -> Option<String> {
        let norm = normalize_key(source);
        if norm.is_empty() {
            return None;
        }
        if let Some(hit) = self.exact.get(&norm) {
            return Some(hit.clone());
        }
        if norm.len() < 8 {
            return None;
        }
        let threshold = if norm.len() >= 22 { 0.84 } else { 0.90 };
        let mut best_score = 0.0_f32;
        let mut best_val: Option<&str> = None;

        for e in self.entries.iter().rev().take(4000) {
            if e.normalized.len() < 8 {
                continue;
            }
            let diff = norm.len().abs_diff(e.normalized.len());
            if (diff as f32) / (norm.len().max(e.normalized.len()) as f32) > 0.24 {
                continue;
            }
            let score = dice_similarity(&norm, &e.normalized);
            if score >= threshold && score > best_score {
                best_score = score;
                best_val = Some(&e.translated);
                if score >= 0.96 {
                    break;
                }
            }
        }
        best_val.map(|s| s.to_string())
    }

    pub fn insert(&mut self, source: &str, translated: &str) {
        let norm = normalize_key(source);
        if norm.is_empty() || translated.trim().is_empty() {
            return;
        }
        if let Some(slot) = self.exact.get_mut(&norm) {
            *slot = translated.to_string();
            return;
        }
        self.exact.insert(norm.clone(), translated.to_string());
        self.entries.push(CacheEntry {
            normalized: norm,
            translated: translated.to_string(),
        });
        if self.entries.len() > 10_000 {
            let old = self.entries.remove(0);
            self.exact.remove(&old.normalized);
        }
        self.dirty += 1;
        if self.dirty >= 5 {
            self.flush();
        }
    }

    pub fn flush(&mut self) {
        if let Ok(json) = serde_json::to_string(&self.entries) {
            let _ = fs::write(&self.path, json);
            self.dirty = 0;
        }
    }
}

pub fn are_similar(a: &str, b: &str, threshold: f32) -> bool {
    let na = normalize_key(a);
    let nb = normalize_key(b);
    if na == nb {
        return true;
    }
    if na.len() < 6 || nb.len() < 6 {
        return false;
    }
    dice_similarity(&na, &nb) >= threshold
}

pub fn normalize_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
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
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len() < 2 || bc.len() < 2 {
        return 0.0;
    }
    let mut counts: HashMap<(char, char), i32> = HashMap::with_capacity(ac.len());
    for pair in ac.windows(2) {
        *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    let mut overlap = 0usize;
    for pair in bc.windows(2) {
        if let Some(c) = counts.get_mut(&(pair[0], pair[1])) {
            if *c > 0 {
                *c -= 1;
                overlap += 1;
            }
        }
    }
    (2.0 * overlap as f32) / ((ac.len() - 1 + bc.len() - 1) as f32)
}
