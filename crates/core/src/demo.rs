//! Offline / demo data shaped exactly like AniList responses. Artwork is generated SVG so nothing is downloaded.
use crate::util::{encode_uri_component, now_s};
use serde_json::{json, Value};
use std::sync::OnceLock;

const GENRES: [&str; 11] = ["Action", "Adventure", "Comedy", "Drama", "Ecchi", "Fantasy", "Mystery", "Romance", "Sci-Fi", "Slice of Life", "Supernatural"];
const RAW: [(&str, &str, &str, i64, &str); 24] = [
    ("Starfall Academy", "ANIME", "TV", 12, "RELEASING"), ("Iron Wolf Chronicles", "ANIME", "TV", 24, "FINISHED"), ("Violet Hour", "ANIME", "TV", 12, "RELEASING"),
    ("The Lantern Keeper", "ANIME", "TV", 13, "FINISHED"), ("Crimson Raid Squad", "ANIME", "TV", 12, "RELEASING"), ("Echoes of Tomorrow", "ANIME", "MOVIE", 1, "FINISHED"),
    ("Neon District Zero", "ANIME", "TV", 12, "RELEASING"), ("Tea Shop at the End of Time", "ANIME", "TV", 12, "FINISHED"), ("Dragon Court Rebellion", "ANIME", "TV", 25, "FINISHED"),
    ("Seaside Summer Days", "ANIME", "TV", 12, "RELEASING"), ("Blade of the Hollow King", "ANIME", "TV", 12, "RELEASING"), ("Moonlit Sorcerer II", "ANIME", "TV", 12, "RELEASING"),
    ("Hollow Crown", "MANGA", "MANGA", 214, "RELEASING"), ("Sword Saint Reborn", "MANGA", "MANGA", 98, "RELEASING"), ("Midnight Ledger", "MANGA", "MANGA", 61, "FINISHED"),
    ("Ashen Frontier", "MANGA", "MANGA", 143, "RELEASING"), ("Little Witch Atelier Days", "MANGA", "MANGA", 77, "RELEASING"), ("Steel Orchard", "MANGA", "MANGA", 120, "FINISHED"),
    ("The Last Summoner", "MANGA", "MANGA", 33, "RELEASING"), ("Paper Moon Café", "MANGA", "MANGA", 45, "RELEASING"), ("Reader of the Fallen Star", "MANGA", "NOVEL", 551, "RELEASING"),
    ("Archivist of Dust", "MANGA", "NOVEL", 310, "FINISHED"), ("Ninth Gate Online", "MANGA", "NOVEL", 188, "RELEASING"), ("Quiet Kingdom", "MANGA", "NOVEL", 96, "FINISHED"),
];

pub fn hash(s: &str) -> u32 { s.encode_utf16().fold(7u32, |a, c| a.wrapping_mul(31).wrapping_add(c as u32)) }
fn hsl(h: u64, s: u32, l: u32) -> String { format!("hsl({} {s}% {l}%)", h % 360) }
fn uri(svg: &str) -> String { format!("data:image/svg+xml;utf8,{}", encode_uri_component(svg)) }
fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }

