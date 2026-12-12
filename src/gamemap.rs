//! Points sur la carte DU JEU (touche M) : on retrouve où est l'image de la carte
//! à l'écran (zoom + décalage) en la comparant à la même image (tuiles de
//! gaming.tools), par corrélation normalisée calculée par FFT sur un indice
//! « eau » (mers et lacs : mêmes formes dans les deux rendus).
//!
//! Étapes : la carte est-elle ouverte (bouton ✕ du jeu en haut à droite) ?
//! → recherche grossière sur toutes les cartes (image réduite, plage de zooms)
//! → suivi fin autour de la dernière position (quand tu déplaces/zoomes).

use rustfft::{num_complex::Complex32, FftPlanner};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Image en niveaux de gris (f32).
#[derive(Clone)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub px: Vec<f32>,
}

impl Gray {
    /// Indice « eau » depuis du RGBA : bleu au-dessus du rouge.
    pub fn water_rgba(w: usize, h: usize, rgba: &[u8]) -> Gray {
        Gray { w, h, px: rgba.chunks(4).map(|c| (c[2] as f32 - c[0] as f32).max(0.0)).collect() }
    }

    /// Même chose depuis du BGRA (captures d'écran Windows).
    pub fn water_bgra(w: usize, h: usize, bgra: &[u8]) -> Gray {
        Gray { w, h, px: bgra.chunks(4).map(|c| (c[0] as f32 - c[2] as f32).max(0.0)).collect() }
    }

    pub fn lum_bgra(w: usize, h: usize, bgra: &[u8]) -> Gray {
        Gray { w, h, px: bgra.chunks(4).map(|c| 0.299 * c[2] as f32 + 0.587 * c[1] as f32 + 0.114 * c[0] as f32).collect() }
    }

    /// Luminosité (pour la mini-carte : peu d'eau, mais reliefs clairs/sombres).
    pub fn lum_rgba(w: usize, h: usize, rgba: &[u8]) -> Gray {
        Gray { w, h, px: rgba.chunks(4).map(|c| 0.299 * c[0] as f32 + 0.587 * c[1] as f32 + 0.114 * c[2] as f32).collect() }
    }

    /// Réduction par moyenne de boîtes.
    pub fn shrink(&self, nw: usize, nh: usize) -> Gray {
        let (nw, nh) = (nw.max(1), nh.max(1));
        if self.w == 0 || self.h == 0 {
            return Gray { w: nw, h: nh, px: vec![0.0; nw * nh] };
        }
        let (fx, fy) = (self.w as f32 / nw as f32, self.h as f32 / nh as f32);
        let mut px = vec![0.0; nw * nh];
        for y in 0..nh {
            let y0 = ((y as f32 * fy) as usize).min(self.h - 1);
            let y1 = (((y + 1) as f32 * fy) as usize).clamp(y0 + 1, self.h);
            for x in 0..nw {
                let x0 = ((x as f32 * fx) as usize).min(self.w - 1);
                let x1 = (((x + 1) as f32 * fx) as usize).clamp(x0 + 1, self.w);
                let mut s = 0.0;
                for yy in y0..y1 {
                    s += self.px[yy * self.w + x0..yy * self.w + x1].iter().sum::<f32>();
                }
                px[y * nw + x] = s / ((y1 - y0) * (x1 - x0)) as f32;
            }
        }
        Gray { w: nw, h: nh, px }
    }

    /// Détails fins seulement (valeur − moyenne locale sur ±`r` pixels) : rend la
    /// comparaison bien plus sélective (zoom, position) que la luminosité brute.
    pub fn highpass(&self, r: usize) -> Gray {
        let (w, h) = (self.w, self.h);
        let w1 = w + 1;
        let mut ii = vec![0.0f64; w1 * (h + 1)];
        for y in 0..h {
            let mut row = 0.0f64;
            for x in 0..w {
                row += self.px[y * w + x] as f64;
                ii[(y + 1) * w1 + x + 1] = ii[y * w1 + x + 1] + row;
            }
        }
        let mut px = vec![0.0; w * h];
        for y in 0..h {
            let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
            for x in 0..w {
                let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
                let sum = ii[y1 * w1 + x1] - ii[y0 * w1 + x1] - ii[y1 * w1 + x0] + ii[y0 * w1 + x0];
                let n = ((y1 - y0) * (x1 - x0)) as f64;
                px[y * w + x] = self.px[y * w + x] - (sum / n) as f32;
            }
        }
        Gray { w, h, px }
    }

    fn mean(&self) -> f32 {
        self.px.iter().sum::<f32>() / self.px.len().max(1) as f32
    }
}

/// Position de la carte dans la zone analysée.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    /// Pixels de la zone par pixel de la carte pleine résolution (8192 de côté).
    pub scale: f32,
    /// Position (dans la zone) du pixel (0, 0) de la carte.
    pub origin: [f32; 2],
    pub score: f32,
}

fn integral(img: &[f32], p: usize, sq: bool) -> Vec<f64> {
    let w1 = p + 1;
    let mut s = vec![0.0f64; w1 * w1];
    for y in 0..p {
        let mut row = 0.0f64;
        for x in 0..p {
            let v = img[y * p + x] as f64;
            row += if sq { v * v } else { v };
            s[(y + 1) * w1 + x + 1] = s[y * w1 + x + 1] + row;
        }
    }
    s
}

fn fft2(data: &mut [Complex32], p: usize, inverse: bool) {
    let mut planner = FftPlanner::<f32>::new();
    let f = if inverse { planner.plan_fft_inverse(p) } else { planner.plan_fft_forward(p) };
    for row in data.chunks_mut(p) {
        f.process(row);
    }
    let mut col = vec![Complex32::default(); p];
    for x in 0..p {
        for y in 0..p {
            col[y] = data[y * p + x];
        }
        f.process(&mut col);
        for y in 0..p {
            data[y * p + x] = col[y];
        }
    }
}

/// Référence prête pour la corrélation : une portion de carte encadrée dans un
/// carré de côté `p` (puissance de 2).
pub struct Ref {
    /// Pixels de carte (8192) par pixel de référence, et pixel de carte du coin (0, 0).
    per: f32,
    off: [f32; 2],
    p: usize,
    fft: Vec<Complex32>,
    sum: Vec<f64>,
    sum2: Vec<f64>,
    /// Le modèle doit être passé en « détails fins » comme la référence.
    hp: bool,
}

/// Rayon (pixels de référence) du filtre de détails fins.
const HP_R: usize = 6;

impl Ref {
    /// `img` est posé en `at` dans le cadre, le reste est rempli par sa moyenne.
    fn new(img: &Gray, per: f32, off: [f32; 2], at: [usize; 2], p: usize) -> Ref {
        let fill = img.mean();
        let mut framed = vec![fill; p * p];
        for y in 0..img.h.min(p - at[1]) {
            for x in 0..img.w.min(p - at[0]) {
                framed[(y + at[1]) * p + x + at[0]] = img.px[y * img.w + x];
            }
        }
        let sum = integral(&framed, p, false);
        let sum2 = integral(&framed, p, true);
        let mut fft: Vec<Complex32> = framed.iter().map(|&v| Complex32::new(v, 0.0)).collect();
        fft2(&mut fft, p, false);
        Ref { per, off, p, fft, sum, sum2, hp: false }
    }

    /// Carte entière réduite (carrée), avec une marge de la moitié autour.
    fn whole(img: &Gray) -> Ref {
        let side = img.w;
        let margin = side / 2;
        let per = 8192.0 / side as f32;
        Ref::new(img, per, [-(margin as f32) * per, -(margin as f32) * per], [margin, margin], (side + 2 * margin).next_power_of_two())
    }

    /// Meilleure position de `screen` pour un zoom donné.
    fn try_scale(&self, screen: &Gray, scale: f32) -> Option<Fit> {
        self.peaks(screen, scale, 1).into_iter().next()
    }

