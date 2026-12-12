//! Password hashing (PBKDF2-HMAC-SHA256), login sessions and brute-force throttling.
use ring::pbkdf2;
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const ITERATIONS: u32 = 600_000;
const SESSION_DAYS: u64 = 30;
pub const COOKIE: &str = "shinyomi_session";

pub fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}
pub fn random_hex(n: usize) -> String { let mut b = vec![0u8; n]; SystemRandom::new().fill(&mut b).expect("system RNG"); hex(&b) }
pub fn same(a: &str, b: &str) -> bool { ring::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok() }

pub fn hash_password(pw: &str) -> String {
    let mut salt = [0u8; 16];
    SystemRandom::new().fill(&mut salt).expect("system RNG");
    let mut out = [0u8; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, NonZeroU32::new(ITERATIONS).unwrap(), &salt, pw.as_bytes(), &mut out);
    format!("pbkdf2-sha256${ITERATIONS}${}${}", hex(&salt), hex(&out))
}

pub fn verify_password(stored: &str, pw: &str) -> bool {
    let p: Vec<&str> = stored.split('$').collect();
    if p.len() != 4 || p[0] != "pbkdf2-sha256" { return false; }
    let (Ok(it), Some(salt), Some(hash)) = (p[1].parse::<u32>(), unhex(p[2]), unhex(p[3])) else { return false };
    let Some(it) = NonZeroU32::new(it) else { return false };
    pbkdf2::verify(pbkdf2::PBKDF2_HMAC_SHA256, it, &salt, pw.as_bytes(), &hash).is_ok()
}

#[derive(Default)]
pub struct Auth {
    sessions: Mutex<HashMap<String, (String, Instant)>>, // session token -> (csrf token, expiry)
    fails: Mutex<HashMap<String, (u32, Instant)>>,       // client ip -> (consecutive failures, last failure)
}

impl Auth {
    /// Seconds the client still has to wait before another attempt, if it is locked out.
    pub fn locked(&self, ip: &str) -> Option<u64> {
        let f = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        let (n, last) = *f.get(ip)?;
        if n < 5 { return None; }
        let wait = Duration::from_secs((15u64 << (n - 5).min(6)).min(900));
        wait.checked_sub(last.elapsed()).map(|d| d.as_secs() + 1)
    }
    pub fn record(&self, ip: &str, ok: bool) {
        let mut f = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        if ok { f.remove(ip); } else { let e = f.entry(ip.to_string()).or_insert((0, Instant::now())); e.0 += 1; e.1 = Instant::now(); }
    }
    /// New login: returns (session token for the cookie, csrf token for the page).
    pub fn create(&self) -> (String, String) {
        let (s, c) = (random_hex(32), random_hex(24));
        let mut m = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        m.retain(|_, v| v.1 > now);
        m.insert(s.clone(), (c.clone(), now + Duration::from_secs(SESSION_DAYS * 86400)));
        (s, c)
    }
    pub fn lookup(&self, session: &str) -> Option<String> {
        let m = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        m.get(session).filter(|v| v.1 > Instant::now()).map(|v| v.0.clone())
    }
    pub fn destroy(&self, session: &str) { self.sessions.lock().unwrap_or_else(|e| e.into_inner()).remove(session); }
    pub fn clear(&self) { self.sessions.lock().unwrap_or_else(|e| e.into_inner()).clear(); }
}

pub fn cookie_value(header: &str, name: &str) -> Option<String> {
    header.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn hash_roundtrip() { let h = hash_password("correct horse"); assert!(verify_password(&h, "correct horse")); assert!(!verify_password(&h, "wrong")); assert!(!verify_password("junk", "x")); }
    #[test] fn lockout_after_five_failures() {
        let a = Auth::default();
        for _ in 0..4 { a.record("1.2.3.4", false); }
        assert!(a.locked("1.2.3.4").is_none());
        a.record("1.2.3.4", false);
        assert!(a.locked("1.2.3.4").is_some());
        a.record("1.2.3.4", true);
        assert!(a.locked("1.2.3.4").is_none());
    }
    #[test] fn sessions() { let a = Auth::default(); let (s, c) = a.create(); assert_eq!(a.lookup(&s), Some(c)); a.destroy(&s); assert!(a.lookup(&s).is_none()); }
    #[test] fn cookies() { assert_eq!(cookie_value("a=1; shinyomi_session=abc; b=2", COOKIE).as_deref(), Some("abc")); }
}
