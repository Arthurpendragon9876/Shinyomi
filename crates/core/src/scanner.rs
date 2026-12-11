//! Local library: finds anime video files, manga archives / image folders and EPUB novels, grouping them into titles.
use crate::epub::open_epub;
use crate::util::{natural_cmp, Res};
use crate::zipx::{is_image, open_cached};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(pat).expect("static regex")) }
fn ext_is(name: &str, exts: &[&str]) -> bool { let l = name.to_ascii_lowercase(); exts.iter().any(|e| l.ends_with(&format!(".{e}"))) }
fn is_video(n: &str) -> bool { ext_is(n, &["mkv", "mp4", "webm", "avi", "mov", "m4v", "ts"]) }
fn is_comic(n: &str) -> bool { ext_is(n, &["cbz", "zip"]) }
fn is_epub(n: &str) -> bool { ext_is(n, &["epub"]) }
pub fn norm(s: &str) -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }
fn key(kind: &str, title: &str) -> String { format!("{kind}:{}", norm(title)) }
fn strip_ext(name: &str) -> String { static R: OnceLock<Regex> = OnceLock::new(); rx(&R, r"\.[^.]+$").replace(name, "").into_owned() }

pub fn clean_title(s: &str) -> String {
    static A: OnceLock<Regex> = OnceLock::new(); static B: OnceLock<Regex> = OnceLock::new(); static C: OnceLock<Regex> = OnceLock::new();
    static D: OnceLock<Regex> = OnceLock::new(); static E: OnceLock<Regex> = OnceLock::new();
    let t = rx(&A, r"\[[^\]]*\]|\([^)]*\)|【[^】]*】").replace_all(s, " ");
    let t = rx(&B, r"(?i)\b(1080p|720p|480p|2160p|4k|x26[45]|h\.?26[45]|hevc|aac|flac|web-?dl|web-?rip|bd-?rip|bluray|10-?bit|multi-?subs?|dual-?audio)\b").replace_all(&t, " ");
    let t = rx(&C, r"[_.]+").replace_all(&t, " ");
    let t = rx(&D, r"\s+").replace_all(&t, " ");
    rx(&E, r"[\s\-–:]+$").replace(&t, "").trim().to_string()
}

/// "[Group] Show Name - 07 (1080p).mkv" -> ("Show Name", Some(7))
pub fn parse_episode(file: &str) -> (String, Option<u32>) {
    static BR: OnceLock<Regex> = OnceLock::new(); static TRIES: OnceLock<Vec<Regex>> = OnceLock::new();
    let base = Path::new(file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stripped = rx(&BR, r"\[[^\]]*\]|\([^)]*\)").replace_all(&strip_ext(&base), " ").into_owned();
    let tries = TRIES.get_or_init(|| [
        r"(?i)^(.*?)[\s._-]*\bS\d{1,2}\s?E(\d{1,4})\b", r"(?i)^(.*?)[\s._-]*\b(?:EP?|Episode)[\s._]?(\d{1,4})\b",
        r"^(.*?)\s-\s(\d{1,4})(?:v\d)?\b", r"^(.*?)[\s._-]+(\d{1,3})$",
    ].iter().map(|p| Regex::new(p).unwrap()).collect());
    let s = stripped.trim();
    for r in tries { if let Some(c) = r.captures(s) { return (clean_title(&c[1]), c[2].parse().ok()); } }
    (clean_title(&stripped), None)
}

pub fn parse_chapter(name: &str, fallback: f64) -> f64 {
    static A: OnceLock<Regex> = OnceLock::new(); static B: OnceLock<Regex> = OnceLock::new();
    let base = strip_ext(name);
    if let Some(c) = rx(&A, r"(?i)(?:ch(?:apter)?\.?\s*|c)(\d+(?:\.\d+)?)").captures(&base) { return c[1].parse().unwrap_or(fallback); }
    rx(&B, r"\d+(?:\.\d+)?").find_iter(&base).last().and_then(|m| m.as_str().parse().ok()).unwrap_or(fallback)
}

fn walk_files(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with('.') { continue; }
        let p = e.path();
        match std::fs::metadata(&p) { Ok(m) if m.is_dir() => { if depth < 4 { walk_files(&p, depth + 1, out) } } Ok(_) => out.push(p), Err(_) => {} }
    }
}
fn s(p: &Path) -> String { p.to_string_lossy().into_owned() }
fn fname(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }

