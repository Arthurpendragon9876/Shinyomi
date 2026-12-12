//! AniList client (public queries + authenticated list/progress sync), mirroring DeepSync's AniListRepository.
use crate::store::Store;
use crate::util::{ApiError, Res};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;

const ENDPOINT: &str = "https://graphql.anilist.co";
const MIN: u64 = 60_000;
const CARD: &str = "id idMal type format status season seasonYear episodes chapters volumes duration averageScore popularity isAdult genres bannerImage countryOfOrigin synonyms
  coverImage { extraLarge large color } title { romaji english native userPreferred }
  nextAiringEpisode { episode airingAt timeUntilAiring } startDate { year }";
const ARG_TYPES: &[(&str, &str)] = &[
    ("type", "MediaType"), ("sort", "[MediaSort]"), ("status", "MediaStatus"), ("search", "String"), ("genre_in", "[String]"), ("genre_not_in", "[String]"),
    ("format", "MediaFormat"), ("format_not", "MediaFormat"), ("isAdult", "Boolean"), ("seasonYear", "Int"), ("season", "MediaSeason"), ("countryOfOrigin", "CountryCode"),
];

/// Which AniList query matches each mode (novels are MANGA with format NOVEL).
pub fn mode_filter(mode: &str) -> Value {
    match mode {
        "anime" => json!({ "type": "ANIME" }),
        "novel" => json!({ "type": "MANGA", "format": "NOVEL" }),
        _ => json!({ "type": "MANGA", "format_not": "NOVEL" }),
    }
}
pub fn extend(base: Value, more: &Value) -> Value {
    let mut m = base.as_object().cloned().unwrap_or_default();
    for (k, v) in more.as_object().into_iter().flatten() { m.insert(k.clone(), v.clone()); }
    Value::Object(m)
}

pub struct AniList { store: Arc<Store>, agent: ureq::Agent, endpoint: String }

