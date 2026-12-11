//! Order-independent merge of one section (the same rules as Yugen's ReplicaMerger). Per key the highest version `v` wins;
//! ties resolve the same way on every device (a deletion first, then the larger content), so devices converge.
//! A device joining the cloud for the first time adopts the remote side of version-0 ties (state that predates change
//! tracking) instead of pushing its own defaults.
use super::canonical::{cmp_js, stable};
use serde_json::{json, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

/// What one other device published for a section: records `{ key, v, data }` and deletions `{ key, v }`.
pub struct Remote { pub records: Vec<Value>, pub tombstones: Vec<Value> }
/// What has to be written locally. A delete with `onlyMark` just records the tombstone (there was nothing to remove).
pub struct Merged { pub upserts: Vec<Value>, pub deletes: Vec<Value> }

#[derive(Default)]
struct Ordered { order: Vec<String>, map: HashMap<String, Value> }
impl Ordered {
    fn set(&mut self, k: &str, v: Value) { if self.map.insert(k.to_string(), v).is_none() { self.order.push(k.to_string()); } }
    fn get(&self, k: &str) -> Option<&Value> { self.map.get(k) }
}

fn key_of(r: &Value) -> String { stable(&r["key"]) }
fn version(r: &Value) -> f64 { r["v"].as_f64().unwrap_or(0.0) }
fn dead(r: &Value) -> bool { r["dead"] == json!(true) }
fn mark_dead(t: &Value) -> Value { let mut o = t.as_object().cloned().unwrap_or_default(); o.insert("dead".into(), json!(true)); Value::Object(o) }

fn beats(c: &Value, cur: &Value, adopt_unknown: bool) -> bool {
    let (vc, vu) = (version(c), version(cur));
    if vc != vu { return vc > vu; }
    let (sc, su) = (stable(c), stable(cur));
    if sc == su { return false; }
    if adopt_unknown && vc == 0.0 { return true; }
    if dead(c) != dead(cur) { return dead(c); }
    cmp_js(&sc, &su) == Ordering::Greater
}

pub fn merge(local: &[Value], local_tombs: &[Value], remotes: &[Remote], is_joining: bool) -> Merged {
    let mut local_by_key = Ordered::default();
    for t in local_tombs { local_by_key.set(&key_of(t), mark_dead(t)); }
    for r in local { local_by_key.set(&key_of(r), r.clone()); }
    let mut best = Ordered { order: local_by_key.order.clone(), map: local_by_key.map.clone() };
    let mut untouched: HashSet<String> = local_by_key.order.iter().cloned().collect(); // keys whose winner is still the local record
    let mut offer = |c: Value, best: &mut Ordered| {
        let k = key_of(&c);
        match best.get(&k) {
            None => best.set(&k, c),
            Some(cur) => if beats(&c, cur, is_joining && untouched.contains(&k)) { untouched.remove(&k); best.set(&k, c); },
        }
    };
    for r in remotes {
        for t in &r.tombstones { offer(mark_dead(t), &mut best); }
        for rec in &r.records { offer(rec.clone(), &mut best); }
    }
    let (mut upserts, mut deletes) = (vec![], vec![]);
    for k in &best.order {
        let w = &best.map[k];
        let cur = local_by_key.get(k);
        if let Some(c) = cur { if untouched.contains(k) || stable(w) == stable(c) { continue; } }
        if dead(w) {
            match cur {
                Some(c) if !dead(c) => deletes.push(json!({ "key": w["key"], "v": w["v"] })),
                None => deletes.push(json!({ "key": w["key"], "v": w["v"], "onlyMark": true })),
                _ => {}
            }
        } else { upserts.push(w.clone()); }
    }
    Merged { upserts, deletes }
}