fn scan_anime(roots: &[String]) -> Vec<Value> {
    let mut groups: Vec<(String, String, Vec<(Option<u32>, String, Value)>)> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    for root in roots {
        let mut files = Vec::new();
        walk_files(Path::new(root), 0, &mut files);
        for f in files {
            let name = fname(&f);
            if !is_video(&name) { continue; }
            let (mut title, episode) = parse_episode(&s(&f));
            if title.chars().count() < 2 { title = clean_title(&f.parent().map(fname).unwrap_or_default()); }
            let k = key("anime", &title);
            let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            let i = *idx.entry(k.clone()).or_insert_with(|| { groups.push((k.clone(), title.clone(), Vec::new())); groups.len() - 1 });
            groups[i].2.push((episode, name.clone(), json!({ "path": s(&f), "name": name, "episode": episode, "size": size })));
        }
    }
    let mut out: Vec<(String, Value)> = groups.into_iter().map(|(k, title, mut files)| {
        files.sort_by(|a, b| a.0.unwrap_or(1_000_000_000).cmp(&b.0.unwrap_or(1_000_000_000)).then_with(|| natural_cmp(&a.1, &b.1)));
        (title.clone(), json!({ "key": k, "type": "anime", "title": title, "files": files.into_iter().map(|f| f.2).collect::<Vec<_>>() }))
    }).collect();
    out.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    out.into_iter().map(|x| x.1).collect()
}

/// (name, path, is_file, is_dir)
fn read_dir_entries(p: &Path) -> Vec<(String, PathBuf, bool, bool)> {
    let Ok(rd) = std::fs::read_dir(p) else { return vec![] };
    rd.flatten().map(|e| {
        let path = e.path();
        let m = std::fs::metadata(&path).ok();
        (e.file_name().to_string_lossy().into_owned(), path, m.as_ref().map(|m| m.is_file()).unwrap_or(false), m.as_ref().map(|m| m.is_dir()).unwrap_or(false))
    }).collect()
}
struct Chapter { chapter: f64, name: String, json: Value }

fn scan_manga(roots: &[String]) -> Vec<Value> {
    static TRAIL: OnceLock<Regex> = OnceLock::new();
    let trail = rx(&TRAIL, r"(?i)[\s._-]*(?:ch(?:apter)?\.?\s*|c|v|vol\.?\s*)?\d+(?:\.\d+)?$");
    let mut groups: Vec<(String, String, Vec<Chapter>)> = Vec::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut add = |title: &str, path: &Path, name: &str, kind: &str| {
        let k = key("manga", title);
        let i = *idx.entry(k.clone()).or_insert_with(|| { groups.push((k.clone(), title.to_string(), Vec::new())); groups.len() - 1 });
        let chapter = parse_chapter(name, 1.0);
        groups[i].2.push(Chapter { chapter, name: name.to_string(), json: json!({ "path": s(path), "name": name, "kind": kind, "chapter": chapter }) });
    };
    for root in roots {
        for (tname, full, is_file, is_dir) in read_dir_entries(Path::new(root)) {
            if tname.starts_with('.') { continue; }
            if is_file && is_comic(&tname) {
                let t = clean_title(&trail.replace(&strip_ext(&tname), ""));
                add(&(if t.is_empty() { clean_title(&tname) } else { t }), &full, &tname, "cbz");
            } else if is_dir {
                let kids = read_dir_entries(&full);
                let title = clean_title(&tname);
                if kids.iter().any(|k| k.2 && is_image(&k.0)) { add(&title, &full, &tname, "dir"); }
                for (kname, kp, kfile, kdir) in kids {
                    if kname.starts_with('.') { continue; }
                    if kfile && is_comic(&kname) { add(&title, &kp, &kname, "cbz"); }
                    else if kdir && std::fs::read_dir(&kp).map(|rd| rd.flatten().any(|e| is_image(&e.file_name().to_string_lossy()))).unwrap_or(false) { add(&title, &kp, &kname, "dir"); }
                }
            }
        }
    }
    let mut out: Vec<(String, Value)> = groups.into_iter().map(|(k, title, mut ch)| {
        ch.sort_by(|a, b| a.chapter.partial_cmp(&b.chapter).unwrap_or(std::cmp::Ordering::Equal).then_with(|| natural_cmp(&a.name, &b.name)));
        (title.clone(), json!({ "key": k, "type": "manga", "title": title, "files": ch.into_iter().map(|c| c.json).collect::<Vec<_>>() }))
    }).collect();
    out.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    out.into_iter().map(|x| x.1).collect()
}