    /// Les `peaks` meilleures positions (candidats) pour un zoom donné.
    fn peaks(&self, screen: &Gray, scale: f32, peaks: usize) -> Vec<Fit> {
        let k = 1.0 / (self.per * scale);
        let (tw, th) = ((screen.w as f32 * k).round() as usize, (screen.h as f32 * k).round() as usize);
        // Modèle trop petit = faux positifs (surtout en « détails fins »).
        let min = if self.hp { 48 } else { 24 };
        if tw < min || th < min * 2 / 3 || tw >= self.p || th >= self.p {
            return vec![];
        }
        let t = screen.shrink(tw, th);
        let t = if self.hp { t.highpass(HP_R) } else { t };
        let n = (tw * th) as f64;
        let mean = t.px.iter().map(|&v| v as f64).sum::<f64>() / n;
        let var: f64 = t.px.iter().map(|&v| (v as f64 - mean).powi(2)).sum();
        if var <= 1e-3 {
            return vec![];
        }
        let p = self.p;
        let mut tf = vec![Complex32::default(); p * p];
        for y in 0..th {
            for x in 0..tw {
                tf[y * p + x] = Complex32::new((t.px[y * tw + x] as f64 - mean) as f32, 0.0);
            }
        }
        fft2(&mut tf, p, false);
        for (a, b) in tf.iter_mut().zip(&self.fft) {
            *a = b * a.conj();
        }
        fft2(&mut tf, p, true);
        let norm = (p * p) as f32;
        let w1 = p + 1;
        let score_at = |x: usize, y: usize| -> f32 {
            let c = tf[y * p + x].re / norm;
            let at = |s: &Vec<f64>| s[(y + th) * w1 + x + tw] - s[y * w1 + x + tw] - s[(y + th) * w1 + x] + s[y * w1 + x];
            let (s1, s2) = (at(&self.sum), at(&self.sum2));
            let rv = s2 - s1 * s1 / n;
            if rv <= 1e-3 {
                return 0.0;
            }
            c / (rv * var).sqrt() as f32
        };
        // Meilleurs pics, éloignés d'au moins une demi-zone entre eux.
        let mut cands: Vec<(f32, usize, usize)> = vec![];
        let floor = if peaks > 1 { 0.3 } else { 0.0 };
        for y in 0..=(p - th) {
            for x in 0..=(p - tw) {
                if tf[y * p + x].re <= 0.0 {
                    continue;
                }
                let s = score_at(x, y);
                if s > floor && (peaks > 1 || cands.first().map_or(true, |c| s > c.0)) {
                    if peaks == 1 {
                        cands.clear();
                    }
                    cands.push((s, x, y));
                }
            }
        }
        cands.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut kept: Vec<(f32, usize, usize)> = vec![];
        for c in cands {
            if kept.len() >= peaks {
                break;
            }
            if kept.iter().all(|k| k.1.abs_diff(c.1) > tw / 2 || k.2.abs_diff(c.2) > th / 2) {
                kept.push(c);
            }
        }
        // Affinage sous le pixel (parabole sur les voisins).
        let sub = |a: f32, b: f32, c: f32| {
            let d = a - 2.0 * b + c;
            if d.abs() < 1e-6 { 0.0 } else { (0.5 * (a - c) / d).clamp(-0.5, 0.5) }
        };
        // Échelle réelle (la zone a été réduite à tw pixels de référence).
        let real = screen.w as f32 / (tw as f32 * self.per);
        kept.into_iter()
            .map(|(score, x, y)| {
                let dx = if x > 0 && x < p - tw { sub(score_at(x - 1, y), score, score_at(x + 1, y)) } else { 0.0 };
                let dy = if y > 0 && y < p - th { sub(score_at(x, y - 1), score, score_at(x, y + 1)) } else { 0.0 };
                let mx = self.off[0] + (x as f32 + dx) * self.per;
                let my = self.off[1] + (y as f32 + dy) * self.per;
                Fit { scale: real, origin: [-mx * real, -my * real], score }
            })
            .collect()
    }

    /// Recherche sur une plage de zooms (pas géométrique), répartie sur plusieurs cœurs.
    fn search(&self, screen: &Gray, lo: f32, hi: f32, step: f32) -> Option<Fit> {
        let mut scales = vec![];
        let mut s = lo;
        while s <= hi {
            scales.push(s);
            s *= step;
        }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
        let chunk = scales.len().div_ceil(threads).max(1);
        std::thread::scope(|sc| {
            let hs: Vec<_> = scales
                .chunks(chunk)
                .map(|c| sc.spawn(move || c.iter().filter_map(|&s| self.try_scale(screen, s)).max_by(|a, b| a.score.total_cmp(&b.score))))
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).max_by(|a, b| a.score.total_cmp(&b.score))
        })
    }
}

/// Image de la carte à plusieurs résolutions, à partir du paquet de tuiles.
pub struct MapSource {
    pub map_id: String,
    pub pack: crate::worldmap::Pack,
    max_zoom: u32,
    tile: usize,
    tiles: Mutex<HashMap<(u32, u32, u32), Option<Arc<Gray>>>>,
    whole: Ref,
    /// Indice utilisé : luminosité (mini-carte) ou eau (grande carte).
    lum: bool,
}

impl MapSource {
    pub fn new(map_id: &str, pack: crate::worldmap::Pack, max_zoom: u32, tile: usize) -> MapSource {
        Self::with(map_id, pack, max_zoom, tile, false)
    }

    /// Variante en luminosité pour la mini-carte : référence entière en 1024².
    pub fn new_lum(map_id: &str, pack: crate::worldmap::Pack, max_zoom: u32, tile: usize) -> MapSource {
        Self::with(map_id, pack, max_zoom, tile, true)
    }

    fn with(map_id: &str, pack: crate::worldmap::Pack, max_zoom: u32, tile: usize, lum: bool) -> MapSource {
        let mut s = MapSource {
            map_id: map_id.into(),
            pack,
            max_zoom,
            tile,
            tiles: Mutex::new(HashMap::new()),
            whole: Ref { per: 1.0, off: [0.0; 2], p: 0, fft: vec![], sum: vec![], sum2: vec![], hp: false },
            lum,
        };
        // Référence grossière : carte entière en 256² (grande carte) ou 1024² (mini-carte).
        s.whole = if lum {
            // Candidats grossiers : formes larges (pas de filtre), vérifiés ensuite finement.
            Ref::whole(&s.region(0.0, 0.0, 1024, 1024, 8.0))
        } else {
            Ref::whole(&s.region(0.0, 0.0, 512, 512, 16.0).shrink(256, 256))
        };
        s
    }

    fn tile_gray(&self, z: u32, tx: u32, ty: u32) -> Option<Arc<Gray>> {
        if let Some(g) = self.tiles.lock().unwrap().get(&(z, tx, ty)) {
            return g.clone();
        }
        let g = self.pack.tile(z, tx, ty).and_then(|b| crate::images::decode(b).ok()).map(|img| {
            let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            Arc::new(if self.lum { Gray::lum_rgba(img.size[0], img.size[1], &rgba) } else { Gray::water_rgba(img.size[0], img.size[1], &rgba) })
        });
        let mut t = self.tiles.lock().unwrap();
        if t.len() > 96 {
            t.clear();
        }
        t.insert((z, tx, ty), g.clone());
        g
    }

    /// `w` × `h` pixels de carte à la résolution `per` (1, 2, 4, 8 ou 16 pixels
    /// de carte par pixel) en partant de (x0, y0) ; hors carte : la moyenne.
    fn region(&self, x0: f32, y0: f32, w: usize, h: usize, per: f32) -> Gray {
        let drop = (per.log2().round() as u32).min(self.max_zoom);
        let z = self.max_zoom - drop;
        let per = 2f32.powi(drop as i32);
        let side = (self.tile as i64) << z;
        let mut px = vec![f32::NAN; w * h];
        for y in 0..h {
            let my = (y0 / per).floor() as i64 + y as i64;
            if my < 0 || my >= side {
                continue;
            }
            for x in 0..w {
                let mx = (x0 / per).floor() as i64 + x as i64;
                if mx < 0 || mx >= side {
                    continue;
                }
                let (tx, ty) = ((mx / self.tile as i64) as u32, (my / self.tile as i64) as u32);
                if let Some(t) = self.tile_gray(z, tx, ty) {
                    px[y * w + x] = t.px[(my as usize % self.tile) * t.w + mx as usize % self.tile];
                }
            }
        }
        let known: Vec<f32> = px.iter().copied().filter(|v| !v.is_nan()).collect();
        let fill = known.iter().sum::<f32>() / known.len().max(1) as f32;
        for v in &mut px {
            if v.is_nan() {
                *v = fill;
            }
        }
        Gray { w, h, px }
    }

