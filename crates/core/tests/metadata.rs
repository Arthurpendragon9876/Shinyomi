mod common;
use common::mock;
use serde_json::{json, Value};
use shinyomi_core::metadata::{best_match, from_mal, from_mangabaka, profile_of, ListOpts, Metadata};
use shinyomi_core::store::Store;

fn mal_node(o: Value) -> Value {
    let mut n = json!({ "id": 1, "title": "Frieren", "media_type": "tv", "mean": 9.3, "nsfw": "white", "genres": [{ "name": "Fantasy" }], "main_picture": { "large": "https://x/c.jpg" },
        "alternative_titles": { "en": "Frieren: Beyond Journey’s End", "ja": "葬送のフリーレン", "synonyms": ["Sousou no Frieren"] }, "start_date": "2023-09-29", "status": "currently_airing", "num_episodes": 28 });
    for (k, v) in o.as_object().unwrap() { n[k] = v.clone(); }
    n
}
fn store(hide: bool) -> (tempfile::TempDir, std::sync::Arc<Store>) { let d = tempfile::tempdir().unwrap(); let st = Store::open(d.path()); st.lock().patch_settings(&json!({ "hideAdult": hide }), false); (d, st) }
fn ids(v: &[Value]) -> Vec<String> { v.iter().map(|m| m["id"].as_str().unwrap().to_string()).collect() }
fn opts<'a>(p: &'a str, k: &'a str, m: &'a str) -> ListOpts<'a> { ListOpts { provider: p, kind: k, mode: m, limit: 10, search: None } }
fn names(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

#[test]
fn mal_titles_are_shaped_like_anilist_ones() {
    let m = from_mal(&mal_node(json!({})), "anime");
    assert_eq!(m["id"], "meta-mal-1"); assert_eq!(m["type"], "ANIME"); assert_eq!(m["format"], "TV"); assert_eq!(m["status"], "RELEASING");
    assert_eq!(m["averageScore"], 93); assert_eq!(m["seasonYear"], 2023); assert_eq!(m["episodes"], 28); assert_eq!(m["title"]["english"], "Frieren: Beyond Journey’s End");
    assert!(m["synonyms"].as_array().unwrap().contains(&json!("Sousou no Frieren")));
    let n = from_mal(&mal_node(json!({ "id": 5, "media_type": "light_novel", "num_chapters": 12 })), "novel");
    assert_eq!((n["format"].clone(), n["type"].clone(), n["chapters"].clone()), (json!("NOVEL"), json!("MANGA"), json!(12)));
}

#[test]
fn mal_lists_endpoint_header_adult_and_novel_split() {
    let body = json!({ "data": [{ "node": mal_node(json!({ "id": 1, "media_type": "manga" })) }, { "node": mal_node(json!({ "id": 2, "media_type": "light_novel" })) }, { "node": mal_node(json!({ "id": 3, "media_type": "manga", "nsfw": "black" })) }] });
    let srv = mock(vec![("/manga/ranking", body.clone())]);
    let (_d, st) = store(true);
    let api = Metadata::new(st).with_bases(&srv.base, &srv.base);
    assert_eq!(ids(&api.list(&opts("mal", "TRENDING", "manga")).unwrap()), ["meta-mal-1"]);
    let r = &srv.requests()[0];
    assert!(r.url.contains("ranking_type=favorite") && r.url.contains("nsfw=false")); assert!(r.header("X-MAL-CLIENT-ID").is_some());
    let srv2 = mock(vec![("/manga/ranking", body)]);
    let (_d2, st2) = store(false);
    assert_eq!(ids(&Metadata::new(st2).with_bases(&srv2.base, &srv2.base).list(&opts("mal", "POPULAR", "novel")).unwrap()), ["meta-mal-2"]);
    assert!(api.list(&opts("mal", "RECENT", "manga")).unwrap().is_empty());
}

#[test]
fn mangabaka_list_search_and_by_id() {
    let series = json!([{ "id": 7, "title": "Solo Leveling", "type": "manhwa", "rating": 85, "cover": { "x250": { "x1": "https://mb/c.png" } }, "genres": ["Action"], "content_rating": "safe", "year": 2018 }, { "id": 8, "title": "Adult", "content_rating": "erotica" }]);
    let srv = mock(vec![("/series/search", json!({ "data": series })), ("/series/7", json!({ "data": { "id": 7, "title": "Solo Leveling", "final_chapter": "179", "status": "Completed" } }))]);
    let (_d, st) = store(true);
    let mb = Metadata::new(st).with_bases(&srv.base, &srv.base);
    let rows = mb.list(&opts("mangabaka", "POPULAR", "manga")).unwrap();
    assert_eq!(ids(&rows), ["meta-mangabaka-7"]); assert_eq!(rows[0]["averageScore"], 85);
    assert!(srv.requests()[0].url.contains("sort_by=popularity_desc") && srv.requests()[0].url.contains("type_not=novel"));
    assert!(mb.list(&opts("mangabaka", "POPULAR", "anime")).unwrap().is_empty());
    assert!(!Metadata::supports("mangabaka", "anime") && Metadata::supports("mal", "anime"));
    assert_eq!(from_mangabaka(&series[0], "manga")["meta"]["country"], "KR");
    let one = mb.by_id("mangabaka", "7", "manga").unwrap();
    assert_eq!((one["chapters"].clone(), one["status"].clone()), (json!(179), json!("FINISHED")));
    assert!(mb.by_id("mal", "9", "anime").unwrap_err().is("HTTP"));
}

#[test]
fn matcher_same_name_is_not_enough() {
    let cand = |id: i64, romaji: &str, o: Value| { let mut m = json!({ "id": id, "title": { "romaji": romaji }, "synonyms": [], "genres": [], "tags": [] }); for (k, v) in o.as_object().unwrap() { m[k] = v.clone(); } m };
    let love = cand(1, "Love Quest", json!({ "genres": ["Boys' Love"], "countryOfOrigin": "JP" }));
    let kr = cand(2, "Love Quest", json!({ "genres": ["Romance"], "countryOfOrigin": "KR" }));
    let pick = |n: &[&str], t: &[&str], pool: &[Value]| best_match(&profile_of(&names(n), &names(t), ""), pool);
    assert_eq!(pick(&["Love Quest"], &["Manhwa", "Romance"], &[love.clone(), kr.clone()]).unwrap()["id"], 2);
    assert_eq!(pick(&["Love Quest"], &["Boys' Love"], &[kr.clone(), love.clone()]).unwrap()["id"], 1);
    assert!(pick(&["Totally Different Thing"], &[], &[love, kr]).is_none());
    let syn = cand(3, "Sousou no Frieren", json!({ "synonyms": ["Frieren: Beyond Journey’s End"] }));
    assert_eq!(pick(&["Frieren: Beyond Journey’s End"], &[], &[syn]).unwrap()["id"], 3);
}