fn scan_novels(roots: &[String]) -> Vec<Value> {
    let mut out: Vec<(String, Value)> = Vec::new();
    for root in roots {
        let mut files = Vec::new();
        walk_files(Path::new(root), 0, &mut files);
        for f in files {
            let name = fname(&f);
            if !is_epub(&name) { continue; }
            let mut title = clean_title(&strip_ext(&name));
            let mut author: Option<String> = None;
            if let Ok(info) = open_epub(&s(&f)) {
                if let Some(t) = info["title"].as_str().filter(|t| !t.is_empty()) { title = t.to_string(); }
                author = info["author"].as_str().map(String::from);
            }
            let size = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
            let mut v = json!({ "key": key("novel", &title), "type": "novel", "title": title, "files": [{ "path": s(&f), "name": name, "kind": "epub", "size": size }] });
            if let Some(a) = author { v["author"] = json!(a); }
            out.push((title, v));
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    out.into_iter().map(|x| x.1).collect()
}

pub fn scan(paths: &Value) -> Value {
    let list = |k: &str| -> Vec<String> { paths.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default() };
    let (a, m, n) = (list("anime"), list("manga"), list("novel"));
    let (anime, manga, novel) = std::thread::scope(|sc| {
        let (ha, hm, hn) = (sc.spawn(|| scan_anime(&a)), sc.spawn(|| scan_manga(&m)), sc.spawn(|| scan_novels(&n)));
        (ha.join().unwrap_or_default(), hm.join().unwrap_or_default(), hn.join().unwrap_or_default())
    });
    json!({ "anime": anime, "manga": manga, "novel": novel, "scannedAt": crate::util::now_ms() })
}

/// Pages of one manga chapter (archive entries, or the image files of a folder) in reading order.
pub fn chapter_pages(file: &Value) -> Res<Value> {
    let path = file.get("path").and_then(|p| p.as_str()).unwrap_or("");
    if std::fs::metadata(path)?.is_dir() {
        let mut names: Vec<String> = std::fs::read_dir(path)?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| is_image(n)).collect();
        names.sort_by(|a, b| natural_cmp(a, b));
        return Ok(Value::Array(names.into_iter().map(|n| json!({ "kind": "file", "path": s(&Path::new(path).join(n)) })).collect()));
    }
    let zip = open_cached(path)?;
    let mut entries: Vec<&String> = zip.list().iter().filter(|n| is_image(n) && !n.split('/').any(|p| p == "__MACOSX")).collect();
    entries.sort_by(|a, b| natural_cmp(a, b));
    Ok(Value::Array(entries.into_iter().map(|n| json!({ "kind": "zip", "path": path, "entry": n })).collect()))
}
