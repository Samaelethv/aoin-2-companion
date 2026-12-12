//! Téléchargements : User-Agent explicite, cache disque (rien n'est demandé deux
//! fois), et au plus une requête par seconde vers gaming.tools (règle convenue
//! avec son auteur pour Soulcrest, qu'on respecte aussi).

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const UA: &str = "AION2-Companion/0.1 (usage perso; cache; 1 req/s vers gaming.tools)";

pub fn cache_dir() -> PathBuf {
    let d = crate::storage::data_dir().join("cache");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn key(url: &str) -> String {
    // FNV-1a 64 bits : nom de fichier stable et court.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    let ext = url.rsplit('.').next().filter(|e| e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin");
    format!("{h:016x}.{ext}")
}

fn throttle(url: &str) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if !url.contains("gaming.tools") {
        return;
    }
    let mut last = LAST.lock().unwrap();
    if let Some(t) = *last {
        let wait = Duration::from_millis(1050).saturating_sub(t.elapsed());
        std::thread::sleep(wait);
    }
    *last = Some(Instant::now());
}

pub fn get(url: &str) -> Result<Vec<u8>, String> {
    throttle(url);
    let resp = ureq::get(url)
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(120))
        .call()
        .map_err(|e| format!("{url} : {e}"))?;
    let mut buf = vec![];
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// Comme `get`, mais garde le fichier sur disque (icônes, portraits, tuiles).
pub fn get_cached(url: &str) -> Result<Vec<u8>, String> {
    let path = cache_dir().join(key(url));
    if let Ok(b) = std::fs::read(&path) {
        return Ok(b);
    }
    let b = get(url)?;
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &b).map_err(|e| e.to_string())?;
    let _ = std::fs::rename(tmp, &path);
    Ok(b)
}

pub fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    let b = get(url)?;
    serde_json::from_slice(&b).map_err(|e| format!("réponse inattendue de {url} : {e}"))
}
