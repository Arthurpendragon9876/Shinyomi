//! Title matching, ported from DeepSync Android (TitleMatcher / MetadataMatcher): every name on one side is compared with every
//! name on the other after stripping case, accents, punctuation and bracketed notes.
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

pub const MIN_NAME_SCORE: f64 = 0.85;

pub fn normalize(title: &str) -> String {
    static BR: OnceLock<Regex> = OnceLock::new();
    static NON: OnceLock<Regex> = OnceLock::new();
    let t: String = title.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect();
    let t = BR.get_or_init(|| Regex::new(r"[(\[{][^)\]}]*[)\]}]").unwrap()).replace_all(&t, " ").to_lowercase();
    let t = NON.get_or_init(|| Regex::new(r"[^\p{L}\p{N}]+").unwrap()).replace_all(&t, " ").trim().to_string();
    t.strip_prefix("the ").map(|s| s.trim().to_string()).unwrap_or(t)
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    if a == b { return 0; }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() { cur[j] = (cur[j - 1] + 1).min(prev[j] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1])); }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// 0..1. 1 means identical once normalised (spaces ignored).
pub fn score(a: &str, b: &str) -> f64 {
    let (x, y) = (normalize(a), normalize(b));
    if x.is_empty() || y.is_empty() { return 0.0; }
    if x == y || x.replace(' ', "") == y.replace(' ', "") { return 1.0; }
    let (tx, ty): (HashSet<&str>, HashSet<&str>) = (x.split(' ').collect(), y.split(' ').collect());
    let overlap = tx.intersection(&ty).count() as f64;
    let jaccard = overlap / tx.union(&ty).count() as f64;
    let (xc, yc): (Vec<char>, Vec<char>) = (x.chars().collect(), y.chars().collect());
    let (lx, ly) = (xc.len() as f64, yc.len() as f64);
    let contained = if xc.len() >= 5 && yc.len() >= 5 && (x.contains(&y) || y.contains(&x)) { lx.min(ly) / lx.max(ly) * 0.5 + 0.4 } else { 0.0 };
    let edit = 1.0 - levenshtein(&xc, &yc) as f64 / lx.max(ly);
    (jaccard * 0.9).max(contained).max(edit * 0.95).clamp(0.0, 0.99)
}

pub fn best_score(left: &[String], right: &[String]) -> f64 {
    let mut best = 0.0f64;
    for a in left { for b in right { best = best.max(score(a, b)); if best >= 1.0 { return 1.0; } } }
    best
}

/// Every name AniList knows for a title, best first, without duplicates.
pub fn names_of(media: &Value) -> Vec<String> {
    let t = &media["title"];
    let mut out: Vec<String> = vec![];
    let syn = media["synonyms"].as_array().cloned().unwrap_or_default();
    for n in [&t["english"], &t["romaji"], &t["userPreferred"], &t["native"]].into_iter().chain(syn.iter()) {
        if let Some(s) = n.as_str().filter(|s| !s.is_empty()) { if !out.iter().any(|o| normalize(o) == normalize(s)) { out.push(s.to_string()); } }
    }
    out
}

/// Ranks a source's search results against the AniList title; only results at or above MIN_NAME_SCORE are kept.
pub fn rank(media: &Value, results: &[Value]) -> Vec<(Value, f64)> {
    let names = names_of(media);
    if names.is_empty() { return vec![]; }
    let mut out: Vec<(Value, f64)> = results.iter().map(|it| (it.clone(), best_score(&names, &[it["title"].as_str().unwrap_or("").to_string()]))).filter(|(_, s)| *s >= MIN_NAME_SCORE).collect();
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out
}
