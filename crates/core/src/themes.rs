//! Theme packs: the skin of the app (shell CSS, splash screen, name, logo, fonts, icons). Two ship with the app (`renderer/themes/*`, trusted);
//! everyone else's live in `<data folder>/themes/<id>/` and are untrusted, so a pack can never contain script and can never load anything from the network.
//!
//! A pack is a folder (or a .zip of one) with a `manifest.json` and plain files. Nothing in here runs code: CSS, images, fonts, SVG icons.
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const DEFAULT_PACK: &str = "shinkai";
const MAX_FILES: usize = 200;
const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 24 * 1024 * 1024;
const MAX_CSS: usize = 512 * 1024;
const EXTS: &[&str] = &["css", "json", "png", "jpg", "jpeg", "webp", "gif", "svg", "woff2", "woff", "ttf", "otf", "txt", "md"];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Splash {
    /// Stylesheet for the startup screen (relative to the pack).
    pub css: String,
    /// Trusted (built-in) packs may ship the whole splash markup; everyone else uses `text` and `logo`.
    pub html: String,
    pub text: String,
    pub logo: String,
    pub min_ms: u32,
    pub hold_ms: u32,
    pub remove_ms: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Layout {
    /// "rail" (icon rail, default) or "pane" (icon rail that expands to show labels, with a menu button).
    pub nav: String,
    /// "overlay" (title on the cover, default) or "below" (title and details under the cover).
    pub poster: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub license: String,
    pub description: String,
    /// What the app calls itself while this pack is active (window title, preferences, boot screen text).
    pub app_name: String,
    pub skin: String,
    pub splash: Splash,
    pub layout: Layout,
    /// App icon (sidebar, title bar, tab icon) and logo mark (splash), relative to the pack.
    pub icon: String,
    pub logo: String,
    /// Icon overrides: icon name -> svg file in the pack. Applied by the renderer.
    pub icons: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Pack { pub m: Manifest, pub builtin: bool, pub dir: PathBuf }

impl Pack {
    pub fn base(&self) -> String { format!("/{}/{}/", if self.builtin { "themes" } else { "userthemes" }, self.m.id) }
    pub fn summary(&self) -> serde_json::Value {
        let m = &self.m;
        serde_json::json!({ "id": m.id, "name": m.name, "version": m.version, "author": m.author, "license": m.license, "description": m.description,
            "builtin": self.builtin, "appName": self.app_name(), "icon": self.url(&m.icon), "layout": { "nav": self.nav(), "poster": self.poster() }, "icons": self.icon_map() })
    }
    pub fn app_name(&self) -> String { if self.m.app_name.trim().is_empty() { self.m.name.clone() } else { self.m.app_name.trim().to_string() } }
    pub fn nav(&self) -> &str { if self.m.layout.nav == "pane" { "pane" } else { "rail" } }
    pub fn poster(&self) -> &str { if self.m.layout.poster == "below" { "below" } else { "overlay" } }
    fn url(&self, rel: &str) -> String { if rel.is_empty() { String::new() } else { format!("{}{}", self.base(), rel) } }
    fn icon_map(&self) -> serde_json::Value {
        serde_json::Value::Object(self.m.icons.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(self.url(v)))).collect())
    }

    /// Attributes for the `<html>` tag. The renderer reads them (nav layout, poster layout, app name ...), so the page is right on its first frame.
    pub fn html_attrs(&self) -> String {
        let s = &self.m.splash;
        let ms = |v: u32, d: u32| if v == 0 { d } else { v.min(20_000) };
        format!(" data-pack=\"{}\" data-nav=\"{}\" data-poster=\"{}\" data-app-name=\"{}\" data-icon=\"{}\" data-splash-min=\"{}\" data-splash-hold=\"{}\" data-splash-remove=\"{}\" data-icon-map=\"{}\"",
            esc(&self.m.id), self.nav(), self.poster(), esc(&self.app_name()), esc(&self.url(&self.m.icon)), ms(s.min_ms, 2700), s.hold_ms.min(5000), ms(s.remove_ms, 400),
            esc(&self.icon_map().to_string()))
    }
    pub fn head(&self) -> String {
        // order matters: shared base styles first, then the pack's splash, then its skin (which overrides the base)
        let mut o = String::from("<!--BASE_CSS-->");
        if !self.m.icon.is_empty() { o += &format!("\n  <link rel=\"icon\" href=\"{}\">", esc(&self.url(&self.m.icon))); }
        if !self.m.splash.css.is_empty() { o += &format!("\n  <link rel=\"stylesheet\" href=\"{}\">", esc(&self.url(&self.m.splash.css))); }
        if !self.m.skin.is_empty() { o += &format!("\n  <link rel=\"stylesheet\" href=\"{}\">", esc(&self.url(&self.m.skin))); }
        o
    }
    pub fn splash_html(&self) -> String {
        let s = &self.m.splash;
        if self.builtin && !s.html.is_empty() {
            return std::fs::read_to_string(self.dir.join(&s.html)).unwrap_or_default().replace("{{BASE}}", &self.base());
        }
        let logo = if s.logo.is_empty() { String::new() } else { format!("<img class=\"sp-logo\" src=\"{}\" alt=\"\">", esc(&self.url(&s.logo))) };
        let text = if s.text.is_empty() { self.app_name() } else { s.text.clone() };
        format!("<div id=\"splash\" aria-hidden=\"true\"><div class=\"sp-center\">{logo}<div class=\"sp-word\">{}</div></div><div class=\"sp-skip\">press any key to skip</div></div>", esc(&text))
    }
}

