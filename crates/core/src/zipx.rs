//! Random-access ZIP reading (cbz, epub, Android backups) with a small LRU of open archives.
use crate::util::{ApiError, Res};
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};
use std::sync::{Arc, Mutex, OnceLock};

pub trait Rs: Read + Seek + Send {}
impl<T: Read + Seek + Send> Rs for T {}

pub struct Zip { ar: Mutex<zip::ZipArchive<Box<dyn Rs>>>, names: HashMap<String, usize>, order: Vec<String>, label: String }

impl Zip {
    fn index(label: &str, r: Box<dyn Rs>) -> Res<Zip> {
        let mut ar = zip::ZipArchive::new(r).map_err(|_| ApiError::new(format!("Not a zip archive: {label}")))?;
        let (mut names, mut order) = (HashMap::new(), Vec::new());
        for i in 0..ar.len() {
            let Ok(f) = ar.by_index_raw(i) else { continue };
            let name = f.name().replace('\\', "/");
            if name.ends_with('/') { continue; }
            if names.insert(name.clone(), i).is_none() { order.push(name); }
        }
        Ok(Zip { ar: Mutex::new(ar), names, order, label: label.to_string() })
    }
    pub fn open(path: &str) -> Res<Zip> { Self::index(path, Box::new(std::fs::File::open(path)?)) }
    pub fn from_bytes(bytes: Vec<u8>) -> Res<Zip> { Self::index("backup", Box::new(Cursor::new(bytes))) }
    pub fn list(&self) -> &[String] { &self.order }
    pub fn has(&self, name: &str) -> bool { self.names.contains_key(name) }
    pub fn read(&self, name: &str) -> Res<Vec<u8>> {
        let i = *self.names.get(name).ok_or_else(|| ApiError::coded("ENOENT", format!("No such entry: {name}")))?;
        let mut ar = self.ar.lock().unwrap_or_else(|p| p.into_inner());
        let mut f = ar.by_index(i).map_err(|e| ApiError::new(format!("Corrupt zip entry {name} in {}: {e}", self.label)))?;
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf)?;
        Ok(buf)
    }
    pub fn read_text(&self, name: &str) -> Res<String> {
        let s = String::from_utf8_lossy(&self.read(name)?).into_owned();
        Ok(s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s))
    }
}

type Pool = Mutex<Vec<(String, Arc<Zip>)>>;
fn pool() -> &'static Pool { static P: OnceLock<Pool> = OnceLock::new(); P.get_or_init(|| Mutex::new(Vec::new())) }

/// Most recently used last; the oldest beyond six are dropped.
pub fn open_cached(path: &str) -> Res<Arc<Zip>> {
    {
        let mut p = pool().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = p.iter().position(|(k, _)| k == path) { let hit = p.remove(i); let z = hit.1.clone(); p.push(hit); return Ok(z); }
    }
    let z = Arc::new(Zip::open(path)?);
    let mut p = pool().lock().unwrap_or_else(|e| e.into_inner());
    p.push((path.to_string(), z.clone()));
    while p.len() > 6 { p.remove(0); }
    Ok(z)
}

pub fn is_image(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".bmp"].iter().any(|e| l.ends_with(e))
}