    /// Référence autour d'un point de la carte (`half` pixels de carte de chaque côté).
    fn local_ref_around(&self, center: [f32; 2], half: f32, per: f32) -> Ref {
        // Au-delà de 16 px de carte par pixel (vue très dézoomée) : on réduit après coup.
        let max_per = 2f32.powi(self.max_zoom as i32);
        let extra = (per / max_per).max(1.0).round() as usize;
        let per_src = per.min(max_per);
        let n_src = ((2.0 * half / per_src) as usize).clamp(16, 1500 * extra);
        let (cx, cy) = (center[0] - half, center[1] - half);
        let mut img = self.region(cx, cy, n_src, n_src, per_src);
        if extra > 1 {
            img = img.shrink(n_src / extra, n_src / extra);
        }
        let (n, per) = (img.w, per_src * extra as f32);
        let img = if self.lum { img.highpass(HP_R) } else { img };
        let mut r = Ref::new(&img, per, [(cx / per).floor() * per, (cy / per).floor() * per], [0, 0], n.next_power_of_two());
        r.hp = self.lum;
        r
    }

    /// Référence fine autour de la vue actuelle (`fit` sur une zone `aw` × `ah`).
    fn local_ref(&self, fit: &Fit, aw: usize, ah: usize) -> Ref {
        // Résolution : la vue fait ~300 pixels de référence de large (au moins 2 px
        // de carte par pixel : la pleine résolution n'apporte rien et coûte cher).
        let vw = aw as f32 / fit.scale;
        let per = 2f32.powi(((vw / 300.0).log2().round() as i32).clamp(1, 4));
        self.local_ref_at(fit, aw, ah, per)
    }

    fn local_ref_at(&self, fit: &Fit, aw: usize, ah: usize, per: f32) -> Ref {
        // Garde-fou : un zoom aberrant demanderait une image énorme (plus de mémoire).
        let scale = fit.scale.clamp(0.02, 8.0);
        let per = per.max(2f32.powi(((aw as f32 / scale * 2.0 / 1500.0).log2().ceil() as i32).clamp(0, 4)));
        let (vw, vh) = (aw as f32 / scale, ah as f32 / scale);
        let fit = &Fit { scale, ..*fit };
        let (vx, vy) = (-fit.origin[0] / fit.scale, -fit.origin[1] / fit.scale);
        let (cx, cy) = (vx - vw * 0.5, vy - vh * 0.5);
        let (w, h) = (((vw * 2.0 / per) as usize).clamp(16, 1500), ((vh * 2.0 / per) as usize).clamp(16, 1500));
        let img = self.region(cx, cy, w, h, per);
        let (ox, oy) = ((cx / per).floor() * per, (cy / per).floor() * per);
        let img = if self.lum { img.highpass(HP_R) } else { img };
        let mut r = Ref::new(&img, per, [ox, oy], [0, 0], w.max(h).next_power_of_two());
        r.hp = self.lum;
        r
    }
}

/// Seuil de confiance (corrélation normalisée).
const MIN_SCORE: f32 = 0.33;