impl AniList {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store, agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(12)).user_agent("ShinYomi").build(), endpoint: ENDPOINT.to_string() }
    }
    /// Point the client somewhere else (tests run a local mock server).
    pub fn with_endpoint(mut self, url: &str) -> Self { self.endpoint = url.to_string(); self }
    fn token(&self) -> String { self.store.setting_str(&["trackers", "anilist", "token"]) }

    pub fn request(&self, query: &str, variables: Value, auth: bool, ttl_ms: u64) -> Res<Value> {
        let key = (ttl_ms > 0).then(|| json!([query, variables]).to_string());
        if let Some(hit) = key.as_ref().and_then(|k| self.store.cache_get(k, false)) { return Ok(hit); }
        let mut req = self.agent.post(&self.endpoint).set("Content-Type", "application/json").set("Accept", "application/json");
        if auth {
            let t = self.token();
            if t.is_empty() { return Err(ApiError::coded("AUTH", "Not signed in to AniList")); }
            req = req.set("Authorization", &format!("Bearer {t}"));
        }
        let (status, resp) = match req.send_json(json!({ "query": query, "variables": variables })) {
            Ok(r) => (r.status(), r),
            Err(ureq::Error::Status(code, r)) => (code, r),
            Err(_) => {
                if let Some(stale) = key.as_ref().and_then(|k| self.store.cache_get(k, true)) { return Ok(stale); }
                return Err(ApiError::coded("OFFLINE", "Cannot reach AniList"));
            }
        };
        if status == 429 { return Err(ApiError::coded("RATE", "AniList rate limit reached, try again in a minute")); }
        let json: Value = resp.into_json().map_err(|_| ApiError::coded("BAD", "Unexpected response from AniList"))?;
        if let Some(first) = json.get("errors").and_then(|e| e.as_array()).and_then(|a| a.first()) {
            let msg = first.get("message").and_then(|m| m.as_str()).unwrap_or("AniList error").to_string();
            let auth_err = status == 401 || msg.to_lowercase().contains("invalid token");
            return Err(ApiError::coded(if auth_err { "AUTH" } else { "GRAPHQL" }, msg));
        }
        let data = json.get("data").cloned().unwrap_or(Value::Null);
        if let Some(k) = &key { self.store.cache_set(k, data.clone(), ttl_ms); }
        Ok(data)
    }

    /// A Page query containing only the filters that were actually given.
    pub fn browse(&self, opts: &Value) -> Res<Value> {
        let mut vars = Map::new();
        vars.insert("page".into(), json!(opts.get("page").and_then(|v| v.as_i64()).unwrap_or(1)));
        vars.insert("perPage".into(), json!(opts.get("perPage").and_then(|v| v.as_i64()).unwrap_or(24)));
        let (mut decl, mut args) = (vec!["$page: Int".to_string(), "$perPage: Int".to_string()], vec![]);
        for (k, ty) in ARG_TYPES {
            let Some(v) = opts.get(*k) else { continue };
            if v.is_null() || v.as_str() == Some("") || v.as_array().map(|a| a.is_empty()).unwrap_or(false) { continue; }
            decl.push(format!("${k}: {ty}"));
            args.push(format!("{k}: ${k}"));
            vars.insert((*k).into(), v.clone());
        }
        let q = format!("query ({}) {{ Page(page: $page, perPage: $perPage) {{ pageInfo {{ hasNextPage }} media({}) {{ {CARD} }} }} }}", decl.join(", "), args.join(", "));
        let d = self.request(&q, Value::Object(vars), false, 15 * MIN)?;
        Ok(json!({ "items": d["Page"]["media"], "hasNext": d["Page"]["pageInfo"]["hasNextPage"] }))
    }

    pub fn details(&self, id: i64) -> Res<Value> {
        let q = format!("query ($id: Int) {{ Media(id: $id) {{ {CARD} description(asHtml: false) countryOfOrigin source synonyms siteUrl trailer {{ id site }}
          studios(isMain: true) {{ nodes {{ name }} }} tags {{ name rank isMediaSpoiler }} streamingEpisodes {{ title thumbnail }}
          relations {{ edges {{ relationType node {{ id type format title {{ userPreferred }} coverImage {{ large }} }} }} }}
          characters(sort: [ROLE, FAVOURITES_DESC], perPage: 14) {{ edges {{ role node {{ id name {{ userPreferred }} image {{ large }} }} }} }}
          recommendations(sort: RATING_DESC, perPage: 12) {{ nodes {{ mediaRecommendation {{ {CARD} }} }} }} }} }}");
        Ok(self.request(&q, json!({ "id": id }), false, 60 * MIN)?["Media"].clone())
    }

    pub fn schedule(&self, from: i64, to: i64) -> Res<Value> {
        let mut out = vec![];
        for page in 1..=4 {
            let q = format!("query ($from: Int, $to: Int, $page: Int) {{ Page(page: $page, perPage: 50) {{ pageInfo {{ hasNextPage }}
          airingSchedules(airingAt_greater: $from, airingAt_lesser: $to, sort: TIME) {{ airingAt episode media {{ {CARD} }} }} }} }}");
            let d = self.request(&q, json!({ "from": from, "to": to, "page": page }), false, 30 * MIN)?;
            out.extend(d["Page"]["airingSchedules"].as_array().cloned().unwrap_or_default());
            if d["Page"]["pageInfo"]["hasNextPage"].as_bool() != Some(true) { break; }
        }
        Ok(Value::Array(out))
    }

    pub fn viewer(&self) -> Res<Value> {
        Ok(self.request("query { Viewer { id name avatar { large medium } bannerImage options { titleLanguage displayAdultContent } } }", json!({}), true, 0)?["Viewer"].clone())
    }

    pub fn user_list(&self, user_id: i64, ty: &str) -> Res<Vec<Value>> {
        let q = format!("query ($userId: Int, $type: MediaType) {{ MediaListCollection(userId: $userId, type: $type) {{ lists {{ name status entries {{
        id mediaId status progress score(format: POINT_10_DECIMAL) updatedAt media {{ {CARD} streamingEpisodes {{ title thumbnail }} }} }} }} }} }}");
        let d = self.request(&q, json!({ "userId": user_id, "type": ty }), true, 2 * MIN)?;
        let mut seen = std::collections::HashSet::new();
        let mut entries = vec![];
        for l in d["MediaListCollection"]["lists"].as_array().into_iter().flatten() {
            for e in l["entries"].as_array().into_iter().flatten() { if seen.insert(e["id"].to_string()) { entries.push(e.clone()); } }
        }
        Ok(entries)
    }

    pub fn entry_for(&self, media_id: i64) -> Res<Value> {
        let d = self.request("query ($id: Int) { Media(id: $id) { mediaListEntry { id status progress score(format: POINT_10_DECIMAL) } } }", json!({ "id": media_id }), true, 0)?;
        Ok(d["Media"]["mediaListEntry"].clone())
    }

    pub fn save_entry(&self, media_id: i64, status: Option<&str>, progress: Option<f64>, score: Option<f64>) -> Res<Value> {
        let mut vars = Map::new();
        vars.insert("mediaId".into(), json!(media_id));
        let (mut decl, mut args) = (vec!["$mediaId: Int".to_string()], vec!["mediaId: $mediaId".to_string()]);
        if let Some(s) = status.filter(|s| !s.is_empty()) { decl.push("$status: MediaListStatus".into()); args.push("status: $status".into()); vars.insert("status".into(), json!(s)); }
        if let Some(p) = progress { decl.push("$progress: Int".into()); args.push("progress: $progress".into()); vars.insert("progress".into(), json!(p.floor().max(0.0) as i64)); }
        if let Some(s) = score { decl.push("$scoreRaw: Int".into()); args.push("scoreRaw: $scoreRaw".into()); vars.insert("scoreRaw".into(), json!((s * 10.0).round() as i64)); }
        let q = format!("mutation ({}) {{ SaveMediaListEntry({}) {{ id status progress score(format: POINT_10_DECIMAL) }} }}", decl.join(", "), args.join(", "));
        let d = self.request(&q, Value::Object(vars), true, 0)?;
        self.store.cache_clear(); // list queries must not serve pre-change data
        Ok(d["SaveMediaListEntry"].clone())
    }

    pub fn delete_entry(&self, id: i64) -> Res<Value> {
        let d = self.request("mutation ($id: Int) { DeleteMediaListEntry(id: $id) { deleted } }", json!({ "id": id }), true, 0)?;
        self.store.cache_clear();
        Ok(d["DeleteMediaListEntry"]["deleted"].clone())
    }

    /// Best AniList match for a local title: Dice coefficient over bigrams of normalised names (>= 0.55).
    pub fn match_title(&self, title: &str, mode: &str) -> Res<Option<Value>> {
        let found = self.browse(&extend(mode_filter(mode), &json!({ "search": title, "sort": "SEARCH_MATCH", "perPage": 5 })))?;
        let mut best: Option<(Value, f64)> = None;
        for m in found["items"].as_array().into_iter().flatten() {
            let score = ["romaji", "english", "native", "userPreferred"].iter().filter_map(|k| m["title"][*k].as_str()).map(|n| similarity(title, n)).fold(0.0_f64, f64::max);
            if best.as_ref().map(|b| score > b.1).unwrap_or(true) { best = Some((m.clone(), score)); }
        }
        Ok(best.filter(|b| b.1 >= 0.55).map(|(media, score)| json!({ "media": media, "score": score })))
    }
}