pub fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") }
pub fn valid_id(id: &str) -> bool { (2..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !id.starts_with('-') && !id.ends_with('-') }

/// A relative path inside a pack: no `..`, no drive or root, no backslash, an allowed extension.
pub fn safe_rel(p: &str) -> bool {
    !p.is_empty() && p.len() < 200 && !p.starts_with('/') && !p.contains('\\') && !p.contains(':') && !p.contains('\0')
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with('.'))
        && p.rsplit_once('.').map(|(_, e)| EXTS.contains(&e.to_ascii_lowercase().as_str())).unwrap_or(false)
}

// ---- sanitising -----------------------------------------------------------------------------------------------------------------------

/// Checks the CSS of an untrusted pack. It must not be able to fetch anything from outside the pack, so: no @import, no image-set(), and url()
/// only to a file inside the pack or a data: image/font. Escapes are rejected outside quoted strings so nothing can hide a keyword.
pub fn check_css(css: &str) -> Result<(), String> {
    if css.len() > MAX_CSS { return Err("A stylesheet is larger than 512 KB".into()); }
    let plain = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(css, " ").to_string();
    let low = plain.to_ascii_lowercase();
    for bad in ["@import", "image-set(", "expression(", "behavior:", "-moz-binding", "</style", "<script", "javascript:", "@charset"] {
        if low.contains(bad) { return Err(format!("CSS may not use {bad}")); }
    }
    // backslashes only inside "strings" (content: '\2713')
    let mut q: Option<char> = None;
    let mut it = plain.chars().peekable();
    while let Some(c) = it.next() {
        match q {
            Some(qc) => { if c == '\\' { it.next(); } else if c == qc { q = None; } }
            None => { if c == '"' || c == '\'' { q = Some(c); } else if c == '\\' { return Err("CSS escapes (\\) are only allowed inside quoted strings".into()); } }
        }
    }
    let url = Regex::new(r#"(?is)url\s*\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)"#).unwrap();
    for c in url.captures_iter(&plain) {
        let u = c.get(1).or(c.get(2)).or(c.get(3)).map(|m| m.as_str().trim()).unwrap_or("");
        if u.contains('\\') { return Err("url() may not contain escapes".into()); }
        let ul = u.to_ascii_lowercase();
        if ul.starts_with("data:") {
            if !(ul.starts_with("data:image/") || ul.starts_with("data:font/") || ul.starts_with("data:application/font")) || ul.starts_with("data:image/svg") { return Err("url(data:) may only hold a png, jpeg, webp, gif or font".into()); }
        } else if !safe_rel(u.split(['?', '#']).next().unwrap_or("")) { return Err(format!("url({u}) must point at a file inside the pack")); }
    }
    Ok(())
}

/// SVG icons and logos: no script, no event handlers, no external references.
pub fn check_svg(bytes: &[u8]) -> Result<(), String> {
    let s = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    for bad in ["<script", "<foreignobject", "<iframe", "<embed", "<object", "<!entity", "javascript:", "<animate", "<set ", "@import", "<link", "<audio", "<video"] {
        if s.contains(bad) { return Err(format!("An SVG file contains {bad}")); }
    }
    if Regex::new(r"\son[a-z]+\s*=").unwrap().is_match(&s) { return Err("An SVG file has an event handler".into()); }
    for c in Regex::new(r#"(?:xlink:)?href\s*=\s*["']?\s*([^"'\s>]*)"#).unwrap().captures_iter(&s) {
        let v = c.get(1).map(|m| m.as_str()).unwrap_or("");
        if !v.starts_with('#') && !v.starts_with("data:image/png") && !v.starts_with("data:image/jpeg") && !v.starts_with("data:image/webp") { return Err("An SVG file links to something outside itself".into()); }
    }
    for c in Regex::new(r#"url\s*\(\s*["']?\s*([^"')\s]*)"#).unwrap().captures_iter(&s) {
        if !c.get(1).map(|m| m.as_str()).unwrap_or("").starts_with('#') { return Err("An SVG file loads an external resource".into()); }
    }
    Ok(())
}

fn magic_ok(ext: &str, b: &[u8]) -> bool {
    match ext {
        "png" => b.starts_with(&[0x89, b'P', b'N', b'G']), "jpg" | "jpeg" => b.starts_with(&[0xFF, 0xD8]), "gif" => b.starts_with(b"GIF8"),
        "webp" => b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP", "woff2" => b.starts_with(b"wOF2"), "woff" => b.starts_with(b"wOFF"),
        "ttf" => b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"true"), "otf" => b.starts_with(b"OTTO"), _ => true,
    }
}