/// Recherche grossière sur toutes les cartes (en parallèle), puis affinage.
/// `prefer` : carte à essayer d'abord seule (la dernière reconnue).
pub fn locate(screen: &Gray, sources: &[Arc<MapSource>], prefer: Option<&Arc<MapSource>>) -> Option<(Arc<MapSource>, Fit)> {
    if let Some(src) = prefer {
        if let Some(c) = src.whole.search(screen, 0.1, 1.6, 1.07) {
            if let Some(f) = Tracker::default().step(src, screen, &c) {
                return Some((src.clone(), f));
            }
        }
    }
    let found: Vec<(Arc<MapSource>, Fit)> = std::thread::scope(|sc| {
        let hs: Vec<_> = sources
            .iter()
            .map(|src| {
                let src = src.clone();
                sc.spawn(move || src.whole.search(screen, 0.1, 1.6, 1.07).map(|f| (src, f)))
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
    });
    let (src, coarse) = found.into_iter().max_by(|a, b| a.1.score.total_cmp(&b.1.score))?;
    let fine = Tracker::default().step(&src, screen, &coarse)?;
    Some((src, fine))
}

/// Mini-carte : position inconnue → candidats sur toute la carte (référence
/// 1024²), chacun vérifié finement ; le meilleur s'il se détache.
pub fn locate_mini(screen: &Gray, src: &MapSource, scales: &[f32]) -> Option<Fit> {
    let center = |f: &Fit| [(screen.w as f32 / 2.0 - f.origin[0]) / f.scale, (screen.h as f32 / 2.0 - f.origin[1]) / f.scale];
    let mut cands: Vec<Fit> = vec![];
    for &s in scales {
        for c in src.whole.peaks(screen, s, 12) {
            let cc = center(&c);
            // Même endroit à une autre échelle : on garde le meilleur.
            match cands.iter_mut().find(|k| {
                let kc = center(k);
                (kc[0] - cc[0]).hypot(kc[1] - cc[1]) < 120.0
            }) {
                Some(k) if k.score >= c.score => {}
                Some(k) => *k = c,
                None => cands.push(c),
            }
        }
    }
    // Vérification fine : référence locale à 2 px de carte par pixel, une seule corrélation.
    let mut checked: Vec<Fit> = cands
        .iter()
        .filter_map(|c| {
            let r = src.local_ref(c, screen.w, screen.h);
            r.search(screen, c.scale / 1.06, c.scale * 1.06, 1.06)
        })
        .collect();
    checked.sort_by(|a, b| b.score.total_cmp(&a.score));
    if std::env::var_os("AION2_DEBUG_TRACK").is_some() {
        for c in checked.iter().take(5) {
            println!("  candidat {:.3} centre {:?}", c.score, center(c));
        }
    }
    let best = *checked.first()?;
    // Le bon endroit se détache nettement (ex. 0,44 contre 0,14 ailleurs).
    let c0 = center(&best);
    let rival = checked.iter().skip(1).find(|f| {
        let c = center(f);
        (c[0] - c0[0]).hypot(c[1] - c0[1]) > 200.0
    });
    if best.score < 0.3 || rival.is_some_and(|r| r.score * 1.6 > best.score) {
        return None;
    }
    Some(best)
}

/// Suivi rapide : la référence locale (2× la vue) est gardée tant que la carte
/// reste dans sa zone ; d'abord le seul déplacement (1 corrélation, ~15 ms),
/// puis le zoom si la ressemblance chute.
#[derive(Default)]
pub struct Tracker {
    local: Option<(Ref, [f32; 2], f32)>,
}

impl Tracker {
    pub fn step(&mut self, src: &MapSource, screen: &Gray, last: &Fit) -> Option<Fit> {
        let (vw, vh) = (screen.w as f32 / last.scale, screen.h as f32 / last.scale);
        let center = [-last.origin[0] / last.scale + vw / 2.0, -last.origin[1] / last.scale + vh / 2.0];
        let stale = match &self.local {
            None => true,
            Some((_, c, s)) => {
                (center[0] - c[0]).abs() > vw * 0.25 || (center[1] - c[1]).abs() > vh * 0.25 || !(0.9..=1.11).contains(&(last.scale / s))
            }
        };
        let dbg = std::env::var_os("AION2_DEBUG_TRACK").is_some();
        let t0 = Instant::now();
        if stale {
            self.local = Some((src.local_ref(last, screen.w, screen.h), center, last.scale));
        }
        if dbg {
            println!("  local {:?} p={}", t0.elapsed(), self.local.as_ref().map_or(0, |l| l.0.p));
        }
        if !(0.02..8.0).contains(&last.scale) || !last.origin.iter().all(|v| v.is_finite()) {
            self.local = None;
            return None;
        }
        let r = &self.local.as_ref()?.0;
        // « Détails fins » : scores plus bas mais très sélectifs (faux ≈ 0,15).
        let min = if r.hp { 0.25 } else { MIN_SCORE };
        if let Some(f) = r.try_scale(screen, last.scale) {
            if f.score >= min && f.score >= last.score * 0.85 {
                return Some(f);
            }
        }
        // Déplacement rapide : zone 3× plus large autour de la dernière vue, même zoom.
        let per = 2f32.powi(((vw / 300.0).log2().round() as i32 + 2).clamp(1, 6));
        let wide = src.local_ref_around(center, vw.max(vh) * 1.6, per);
        if dbg {
            println!("  wide {:?} p={}", t0.elapsed(), wide.p);
        }
        if let Some(f) = wide.try_scale(screen, last.scale).filter(|f| f.score >= min) {
            self.local = None;
            return Some(f);
        }
        let f = r.search(screen, last.scale / 1.2, last.scale * 1.2, 1.04).filter(|f| f.score >= min);
        if dbg {
            println!("  ±20% {:?} {:?}", t0.elapsed(), f.map(|f| (f.scale, f.score)));
        }
        if f.is_some() {
            return f;
        }
        // Zoom (un cran du jeu change beaucoup l'échelle) : zone large autour du
        // centre de la vue, zooms de ×0,4 à ×2,5.
        // Résolution : le modèle doit garder ≥ 60 px même au zoom ×2,5.
        let per = 2f32.powi(((vw / 150.0).log2().floor() as i32).clamp(0, 6));
        let zoom = src.local_ref_around(center, vw.max(vh) * 1.35, per);
        if dbg {
            println!("  zoomref {:?} p={}", t0.elapsed(), zoom.p);
        }
        let f = zoom.search(screen, last.scale / 2.5, last.scale * 2.5, 1.08).and_then(|c| {
            zoom.search(screen, c.scale / 1.05, c.scale * 1.05, 1.02)
        });
        let f = f.filter(|f| f.score >= min);
        if f.is_none() {
            self.local = None;
        }
        f
    }
}

/// Résultat partagé avec l'interface : carte reconnue et position à l'écran.
#[derive(Clone)]
pub struct Lock {
    pub map_id: String,
    /// Zone de la carte à l'écran [x, y, largeur, hauteur] (pixels physiques).
    pub area: [f32; 4],
    /// Pixels d'écran par pixel de carte (8192) et position écran absolue du pixel (0, 0).
    pub scale: f32,
    pub origin: [f32; 2],
}

#[derive(Default)]
pub struct Shared {
    pub enabled: AtomicBool,
    pub game_front: AtomicBool,
    pub pattern: Mutex<String>,
    pub lock: Mutex<Option<Lock>>,
    /// Mini-carte calée (quand la grande carte est fermée).
    pub mini: Mutex<Option<Lock>>,
    /// Points que l'app a dessinés (x, y, rayon en pixels écran) : effacés de la
    /// capture avant la comparaison, sinon l'app se verrait elle-même.
    pub drawn: Mutex<Vec<[f32; 3]>>,
    /// Carte choisie à la main (panneau de filtres) ; None = automatique.
    pub forced: Mutex<Option<String>>,
    /// La grande carte du jeu est ouverte (bouton ✕ visible), calée ou non.
    pub map_open: AtomicBool,
    /// Message d'état (pour l'interface).
    pub status: Mutex<String>,
}

/// Masque du titre « Carte : » (1080p, coin haut-gauche (64, 30)) : `#` = pixel clair.
const TITLE_MASK: [&str; 22] = [
    "...........######...........................................................................",
    "........###########.........................................................................",
    ".......############.................................###.....................................",
    "......#############.................................###.....................................",
    ".....######........................................####.....................................",
    ".....#####...............#######......###....###...########.......######.............####...",
    "....#####..............###########....####.#####.##########.....##########...........####...",
    "....#####..............###########....####.#####.##########....############..........####...",
    "....####................##....#####...##########...####.......#####....####..........####...",
    "....####.......................####...######.......####.......####......###...........##....",
    "....####.......................####...#####........####.......####......####................",
    "....####...................########...#####........####.......##############................",
    "....####...............############...####.........####.......##############................",
    "....####..............#############...####.........####.......##############................",
    "....#####.............####.....####...####.........####.......####..........................",
    ".....####............#####.....####...####.........####.......####..........................",
    ".....#####...........#####.....####...####.........####.......####..........................",
    ".....#######....###..#####....#####...####.........#####......######......#..........####...",
    "......#############...#############...####.........#########...############..........####...",
    ".......############...#########.###...####..........########....###########..........####...",
    ".........#########.....######...###...####...........######.......########...........####...",
    "............................................................................................",
];

/// La carte du jeu est ouverte : titre « Carte : » en haut à gauche (le bouton ✕
/// seul ne suffit pas, il est sur tous les menus). Tolérance : quelques pixels.
fn map_title_visible(g: [i32; 4]) -> bool {
    let f = g[3] as f32 / 1080.0;
    let (mw, mh) = (TITLE_MASK[0].len() as i32, TITLE_MASK.len() as i32);
    let pad = 5;
    let (x0, y0) = (g[0] + ((64 - pad) as f32 * f) as i32, g[1] + ((30 - pad) as f32 * f) as i32);
    let (w, h) = (((mw + 2 * pad) as f32 * f) as i32, ((mh + 2 * pad) as f32 * f) as i32);
    let Some(shot) = crate::gamewin::grab(x0, y0, w, h) else { return false };
    title_in(&shot, f)
}

fn title_in(shot: &crate::gamewin::Shot, f: f32) -> bool {
    let pad = 5;
    let mut best = 0.0f32;
    for dy in -pad..=pad {
        for dx in -pad..=pad {
            let (mut inter, mut union) = (0, 0);
            for (y, row) in TITLE_MASK.iter().enumerate() {
                for (x, c) in row.bytes().enumerate() {
                    let sx = ((x as i32 + pad + dx) as f32 * f) as i32;
                    let sy = ((y as i32 + pad + dy) as f32 * f) as i32;
                    let lit = shot.level(sx, sy).unwrap_or(0) > 150;
                    let want = c == b'#';
                    if lit && want {
                        inter += 1;
                    }
                    if lit || want {
                        union += 1;
                    }
                }
            }
            best = best.max(inter as f32 / union.max(1) as f32);
        }
    }
    if std::env::var_os("AION2_DEBUG_X").is_some() {
        println!("titre « Carte : » : {best:.2}");
    }
    best > 0.6
}

/// Le bouton ✕ en haut à droite des fenêtres plein écran du jeu (carte…).
fn close_button_visible(g: [i32; 4]) -> bool {
    let f = g[3] as f32 / 1080.0;
    let (cx, cy) = (g[0] as f32 + g[2] as f32 - 37.5 * f, g[1] as f32 + 40.8 * f);
    let r = (24.0 * f) as i32;
    let Some(shot) = crate::gamewin::grab(cx as i32 - r, cy as i32 - r, 2 * r, 2 * r) else { return false };
    close_button_in(&shot, r, f)
}

fn close_button_in(shot: &crate::gamewin::Shot, r: i32, f: f32) -> bool {
    // Pixels clairs autour du centre attendu (±6 px de tolérance) : ils doivent
    // dessiner les deux diagonales d'une croix, sur un fond sombre.
    let reach = (14.0 * f) as i32;
    let mut best = false;
    for cy in -6..=6 {
        for cx in -6..=6 {
            let (mut on_diag, mut off_diag, mut quads) = (0, 0, [false; 4]);
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    if shot.level(r + cx + dx, r + cy + dy).unwrap_or(0) < 130 {
                        continue;
                    }
                    if (dx.abs() - dy.abs()).abs() <= (2.0 * f).ceil() as i32 {
                        on_diag += 1;
                        if dx.abs() >= reach / 2 {
                            quads[((dx > 0) as usize) * 2 + (dy > 0) as usize] = true;
                        }
                    } else {
                        off_diag += 1;
                    }
                }
            }
            if on_diag as f32 >= 16.0 * f && off_diag * 4 <= on_diag && quads.iter().all(|&q| q) {
                best = true;
            }
        }
    }
    if std::env::var_os("AION2_DEBUG_X").is_some() {
        println!("✕ reconnu : {best}");
    }
    best
}

