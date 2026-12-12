//! Lecture du plateau Daevanion à l'écran : quelles cases sont acquises ?
//!
//! Une case acquise est colorée (dorée, bleue, verte), une case non acquise
//! grise. On mesure la luminosité moyenne d'un anneau autour du centre de chaque
//! case (entre 0,29 et 0,40 case : hors de la pastille de l'overlay). Relevé sur
//! une capture 1080p : acquises 65 à 119, non acquises ≈ 27, vides ≤ 47.

use std::collections::HashSet;

const ACQUIRED: f32 = 50.0;

pub struct Reading {
    /// Le plateau est bien affiché (les emplacements vides sont sombres).
    pub open: bool,
    pub acquired: HashSet<u32>,
    /// Toutes les cases du plateau sont acquises.
    pub complete: bool,
}

/// Valeur moyenne de l'anneau autour de (cx, cy), en pixels de la capture.
fn ring(shot: &crate::gamewin::Shot, cx: f32, cy: f32, pitch: f32) -> f32 {
    let r = (0.40 * pitch).ceil() as i32;
    let (mut sum, mut n) = (0u32, 0u32);
    for dy in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dy * dy) as f32).sqrt() / pitch;
            if (0.29..=0.40).contains(&d) {
                if let Some(v) = shot.level(cx as i32 + dx, cy as i32 + dy) {
                    sum += v as u32;
                    n += 1;
                }
            }
        }
    }
    if n == 0 {
        0.0
    } else {
        sum as f32 / n as f32
    }
}

/// Cases acquises d'un plateau dont la grille commence en (ox, oy) dans `shot`
/// (pixels de la capture), avec `pitch` pixels par case.
fn read_in(shot: &crate::gamewin::Shot, ox: f32, oy: f32, pitch: f32, board: &crate::sitedata::Board) -> Reading {
    let (lo, hi) = crate::aion2run::board_extent(&board.id, &[]);
    let center = |r: u32, c: u32| (ox + ((c - lo) as f32 + 0.5) * pitch, oy + ((r - lo) as f32 + 0.5) * pitch);
    let mut acquired = HashSet::new();
    let mut start_lit = false;
    for node in &board.nodes {
        let (x, y) = center(node.r, node.c);
        let lit = ring(shot, x, y, pitch) >= ACQUIRED;
        if lit {
            acquired.insert(node.num());
        }
        if node.g == "start" {
            start_lit = lit;
        }
    }
    let used: HashSet<(u32, u32)> = board.nodes.iter().map(|n| (n.r, n.c)).collect();
    let (mut empty, mut dark) = (0, 0);
    for r in lo..=hi {
        for c in lo..=hi {
            if !used.contains(&(r, c)) {
                empty += 1;
                let (x, y) = center(r, c);
                dark += (ring(shot, x, y, pitch) < ACQUIRED) as i32;
            }
        }
    }
    let open = start_lit && empty > 0 && dark * 10 >= empty * 8;
    let complete = acquired.len() == board.nodes.len();
    Reading { open, acquired, complete }
}

/// `rect` = grille du plateau à l'écran [x, y, largeur, hauteur] en pixels physiques.
pub fn read(rect: [f32; 4], class_id: &str, board_id: &str) -> Option<Reading> {
    let board = crate::sitedata::class(class_id)?.boards.iter().find(|b| b.id == board_id)?;
    let (lo, hi) = crate::aion2run::board_extent(board_id, &[]);
    let shot = crate::gamewin::grab(rect[0].round() as i32, rect[1].round() as i32, rect[2].round() as i32, rect[3].round() as i32)?;
    Some(read_in(&shot, 0.0, 0.0, rect[2] / (hi - lo + 1) as f32, board))
}

/// « Il y a une case ici » : une icône a des contours (pixels contrastés), un
/// emplacement vide est un fond uni. Écart-type sur le carré central de la case.
fn present(shot: &crate::gamewin::Shot, cx: f32, cy: f32, pitch: f32) -> f32 {
    let h = (0.30 * pitch) as i32;
    let (mut s, mut s2, mut n) = (0f32, 0f32, 0f32);
    for dy in (-h..=h).step_by(2) {
        for dx in (-h..=h).step_by(2) {
            if let Some(v) = shot.level(cx as i32 + dx, cy as i32 + dy) {
                let v = v as f32;
                s += v;
                s2 += v * v;
                n += 1.0;
            }
        }
    }
    if n == 0.0 {
        return 0.0;
    }
    let m = s / n;
    (s2 / n - m * m).max(0.0).sqrt()
}

/// Proportion de paires (case, emplacement vide) où la case est la plus contrastée.
fn separation(cells: &[f32], empties: &[f32]) -> f32 {
    if cells.is_empty() || empties.is_empty() {
        return 0.0;
    }
    let mut e = empties.to_vec();
    e.sort_by(|a, b| a.total_cmp(b));
    let wins: usize = cells.iter().map(|c| e.partition_point(|x| x < c)).sum();
    wins as f32 / (cells.len() * e.len()) as f32
}

pub struct Detected {
    pub board: String,
    /// Grille à l'écran [x, y, largeur, hauteur], pixels physiques.
    pub rect: [f32; 4],
    pub reading: Reading,
}

