//! EPUB support: regex-level XML parsing is enough for OPF / NCX / nav, as in the original.
use crate::util::{decode_uri, posix, ApiError, Res};
use crate::zipx::open_cached;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn decode(s: &str) -> String {
    let t = Regex::new(r"<[^>]+>").unwrap().replace_all(s, "").into_owned();
    let t = t.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'");
    Regex::new(r"\s+").unwrap().replace_all(&t, " ").trim().to_string()
}
fn attr(tag: &str, name: &str) -> Option<String> {
    let r = Regex::new(&format!(r#"(?i)\b{}\s*=\s*("([^"]*)"|'([^']*)')"#, regex::escape(name))).ok()?;
    let c = r.captures(tag)?;
    c.get(2).or_else(|| c.get(3)).map(|m| m.as_str().to_string())
}
struct Item { id: String, href: String, typ: String, props: String }
fn first_tag(xml: &str, tag: &str) -> String {
    Regex::new(&format!(r"(?i)<{tag}\b[^>]*>")).ok().and_then(|r| r.find(xml)).map(|m| m.as_str().to_string()).unwrap_or_default()
}
fn resolve_in(base: &str, href: &str) -> String { posix::normalize(&posix::join(base, &decode_uri(href.split('#').next().unwrap_or("")))) }
fn dir_of(p: &str) -> String { let d = posix::dirname(p); if d == "." { String::new() } else { d } }

pub fn open_epub(file: &str) -> Res<Value> {
    let zip = open_cached(file)?;
    let container = zip.read_text("META-INF/container.xml")?;
    let opf_path = attr(&first_tag(&container, "rootfile"), "full-path").ok_or_else(|| ApiError::new("EPUB has no rootfile"))?;
    let opf = zip.read_text(&opf_path)?;
    let base = dir_of(&opf_path);
    let meta = |name: &str| -> String {
        Regex::new(&format!(r"(?is)<dc:{name}\b[^>]*>(.*?)</dc:{name}>")).ok().and_then(|r| r.captures(&opf).map(|c| decode(&c[1]))).unwrap_or_default()
    };
    let mut manifest: Vec<Item> = Vec::new();
    for m in Regex::new(r"(?i)<item\b[^>]*>").unwrap().find_iter(&opf) {
        if let Some(id) = attr(m.as_str(), "id") {
            manifest.push(Item { id, href: attr(m.as_str(), "href").unwrap_or_default(), typ: attr(m.as_str(), "media-type").unwrap_or_default(), props: attr(m.as_str(), "properties").unwrap_or_default() });
        }
    }
    let by_id: HashMap<&str, &Item> = manifest.iter().map(|i| (i.id.as_str(), i)).collect();
    let spine: Vec<String> = Regex::new(r"(?i)<itemref\b[^>]*>").unwrap().find_iter(&opf)
        .filter_map(|m| attr(m.as_str(), "idref").and_then(|id| by_id.get(id.as_str()).copied()))
        .filter(|it| !it.href.is_empty() && it.typ.contains("html")).map(|it| resolve_in(&base, &it.href)).collect();

    let mut labels: HashMap<String, String> = HashMap::new();
    let nav = manifest.iter().find(|i| i.props.split(' ').any(|p| p == "nav"));
    let ncx = manifest.iter().find(|i| i.typ == "application/x-dtbncx+xml");
    let _ = (|| -> Res<()> {
        if let Some(nav) = nav {
            let nav_path = resolve_in(&base, &nav.href);
            let html = zip.read_text(&nav_path)?;
            for m in Regex::new(r"(?is)<a\b([^>]*)>(.*?)</a>").unwrap().captures_iter(&html) {
                if let Some(href) = attr(&m[1], "href") { labels.insert(resolve_in(&dir_of(&nav_path), &href), decode(&m[2])); }
            }
        } else if let Some(ncx) = ncx {
            let p = resolve_in(&base, &ncx.href);
            let xml = zip.read_text(&p)?;
            for m in Regex::new(r"(?is)<navPoint\b.*?<text>(.*?)</text>.*?<content\b([^>]*)>").unwrap().captures_iter(&xml) {
                if let Some(src) = attr(&m[2], "src") { labels.insert(resolve_in(&dir_of(&p), &src), decode(&m[1])); }
            }
        }
        Ok(())
    })();

    let chapters: Vec<Value> = spine.iter().enumerate()
        .map(|(i, href)| json!({ "index": i, "href": href, "title": labels.get(href).cloned().unwrap_or_else(|| format!("Section {}", i + 1)) })).collect();
    let cover_id = Regex::new(r#"(?i)<meta\b[^>]*name\s*=\s*["']cover["'][^>]*>"#).ok().and_then(|r| r.find(&opf)).and_then(|m| attr(m.as_str(), "content"));
    let cover = manifest.iter().find(|it| it.props.split(' ').any(|p| p == "cover-image") || cover_id.as_deref() == Some(it.id.as_str()));
    let fallback = Regex::new(r"(?i)\.epub$").unwrap().replace(&posix::basename(&file.replace('\\', "/")), "").to_string();
    let title = meta("title");
    Ok(json!({ "title": if title.is_empty() { fallback } else { title }, "author": meta("creator"), "language": meta("language"),
        "cover": cover.map(|c| resolve_in(&base, &c.href)), "chapters": chapters }))
}

/// Chapter body with scripts and handlers removed; resources are routed through `zip_url(file, entry)`.
pub fn chapter_html(file: &str, href: &str, zip_url: &dyn Fn(&str, &str) -> String) -> Res<String> {
    let zip = open_cached(file)?;
    let mut html = zip.read_text(href)?;
    if let Some(c) = Regex::new(r"(?is)<body\b[^>]*>(.*)</body>").unwrap().captures(&html) { html = c[1].to_string(); }
    for p in [
        r"(?is)<script\b.*?</script>", r"(?is)<style\b.*?</style>", r"(?is)<link\b[^>]*>", r"(?is)<iframe\b.*?</iframe\s*>", r"(?is)<object\b.*?</object\s*>",
        r"(?is)<embed\b.*?</embed\s*>", r"(?is)<form\b.*?</form\s*>", r"(?i)</?(iframe|object|embed|form|base|meta)\b[^>]*>",
        r#"(?i)\son\w+\s*=\s*("[^"]*"|'[^']*')"#, r#"(?i)\s(href|src)\s*=\s*"\s*javascript:[^"]*""#, r#"(?i)\s(href|src)\s*=\s*'\s*javascript:[^']*'"#,
        r#"(?i)\sstyle\s*=\s*("[^"]*"|'[^']*')"#,
    ] { html = Regex::new(p).unwrap().replace_all(&html, "").into_owned(); }
    let dir = dir_of(href);
    let out = Regex::new(r#"(?i)\b(src|xlink:href)\s*=\s*(["'])([^"']+)["']"#).unwrap().replace_all(&html, |c: &regex::Captures| {
        let (a, q, v) = (&c[1], &c[2], &c[3]);
        let l = v.to_ascii_lowercase();
        if l.starts_with("http:") || l.starts_with("https:") || l.starts_with("data:") { return format!("{a}={q}{v}{q}"); }
        format!("{a}={q}{}{q}", zip_url(file, &resolve_in(&dir, v)))
    });
    Ok(out.into_owned())
}