pub fn cover(title: &str, _i: usize) -> String {
    let h = hash(title) as u64;
    let (a, b) = (hsl(h, 65, 38), hsl(h + 50, 70, 16));
    let lines: String = title.split(' ').take(3).enumerate().map(|(n, w)| format!(r##"<text x="30" y="{}" font-family="sans-serif" font-weight="800" font-size="46" fill="#fff" fill-opacity=".92">{}</text>"##, 470 + n * 54, esc(&w.to_uppercase()))).collect();
    uri(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 460 650"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient><linearGradient id="f" x1="0" y1="0" x2="0" y2="1"><stop offset=".45" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity=".75"/></linearGradient></defs><rect width="460" height="650" fill="url(#g)"/><circle cx="{}" cy="170" r="{}" fill="#fff" fill-opacity=".10"/><path d="M0 {} L460 {} L460 650 L0 650Z" fill="#000" fill-opacity=".22"/><rect width="460" height="650" fill="url(#f)"/>{lines}</svg>"##, 120 + (h % 240), 110 + (h % 60), 300 + (h % 90), 160 + (h % 120)))
}
pub fn banner(title: &str) -> String {
    let h = hash(title) as u64;
    let shapes: String = (0..7u64).map(|n| format!(r#"<circle cx="{}" cy="{}" r="{}" fill="{}" fill-opacity="{}"/>"#, (h * (n + 3)) % 1920, (h * (n + 5)) % 520, 60 + ((h >> n) % 190), hsl(h + n * 33, 70, 55), 0.05 + (n % 3) as f64 * 0.04)).collect();
    uri(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1920 520" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{}"/><stop offset="1" stop-color="{}"/></linearGradient></defs><rect width="1920" height="520" fill="url(#g)"/>{shapes}<path d="M0 520 L1100 0 L1500 0 L600 520Z" fill="#000" fill-opacity=".18"/></svg>"##, hsl(h, 60, 30), hsl(h + 60, 55, 14)))
}

pub fn media() -> &'static Vec<Value> {
    static M: OnceLock<Vec<Value>> = OnceLock::new();
    M.get_or_init(|| RAW.iter().enumerate().map(|(i, (title, ty, format, count, status))| {
        let h = hash(title) as u64;
        let anime = *ty == "ANIME";
        let next = (anime && *status == "RELEASING").then(|| json!({ "episode": 1 + h % 7, "airingAt": now_s() + ((h % 6) + 1) * 3600 * 20, "timeUntilAiring": 0 }));
        let mut genres: Vec<&str> = vec![];
        for g in [GENRES[(h % 11) as usize], GENRES[((h >> 3) % 11) as usize], GENRES[((h >> 5) % 11) as usize]] { if !genres.contains(&g) { genres.push(g); } }
        let season = ["WINTER", "SPRING", "SUMMER", "FALL"][(h % 4) as usize];
        json!({ "id": 1000 + i, "idMal": null, "type": ty, "format": format, "status": status, "season": season, "seasonYear": 2026 - (h % 3),
            "episodes": if anime { json!(count) } else { Value::Null }, "chapters": if anime { Value::Null } else { json!(count) }, "volumes": null,
            "duration": if anime { json!(24) } else { Value::Null }, "averageScore": 62 + (h % 34), "popularity": 20000 + ((h * 7) % 90000), "isAdult": false, "genres": genres,
            "bannerImage": banner(title), "coverImage": { "extraLarge": cover(title, i), "large": cover(title, i), "color": hsl(h, 60, 45) },
            "title": { "romaji": title, "english": title, "native": title, "userPreferred": title }, "nextAiringEpisode": next, "startDate": { "year": 2026 - (h % 3) } })
    }).collect())
}

fn matches(m: &Value, o: &Value) -> bool {
    let eq = |k: &str| o.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty());
    if eq("type").map(|t| m["type"] != t).unwrap_or(false) || eq("format").map(|t| m["format"] != t).unwrap_or(false) { return false; }
    if eq("format_not").map(|t| m["format"] == t).unwrap_or(false) || eq("status").map(|t| m["status"] != t).unwrap_or(false) { return false; }
    if let Some(q) = eq("search") { if !m["title"]["romaji"].as_str().unwrap_or("").to_lowercase().contains(&q.to_lowercase()) { return false; } }
    if let Some(g) = o.get("genre_in").and_then(|g| g.as_array()).filter(|g| !g.is_empty()) {
        let have: Vec<&str> = m["genres"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).collect();
        if !g.iter().all(|x| x.as_str().map(|s| have.contains(&s)).unwrap_or(false)) { return false; }
    }
    true
}

pub fn browse(o: &Value) -> Value {
    let page = o.get("page").and_then(|v| v.as_i64()).unwrap_or(1).max(1) as usize;
    let per = o.get("perPage").and_then(|v| v.as_i64()).unwrap_or(24).max(1) as usize;
    let sort = match o.get("sort") { Some(Value::Array(a)) => a.first().and_then(|v| v.as_str()).unwrap_or("TRENDING_DESC"), Some(Value::String(s)) => s.as_str(), _ => "TRENDING_DESC" };
    let mut all: Vec<&Value> = media().iter().filter(|m| matches(m, o)).collect();
    let num = |m: &Value, k: &str| m[k].as_i64().unwrap_or(0);
    match sort {
        "SCORE_DESC" => all.sort_by(|a, b| num(b, "averageScore").cmp(&num(a, "averageScore"))),
        "START_DATE_DESC" => all.sort_by(|a, b| num(b, "seasonYear").cmp(&num(a, "seasonYear")).then(num(b, "id").cmp(&num(a, "id")))),
        _ => all.sort_by(|a, b| num(b, "popularity").cmp(&num(a, "popularity"))),
    }
    let total = all.len();
    json!({ "items": all.into_iter().skip((page - 1) * per).take(per).cloned().collect::<Vec<_>>(), "hasNext": total > page * per })
}

pub fn details(id: i64) -> Value {
    let m = media().iter().find(|x| x["id"] == id).unwrap_or(&media()[0]).clone();
    let others: Vec<&Value> = media().iter().filter(|x| x["id"] != m["id"] && x["type"] == m["type"]).collect();
    let title = m["title"]["romaji"].as_str().unwrap_or("").to_string();
    let tags: Vec<Value> = ["Ensemble Cast", "Coming of Age", "Urban Fantasy", "Betrayal"].iter().enumerate().map(|(n, name)| json!({ "name": name, "rank": 80 - n as i64 * 12, "isMediaSpoiler": false })).collect();
    let eps: Vec<Value> = if m["type"] == "ANIME" { (0..m["episodes"].as_i64().unwrap_or(0)).map(|n| json!({ "title": format!("Episode {} - Chapter {}", n + 1, n + 1), "thumbnail": null })).collect() } else { vec![] };
    let rel: Vec<Value> = others.iter().take(3).enumerate().map(|(k, n)| json!({ "relationType": (["SEQUEL", "SIDE_STORY", "ADAPTATION"][k]), "node": { "id": n["id"], "type": n["type"], "format": n["format"], "title": n["title"], "coverImage": n["coverImage"] } })).collect();
    let chars: Vec<Value> = ["Aiko", "Ren", "Sora", "Mika", "Kaito", "Yuna"].iter().enumerate().map(|(k, n)| json!({ "role": if k < 2 { "MAIN" } else { "SUPPORTING" }, "node": { "id": k, "name": { "userPreferred": n }, "image": { "large": cover(n, k) } } })).collect();
    let recs: Vec<Value> = others.iter().skip(3).take(6).map(|n| json!({ "mediaRecommendation": n })).collect();
    let mut d = m.clone();
    let extra = json!({ "countryOfOrigin": "JP", "source": "ORIGINAL", "synonyms": [], "siteUrl": "", "trailer": null,
        "description": format!("{title} is demo data shown while AniList is unreachable.<br><br>Reconnect to the internet (or switch Demo mode off in Settings) to see real titles, covers and scores. Everything else (library, trackers, readers) works exactly the same."),
        "studios": { "nodes": [{ "name": "Demo Studio" }] }, "tags": tags, "streamingEpisodes": eps, "relations": { "edges": rel }, "characters": { "edges": chars }, "recommendations": { "nodes": recs } });
    for (k, v) in extra.as_object().unwrap() { d[k] = v.clone(); }
    d
}

pub fn schedule(from: i64, to: i64) -> Value {
    let mut out: Vec<Value> = vec![];
    for (i, m) in media().iter().filter(|m| m["type"] == "ANIME" && m["status"] == "RELEASING").enumerate() {
        let h = hash(m["title"]["romaji"].as_str().unwrap_or("")) as i64;
        let t = from - from.rem_euclid(86400) + (h % 7) * 86400 + (8 + (i as i64 * 3) % 14) * 3600 + (i as i64 * 17 % 60) * 60;
        if t > from && t < to { out.push(json!({ "airingAt": t, "episode": 1 + h % 8, "media": m })); }
    }
    out.sort_by_key(|e| e["airingAt"].as_i64().unwrap_or(0));
    Value::Array(out)
}

pub fn viewer() -> Value { json!({ "id": 1, "name": "DemoUser", "avatar": { "large": cover("DU", 3), "medium": cover("DU", 3) }, "bannerImage": null, "options": { "titleLanguage": "ROMAJI" } }) }

pub fn user_list(ty: &str) -> Vec<Value> {
    let statuses = ["CURRENT", "CURRENT", "CURRENT", "CURRENT", "PLANNING", "COMPLETED", "COMPLETED", "PAUSED", "DROPPED", "CURRENT"];
    media().iter().filter(|m| m["type"] == ty).enumerate().map(|(i, media)| {
        let total = media["episodes"].as_i64().or_else(|| media["chapters"].as_i64()).unwrap_or(12);
        let status = statuses[i % statuses.len()];
        let progress = match status { "COMPLETED" => total, "PLANNING" => 0, _ => ((total as f64 * (0.2 + ((i * 13) % 60) as f64 / 100.0)).floor() as i64).max(1) };
        let eps: Vec<Value> = if media["type"] == "ANIME" { (0..total).map(|n| json!({ "title": format!("Episode {} - {}", n + 1, ["Overture", "First Blood", "Purpose", "Departure", "Crossroads", "Reunion"][(n % 6) as usize]), "thumbnail": null })).collect() } else { vec![] };
        let mut m = media.clone();
        m["streamingEpisodes"] = Value::Array(eps);
        json!({ "id": 5000 + media["id"].as_i64().unwrap_or(0), "mediaId": media["id"], "status": status, "progress": progress, "score": if status == "COMPLETED" { 7 + (i as i64 % 3) } else { 0 }, "updatedAt": now_s() as i64 - i as i64 * 7200, "media": m })
    }).collect()
}
