//! Minimal protobuf reader for the "index.pb" extension repo format (Keiyoushi and compatible repos).
use serde_json::{json, Value};
use std::collections::HashMap;

enum F { Int(u64), Bytes(Vec<u8>) }

fn varint(buf: &[u8], mut pos: usize) -> Option<(u64, usize)> {
    let (mut result, mut shift) = (0u64, 0u32);
    while pos < buf.len() {
        let b = buf[pos]; pos += 1;
        if shift < 64 { result |= u64::from(b & 0x7f) << shift; }
        if b & 0x80 == 0 { return Some((result, pos)); }
        shift += 7;
        if shift > 70 { break; }
    }
    None
}

fn parse(buf: &[u8]) -> HashMap<u64, Vec<F>> {
    let mut map: HashMap<u64, Vec<F>> = HashMap::new();
    let mut pos = 0;
    while pos < buf.len() {
        let Some((key, p)) = varint(buf, pos) else { break };
        pos = p;
        let (wire, field) = (key & 7, key >> 3);
        match wire {
            0 => { let Some((v, p)) = varint(buf, pos) else { break }; pos = p; map.entry(field).or_default().push(F::Int(v)); }
            1 => pos += 8,
            5 => pos += 4,
            2 => {
                let Some((len, p)) = varint(buf, pos) else { break };
                let n = len as usize;
                if p + n > buf.len() { break; }
                map.entry(field).or_default().push(F::Bytes(buf[p..p + n].to_vec()));
                pos = p + n;
            }
            _ => break,
        }
    }
    map
}
fn bytes(m: &HashMap<u64, Vec<F>>, f: u64) -> Option<&Vec<u8>> { match m.get(&f)?.first()? { F::Bytes(b) => Some(b), _ => None } }
fn string(m: &HashMap<u64, Vec<F>>, f: u64) -> String { bytes(m, f).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default() }
fn int(m: &HashMap<u64, Vec<F>>, f: u64) -> u64 { match m.get(&f).and_then(|v| v.first()) { Some(F::Int(i)) => *i, _ => 0 } }

fn extensions(list: &[&Vec<u8>]) -> Vec<Value> {
    list.iter().map(|b| {
        let m = parse(b);
        let res = bytes(&m, 3).map(|r| parse(r)).unwrap_or_default();
        let sources: Vec<Value> = m.get(&8).into_iter().flatten().filter_map(|f| if let F::Bytes(sb) = f { Some(sb) } else { None }).map(|sb| {
            let s = parse(sb);
            json!({ "id": int(&s, 1).to_string(), "name": string(&s, 2), "lang": string(&s, 3), "baseUrl": string(&s, 4) })
        }).collect();
        let apk_url = string(&res, 1);
        let apk = if apk_url.contains('/') { apk_url.rsplit('/').next().unwrap_or("").to_string() } else { apk_url.clone() };
        let lang = sources.first().and_then(|s| s["lang"].as_str()).filter(|l| !l.is_empty()).unwrap_or("en").to_string();
        json!({ "name": string(&m, 1), "pkg": string(&m, 2), "apk": apk, "apkUrl": apk_url, "iconUrl": string(&res, 2), "lang": lang,
                "code": int(&m, 5), "version": string(&m, 6), "nsfw": if int(&m, 7) >= 2 { 1 } else { 0 }, "sources": sources })
    }).collect()
}

pub fn decode_index(buf: &[u8]) -> Vec<Value> {
    let root = parse(buf);
    if let Some(inner) = bytes(&root, 101) {
        let m = parse(inner);
        let list: Vec<&Vec<u8>> = m.get(&1).into_iter().flatten().filter_map(|f| if let F::Bytes(b) = f { Some(b) } else { None }).collect();
        return extensions(&list);
    }
    let list: Vec<&Vec<u8>> = root.get(&1).into_iter().flatten().filter_map(|f| if let F::Bytes(b) = f { Some(b) } else { None }).collect();
    if list.first().map(|b| parse(b).contains_key(&2)).unwrap_or(false) { return extensions(&list); }
    vec![]
}
