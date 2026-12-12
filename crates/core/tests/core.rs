use shinyomi_core::anilist::similarity;
use shinyomi_core::scanner::{parse_chapter, parse_episode};
use shinyomi_core::util::{b64, natural_cmp, unb64, deep_merge};
use serde_json::json;

#[test]
fn episode_and_chapter_parsing() {
    assert_eq!(parse_episode("/x/[Grp] Tougen Anki - 07 (1080p) [AB12].mkv"), ("Tougen Anki".into(), Some(7)));
    assert_eq!(parse_episode("/x/Show.Name.S01E05.720p.mp4"), ("Show Name".into(), Some(5)));
    assert_eq!(parse_episode("/x/Another Show EP12.mkv"), ("Another Show".into(), Some(12)));
    assert_eq!(parse_episode("/x/Movie Title.mkv").1, None);
    assert_eq!(parse_chapter("Hollow Crown - Chapter 012.cbz", 1.0), 12.0);
    assert_eq!(parse_chapter("c045.5.cbz", 1.0), 45.5);
}

#[test]
fn title_similarity() {
    assert_eq!(similarity("One Piece", "one piece"), 1.0);
    assert!(similarity("Tougen Anki", "Tougen Anki: Nikko Kegon Falls Arc") > 0.55);
    assert!(similarity("Tougen Anki", "Completely Different") < 0.4);
}

#[test]
fn natural_order_and_base64() {
    let mut v = vec!["10.png", "2.png", "1.png"];
    v.sort_by(|a, b| natural_cmp(a, b));
    assert_eq!(v, ["1.png", "2.png", "10.png"]);
    assert_eq!(unb64(&b64("/tmp/ünï/a b.mkv")), "/tmp/ünï/a b.mkv");
}

#[test]
fn settings_merge_replaces_arrays_merges_objects() {
    let m = deep_merge(&json!({ "a": { "x": 1, "y": 2 }, "l": [1, 2] }), &json!({ "a": { "y": 3 }, "l": [9] }));
    assert_eq!(m, json!({ "a": { "x": 1, "y": 3 }, "l": [9] }));
}