/// Everything in the manifest that names a file must name a file that exists, and the whole pack must pass the checks above.
fn validate_files(m: &Manifest, files: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<(), String> {
    if !valid_id(&m.id) { return Err("The pack id must be 2-40 characters: lowercase letters, digits and dashes".into()); }
    if m.name.trim().is_empty() || m.name.len() > 60 { return Err("The pack needs a name (up to 60 characters)".into()); }
    if m.app_name.len() > 40 || m.splash.text.len() > 24 || m.author.len() > 80 || m.description.len() > 400 || m.version.len() > 20 || m.license.len() > 40 { return Err("A manifest text field is too long".into()); }
    if !m.splash.html.is_empty() { return Err("Only built-in packs may use splash.html; use splash.text and splash.logo".into()); }
    let mut named: Vec<&str> = vec![&m.skin, &m.splash.css, &m.icon, &m.logo, &m.splash.logo];
    named.extend(m.icons.values().map(|s| s.as_str()));
    for p in named.into_iter().filter(|p| !p.is_empty()) {
        if !safe_rel(p) { return Err(format!("Unsafe or unsupported file name in the manifest: {p}")); }
        if files(p).is_none() { return Err(format!("The manifest names {p}, which is not in the pack")); }
    }
    if m.icons.len() > 80 || m.icons.keys().any(|k| k.is_empty() || k.len() > 40 || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')) { return Err("icons: up to 80 entries with simple names".into()); }
    if !["", "rail", "pane"].contains(&m.layout.nav.as_str()) || !["", "overlay", "below"].contains(&m.layout.poster.as_str()) { return Err("layout.nav is rail or pane; layout.poster is overlay or below".into()); }
    Ok(())
}

fn check_file(path: &str, data: &[u8]) -> Result<(), String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if !magic_ok(&ext, data) { return Err(format!("{path} is not a real {ext} file")); }
    match ext.as_str() {
        "css" => check_css(std::str::from_utf8(data).map_err(|_| format!("{path} is not UTF-8 text"))?).map_err(|e| format!("{path}: {e}")),
        "svg" => check_svg(data).map_err(|e| format!("{path}: {e}")),
        _ => Ok(()),
    }
}

// ---- reading and installing -------------------------------------------------------------------------------------------------------------

pub fn read_manifest(dir: &Path) -> Option<Manifest> { serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).ok()?).ok() }

