//! Alerte « cube caché à proximité ».
//!
//! Chaque objet posé dans le monde (kibélisque, trace, cube…) a son propre
//! numéro : il n'y a pas d'identifiant commun aux cubes. Mais le jeu envoie la
//! position exacte de chaque objet qui apparaît autour de toi (message 3436 :
//! entité varint, 2 octets, modèle u32, x/y/z f32) ; un objet posé sur un
//! emplacement de cube connu (gaming.tools) = un cube présent (un cube déjà
//! ouvert n'apparaît plus). Message 3536 (entité varint, 04 03 00) : objet
//! retiré (cube ouvert, point de récolte épuisé).

use std::sync::Mutex;
use std::time::Instant;

pub const OP_OBJECT_SPAWN: u16 = 0x3634;
pub const OP_OBJECT_GONE: u16 = 0x3635;

/// Distance max (unités du monde, ~1 m = 100) entre l'objet et l'emplacement connu.
const MATCH: f64 = 80.0;

#[derive(Clone, Debug)]
pub struct Cube {
    pub entity: u64,
    pub map_id: String,
    pub pos: [f64; 3],
    pub seen: Instant,
}

static CUBES: Mutex<Vec<Cube>> = Mutex::new(Vec::new());
static NEW: Mutex<u32> = Mutex::new(0);

/// Emplacements connus : (carte, x, y), depuis les données des cartes.
fn known() -> &'static [(String, f64, f64)] {
    static K: std::sync::OnceLock<Vec<(String, f64, f64)>> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let d = crate::petspage::data();
        let mut v = vec![];
        for (map, rs) in &d.resources {
            for r in rs.iter().filter(|r| r.kind == "cube") {
                v.extend(r.pos.chunks(2).map(|c| (map.clone(), c[0], c[1])));
            }
        }
        v
    })
}

/// Apparition d'un objet : est-ce un cube caché ?
pub fn on_spawn(entity: u64, x: f64, y: f64, z: f64) {
    let Some((map, _, _)) = known().iter().find(|(_, cx, cy)| (cx - x).hypot(cy - y) < MATCH) else { return };
    let mut cubes = CUBES.lock().unwrap();
    if cubes.iter().any(|c| c.entity == entity || (c.pos[0] - x).hypot(c.pos[1] - y) < MATCH) {
        return;
    }
    cubes.push(Cube { entity, map_id: map.clone(), pos: [x, y, z], seen: Instant::now() });
    *NEW.lock().unwrap() += 1;
}

/// Objet retiré (cube ouvert).
pub fn on_gone(entity: u64) {
    CUBES.lock().unwrap().retain(|c| c.entity != entity);
}

/// Cubes présents vus ces 5 dernières minutes (au-delà, tu es sûrement loin).
pub fn active() -> Vec<Cube> {
    let mut cubes = CUBES.lock().unwrap();
    cubes.retain(|c| c.seen.elapsed().as_secs() < 300);
    cubes.clone()
}

/// Nombre de nouveaux cubes depuis le dernier appel (pour le son d'alerte).
pub fn take_new() -> u32 {
    std::mem::take(&mut *NEW.lock().unwrap())
}

/// Direction en toutes lettres (nord en haut, y du monde vers le sud).
pub fn direction(dx: f64, dy: f64) -> &'static str {
    let a = (-dy).atan2(dx).to_degrees(); // 0 = est, 90 = nord
    match ((a + 360.0 + 22.5) % 360.0 / 45.0) as u32 {
        0 => "est",
        1 => "nord-est",
        2 => "nord",
        3 => "nord-ouest",
        4 => "ouest",
        5 => "sud-ouest",
        6 => "sud",
        _ => "sud-est",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn directions() {
        assert_eq!(super::direction(100.0, 0.0), "est");
        assert_eq!(super::direction(0.0, -100.0), "nord");
        assert_eq!(super::direction(-70.0, 70.0), "sud-ouest");
    }

    /// Capture du 20/10 22:52 : le cube caché ouvert (Altgard, entité 17923).
    #[test]
    fn finds_cube_in_capture() {
        let Some(dir) = std::env::var_os("APPDATA") else { return };
        let path = std::path::Path::new(&dir).join("aion2-companion").join("captures").join("2026-10-20_22-52-27_5min.a2cap");
        let Ok(cap) = crate::capfile::Capture::load(&path) else { return };
        let mut seen = false;
        for (_, s) in cap.streams.iter().filter(|(k, _)| k.1 == crate::capfile::S2C) {
            if let Some((msgs, _)) = crate::protocol::split(s) {
                let mut out = vec![];
                for m in msgs {
                    crate::protocol::decode(m, &mut out, 0);
                    if super::CUBES.lock().unwrap().iter().any(|c| c.entity == 17923) {
                        seen = true;
                    }
                }
            }
        }
        assert!(seen, "cube 17923 vu");
        // Ouvert à la fin de la capture : retiré.
        assert!(!super::CUBES.lock().unwrap().iter().any(|c| c.entity == 17923));
    }
}