/// Score minimal pour considérer qu'un plateau est affiché.
const MIN_SEPARATION: f32 = 0.9;

/// Cherche quel plateau Daevanion est affiché dans la fenêtre du jeu `game`,
/// et à quelle taille : chaque plateau a sa propre disposition de cases.
pub fn detect(game: [i32; 4], class_id: &str) -> Option<Detected> {
    // Emplacement de référence du plateau (relevé en 1080p, voir overlay.rs).
    let r = crate::overlay::dae_rect_in_game(game, "", &[]);
    let (cx, cy, base) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, r[2]);
    let half = (base * 1.25 / 2.0).ceil() + 4.0;
    let x0 = (cx - half).max(game[0] as f32);
    let y0 = (cy - half).max(game[1] as f32);
    let x1 = (cx + half).min((game[0] + game[2]) as f32);
    let y1 = (cy + half).min((game[1] + game[3]) as f32);
    let shot = crate::gamewin::grab(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32)?;
    detect_in(&shot, [x0.floor(), y0.floor()], game, class_id)
}

/// Même chose sur une capture déjà faite, dont le coin haut-gauche est `origin` à l'écran.
pub fn detect_in(shot: &crate::gamewin::Shot, origin: [f32; 2], game: [i32; 4], class_id: &str) -> Option<Detected> {
    let cd = crate::sitedata::class(class_id)?;
    let s = game[3] as f32 / 1080.0;
    // Emplacement de référence du plateau (relevé en 1080p, voir overlay.rs).
    let r = crate::overlay::dae_rect_in_game(game, "", &[]);
    let (cx, cy, base) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0, r[2]);
    let (lcx, lcy) = (cx - origin[0], cy - origin[1]);

    let mut best: Option<(f32, &crate::sitedata::Board, f32)> = None;
    for board in &cd.boards {
        let (lo, hi) = crate::aion2run::board_extent(&board.id, &[]);
        let n = (hi - lo + 1) as f32;
        let used: HashSet<(u32, u32)> = board.nodes.iter().map(|x| (x.r, x.c)).collect();
        // Tailles essayées : la surface commune à tous les plateaux (relevée sur
        // Triniel et Nezekan) à ±6 %, et « même case que Triniel » par sécurité.
        // À séparation égale, on préfère la taille la plus proche de la référence.
        let sizes = (0..=12)
            .map(|k| (base * (0.94 + 0.01 * k as f32), (k as f32 - 6.0).abs() * 0.005))
            .chain(std::iter::once((n * 72.67 * s, 0.04)));
        for (size, penalty) in sizes {
            let p = size / n;
            let (mut cells, mut empties) = (vec![], vec![]);
            for r in lo..=hi {
                for c in lo..=hi {
                    let v = present(shot, lcx + (c as f32 - 8.0) * p, lcy + (r as f32 - 8.0) * p, p);
                    if used.contains(&(r, c)) {
                        cells.push(v);
                    } else {
                        empties.push(v);
                    }
                }
            }
            let score = separation(&cells, &empties) - penalty;
            if best.map_or(true, |(b, _, _)| score > b) {
                best = Some((score, board, size));
            }
        }
    }
    let (score, board, size) = best?;
    if score < MIN_SEPARATION {
        return None;
    }
    let (lo, hi) = crate::aion2run::board_extent(&board.id, &[]);
    let p = size / (hi - lo + 1) as f32;
    let mut reading = read_in(shot, lcx - size / 2.0, lcy - size / 2.0, p, board);
    // Plateau reconnu = Daevanion ouvert (la case de départ n'est pas toujours claire).
    reading.open = true;
    Some(Detected { board: board.id.clone(), rect: [cx - size / 2.0, cy - size / 2.0, size, size], reading })
}

#[cfg(test)]
mod tests {
    /// Capture du jeu (plateau Triniel, 1919×1077) convertie par
    /// `python -c "..."` en BGRA brut dans le dossier temporaire.
    #[test]
    #[ignore]
    fn detects_triniel_on_screenshot() {
        let path = std::env::temp_dir().join("claude").join("triniel_1919x1077.bgra");
        let Ok(data) = std::fs::read(&path) else {
            println!("capture absente : {}", path.display());
            return;
        };
        let shot = crate::gamewin::Shot::from_bgra(1919, 1077, data);
        let d = super::detect_in(&shot, [0.0, 0.0], [0, 0, 1919, 1077], "rodeur").expect("plateau non reconnu");
        println!("plateau {} · grille {:?} · acquises {}", d.board, d.rect, d.reading.acquired.len());
        assert_eq!(d.board, "34");
        assert!(d.reading.open);
        assert_eq!(d.reading.acquired.len(), 34);
    }

    /// Lit l'écran réel : `cargo test -- --ignored --nocapture reads_live`.
    #[test]
    #[ignore]
    fn reads_live_screen() {
        let Some(g) = crate::gamewin::game_client_rect("aion2") else {
            println!("jeu introuvable");
            return;
        };
        match super::detect(g, "rodeur") {
            Some(d) => println!("plateau {} · grille {:?} · ouvert {} · acquises {}", d.board, d.rect, d.reading.open, d.reading.acquired.len()),
            None => println!("aucun plateau Daevanion à l'écran"),
        }
    }
}
