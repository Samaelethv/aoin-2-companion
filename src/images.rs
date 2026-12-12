//! Images affichées dans l'app (icônes de compétences et d'objets, portraits de
//! familiers) : téléchargées en arrière-plan, gardées en cache disque, puis en
//! texture GPU. `get` ne bloque jamais : `None` tant que l'image arrive.

use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};

pub struct Images {
    textures: HashMap<String, egui::TextureHandle>,
    failed: HashSet<String>,
    asked: HashSet<String>,
    jobs: Sender<(String, egui::Context)>,
    done: Receiver<(String, Result<egui::ColorImage, String>)>,
}

pub fn decode(bytes: &[u8]) -> Result<egui::ColorImage, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Ok(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

impl Default for Images {
    fn default() -> Self {
        let (jobs, rx) = channel::<(String, egui::Context)>();
        let (tx, done) = channel();
        // Deux ouvriers : les petites icônes arrivent vite même pendant un gros téléchargement.
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..2 {
            let (rx, tx) = (rx.clone(), tx.clone());
            std::thread::spawn(move || loop {
                let job = rx.lock().unwrap().recv();
                let Ok((url, ctx)) = job else { break };
                let res = crate::net::get_cached(&url).and_then(|b| decode(&b));
                if tx.send((url, res)).is_err() {
                    break;
                }
                ctx.request_repaint();
            });
        }
        Self { textures: HashMap::new(), failed: HashSet::new(), asked: HashSet::new(), jobs, done }
    }
}

impl Images {
    pub fn get(&mut self, ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
        while let Ok((u, res)) = self.done.try_recv() {
            match res {
                Ok(img) => {
                    let tex = ctx.load_texture(u.clone(), img, egui::TextureOptions::LINEAR);
                    self.textures.insert(u, tex);
                }
                Err(_) => {
                    self.failed.insert(u);
                }
            }
        }
        if url.is_empty() || self.failed.contains(url) {
            return None;
        }
        if let Some(t) = self.textures.get(url) {
            return Some(t.clone());
        }
        if self.asked.insert(url.to_string()) {
            let _ = self.jobs.send((url.to_string(), ctx.clone()));
        }
        None
    }

    /// Icône carrée de `size` points (ou un carré vide tant qu'elle charge).
    pub fn icon(&mut self, ui: &mut egui::Ui, url: Option<&str>, size: f32) -> egui::Response {
        match url.and_then(|u| self.get(ui.ctx(), u)) {
            Some(t) => ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)).rounding(3.0)),
            None => ui.allocate_response(egui::vec2(size, size), egui::Sense::hover()),
        }
    }
}

#[cfg(test)]
mod tests {
    /// Réseau : `cargo test -- --ignored --nocapture decodes_icons`.
    #[test]
    #[ignore]
    fn decodes_icons() {
        for url in [
            "https://assets.playnccdn.com/static-aion2-gamedata/resources/ICON_SO_SKILL_020.png",
            crate::official::skill_icon(14050000).expect("icône aion2.run").as_str(),
        ] {
            let b = crate::net::get_cached(url).unwrap();
            let img = super::decode(&b).unwrap();
            println!("{url} -> {:?}", img.size);
            assert!(img.size[0] >= 32);
        }
    }
}