/// Largeur du panneau de filtres posé à droite de la grande carte (zone de 950 px de haut).
pub const PANEL_W: f32 = 260.0;

/// Efface de la capture (zone `area`, réduite d'un facteur `down`) les points
/// dessinés par l'app : remplacés par la moyenne de l'image.
fn mask_drawn(img: &mut Gray, area: [i32; 4], down: f32, drawn: &[[f32; 3]]) {
    let mean = img.mean();
    for d in drawn {
        let (cx, cy) = ((d[0] - area[0] as f32) / down, (d[1] - area[1] as f32) / down);
        let r = (d[2] + 3.0) / down;
        if cx < -r || cy < -r || cx > img.w as f32 + r || cy > img.h as f32 + r {
            continue;
        }
        let (x0, x1) = ((cx - r).floor().max(0.0) as usize, ((cx + r).ceil() as usize).min(img.w));
        let (y0, y1) = ((cy - r).floor().max(0.0) as usize, ((cy + r).ceil() as usize).min(img.h));
        for y in y0..y1 {
            for x in x0..x1 {
                img.px[y * img.w + x] = mean;
            }
        }
    }
}

/// Zone de la mini-carte (sans son titre ni ses bords), en haut à droite.
pub fn minimap_area(g: [i32; 4]) -> [i32; 4] {
    let f = g[3] as f32 / 1080.0;
    [g[0] + g[2] - (265.0 * f) as i32, g[1] + (100.0 * f) as i32, (238.0 * f) as i32, (150.0 * f) as i32]
}

/// Zone de la carte dans la fenêtre du jeu (sans la liste à gauche ni les barres).
pub fn map_area(g: [i32; 4]) -> [i32; 4] {
    let f = g[3] as f32 / 1080.0;
    let (l, t, r, b) = ((340.0 * f) as i32, (110.0 * f) as i32, (100.0 * f) as i32, (20.0 * f) as i32);
    [g[0] + l, g[1] + t, g[2] - l - r, g[3] - t - b]
}

