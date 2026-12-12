//! Cartes du jeu (tuiles de aion2.gaming.tools) avec déplacement et zoom.
//!
//! Paquet `.gtpk` : « GTPK », version u32, nombre de tuiles u32, taille de tuile
//! u32, zoom min u32, zoom max u32, largeur u32, hauteur u32, taille d'entrée u32
//! (24), début de l'index u32 ; puis par tuile : zoom u32, x u32, y u32,
//! position u64, longueur u32 → image WebP de `taille de tuile` pixels.

use eframe::egui;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Deserialize, Clone, Debug)]
pub struct Bounds {
    #[serde(rename = "minX")]
    pub min_x: f64,
    #[serde(rename = "minY")]
    pub min_y: f64,
    #[serde(rename = "maxX")]
    pub max_x: f64,
    #[serde(rename = "maxY")]
    pub max_y: f64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MapInfo {
    pub id: String,
    pub name: String,
    /// elyos, asmodian ou abyss.
    #[allow(dead_code)]
    pub group: String,
    pub tiles: String,
    pub width: u32,
    pub height: u32,
    pub tile_size: u32,
    pub max_zoom: u32,
    pub bounds: Bounds,
}

impl MapInfo {
    /// Coordonnées du monde → pixels de l'image pleine résolution (0..largeur).
    pub fn to_pixel(&self, x: f64, y: f64) -> egui::Pos2 {
        let b = &self.bounds;
        egui::pos2(
            ((x - b.min_x) / (b.max_x - b.min_x) * self.width as f64) as f32,
            // Pas d'inversion : y du monde croît vers le bas de l'image (vérifié sur
            // Altgard : étiquettes et donjons tombent sur la terre ferme).
            ((y - b.min_y) / (b.max_y - b.min_y) * self.height as f64) as f32,
        )
    }

    /// Pixels de l'image pleine résolution → coordonnées du monde.
    pub fn to_world(&self, px: f32, py: f32) -> [f64; 2] {
        let b = &self.bounds;
        [
            b.min_x + px as f64 / self.width as f64 * (b.max_x - b.min_x),
            b.min_y + py as f64 / self.height as f64 * (b.max_y - b.min_y),
        ]
    }
}

pub struct Pack {
    data: Vec<u8>,
    index: HashMap<(u32, u32, u32), (usize, usize)>,
}

impl Pack {
    pub fn parse(data: Vec<u8>) -> Result<Pack, String> {
        let u32_at = |o: usize| -> Result<u32, String> {
            Ok(u32::from_le_bytes(data.get(o..o + 4).ok_or("paquet de tuiles tronqué")?.try_into().unwrap()))
        };
        if data.get(..4) != Some(b"GTPK") {
            return Err("ce n'est pas un paquet de tuiles".into());
        }
        let (count, entry, start) = (u32_at(8)? as usize, u32_at(32)? as usize, u32_at(36)? as usize);
        let mut index = HashMap::new();
        for i in 0..count {
            let o = start + i * entry;
            let off = u64::from_le_bytes(data.get(o + 12..o + 20).ok_or("index tronqué")?.try_into().unwrap()) as usize;
            index.insert((u32_at(o)?, u32_at(o + 4)?, u32_at(o + 8)?), (off, u32_at(o + 20)? as usize));
        }
        Ok(Pack { data, index })
    }

    pub fn tile(&self, z: u32, x: u32, y: u32) -> Option<&[u8]> {
        let (o, l) = *self.index.get(&(z, x, y))?;
        self.data.get(o..o + l)
    }
}

/// Une carte affichable : paquet téléchargé en arrière-plan, tuiles décodées à la demande.
pub struct MapView {
    pub info: MapInfo,
    pack: Arc<Mutex<Option<Result<Pack, String>>>>,
    tiles: HashMap<(u32, u32, u32), Option<egui::TextureHandle>>,
    /// Centre de la vue (pixels pleine résolution) et zoom (points écran par pixel).
    center: egui::Pos2,
    scale: f32,
    fitted: bool,
}

impl MapView {
    pub fn new(info: MapInfo, ctx: &egui::Context) -> MapView {
        let pack: Arc<Mutex<Option<Result<Pack, String>>>> = Arc::default();
        let url = format!("https://cdn-hosted.gaming.tools/aion2{}", info.tiles);
        let (p, ctx) = (pack.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = crate::net::get_cached(&url).and_then(Pack::parse);
            *p.lock().unwrap() = Some(r);
            ctx.request_repaint();
        });
        let center = egui::pos2(info.width as f32 / 2.0, info.height as f32 / 2.0);
        MapView { info, pack, tiles: HashMap::new(), center, scale: 0.1, fitted: false }
    }