pub fn user_dir(data: &Path) -> PathBuf { data.join("themes") }

pub fn list(builtin_root: Option<&Path>, data: &Path) -> Vec<Pack> {
    let mut out: Vec<Pack> = vec![];
    let mut seen = HashSet::new();
    for (root, builtin) in [(builtin_root.map(|r| r.join("themes")), true), (Some(user_dir(data)), false)] {
        let Some(root) = root else { continue };
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default();
        dirs.sort();
        for d in dirs {
            let Some(m) = read_manifest(&d) else { continue };
            if m.id != d.file_name().and_then(|n| n.to_str()).unwrap_or("") || !valid_id(&m.id) || !seen.insert(m.id.clone()) { continue; }
            out.push(Pack { m, builtin, dir: d });
        }
    }
    out
}

pub fn find(builtin_root: Option<&Path>, data: &Path, id: &str) -> Option<Pack> { list(builtin_root, data).into_iter().find(|p| p.m.id == id) }

/// Installs a .zip (a manifest.json at the top, or inside one folder). Everything is checked before anything is written.
pub fn install_zip(builtin_root: Option<&Path>, data: &Path, bytes: &[u8]) -> Result<Pack, String> {
    if bytes.len() as u64 > MAX_TOTAL { return Err("The pack is larger than 24 MB".into()); }
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "That is not a zip file".to_string())?;
    if z.len() > MAX_FILES { return Err(format!("A pack may hold at most {MAX_FILES} files")); }
    let mut names: Vec<String> = (0..z.len()).filter_map(|i| z.by_index(i).ok().filter(|f| !f.is_dir()).map(|f| f.name().to_string())).collect();
    names.sort();
    let prefix = if names.iter().any(|n| n == "manifest.json") { String::new() } else {
        let tops: HashSet<&str> = names.iter().filter_map(|n| n.split_once('/').map(|x| x.0)).collect();
        match (tops.len(), tops.iter().next()) { (1, Some(t)) if names.iter().any(|n| n == &format!("{t}/manifest.json")) => format!("{t}/"), _ => return Err("manifest.json not found at the top of the zip".into()) }
    };
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut total = 0u64;
    for n in &names {
        let Some(rel) = n.strip_prefix(prefix.as_str()) else { continue };
        if rel.starts_with("__MACOSX/") || rel.ends_with(".DS_Store") { continue; }
        if !safe_rel(rel) { return Err(format!("Unsupported file in the pack: {rel} (allowed: css, images, svg, fonts, json, txt, md; no hidden files)")); }
        let f = z.by_name(n).map_err(|e| e.to_string())?;
        if f.size() > MAX_FILE { return Err(format!("{rel} is larger than 8 MB")); }
        let mut buf = vec![];
        f.take(MAX_FILE + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        total += buf.len() as u64;
        if buf.len() as u64 > MAX_FILE || total > MAX_TOTAL { return Err("The unpacked pack is too large".into()); }
        files.push((rel.to_string(), buf));
    }
    let get = |p: &str| files.iter().find(|(n, _)| n == p).map(|(_, d)| d.clone());
    let m: Manifest = serde_json::from_slice(&get("manifest.json").ok_or("manifest.json not found")?).map_err(|e| format!("manifest.json is not valid: {e}"))?;
    validate_files(&m, &get)?;
    for (n, d) in &files { check_file(n, d)?; }
    if list(builtin_root, data).iter().any(|p| p.builtin && p.m.id == m.id) { return Err(format!("\"{}\" is the id of a built-in pack; choose another id", m.id)); }
    let root = user_dir(data);
    let tmp = root.join(format!(".{}.tmp", m.id));
    let _ = std::fs::remove_dir_all(&tmp);
    for (n, d) in &files {
        let p = tmp.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, d).map_err(|e| e.to_string())?;
    }
    let dest = root.join(&m.id);
    let _ = std::fs::remove_dir_all(&dest);
    std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    Ok(Pack { m, builtin: false, dir: dest })
}

