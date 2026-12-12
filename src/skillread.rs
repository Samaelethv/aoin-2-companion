//! Lecture de la fenêtre « Compétences » (onglet Maîtrise) à l'écran : quelle
//! compétence occupe chaque case de la grille de droite (Active / Passif).
//!
//! Chaque case est comparée aux icônes d'aion2.run (empreintes 12 × 9 générées
//! par `tools/fetch_icons.py`), uniquement parmi les compétences du bon type, et
//! chaque compétence n'est attribuée qu'une fois. Positions relevées sur une
//! capture 1080p : panneau ancré à droite, cases de 62 px tous les 70 px.

use std::collections::HashMap;
use std::sync::OnceLock;

const SIG_W: usize = 12;
const SIG_H: usize = 9;
/// Écart maximal pour accepter une icône (bonnes correspondances : 375 à 1 125).
const MAX_DIST: f32 = 1400.0;
/// Une case vide est un fond uni (écart-type ≈ 2, icônes ≥ 37).
const EMPTY_STDDEV: f32 = 15.0;

struct Icon {
    slug: String,
    kind: String,
    sig: Vec<u8>,
    url: String,
}

fn icons() -> &'static HashMap<String, Vec<Icon>> {
    static I: OnceLock<HashMap<String, Vec<Icon>>> = OnceLock::new();
    I.get_or_init(|| {
        #[derive(serde::Deserialize)]
        struct Raw {
            kind: String,
            sig: String,
            #[serde(default)]
            url: String,
        }
        let raw: HashMap<String, HashMap<String, Raw>> =
            serde_json::from_str(include_str!("data/icons.json")).expect("data/icons.json invalide");
        raw.into_iter()
            .map(|(cls, m)| {
                let v = m
                    .into_iter()
                    .filter_map(|(slug, r)| Some(Icon { slug, kind: r.kind, sig: crate::aion2run::b64url(&r.sig).ok()?, url: r.url }))
                    .collect();
                (cls, v)
            })
            .collect()
    })
}

/// Icône aion2.run d'une compétence, par numéro de base (id du jeu / 10 000).
pub fn icon_url_by_base(base: u32) -> Option<String> {
    static M: OnceLock<HashMap<u32, String>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = HashMap::new();
        for (cls, list) in icons() {
            let Some(cd) = crate::sitedata::class(cls) else { continue };
            for ic in list {
                if let Some(nc) = cd.skills.iter().find(|s| s.id == ic.slug).and_then(|s| s.nc_id) {
                    m.insert(nc / 10_000, ic.url.clone());
                }
            }
        }
        m
    })
    .get(&base)
    .filter(|u| !u.is_empty())
    .cloned()
}

/// Doit rester identique à `signature` de tools/fetch_icons.py : partie centrale
/// de l'icône, réduite par moyenne en 12 × 9 pixels RGB.
fn signature(shot: &crate::gamewin::Shot, x: f32, y: f32, size: f32) -> Vec<u8> {
    let (cx0, cy0) = (x + size * 0.18, y + size * 0.12);
    let (cw, ch) = (size * 0.64, size * 0.54);
    let mut out = Vec::with_capacity(SIG_W * SIG_H * 3);
    for j in 0..SIG_H {
        for i in 0..SIG_W {
            let (x0, x1) = (cx0 + cw * i as f32 / SIG_W as f32, cx0 + cw * (i + 1) as f32 / SIG_W as f32);
            let (y0, y1) = (cy0 + ch * j as f32 / SIG_H as f32, cy0 + ch * (j + 1) as f32 / SIG_H as f32);
            let mut acc = [0u32; 3];
            let mut n = 0u32;
            for py in y0.floor() as i32..(y1.ceil() as i32).max(y0.floor() as i32 + 1) {
                for px in x0.floor() as i32..(x1.ceil() as i32).max(x0.floor() as i32 + 1) {
                    if let Some(c) = shot.rgb(px, py) {
                        for k in 0..3 {
                            acc[k] += c[k] as u32;
                        }
                        n += 1;
                    }
                }
            }
            for a in acc {
                out.push((a / n.max(1)) as u8);
            }
        }
    }
    out
}

fn dist(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (*x as f32 - *y as f32).powi(2)).sum::<f32>().sqrt()
}

