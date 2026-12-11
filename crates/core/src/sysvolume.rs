//! System volume for the player's volume keys: PipeWire (wpctl), then PulseAudio (pactl), then ALSA (amixer).
use regex::Regex;
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let mut child = Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => { if !st.success() { return None; } let mut o = String::new(); child.stdout.take()?.read_to_string(&mut o).ok()?; return Some(o); }
            Ok(None) if start.elapsed() < Duration::from_millis(2500) => std::thread::sleep(Duration::from_millis(15)),
            _ => { let _ = child.kill(); let _ = child.wait(); return None; }
        }
    }
}
fn clamp(n: f64) -> i64 { n.round().clamp(0.0, 100.0) as i64 }
fn first_num(re: &str, s: &str) -> Option<f64> { Regex::new(re).ok()?.captures(s)?[1].parse().ok() }

#[derive(Clone, Copy, PartialEq)]
enum Backend { Wpctl, Pactl, Amixer }
const ALL: [Backend; 3] = [Backend::Wpctl, Backend::Pactl, Backend::Amixer];

impl Backend {
    fn name(self) -> &'static str { match self { Backend::Wpctl => "wpctl", Backend::Pactl => "pactl", Backend::Amixer => "amixer" } }
    fn get(self) -> Option<(i64, bool)> {
        match self {
            Backend::Wpctl => { let o = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?; Some((clamp(first_num(r"Volume:\s*([\d.]+)", &o)? * 100.0), o.contains("MUTED"))) }
            Backend::Pactl => {
                let v = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
                let m = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
                Some((clamp(first_num(r"(\d+)%", &v)?), m.to_lowercase().contains("yes")))
            }
            Backend::Amixer => { let o = run("amixer", &["sget", "Master"])?; Some((clamp(first_num(r"\[(\d+)%\]", &o)?), o.contains("[off]"))) }
        }
    }
    fn set(self, p: i64, unmute: bool) -> bool {
        match self {
            Backend::Wpctl => { let ok = run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", p as f64 / 100.0)]).is_some(); if ok && unmute { run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]); } ok }
            Backend::Pactl => { let ok = run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{p}%")]).is_some(); if ok && unmute { run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]); } ok }
            Backend::Amixer => { let pct = format!("{p}%"); let mut a = vec!["sset", "Master", pct.as_str()]; if unmute { a.push("unmute"); } run("amixer", &a).is_some() }
        }
    }
}
static WORKING: Mutex<Option<Backend>> = Mutex::new(None);

/// Moves the system volume by `delta` points (clamped 0-100). Raising it also unmutes.
pub fn change(delta: f64) -> Value {
    let d = delta.round().clamp(-50.0, 50.0) as i64;
    let first = *WORKING.lock().unwrap_or_else(|p| p.into_inner());
    let mut order: Vec<Backend> = first.into_iter().collect();
    order.extend(ALL.iter().copied().filter(|b| Some(*b) != first));
    for b in order {
        let Some((cur, muted)) = b.get() else { continue };
        let percent = clamp((cur + d) as f64);
        if !b.set(percent, d > 0 && muted) { continue; }
        *WORKING.lock().unwrap_or_else(|p| p.into_inner()) = Some(b);
        return json!({ "percent": percent, "backend": b.name() });
    }
    *WORKING.lock().unwrap_or_else(|p| p.into_inner()) = None;
    json!({ "error": "Could not reach the system mixer. Install wpctl (PipeWire), pactl (PulseAudio) or amixer (ALSA)." })
}