pub fn install_b64(builtin_root: Option<&Path>, data: &Path, b64: &str) -> Result<Pack, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|_| "The file could not be read".to_string())?;
    install_zip(builtin_root, data, &bytes)
}

pub fn uninstall(data: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) { return Err("Bad pack id".into()); }
    let d = user_dir(data).join(id);
    if !d.is_dir() { return Err("That pack is not installed".into()); }
    std::fs::remove_dir_all(d).map_err(|e| e.to_string())
}

/// Resolves `/userthemes/<id>/<file>` to a file on disk, only for a file that passes `safe_rel` inside an installed pack.
pub fn user_file(data: &Path, url_path: &str) -> Option<PathBuf> {
    let rest = url_path.strip_prefix("/userthemes/")?;
    let (id, rel) = rest.split_once('/')?;
    if !valid_id(id) || !safe_rel(rel) { return None; }
    let p = user_dir(data).join(id).join(rel);
    p.is_file().then_some(p)
}

/// Builds the page: the template's placeholders are filled from the pack. `base_css` is the list of stylesheets every skin sits on.
pub fn render_index(template: &str, pack: &Pack, base_css: &str) -> String {
    template.replace("<!--PACK_ATTRS-->", &pack.html_attrs()).replace("<!--PACK_HEAD-->", &pack.head().replace("<!--BASE_CSS-->", base_css))
        .replace("<!--PACK_TITLE-->", &esc(&pack.app_name())).replace("<!--PACK_SPLASH-->", &pack.splash_html())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        for (n, d) in files { w.start_file(*n, zip::write::FileOptions::default()).unwrap(); w.write_all(d).unwrap(); }
        w.finish().unwrap().into_inner()
    }
    const MAN: &str = r#"{"id":"sakura","name":"Sakura","skin":"skin.css","appName":"Sakura","splash":{"text":"SAKURA","css":"splash.css"}}"#;

    #[test]
    fn css_rules() {
        assert!(check_css("body{background:url('img/a.png')} @font-face{src:url(fonts/x.woff2)} a::after{content:'\\2713'}").is_ok());
        for bad in ["@import 'x.css';", "a{background:url(https://evil/x.png)}", "a{background:url(//evil/x)}", "a{background:url(/etc/passwd)}", "a{background:url(../x.png)}", "a{background:image-set('http://x' 1x)}",
            "a{background:u\\72l(http://x)}", "a{background:url(data:image/svg+xml;base64,AAAA)}", "a{b:expression(1)}", "/* c */ @IMPORT url(x);"] {
            assert!(check_css(bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn svg_rules() {
        assert!(check_svg(b"<svg xmlns='http://www.w3.org/2000/svg'><path d='M0 0'/><use href='#a'/></svg>").is_ok());
        for bad in ["<svg><script>1</script></svg>", "<svg onload='x()'></svg>", "<svg><image href='http://x/a.png'/></svg>", "<svg><a xlink:href='javascript:1'/></svg>", "<svg style='fill:url(http://x)'/>"] { assert!(check_svg(bad.as_bytes()).is_err(), "{bad}"); }
    }

    #[test]
    fn install_and_list() {
        let d = tempfile::tempdir().unwrap();
        let z = zip_of(&[("sakura/manifest.json", MAN.as_bytes()), ("sakura/skin.css", b"body{color:pink}"), ("sakura/splash.css", b"#splash{background:#000}")]);
        let p = install_zip(None, d.path(), &z).unwrap();
        assert_eq!(p.base(), "/userthemes/sakura/");
        assert_eq!(list(None, d.path()).len(), 1);
        assert!(user_file(d.path(), "/userthemes/sakura/skin.css").is_some());
        assert!(user_file(d.path(), "/userthemes/sakura/../../server.json").is_none());
        let page = render_index("<html<!--PACK_ATTRS-->><head><!--PACK_HEAD--></head><!--PACK_SPLASH--><title><!--PACK_TITLE--></title>", &p, "<link href=\"css/app.css\">");
        assert!(page.contains("data-pack=\"sakura\"") && page.contains("/userthemes/sakura/skin.css") && page.contains("SAKURA") && !page.contains("<!--"));
        uninstall(d.path(), "sakura").unwrap();
        assert!(list(None, d.path()).is_empty());
    }

    #[test]
    fn install_rejects() {
        let d = tempfile::tempdir().unwrap();
        let t = |files: &[(&str, &[u8])]| install_zip(None, d.path(), &zip_of(files)).unwrap_err();
        assert!(t(&[("manifest.json", MAN.as_bytes()), ("skin.css", b"@import 'a';"), ("splash.css", b"")]).contains("@import"));
        assert!(t(&[("manifest.json", MAN.as_bytes()), ("skin.css", b""), ("splash.css", b""), ("evil.js", b"1")]).contains("Unsupported"));
        assert!(t(&[("manifest.json", MAN.as_bytes()), ("skin.css", b""), ("../x.css", b"")]).contains("Unsupported"));
        assert!(t(&[("manifest.json", MAN.as_bytes()), ("skin.css", b"")]).contains("splash.css"));
        assert!(t(&[("manifest.json", br#"{"id":"Bad Id","name":"x"}"#)]).contains("id"));
        assert!(t(&[("manifest.json", br#"{"id":"htm","name":"x","splash":{"html":"s.html"}}"#)]).contains("built-in"));
        assert!(t(&[("manifest.json", br#"{"id":"fnt","name":"x","icon":"a.png"}"#), ("a.png", b"not a png")]).contains("real png"));
        assert!(!user_dir(d.path()).join("sakura").exists());
    }

    #[test]
    fn example_pack_installs() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/sakura-pack");
        let mut files: Vec<(String, Vec<u8>)> = vec![];
        for e in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().is_file()) { files.push((e.file_name().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap())); }
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let d = tempfile::tempdir().unwrap();
        let p = install_zip(None, d.path(), &zip_of(&refs)).unwrap();
        assert_eq!((p.m.id.as_str(), p.nav(), p.poster()), ("sakura", "rail", "below"));
    }

    #[test]
    fn builtin_packs_are_complete() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../renderer");
        let packs = list(Some(&root), Path::new("/nonexistent"));
        let ids: Vec<&str> = packs.iter().map(|p| p.m.id.as_str()).collect();
        assert!(ids.contains(&"shinkai") && ids.contains(&"yomi"), "{ids:?}");
        for p in packs.iter().filter(|p| p.builtin) {
            for f in [&p.m.skin, &p.m.splash.css, &p.m.splash.html, &p.m.icon, &p.m.logo] { if !f.is_empty() { assert!(p.dir.join(f).is_file(), "{}: missing {f}", p.m.id); } }
            assert!(p.splash_html().contains("id=\"splash\""), "{} splash", p.m.id);
        }
    }
}