fn stddev(v: &[u8]) -> f32 {
    let m = v.iter().map(|&x| x as f32).sum::<f32>() / v.len() as f32;
    (v.iter().map(|&x| (x as f32 - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
}

/// « Vivacité » des couleurs (saturation × luminosité, 0 à 1) : un stigma
/// verrouillé est gris (≤ 0,14), un stigma débloqué coloré (≥ 0,30).
fn colorful(sig: &[u8]) -> f32 {
    let px = sig.chunks(3).map(|p| {
        let (mx, mn) = (p.iter().copied().max().unwrap_or(0) as f32, p.iter().copied().min().unwrap_or(0) as f32);
        if mx == 0.0 {
            0.0
        } else {
            (mx - mn) / mx * mx / 255.0
        }
    });
    let n = sig.len() / 3;
    px.sum::<f32>() / n.max(1) as f32
}
const LOCKED_COLORFUL: f32 = 0.2;

#[derive(Clone, Debug, PartialEq)]
pub enum SlotState {
    /// Case vide (fond uni).
    Empty,
    /// Icône présente mais pas reconnue avec certitude.
    Unknown,
    Skill { slug: String, kind: String },
}

pub struct Detected {
    /// « maitrise » ou « stigma ».
    pub tab: &'static str,
    /// Centre de chaque case à l'écran (pixels physiques) et son contenu.
    pub slots: Vec<([f32; 2], SlotState)>,
    /// Échelle de l'interface (hauteur du jeu / 1080).
    pub scale: f32,
}

/// Centres des cases dans la fenêtre du jeu : 3 lignes du haut (actives ou
/// stigmas selon l'onglet) puis 2 lignes de passifs (onglet Maîtrise).
pub fn slot_centers(game: [i32; 4]) -> Vec<([f32; 2], bool)> {
    let s = game[3] as f32 / 1080.0;
    let right = (game[0] + game[2]) as f32;
    let mut v = vec![];
    for (rows, top) in [([250.0, 320.0, 390.0].as_slice(), true), ([518.0, 588.0].as_slice(), false)] {
        for &y in rows {
            for c in 0..5 {
                v.push(([right - (351.0 - 70.0 * c as f32) * s, game[1] as f32 + y * s], top));
            }
        }
    }
    v
}

/// Reconnaît les compétences affichées. `None` si la fenêtre n'est pas ouverte.
pub fn detect(game: [i32; 4], class_id: &str) -> Option<Detected> {
    let s = game[3] as f32 / 1080.0;
    let right = game[0] + game[2];
    // De la barre de titre du panneau (y ≈ 170) jusque sous les passifs.
    let (x0, y0) = ((right as f32 - 400.0 * s) as i32, (game[1] as f32 + 160.0 * s) as i32);
    let shot = crate::gamewin::grab(x0, y0, (380.0 * s) as i32, (470.0 * s) as i32)?;
    detect_in(&shot, [x0 as f32, y0 as f32], game, class_id)
}

/// Attribution gloutonne : toutes les paires (case, icône permise) triées par
/// écart, chaque case et chaque compétence au plus une fois.
fn assign(sigs: &[Option<Vec<u8>>], refs: &[Icon], allowed: impl Fn(usize, &Icon) -> bool) -> Vec<Option<usize>> {
    let mut pairs = vec![];
    for (i, sig) in sigs.iter().enumerate() {
        let Some(sig) = sig else { continue };
        for (j, icon) in refs.iter().enumerate() {
            if allowed(i, icon) {
                let d = dist(sig, &icon.sig);
                if d < MAX_DIST {
                    pairs.push((d, i, j));
                }
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![None; sigs.len()];
    let mut used = vec![false; refs.len()];
    for (_, i, j) in pairs {
        if out[i].is_none() && !used[j] {
            out[i] = Some(j);
            used[j] = true;
        }
    }
    out
}

/// Le panneau de droite est bien là : sa barre de titre (« Active » / « Stigma »)
/// est un bandeau uni gris-bleu (luminosité ≈ 44, écart-type < 4 sur les
/// captures), avec une bande sombre (≈ 14) juste au-dessus. Sans ce repère,
/// un décor coloré pouvait passer pour des icônes de stigma.
fn panel_visible(shot: &crate::gamewin::Shot, origin: [f32; 2], game: [i32; 4]) -> bool {
    let s = game[3] as f32 / 1080.0;
    let right = (game[0] + game[2]) as f32;
    let strip = |x0: f32, x1: f32, y0: f32, y1: f32| {
        let mut v = vec![];
        let mut y = y0;
        while y < y1 {
            let mut x = x0;
            while x < x1 {
                let (px, py) = (right - (1919.0 - x) * s - origin[0], game[1] as f32 + y * s - origin[1]);
                if let Some(c) = shot.rgb(px as i32, py as i32) {
                    v.push(0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32);
                }
                x += 2.0;
            }
            y += 1.0;
        }
        let m = v.iter().sum::<f32>() / v.len().max(1) as f32;
        let sd = (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len().max(1) as f32).sqrt();
        (m, sd)
    };
    let header = |(m, sd): (f32, f32)| (36.0..=54.0).contains(&m) && sd < 8.0;
    let (above, _) = strip(1545.0, 1876.0, 170.0, 176.0);
    header(strip(1545.0, 1640.0, 184.0, 204.0)) && header(strip(1780.0, 1876.0, 184.0, 204.0)) && above < 25.0
}

pub fn detect_in(shot: &crate::gamewin::Shot, origin: [f32; 2], game: [i32; 4], class_id: &str) -> Option<Detected> {
    let refs = icons().get(class_id)?;
    if !panel_visible(shot, origin, game) {
        return None;
    }
    let s = game[3] as f32 / 1080.0;
    let size = 62.0 * s;
    let centers = slot_centers(game);
    // Empreinte de chaque case (None = case vide).
    let sigs: Vec<Option<Vec<u8>>> = centers
        .iter()
        .map(|(c, _)| {
            let sig = signature(shot, c[0] - origin[0] - size / 2.0, c[1] - origin[1] - size / 2.0, size);
            (stddev(&sig) >= EMPTY_STDDEV).then_some(sig)
        })
        .collect();
    // Deux lectures : onglet Maîtrise (actives + passifs) ou onglet Stigma
    // (stigmas colorés, donc débloqués, en haut seulement). On garde la meilleure.
    let maitrise = assign(&sigs, refs, |i, ic| ic.kind == if centers[i].1 { "active" } else { "passive" });
    let stigma = assign(&sigs, refs, |i, ic| {
        centers[i].1 && ic.kind == "stigma" && sigs[i].as_ref().is_some_and(|g| colorful(g) >= LOCKED_COLORFUL)
    });
    let count = |a: &[Option<usize>], top: bool| a.iter().zip(&centers).filter(|(x, c)| x.is_some() && c.1 == top).count();
    let (tab, chosen) = if count(&maitrise, true) >= 6 && count(&maitrise, true) >= count(&stigma, true) {
        ("maitrise", maitrise)
    } else if count(&stigma, true) >= 2 {
        ("stigma", stigma)
    } else {
        return None;
    };
    let slots = centers
        .iter()
        .zip(&sigs)
        .zip(&chosen)
        .map(|(((c, _), sig), pick)| {
            let state = match (sig, pick) {
                (None, _) => SlotState::Empty,
                (Some(_), Some(j)) => SlotState::Skill { slug: refs[*j].slug.clone(), kind: refs[*j].kind.clone() },
                (Some(_), None) => SlotState::Unknown,
            };
            (*c, state)
        })
        .collect();
    Some(Detected { tab, slots, scale: s })
}

#[cfg(test)]
mod tests {
    /// Capture de la fenêtre Compétences (Rôdeur, 1919×1079) convertie en BGRA
    /// brut dans le dossier temporaire (voir daeread.rs).
    fn load(name: &str, w: i32, h: i32) -> Option<crate::gamewin::Shot> {
        let data = std::fs::read(std::env::temp_dir().join("claude").join(name)).ok()?;
        Some(crate::gamewin::Shot::from_bgra(w, h, data))
    }

    fn skills(d: &super::Detected) -> Vec<(usize, String)> {
        d.slots
            .iter()
            .enumerate()
            .filter_map(|(i, (_, st))| match st {
                super::SlotState::Skill { slug, .. } => Some((i, slug.clone())),
                _ => None,
            })
            .collect()
    }

    /// Captures de la fenêtre Compétences (Rôdeur, 1919×1079) converties en
    /// BGRA brut dans le dossier temporaire (voir daeread.rs).
    #[test]
    #[ignore]
    fn reads_mastery_tab() {
        let Some(shot) = load("skills_1919x1079.bgra", 1919, 1079) else { return };
        let d = super::detect_in(&shot, [0.0, 0.0], [0, 0, 1919, 1079], "rodeur").expect("fenêtre non reconnue");
        assert_eq!(d.tab, "maitrise");
        let k = skills(&d);
        assert_eq!(k.len(), 22, "{k:?}");
        for (i, slug) in [(0, "snipe"), (10, "deadshot"), (24, "hunters-soul")] {
            assert!(k.contains(&(i, slug.to_string())), "{k:?}");
        }
    }

    #[test]
    #[ignore]
    fn ignores_other_screens() {
        let Some(shot) = load("triniel_1919x1077.bgra", 1919, 1077) else { return };
        assert!(super::detect_in(&shot, [0.0, 0.0], [0, 0, 1919, 1077], "rodeur").is_none());
    }

    #[test]
    #[ignore]
    fn reads_stigma_tab() {
        let Some(shot) = load("stigma_1919x1079.bgra", 1919, 1079) else { return };
        let d = super::detect_in(&shot, [0.0, 0.0], [0, 0, 1919, 1079], "rodeur").expect("fenêtre non reconnue");
        assert_eq!(d.tab, "stigma");
        let k = skills(&d);
        println!("{k:?}");
        for (i, slug) in [(1, "vaizels-authority"), (2, "bow-of-blessing"), (9, "griffon-arrow")] {
            assert!(k.contains(&(i, slug.to_string())), "{k:?}");
        }
        // Les stigmas verrouillés (gris) ne sont pas attribués.
        assert!(k.len() <= 4, "{k:?}");
    }
}

#[cfg(test)]
mod live {
    /// Écran réel : `cargo test -- --ignored --nocapture skills_live`.
    #[test]
    #[ignore]
    fn skills_live_screen() {
        match crate::gamewin::game_client_rect("aion2") {
            Some(g) => println!("fenêtre Compétences : {:?}", super::detect(g, "rodeur").map(|d| (d.tab, d.slots.len()))),
            None => println!("jeu introuvable"),
        }
    }
}