pub fn similarity(a: &str, b: &str) -> f64 {
    fn n(s: &str) -> Vec<char> {
        let (mut out, mut gap) = (String::new(), false);
        for c in s.to_lowercase().chars() {
            if c.is_alphanumeric() { out.push(c); gap = false; } else if !gap { out.push(' '); gap = true; }
        }
        out.trim().chars().collect()
    }
    let (a, b) = (n(a), n(b));
    if a.is_empty() || b.is_empty() { return 0.0; }
    if a == b { return 1.0; }
    let grams = |s: &[char]| { let mut m: std::collections::HashMap<(char, char), usize> = Default::default(); for w in s.windows(2) { *m.entry((w[0], w[1])).or_default() += 1; } m };
    let (ga, gb) = (grams(&a), grams(&b));
    let inter: usize = ga.iter().map(|(g, c)| (*c).min(*gb.get(g).unwrap_or(&0))).sum();
    let dice = 2.0 * inter as f64 / ((a.len().saturating_sub(1) + b.len().saturating_sub(1)).max(1) as f64);
    let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
    let (ls, ss): (String, String) = (long.iter().collect(), short.iter().collect());
    let prefix = if short.len() >= 4 && ls.starts_with(&format!("{ss} ")) { 0.6 + 0.4 * (short.len() as f64 / long.len() as f64) } else { 0.0 };
    dice.max(prefix)
}