/// Boucle de fond : ne calcule que si l'option est cochée, le jeu au premier
/// plan et une fenêtre avec ✕ ouverte (la carte).
pub fn spawn(shared: Arc<Shared>, maps: Vec<crate::worldmap::MapInfo>, ctx: eframe::egui::Context) {
    std::thread::spawn(move || {
        let mut sources: Option<Vec<Arc<MapSource>>> = None;
        let mut current: Option<(Arc<MapSource>, Fit)> = None;
        // Mini-carte : cartes en luminosité (créées au besoin), suivi, prochain essai.
        let mut lum_sources: HashMap<String, Arc<MapSource>> = HashMap::new();
        let mut mini: Option<(Arc<MapSource>, Fit)> = None;
        let mut mini_tracker = Tracker::default();
        let mut mini_retry = Instant::now();
        let mut mini_at = Instant::now();
        let mut mini_saved = Instant::now() - Duration::from_secs(60);
        let mut last_map: Option<Arc<MapSource>> = None;
        let mut lost_at: Option<Instant> = None;
        let mut mini_lost: Option<Instant> = None;
        let mut tracker = Tracker::default();
        let mut retry_at = Instant::now();
        // Journal (gamemap.log) : chaque changement d'état, pour le diagnostic.
        let log_path = crate::storage::data_dir().join("gamemap.log");
        let _ = std::fs::write(&log_path, "");
        let set_status = |s: &str| {
            let mut st = shared.status.lock().unwrap();
            if *st != s {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&log_path) {
                    let _ = writeln!(f, "{} {s}", chrono::Local::now().format("%H:%M:%S"));
                }
                *st = s.to_string();
            }
        };
        let mut shot_saved = Instant::now() - Duration::from_secs(60);
        let clear_all = || {
            if shared.mini.lock().unwrap().take().is_some() {
                ctx.request_repaint();
            }
        };
        let clear = |current: &mut Option<(Arc<MapSource>, Fit)>| {
            *current = None;
            if shared.lock.lock().unwrap().take().is_some() {
                ctx.request_repaint();
            }
        };
        loop {
            // Carte suivie : ~30 images/s ; sinon on vérifie 5 fois par seconde.
            std::thread::sleep(Duration::from_millis(if current.is_some() { 15 } else { 50 }));
            if !shared.enabled.load(Ordering::Relaxed) {
                clear(&mut current);
                clear_all();
                set_status("Désactivé.");
                continue;
            }
            if !shared.game_front.load(Ordering::Relaxed) {
                clear(&mut current);
                clear_all();
                set_status("Le jeu n'est pas au premier plan.");
                continue;
            }
            let pattern = shared.pattern.lock().unwrap().clone();
            let Some(g) = crate::gamewin::game_client_rect(&pattern) else {
                set_status("Jeu introuvable.");
                continue;
            };
            let forced = shared.forced.lock().unwrap().clone();
            if let Some(fid) = &forced {
                if current.as_ref().is_some_and(|(s, _)| &s.map_id != fid) {
                    current = None;
                }
                if mini.as_ref().is_some_and(|(s, _)| &s.map_id != fid) {
                    mini = None;
                    mini_retry = Instant::now();
                }
                if last_map.as_ref().is_some_and(|s| &s.map_id != fid) {
                    last_map = None;
                }
            }
            let any_menu = close_button_visible(g);
            let open = any_menu && map_title_visible(g);
            if any_menu && !open {
                // Autre menu plein écran (inventaire…) : rien à afficher, rien à calculer.
                shared.map_open.store(false, Ordering::Relaxed);
                clear(&mut current);
                clear_all();
                set_status("Menu du jeu ouvert (pas la carte).");
                continue;
            }
            if shared.map_open.swap(open, Ordering::Relaxed) != open {
                ctx.request_repaint();
            }
            if !open {
                clear(&mut current);
                set_status(&match &mini {
                    Some((src, _)) => format!("Mini-carte calée ({}).", src.map_id),
                    None => "Mini-carte : recherche de ta position…".to_string(),
                });
                // Mini-carte, 10 fois par seconde.
                if mini_at.elapsed() >= Duration::from_millis(100) {
                    mini_at = Instant::now();
                    let area = minimap_area(g);
                    if let Some(shot) = crate::gamewin::grab(area[0], area[1], area[2], area[3]) {
                        let mut screen = Gray::lum_bgra(shot.w as usize, shot.h as usize, &shot.data);
                        mask_drawn(&mut screen, area, 1.0, &shared.drawn.lock().unwrap());
                        // La mini-carte est forcément sur la carte reconnue par la grande carte.
                        if let (Some((m, _)), Some(l)) = (&mini, &last_map) {
                            if m.map_id != l.map_id {
                                mini = None;
                                mini_retry = Instant::now();
                            }
                        }
                        let mut fit = mini.as_ref().and_then(|(src, last)| mini_tracker.step(src, &screen, last).map(|f| (src.clone(), f)));
                        let keep = if fit.is_some() {
                            mini_lost = None;
                            false
                        } else {
                            mini.is_some() && mini_lost.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(1500)
                        };
                        if keep {
                            mini_tracker = Tracker::default();
                        } else if fit.is_none() && Instant::now() >= mini_retry {
                            mini_tracker = Tracker::default();
                            // Carte la plus probable d'abord (dernière reconnue), puis les autres en parallèle.
                            let order: Vec<&crate::worldmap::MapInfo> = {
                                let pref = forced.clone().or_else(|| last_map.as_ref().map(|m| m.map_id.clone())).or_else(|| mini.as_ref().map(|m| m.0.map_id.clone()));
                                let mut v: Vec<&crate::worldmap::MapInfo> = maps.iter().collect();
                                v.sort_by_key(|m| Some(&m.id) != pref.as_ref());
                                v
                            };
                            // Une référence de mini-carte pèse ~100 Mo : on ne garde que la carte utile.
                            let keep_id = order.first().map(|m| m.id.clone());
                            lum_sources.retain(|k, _| Some(k) == keep_id.as_ref());
                            for m in order.iter().take(1) {
                                if !lum_sources.contains_key(&m.id) {
                                    let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
                                    if let Ok(pack) = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse) {
                                        lum_sources.insert(m.id.clone(), Arc::new(MapSource::new_lum(&m.id, pack, m.max_zoom, m.tile_size as usize)));
                                    }
                                }
                            }
                            let scales = [0.6, 0.7, 0.8, 0.9, 1.0, 1.15];
                            let first = order.first().and_then(|m| lum_sources.get(&m.id)).cloned();
                            fit = first.and_then(|src| locate_mini(&screen, &src, &scales).map(|f| (src, f)));
                            if fit.is_none() {
                                // Grande carte déjà reconnue : c'est forcément celle-là, on n'en essaie pas
                                // d'autre (évite de se caler sur une carte ressemblante). Sinon, toutes
                                // une par une (mémoire) et on garde la meilleure.
                                if last_map.is_none() && forced.is_none() {
                                    let mut best: Option<(Arc<MapSource>, Fit)> = None;
                                    for m in order.iter().skip(1) {
                                        let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
                                        let Ok(pack) = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse) else { continue };
                                        let src = Arc::new(MapSource::new_lum(&m.id, pack, m.max_zoom, m.tile_size as usize));
                                        if let Some(f) = locate_mini(&screen, &src, &scales) {
                                            if best.as_ref().map_or(true, |b| f.score > b.1.score) {
                                                best = Some((src, f));
                                            }
                                        }
                                    }
                                    if let Some((src, f)) = best {
                                        lum_sources.clear();
                                        lum_sources.insert(src.map_id.clone(), src.clone());
                                        fit = Some((src, f));
                                    }
                                }
                            }
                            if fit.is_none() && mini_saved.elapsed() > Duration::from_secs(20) {
                                // Diagnostic : ce que voit l'app de la mini-carte.
                                mini_saved = Instant::now();
                                let rgba: Vec<u8> = shot.data.chunks(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect();
                                if let Some(img) = image::RgbaImage::from_raw(shot.w as u32, shot.h as u32, rgba) {
                                    let _ = img.save(crate::storage::data_dir().join("gamemap_mini.png"));
                                }
                            }
                            if fit.is_none() {
                                // Aucune carte connue (donjon, chargement…) : on réessaie plus tard
                                // pour ne pas occuper le processeur en continu.
                                let known = forced.is_some() || last_map.is_some();
                                mini_retry = Instant::now() + Duration::from_secs(if known { 4 } else { 15 });
                            }
                        }
                        if !keep {
                        mini = fit.clone();
                        let lock = fit.map(|(src, f)| Lock {
                            map_id: src.map_id.clone(),
                            area: [area[0] as f32, area[1] as f32, area[2] as f32, area[3] as f32],
                            scale: f.scale,
                            origin: [area[0] as f32 + f.origin[0], area[1] as f32 + f.origin[1]],
                        });
                        *shared.mini.lock().unwrap() = lock;
                        ctx.request_repaint();
                        }
                    }
                }
                if false {
                // Diagnostic : ce que voit l'app en haut à droite (au plus 1 fois / 20 s).
                if shot_saved.elapsed() > Duration::from_secs(20) {
                    shot_saved = Instant::now();
                    let f = g[3] as f32 / 1080.0;
                    let (w, h) = ((160.0 * f) as i32, (90.0 * f) as i32);
                    if let Some(s) = crate::gamewin::grab(g[0] + g[2] - w, g[1], w, h) {
                        let rgba: Vec<u8> = s.data.chunks(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect();
                        if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                            let _ = img.save(crate::storage::data_dir().join("gamemap_x.png"));
                        }
                    }
                }
                }
                continue;
            }
            // Grande carte ouverte : la mini-carte est cachée par le jeu.
            *shared.mini.lock().unwrap() = None;
            // Paquets de tuiles (téléchargés une fois, puis en cache disque).
            if sources.is_none() {
                set_status("Préparation des cartes (premier lancement : téléchargement)…");
                let mut v = vec![];
                for m in &maps {
                    let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
                    if let Ok(pack) = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse) {
                        v.push(Arc::new(MapSource::new(&m.id, pack, m.max_zoom, m.tile_size as usize)));
                    }
                }
                sources = Some(v);
            }
            let area = map_area(g);
            // Le panneau de filtres (opaque, à droite) n'est pas analysé : sinon il
            // masquerait la carte et ferait perdre le calage en boucle.
            let panel_w = (PANEL_W * area[3] as f32 / 950.0) as i32;
            let Some(shot) = crate::gamewin::grab(area[0], area[1], area[2] - panel_w, area[3]) else { continue };
            // Écran réduit de moitié : assez précis, 4× moins de calcul. Deux indices :
            // la luminosité (suivi, marche même très zoomé) et l'eau (première détection).
            let drawn = shared.drawn.lock().unwrap().clone();
            let mut lum_full = Gray::lum_bgra(shot.w as usize, shot.h as usize, &shot.data);
            mask_drawn(&mut lum_full, area, 1.0, &drawn);
            let screen = lum_full.shrink(lum_full.w / 2, lum_full.h / 2);
            let mut fit = current.as_ref().and_then(|(src, last)| tracker.step(src, &screen, last).map(|f| (src.clone(), f)));
            if fit.is_some() {
                lost_at = None;
            } else if current.is_some() && lost_at.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(800) {
                // Perte passagère (animation, déplacement très rapide) : on garde
                // l'affichage et on réessaie le suivi (zone élargie) depuis la dernière position.
                tracker = Tracker::default();
                continue;
            }
            if fit.is_none() && Instant::now() >= retry_at {
                set_status("Recherche de la carte…");
                tracker = Tracker::default();
                // 1) Position connue par la mini-carte : on cherche autour d'elle.
                if let Some((msrc, mf)) = &mini {
                    let ma = minimap_area(g);
                    let me = [(ma[2] as f32 / 2.0 - mf.origin[0]) / mf.scale, (ma[3] as f32 / 2.0 - mf.origin[1]) / mf.scale];
                    let r = msrc.local_ref_around(me, 5000.0, 16.0);
                    if let Some(c) = r.search(&screen, 0.04, 0.8, 1.1) {
                        fit = Tracker::default().step(msrc, &screen, &c).filter(|f| f.score >= 0.45).map(|f| (msrc.clone(), f));
                    }
                }
                // 2) Sinon : quelle carte ? (indice eau, toutes les cartes), puis luminosité.
                if fit.is_none() {
                    let mut water_full = Gray::water_bgra(shot.w as usize, shot.h as usize, &shot.data);
                    mask_drawn(&mut water_full, area, 1.0, &drawn);
                    let wscreen = water_full.shrink(water_full.w / 2, water_full.h / 2);
                    let pool: Vec<Arc<MapSource>> = sources
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .filter(|s| forced.as_ref().map_or(true, |f| &s.map_id == f))
                        .cloned()
                        .collect();
                    if let Some((wsrc, wf)) = locate(&wscreen, &pool, last_map.as_ref()) {
                        last_map = Some(wsrc.clone());
                        if !lum_sources.contains_key(&wsrc.map_id) {
                            if let Some(m) = maps.iter().find(|m| m.id == wsrc.map_id) {
                                let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
                                if let Ok(pack) = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse) {
                                    lum_sources.clear();
                                    lum_sources.insert(m.id.clone(), Arc::new(MapSource::new_lum(&m.id, pack, m.max_zoom, m.tile_size as usize)));
                                }
                            }
                        }
                        if let Some(lsrc) = lum_sources.get(&wsrc.map_id).cloned() {
                            fit = Tracker::default().step(&lsrc, &screen, &wf).map(|f| (lsrc, f));
                        }
                    }
                }
                if fit.is_none() {
                    retry_at = Instant::now() + Duration::from_millis(1500);
                }
            }

            current = fit.clone();
            let lock = fit.map(|(src, f)| {
                set_status(&format!("Carte reconnue ({}).", src.map_id));
                // L'écran a été réduit de moitié : on repasse en pixels réels.
                Lock {
                    map_id: src.map_id.clone(),
                    area: [area[0] as f32, area[1] as f32, area[2] as f32, area[3] as f32],
                    scale: f.scale * 2.0,
                    origin: [area[0] as f32 + f.origin[0] * 2.0, area[1] as f32 + f.origin[1] * 2.0],
                }
            });
            if lock.is_none() {
                set_status(&format!("Carte du jeu pas encore reconnue ({} cartes chargées).", sources.as_ref().map_or(0, |v| v.len())));
                if shot_saved.elapsed() > Duration::from_secs(20) {
                    shot_saved = Instant::now();
                    let rgba: Vec<u8> = shot.data.chunks(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect();
                    if let Some(img) = image::RgbaImage::from_raw(shot.w as u32, shot.h as u32, rgba) {
                        let _ = img.save(crate::storage::data_dir().join("gamemap_area.png"));
                    }
                }
            }
            *shared.lock.lock().unwrap() = lock;
            ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Capture d'écran de la carte d'Altgard envoyée par l'utilisateur (1919×1079) :
    /// `AION2_MAP_SHOT=<fichier> cargo test --release finds_altgard -- --ignored --nocapture`.
    /// Titre « Carte : » : présent sur les captures de carte, absent en jeu.
    #[test]
    #[ignore]
    fn sees_map_title() {
        let dir = std::env::var("AION2_SHOTS").unwrap_or_default();
        for (n, want) in [("26.webp", true), ("27.webp", true), ("31.webp", true), ("32.webp", true), ("33.webp", true), ("29.webp", false)] {
            let Ok(img) = image::open(std::path::Path::new(&dir).join(n)) else { continue };
            let img = img.to_rgba8();
            let (x0, y0, w, h) = (59u32, 25u32, 102u32, 32u32);
            let mut bgra = vec![];
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    let p = img.get_pixel(x, y).0;
                    bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
                }
            }
            let got = title_in(&crate::gamewin::Shot::from_bgra(w as i32, h as i32, bgra), 1.0);
            assert_eq!(got, want, "{n}");
        }
    }

    /// Coin haut-droit vu par l'app en jeu (160 × 90, 1080p).
    #[test]
    fn sees_close_button_live() {
        let Ok(img) = image::open(std::env::temp_dir().join("claude").join("gm").join("x_live.png")) else { return };
        let img = img.to_rgba8();
        let (cx, cy, r) = (160 - 37, 41, 24);
        let mut bgra = vec![];
        for y in cy - r..cy + r {
            for x in cx - r..cx + r {
                let p = img.get_pixel(x as u32, y as u32).0;
                bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        assert!(close_button_in(&crate::gamewin::Shot::from_bgra(2 * r, 2 * r, bgra), r, 1.0));
        // Et pas sur un coin sans croix.
        let mut bgra = vec![];
        for y in 0..2 * r {
            for x in 0..2 * r {
                let p = img.get_pixel(x as u32, y as u32 + 30).0;
                bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        assert!(!close_button_in(&crate::gamewin::Shot::from_bgra(2 * r, 2 * r, bgra), r, 1.0));
    }

    /// Mini-carte (capture 29) : cherchée autour de la position probable.
    #[test]
    #[ignore]
    fn probes_minimap() {
        let Ok(img) = image::open(std::env::var("AION2_MINI_SHOT").unwrap_or_default()) else { return };
        let img = img.to_rgba8();
        let (x0, y0, w, h) = (1655u32, 100u32, 238u32, 150u32);
        let crop = image::imageops::crop_imm(&img, x0, y0, w, h).to_image();
        let lum = std::env::var_os("AION2_WATER").is_none();
        let screen = if lum { Gray::lum_rgba(w as usize, h as usize, crop.as_raw()) } else { Gray::water_rgba(w as usize, h as usize, crop.as_raw()) };
        let pack = crate::net::get_cached("https://cdn-hosted.gaming.tools/aion2/tiles/world_d_a.gtpk").and_then(crate::worldmap::Pack::parse).unwrap();
        let src = MapSource::new("1110", pack, 4, 512);
        // Région de 3000 px autour de (3057, 3745), à 4 px de carte par pixel.
        let per: f32 = std::env::var("AION2_PER").ok().and_then(|v| v.parse().ok()).unwrap_or(4.0);
        let (cx, cy, half) = (3057.0f32, 3745.0f32, 1500.0f32);
        let n = (2.0 * half / per) as usize;
        let mut reg = src.region(cx - half, cy - half, n, n, per);
        if lum {
            // Même indice que l'écran : on recalcule en luminosité depuis les tuiles.
            let z = 4 - per.log2() as u32;
            let mut px = vec![0.0; n * n];
            let mut cache: HashMap<(u32, u32), Option<eframe::egui::ColorImage>> = HashMap::new();
            for y in 0..n {
                for x in 0..n {
                    let (mx, my) = (((cx - half) / per) as i64 + x as i64, ((cy - half) / per) as i64 + y as i64);
                    let (tx, ty) = ((mx / 512) as u32, (my / 512) as u32);
                    let t = cache.entry((tx, ty)).or_insert_with(|| src.pack.tile(z, tx, ty).and_then(|b| crate::images::decode(b).ok()));
                    if let Some(t) = t {
                        let c = t.pixels[(my as usize % 512) * 512 + mx as usize % 512];
                        px[y * n + x] = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
                    }
                }
            }
            reg = Gray { w: n, h: n, px };
        }
        let r = Ref::new(&reg, per, [((cx - half) / per).floor() * per, ((cy - half) / per).floor() * per], [0, 0], n.next_power_of_two());
        let t = Instant::now();
        let pack2 = crate::net::get_cached("https://cdn-hosted.gaming.tools/aion2/tiles/world_d_a.gtpk").and_then(crate::worldmap::Pack::parse).unwrap();
        let lsrc = MapSource::new_lum("1110", pack2, 4, 512);
        println!("préparation {:?}", t.elapsed());
        let t = Instant::now();
        let found = locate_mini(&screen, &lsrc, &[0.7, 0.78, 0.86, 0.95]);
        match found {
            Some(f) => println!("GLOBAL : échelle {:.3} score {:.3} centre ({:.0}, {:.0}) en {:?}", f.scale, f.score, (w as f32 / 2.0 - f.origin[0]) / f.scale, (h as f32 / 2.0 - f.origin[1]) / f.scale, t.elapsed()),
            None => println!("GLOBAL : rien ({:?})", t.elapsed()),
        }
        let mut s = 0.3;
        while s < 6.0 {
            if let Some(f) = r.try_scale(&screen, s) {
                let (px, py) = ((w as f32 / 2.0 - f.origin[0]) / f.scale, (h as f32 / 2.0 + 0.0 - f.origin[1]) / f.scale);
                println!("échelle {s:.2} score {:.3} centre carte ({px:.0}, {py:.0})", f.score);
            }
            s *= 1.12;
        }
    }

    /// Grande carte très zoomée (capture 32), position de départ = mini-carte.
    #[test]
    #[ignore]
    fn finds_zoomed_map_from_minimap_prior() {
        let Ok(img) = image::open(std::env::var("AION2_ZOOM_SHOT").unwrap_or_default()) else { return };
        let img = img.to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let a = map_area([0, 0, w as i32, h as i32]);
        let pw = (PANEL_W * a[3] as f32 / 950.0) as usize;
        let full = Gray::lum_rgba(w, h, img.as_raw());
        let mut area = Gray { w: a[2] as usize - pw, h: a[3] as usize, px: vec![] };
        for y in a[1] as usize..(a[1] + a[3]) as usize {
            area.px.extend_from_slice(&full.px[y * w + a[0] as usize..y * w + a[0] as usize + area.w]);
        }
        let screen = area.shrink(area.w / 2, area.h / 2);
        let pack = crate::net::get_cached("https://cdn-hosted.gaming.tools/aion2/tiles/world_d_a.gtpk").and_then(crate::worldmap::Pack::parse).unwrap();
        let t = Instant::now();
        let src = MapSource::new_lum("1110", pack, 4, 512);
        println!("source {:?}", t.elapsed());
        let t = Instant::now();
        let r = src.local_ref_around([3181.0, 3657.0], 5000.0, 16.0);
        let c = r.search(&screen, 0.04, 0.8, 1.1).expect("candidat");
        let f = Tracker::default().step(&src, &screen, &c).expect("calage");
        println!("{c:?}
{f:?} en {:?}", t.elapsed());
        // Tente du Veilleur (-104603, -36713) -> pixel carte ≈ (3046, 3728) ; à l'écran ≈ (725, 545).
        let (sx, sy) = (a[0] as f32 + (f.origin[0] + 3046.0 * f.scale) * 2.0, a[1] as f32 + (f.origin[1] + 3728.0 * f.scale) * 2.0);
        println!("Tente du Veilleur -> ({sx:.0}, {sy:.0}), échelle {:.3}", f.scale * 2.0);
    }

    /// Chaîne complète comme en direct (eau → luminosité) sur une capture.
    #[test]
    #[ignore]
    fn live_pipeline_on_screenshot() {
        let Ok(img) = image::open(std::env::var("AION2_LIVE_SHOT").unwrap_or_default()) else { return };
        let img = img.to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let a = map_area([0, 0, w as i32, h as i32]);
        let pw = (PANEL_W * a[3] as f32 / 950.0) as usize;
        let cut = |g: Gray| {
            let mut area = Gray { w: a[2] as usize - pw, h: a[3] as usize, px: vec![] };
            for y in a[1] as usize..(a[1] + a[3]) as usize {
                area.px.extend_from_slice(&g.px[y * w + a[0] as usize..y * w + a[0] as usize + area.w]);
            }
            area.shrink(area.w / 2, area.h / 2)
        };
        let wscreen = cut(Gray::water_rgba(w, h, img.as_raw()));
        let lscreen = cut(Gray::lum_rgba(w, h, img.as_raw()));
        let d = crate::petspage::data();
        let mut sources = vec![];
        for m in d.maps.iter().filter(|m| ["1010", "1110", "20", "22", "23"].contains(&m.id.as_str())) {
            let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
            let pack = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse).unwrap();
            sources.push(Arc::new(MapSource::new(&m.id, pack, m.max_zoom, m.tile_size as usize)));
        }
        let (wsrc, wf) = locate(&wscreen, &sources, None).expect("eau");
        println!("eau : {} {wf:?}", wsrc.map_id);
        let pack = crate::net::get_cached("https://cdn-hosted.gaming.tools/aion2/tiles/world_d_a.gtpk").and_then(crate::worldmap::Pack::parse).unwrap();
        let lsrc = MapSource::new_lum("1110", pack, 4, 512);
        let f = Tracker::default().step(&lsrc, &lscreen, &wf).expect("luminosité");
        println!("lum : {f:?}");
        let (scale, origin) = (f.scale * 2.0, [a[0] as f32 + f.origin[0] * 2.0, a[1] as f32 + f.origin[1] * 2.0]);
        let info = d.maps.iter().find(|m| m.id == "1110").unwrap();
        let mut inside = 0;
        let mut total = 0;
        for r in d.resources.get("1110").into_iter().flatten().filter(|r| r.name == "Rubis") {
            for c in r.pos.chunks(2) {
                let px = info.to_pixel(c[0], c[1]);
                let s = [origin[0] + px.x * scale, origin[1] + px.y * scale];
                total += 1;
                if s[0] >= a[0] as f32 && s[1] >= a[1] as f32 && s[0] < (a[0] + a[2]) as f32 && s[1] < (a[1] + a[3]) as f32 {
                    inside += 1;
                }
            }
        }
        println!("rubis à l'écran : {inside} / {total}");
        // Carte déplacée d'un coup (400 px réduits ≈ la moitié de la vue) : le suivi doit tenir.
        let moved = Fit { origin: [f.origin[0] + 400.0, f.origin[1] - 250.0], ..f };
        let t = Instant::now();
        let g = Tracker::default().step(&lsrc, &lscreen, &moved);
        println!("après saut : {g:?} en {:?}", t.elapsed());
        // Zoom simulé : la dernière position connue avait un zoom 2× plus fort (ou plus faible).
        for k in [0.5f32, 2.0] {
            let cx = lscreen.w as f32 / 2.0;
            let cy = lscreen.h as f32 / 2.0;
            let zoomed = Fit { scale: f.scale * k, origin: [cx - (cx - f.origin[0]) * k, cy - (cy - f.origin[1]) * k], ..f };
            let t = Instant::now();
            let g = Tracker::default().step(&lsrc, &lscreen, &zoomed);
            println!("zoom ×{k} : {g:?} en {:?}", t.elapsed());
        }

    }

    #[test]
    #[ignore]
    fn finds_altgard_on_screenshot() {
        let Ok(img) = image::open(std::env::var("AION2_MAP_SHOT").unwrap_or_default()) else { return };
        let img = img.to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let a = map_area([0, 0, w as i32, h as i32]);
        let full = Gray::water_rgba(w, h, img.as_raw());
        let mut area = Gray { w: a[2] as usize, h: a[3] as usize, px: vec![] };
        for y in a[1] as usize..(a[1] + a[3]) as usize {
            area.px.extend_from_slice(&full.px[y * w + a[0] as usize..y * w + (a[0] + a[2]) as usize]);
        }
        let screen = area.shrink(area.w / 2, area.h / 2);
        // Bouton ✕ (même calcul qu'en direct, sur la capture).
        let (cx, cy, r) = (w as i32 - 37, 41, 24);
        let mut bgra = vec![];
        for y in cy - r..cy + r {
            for x in cx - r..cx + r {
                let p = img.get_pixel(x as u32, y as u32).0;
                bgra.extend_from_slice(&[p[2], p[1], p[0], 255]);
            }
        }
        let shot = crate::gamewin::Shot::from_bgra(2 * r, 2 * r, bgra);
        println!("bouton ✕ vu : {}", close_button_in(&shot, r, 1.0));
        let d = crate::petspage::data();
        let t = Instant::now();
        let mut sources = vec![];
        for m in d.maps.iter().filter(|m| ["1010", "1110", "20", "22", "23"].contains(&m.id.as_str())) {
            let url = format!("https://cdn-hosted.gaming.tools/aion2{}", m.tiles);
            let pack = crate::net::get_cached(&url).and_then(crate::worldmap::Pack::parse).unwrap();
            sources.push(Arc::new(MapSource::new(&m.id, pack, m.max_zoom, m.tile_size as usize)));
        }
        println!("préparation {:?}", t.elapsed());
        let t = Instant::now();
        let (src, fit) = locate(&screen, &sources, None).expect("carte reconnue");
        println!("{} {:?} en {:?}", src.map_id, fit, t.elapsed());
        assert_eq!(src.map_id, "1110");
        // Arbre rouge de la Forêt de Purification : ≈ (4590, 3240) sur la carte,
        // ≈ (1390, 385) sur la capture.
        let at = |f: &Fit, x: f32, y: f32| (a[0] as f32 + (f.origin[0] + x * f.scale) * 2.0, a[1] as f32 + (f.origin[1] + y * f.scale) * 2.0);
        let (sx, sy) = at(&fit, 4590.0, 3240.0);
        println!("arbre -> ({sx:.0}, {sy:.0}), échelle {:.3}", fit.scale * 2.0);
        assert!((sx - 1390.0).abs() < 40.0 && (sy - 385.0).abs() < 40.0);
        let t = Instant::now();
        let mut tr = Tracker::default();
        let _ = tr.step(&src, &screen, &fit);
        let again = tr.step(&src, &screen, &fit).expect("suivi");
        println!("suivi {:?} en {:?}", again, t.elapsed());
        // Contrôle visuel : la carte de gaming.tools en damier sur la capture.
        if let Ok(out) = std::env::var("AION2_BLEND") {
            let refimg = image::open(std::env::temp_dir().join("claude").join("gt").join("alt_noflip.png")).unwrap().to_rgba8();
            let mut shot = img.clone();
            let per = 8192.0 / refimg.width() as f32;
            for y in 0..h as u32 {
                for x in 0..w as u32 {
                    let mx = ((x as f32 - a[0] as f32) / 2.0 - again.origin[0]) / again.scale / per;
                    let my = ((y as f32 - a[1] as f32) / 2.0 - again.origin[1]) / again.scale / per;
                    if (x / 60 + y / 60) % 2 == 0 && mx >= 0.0 && my >= 0.0 && (mx as u32) < refimg.width() && (my as u32) < refimg.height() {
                        shot.put_pixel(x, y, *refimg.get_pixel(mx as u32, my as u32));
                    }
                }
            }
            shot.save(out).unwrap();
        }
    }
}
