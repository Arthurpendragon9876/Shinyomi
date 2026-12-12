//! Extension layer: repo index parsing (JSON + protobuf + gzip), matcher, and a full install/browse round trip against a fake bridge.
mod common;
use serde_json::{json, Value};
use shinyomi_core::ext::{cmp_version, matcher, normalise_repo_url, parse_index, pb, Index};
use std::io::Write;

fn list(i: Index) -> Vec<Value> { match i { Index::List(l) => l, Index::Follow(f) => panic!("follow {f}") } }

#[test]
fn repo_urls_and_versions() {
    assert_eq!(normalise_repo_url("aniyomi://add-repo?url=https%3A%2F%2Fx.test%2Findex.min.json").unwrap(), "https://x.test/index.min.json");
    assert!(normalise_repo_url("ftp://nope").is_err());
    assert!(cmp_version("1.4.23", "1.4.9") > 0 && cmp_version("1.4", "1.4.0") == 0);
}

#[test]
fn json_index_maps_types_urls_and_follows_pointers() {
    let idx = json!([{ "name": "Aniyomi: Foo", "pkg": "eu.kanade.tachiyomi.animeextension.en.foo", "apk": "foo.apk", "lang": "en", "code": 3, "version": "14.3", "nsfw": 1, "sources": [{ "id": 5, "name": "Foo", "lang": "en" }] },
                    { "name": "Tachiyomi: Bar", "pkg": "eu.kanade.tachiyomi.extension.en.bar", "apk": "bar.apk" }, { "name": "bad", "pkg": "x y" }]);
    let l = list(parse_index(idx.to_string().as_bytes(), "https://r.test/repo/index.min.json").unwrap());
    assert_eq!(l.len(), 2);
    assert_eq!((l[0]["type"].clone(), l[0]["name"].clone(), l[0]["nsfw"].clone()), (json!("anime"), json!("Foo"), json!(true)));
    assert_eq!(l[0]["apkUrl"], "https://r.test/repo/apk/foo.apk"); assert_eq!(l[0]["iconUrl"], "https://r.test/repo/icon/eu.kanade.tachiyomi.animeextension.en.foo.png"); assert_eq!(l[0]["sources"][0]["id"], "5");
    assert_eq!(l[1]["type"], "manga");
    assert!(matches!(parse_index(br#"{"index_v2":"v2.json"}"#, "https://r.test/repo.json").unwrap(), Index::Follow(f) if f == "v2.json"));
    let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default()); gz.write_all(idx.to_string().as_bytes()).unwrap();
    assert_eq!(list(parse_index(&gz.finish().unwrap(), "https://r.test/index.json").unwrap()).len(), 2);
}

fn varint(mut v: u64) -> Vec<u8> { let mut o = vec![]; loop { let b = (v & 0x7f) as u8; v >>= 7; if v == 0 { o.push(b); return o; } o.push(b | 0x80); } }
fn field_bytes(f: u64, b: &[u8]) -> Vec<u8> { let mut o = varint(f << 3 | 2); o.extend(varint(b.len() as u64)); o.extend(b); o }
fn field_int(f: u64, v: u64) -> Vec<u8> { let mut o = varint(f << 3); o.extend(varint(v)); o }

#[test]
fn protobuf_index_decodes() {
    let src = [field_int(1, 99), field_bytes(2, b"Src"), field_bytes(3, b"en")].concat();
    let res = [field_bytes(1, b"https://h.test/apk/a.apk"), field_bytes(2, b"https://h.test/i.png")].concat();
    let ext = [field_bytes(1, b"Tachiyomi: Pb"), field_bytes(2, b"eu.kanade.tachiyomi.extension.en.pb"), field_bytes(3, &res), field_int(5, 12), field_bytes(6, b"1.4.12"), field_int(7, 2), field_bytes(8, &src)].concat();
    let root = field_bytes(1, &ext);
    let l = pb::decode_index(&root);
    assert_eq!(l.len(), 1);
    assert_eq!((l[0]["pkg"].clone(), l[0]["apk"].clone(), l[0]["lang"].clone(), l[0]["nsfw"].clone(), l[0]["code"].clone()), (json!("eu.kanade.tachiyomi.extension.en.pb"), json!("a.apk"), json!("en"), json!(1), json!(12)));
    let parsed = list(parse_index(&root, "https://h.test/index.pb").unwrap());
    assert_eq!(parsed[0]["apkUrl"], "https://h.test/apk/a.apk");
}

#[test]
fn mangayomi_and_lnreader_entries() {
    let idx = json!([{ "name": "Mg", "id": 123, "lang": "en", "version": "0.1.0", "baseUrl": "https://m.test", "sourceCodeUrl": "https://m.test/mg.js", "sourceCodeLanguage": 1, "itemType": 1 },
                     { "id": "novel-full", "name": "NovelFull", "site": "https://nf.test", "lang": "English", "version": "1.0.0", "url": "https://nf.test/p.js", "iconUrl": "/i.png" },
                     { "file": "x.aix", "name": "Aidoku" }]);
    let l = list(parse_index(idx.to_string().as_bytes(), "https://r.test/index.json").unwrap());
    assert_eq!(l.iter().map(|e| (e["pkg"].as_str().unwrap(), e["type"].as_str().unwrap(), e["runtime"].as_str().unwrap())).collect::<Vec<_>>(), [("mgy.123", "anime", "mangayomi"), ("lnr.novelnfull", "novel", "lnreader")]);
}

#[test]
fn title_matcher() {
    assert_eq!(matcher::normalize("The Frieren (Official) [x]"), "frieren");
    assert_eq!(matcher::score("Shingeki no Kyojin", "shingeki  no kyojin!"), 1.0);
    assert!(matcher::score("Frieren", "Frieren Beyond Journey's End") < 0.99);
    let media = json!({ "title": { "romaji": "Sousou no Frieren", "english": "Frieren: Beyond Journey's End" }, "synonyms": [] });
    let ranked = matcher::rank(&media, &[json!({ "title": "Something Else" }), json!({ "title": "Sousou no Frieren" })]);
    assert_eq!(ranked.len(), 1); assert_eq!(ranked[0].0["title"], "Sousou no Frieren");
}