    pub fn focus(&mut self, px: egui::Pos2) {
        self.center = px;
    }

    /// Dessine la carte puis appelle `overlay(painter, vers_écran)` pour les points.
    pub fn show(&mut self, ui: &mut egui::Ui, overlay: impl FnOnce(&egui::Painter, &dyn Fn(egui::Pos2) -> egui::Pos2, f32)) {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(18, 20, 24));
        if !self.fitted {
            self.scale = (rect.width() / self.info.width as f32).min(rect.height() / self.info.height as f32);
            self.fitted = true;
        }
        if resp.dragged() {
            self.center -= resp.drag_delta() / self.scale;
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                // Zoom autour du curseur.
                let mouse = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                let before = self.center + (mouse - rect.center()) / self.scale;
                self.scale = (self.scale * (1.0 + scroll * 0.0015)).clamp(0.02, 4.0);
                self.center = before - (mouse - rect.center()) / self.scale;
            }
        }
        let to_screen = |p: egui::Pos2| rect.center() + (p - self.center) * self.scale;

        let state = self.pack.lock().unwrap();
        match state.as_ref() {
            None => {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Téléchargement de la carte…", egui::FontId::proportional(16.0), egui::Color32::GRAY);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            }
            Some(Err(e)) => {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(14.0), egui::Color32::LIGHT_RED);
            }
            Some(Ok(pack)) => {
                // Niveau de tuiles : à l'échelle 1 le plus détaillé, puis un cran de
                // moins à chaque division par deux (une tuile ≈ sa taille réelle à l'écran).
                let full = self.info.width.max(self.info.height) as f32;
                let drop = (1.0 / self.scale).log2().ceil().max(0.0) as u32;
                let z = self.info.max_zoom.saturating_sub(drop);
                let tile_px = self.info.tile_size as f32 * 2f32.powi((self.info.max_zoom - z) as i32);
                let n = (full / tile_px).ceil() as u32;
                let mut decoded = 0;
                for ty in 0..n {
                    for tx in 0..n {
                        let r = egui::Rect::from_min_size(
                            to_screen(egui::pos2(tx as f32 * tile_px, ty as f32 * tile_px)),
                            egui::vec2(tile_px, tile_px) * self.scale,
                        );
                        if !r.intersects(rect) {
                            continue;
                        }
                        let key = (z, tx, ty);
                        if !self.tiles.contains_key(&key) && decoded < 6 {
                            decoded += 1;
                            let tex = pack
                                .tile(z, tx, ty)
                                .and_then(|b| crate::images::decode(b).ok())
                                .map(|img| ui.ctx().load_texture(format!("tile-{}-{z}-{tx}-{ty}", self.info.id), img, egui::TextureOptions::LINEAR));
                            self.tiles.insert(key, tex);
                        }
                        match self.tiles.get(&key) {
                            Some(Some(t)) => {
                                painter.image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                            }
                            Some(None) => {}
                            None => ui.ctx().request_repaint(),
                        }
                    }
                }
            }
        }
        drop(state);
        overlay(&painter, &to_screen, self.scale);
    }
}

#[cfg(test)]
mod tests {
    /// Paquet d'Altgard téléchargé dans %TEMP%\claude\gt (voir tools/fetch_gamingtools.py).
    #[test]
    #[ignore]
    fn reads_altgard_pack() {
        let Ok(data) = std::fs::read(std::env::temp_dir().join("claude").join("gt").join("altgard.gtpk")) else { return };
        let pack = super::Pack::parse(data).unwrap();
        assert_eq!(pack.index.len(), 341);
        let img = crate::images::decode(pack.tile(4, 15, 15).expect("tuile 4/15/15")).unwrap();
        assert_eq!(img.size, [512, 512]);
    }
}
