//! Page « Carte & familiers » : les 209 familiers (nom, genre, âmes requises), ta
//! progression (possédé, niveau max), et une carte avec les apparitions des
//! monstres qui donnent leur âme et les ressources à récolter, filtrables.
//! Données et cartes : aion2.gaming.tools (instantané `tools/fetch_gamingtools.py`,
//! tuiles et icônes téléchargées au besoin, 1 requête/s, lien affiché).

use crate::images::Images;
use crate::worldmap::{MapInfo, MapView};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

const CDN: &str = "https://cdn-hosted.gaming.tools/aion2";
const PET_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 140, 40);

#[derive(Deserialize)]
pub struct Pet {
    pub id: String,
    pub name: String,
    pub genus: String,
    pub souls: u32,
    /// Niveau max (0 = inconnu, familiers spéciaux : 3 comme les autres).
    #[serde(default, rename = "maxLevel")]
    pub max_level: u32,
    pub icon: String,
    pub npcs: Vec<String>,
}

impl Pet {
    pub fn max_level(&self) -> u32 {
        if self.max_level == 0 { 3 } else { self.max_level }
    }
}

/// Message 0090 envoyé à la connexion : u32, nombre (varint) puis par familier
/// possédé : id u32, id u32, niveau u32 ; puis nombre (varint) et par familier :
/// id u32, âmes récoltées u32.
pub const OP_PETS: u16 = 0x9000;

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct PetsAuto {
    /// Familier -> niveau.
    pub owned: HashMap<String, u32>,
    /// Familier -> âmes récoltées.
    pub souls: HashMap<String, u32>,
    /// Moment du relevé (secondes Unix).
    pub at: i64,
}

pub fn parse_pets(m: &[u8]) -> Option<PetsAuto> {
    let u32_at = |p: usize| m.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let ok = |id: u32| (1000..5000).contains(&id);
    let mut p = 6;
    let n = crate::protocol::varint(m, &mut p)? as usize;
    if n > 2000 {
        return None;
    }
    let mut a = PetsAuto { at: chrono::Local::now().timestamp(), ..Default::default() };
    for _ in 0..n {
        let (id, id2, lvl) = (u32_at(p)?, u32_at(p + 4)?, u32_at(p + 8)?);
        if !ok(id) || id2 != id || lvl > 20 {
            return None;
        }
        a.owned.insert(id.to_string(), lvl);
        p += 12;
    }
    let n = crate::protocol::varint(m, &mut p)? as usize;
    if n > 2000 {
        return None;
    }
    for _ in 0..n {
        let (id, souls) = (u32_at(p)?, u32_at(p + 4)?);
        if !ok(id) {
            return None;
        }
        a.souls.insert(id.to_string(), souls);
        p += 8;
    }
    Some(a)
}

static AUTO: std::sync::Mutex<Option<PetsAuto>> = std::sync::Mutex::new(None);

pub fn publish_auto(a: PetsAuto) {
    *AUTO.lock().unwrap() = Some(a);
}

/// En cours de jeu (sans reconnexion) :
/// - 0d90 : nombre, puis par familier id u32 + âmes gagnées u32 (+1 à chaque âme) ;
/// - 0e90 : nombre, puis par familier id u32 + total d'âmes u32 ;
/// - 0990 : entité varint, id u32, niveau u32 → familier obtenu.
pub const OP_PET_SOUL: u16 = 0x900d;
pub const OP_PET_SOULS_TOTAL: u16 = 0x900e;
pub const OP_PET_GAINED: u16 = 0x9009;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PetEvent {
    Soul(u32, u32),
    SoulsTotal(u32, u32),
    Gained(u32, u32),
}

static EVENTS: std::sync::Mutex<Vec<PetEvent>> = std::sync::Mutex::new(Vec::new());

pub fn parse_pet_event(op: u16, m: &[u8]) -> Vec<PetEvent> {
    let u32_at = |p: usize| m.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let ok = |id: u32| (1000..5000).contains(&id);
    let mut out = vec![];
    match op {
        OP_PET_SOUL | OP_PET_SOULS_TOTAL => {
            let n = *m.get(2).unwrap_or(&0) as usize;
            for k in 0..n.min(64) {
                let (Some(id), Some(v)) = (u32_at(3 + k * 8), u32_at(7 + k * 8)) else { break };
                if !ok(id) || v > 1000 {
                    return vec![];
                }
                out.push(if op == OP_PET_SOUL { PetEvent::Soul(id, v) } else { PetEvent::SoulsTotal(id, v) });
            }
        }
        OP_PET_GAINED => {
            let mut p = 2;
            if crate::protocol::varint(m, &mut p).is_some() {
                if let (Some(id), Some(lvl)) = (u32_at(p), u32_at(p + 4)) {
                    if ok(id) && lvl <= 20 {
                        out.push(PetEvent::Gained(id, lvl));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

pub fn publish_events(ev: Vec<PetEvent>) {
    EVENTS.lock().unwrap().extend(ev);
}

#[derive(Deserialize)]
pub struct SpawnGroup {
    pub npc: String,
    pub name: String,
    pub level: Option<u32>,
    /// Portrait du monstre (chemin sur le CDN de gaming.tools).
    #[serde(default)]
    pub icon: String,
    /// x1, y1, x2, y2… (coordonnées du monde)
    pub pos: Vec<f64>,
}

#[derive(Deserialize)]
pub struct Resource {
    pub name: String,
    pub kind: String,
    pub icon: String,
    pub pos: Vec<f64>,
}

#[derive(Deserialize)]
pub struct PetData {
    pub fetched: String,
    pub maps: Vec<MapInfo>,
    pub pets: Vec<Pet>,
    pub spawns: HashMap<String, Vec<SpawnGroup>>,
    #[serde(default)]
    pub resources: HashMap<String, Vec<Resource>>,
    /// Types de récolte par numéro de modèle (Od, Rubis…).
    #[serde(default)]
    pub gatherables: HashMap<String, Gatherable>,
    /// Repères nommés par carte (kibélisques, entrées de donjon…).
    #[serde(default)]
    pub points: HashMap<String, Vec<Landmark>>,
}

#[derive(Deserialize)]
pub struct Gatherable {
    pub name: String,
    pub kind: String,
}

#[derive(Deserialize)]
pub struct Landmark {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub x: f64,
    pub y: f64,
}

/// Couleur stable par ressource (points sur la carte du jeu).
pub fn resource_color(name: &str) -> egui::Color32 {
    match name {
        "Rubis" => egui::Color32::from_rgb(235, 50, 60),
        "Diamant" => egui::Color32::from_rgb(120, 230, 255),
        "Saphir" => egui::Color32::from_rgb(60, 110, 255),
        "Orichalque" => egui::Color32::from_rgb(230, 170, 60),
        "Od" => egui::Color32::from_rgb(190, 120, 255),
        "Cube caché" => egui::Color32::from_rgb(255, 240, 90),
        _ => {
            let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
            egui::Color32::from_rgb(80 + (h % 160) as u8, 80 + (h / 160 % 160) as u8, 80 + (h / 25600 % 160) as u8)
        }
    }
}

pub fn data() -> &'static PetData {
    static D: OnceLock<PetData> = OnceLock::new();
    D.get_or_init(|| serde_json::from_str(include_str!("data/pets.json")).expect("data/pets.json invalide"))
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
pub enum Tri {
    #[default]
    Tous,
    Oui,
    Non,
}

impl Tri {
    fn label(self) -> &'static str {
        match self {
            Tri::Tous => "Tous",
            Tri::Oui => "Oui",
            Tri::Non => "Non",
        }
    }
    fn keep(self, v: bool) -> bool {
        match self {
            Tri::Tous => true,
            Tri::Oui => v,
            Tri::Non => !v,
        }
    }
}

/// Réglages de la page, gardés entre deux lancements.
#[derive(Serialize, Deserialize, Clone, PartialEq, Default)]
#[serde(default)]
pub struct Prefs {
    pub map: String,
    pub owned: Tri,
    pub max: Tri,
    pub show_pets: bool,
    /// Ressources affichées (par nom).
    pub resources: Vec<String>,
    /// Familiers au niveau max.
    pub maxed: HashSet<String>,
    /// Carte du jeu choisie à la main (vide = automatique).
    pub force_map: String,
}

pub struct PetsPage {
    filter: String,
    genus: String,
    selected: Option<usize>,
    /// Âmes obtenues par familier (sauvegardé dans pets_progress.json).
    progress: HashMap<String, u32>,
    saved: HashMap<String, u32>,
    prefs: Prefs,
    saved_prefs: Prefs,
    map: Option<MapView>,
    icons: Images,
    /// Relevé automatique (trafic du jeu), gardé dans pets_auto.json.
    auto: Option<PetsAuto>,
}

impl Default for PetsPage {
    fn default() -> Self {
        let progress: HashMap<String, u32> = crate::storage::load_json("pets_progress.json");
        let mut prefs: Prefs = crate::storage::load_json("map_prefs.json");
        if prefs.map.is_empty() {
            prefs.map = "1010".into();
            prefs.show_pets = true;
        }
        Self {
            filter: String::new(),
            genus: String::new(),
            selected: None,
            saved: progress.clone(),
            progress,
            saved_prefs: prefs.clone(),
            prefs,
            map: None,
            icons: Images::default(),
            auto: crate::storage::load_json::<Option<PetsAuto>>("pets_auto.json"),
        }
    }
}

impl PetsPage {
    /// Pour les captures de vérification : `AION2_TEST_PET=<id>` présélectionne un familier.
    pub fn preselect(&mut self, id: &str) {
        self.selected = data().pets.iter().position(|p| p.id == id);
        if let Some(p) = self.selected.map(|i| &data().pets[i]) {
            if let Some((m, _)) = Self::maps_for(p).first() {
                self.prefs.map = m.id.clone();
            }
        }
    }

    /// Reprend le relevé du jeu s'il en est arrivé un.
    pub fn poll_auto(&mut self) {
        let mut changed = false;
        if let Some(a) = AUTO.lock().unwrap().take() {
            self.auto = Some(a);
            changed = true;
        }
        let events: Vec<PetEvent> = std::mem::take(&mut *EVENTS.lock().unwrap());
        for e in &events {
            let id = match e {
                PetEvent::Soul(id, _) | PetEvent::SoulsTotal(id, _) | PetEvent::Gained(id, _) => *id,
            };
            let name = data().pets.iter().find(|p| p.id == id.to_string()).map(|p| p.name.clone());
            crate::idlib::record("familier", id, name, None, None);
        }
        if !events.is_empty() {
            let a = self.auto.get_or_insert_with(PetsAuto::default);
            for e in events {
                match e {
                    PetEvent::Soul(id, n) => *a.souls.entry(id.to_string()).or_default() += n,
                    PetEvent::SoulsTotal(id, n) => {
                        a.souls.insert(id.to_string(), n);
                    }
                    PetEvent::Gained(id, lvl) => {
                        a.owned.insert(id.to_string(), lvl.max(1));
                    }
                }
            }
            a.at = chrono::Local::now().timestamp();
            changed = true;
        }
        if changed {
            let _ = crate::storage::save_json("pets_auto.json", &self.auto);
        }
    }

    fn level(&self, p: &Pet) -> Option<u32> {
        self.auto.as_ref().and_then(|a| a.owned.get(&p.id).copied())
    }

    fn owned_souls(&self, p: &Pet) -> u32 {
        match &self.auto {
            Some(a) if a.owned.contains_key(&p.id) => p.souls,
            Some(a) => a.souls.get(&p.id).copied().unwrap_or(0).min(p.souls),
            None => self.progress.get(&p.id).copied().unwrap_or(0).min(p.souls),
        }
    }

    fn is_owned(&self, p: &Pet) -> bool {
        match &self.auto {
            Some(a) => a.owned.contains_key(&p.id),
            None => p.souls > 0 && self.owned_souls(p) >= p.souls,
        }
    }

    fn is_max(&self, p: &Pet) -> bool {
        match self.level(p) {
            Some(l) => l >= p.max_level(),
            None => self.prefs.maxed.contains(&p.id),
        }
    }

    fn passes(&self, p: &Pet, f: &str) -> bool {
        let d = data();
        (self.genus.is_empty() || p.genus == self.genus)
            && self.prefs.owned.keep(self.is_owned(p))
            && self.prefs.max.keep(self.is_max(p))
            && (f.is_empty()
                || p.name.to_lowercase().contains(f)
                || d.spawns.values().flatten().any(|g| p.npcs.contains(&g.npc) && g.name.to_lowercase().contains(f)))
    }

    /// Cartes où apparaissent les monstres d'un familier, avec le nombre de points.
    fn maps_for(pet: &Pet) -> Vec<(&'static MapInfo, usize)> {
        let d = data();
        let mut v: Vec<(&MapInfo, usize)> = d
            .maps
            .iter()
            .map(|m| {
                let n = d.spawns.get(&m.id).map_or(0, |gs| gs.iter().filter(|g| pet.npcs.contains(&g.npc)).map(|g| g.pos.len() / 2).sum());
                (m, n)
            })
            .filter(|(_, n)| *n > 0)
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1));
        v
    }

    fn list_ui(&mut self, ui: &mut egui::Ui) {
        let d = data();
        ui.heading("Familiers");
        let done = d.pets.iter().filter(|p| self.is_owned(p)).count();
        let maxed = d.pets.iter().filter(|p| self.is_owned(p) && self.is_max(p)).count();
        ui.label(format!("{done} / {} possédés · {maxed} au niveau max", d.pets.len()));
        match &self.auto {
            Some(a) => {
                let when = chrono::TimeZone::timestamp_opt(&chrono::Local, a.at, 0).single().map_or(String::new(), |t| t.format("%d/%m %H:%M").to_string());
                ui.weak(format!("Lu automatiquement dans le jeu ({when}).")).on_hover_text("Se met à jour à chaque connexion de ton personnage, écoute active");
            }
            None => {
                ui.weak("Connecte ton perso (écoute active) : tes familiers seront lus tout seuls.");
            }
        }
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Chercher un familier ou un monstre…"));
        ui.horizontal(|ui| {
            let mut genres: Vec<&str> = d.pets.iter().map(|p| p.genus.as_str()).collect();
            genres.sort();
            genres.dedup();
            egui::ComboBox::from_id_salt("genus")
                .selected_text(if self.genus.is_empty() { "Tous les genres" } else { &self.genus })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.genus, String::new(), "Tous les genres");
                    for g in genres {
                        ui.selectable_value(&mut self.genus, g.to_string(), g);
                    }
                });
        });
        ui.horizontal(|ui| {
            for (label, v, id) in [("Possédé", &mut self.prefs.owned, "owned"), ("Niveau max", &mut self.prefs.max, "max")] {
                ui.label(label);
                egui::ComboBox::from_id_salt(id).width(56.0).selected_text(v.label()).show_ui(ui, |ui| {
                    for t in [Tri::Tous, Tri::Oui, Tri::Non] {
                        ui.selectable_value(v, t, t.label());
                    }
                });
            }
        });
        ui.separator();
        let f = self.filter.to_lowercase();
        let rows: Vec<usize> = (0..d.pets.len()).filter(|&i| self.passes(&d.pets[i], &f)).collect();
        if self.selected.is_some() && ui.button("✖ Montrer tous les familiers filtrés sur la carte").clicked() {
            self.selected = None;
        }
        egui::ScrollArea::vertical().id_salt("pets_scroll").show_rows(ui, 34.0, rows.len(), |ui, range| {
            for &i in &rows[range] {
                let p = &d.pets[i];
                let owned = self.owned_souls(p);
                let complete = self.is_owned(p);
                ui.horizontal(|ui| {
                    self.icons.icon(ui, Some(&format!("{CDN}{}", p.icon)), 30.0);
                    let label = egui::RichText::new(&p.name).color(if complete { egui::Color32::from_rgb(110, 210, 110) } else { ui.visuals().text_color() });
                    if ui.selectable_label(self.selected == Some(i), label).clicked() {
                        self.selected = Some(i);
                        if let Some((m, _)) = Self::maps_for(p).first() {
                            if self.prefs.map != m.id {
                                self.prefs.map = m.id.clone();
                            }
                            self.map = None;
                        }
                    }
                    let level = self.level(p);
                    let auto = self.auto.is_some();
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if auto {
                            match level {
                                Some(l) => {
                                    let c = if l >= p.max_level() { egui::Color32::from_rgb(240, 200, 70) } else { ui.visuals().text_color() };
                                    ui.label(egui::RichText::new(format!("niv. {l}/{}", p.max_level())).color(c));
                                }
                                None => {
                                    ui.label(format!("{owned}/{} âmes", p.souls));
                                }
                            }
                            return;
                        }
                        let mut max = self.prefs.maxed.contains(&p.id);
                        if ui.toggle_value(&mut max, "⭐").on_hover_text("Niveau max").changed() {
                            if max {
                                self.prefs.maxed.insert(p.id.clone());
                            } else {
                                self.prefs.maxed.remove(&p.id);
                            }
                        }
                        if ui.small_button("+").clicked() {
                            self.progress.insert(p.id.clone(), (owned + 1).min(p.souls));
                        }
                        ui.label(format!("{owned}/{}", p.souls)).on_hover_text("Âmes obtenues (complet = possédé)");
                        if ui.small_button("−").clicked() {
                            self.progress.insert(p.id.clone(), owned.saturating_sub(1));
                        }
                    });
                });
            }
        });
    }

    /// Points à poser sur la carte DU JEU (mêmes filtres que la page) :
    /// (coordonnées monde, couleur, rayon).
    pub fn ingame_points(&mut self, map_id: &str) -> Vec<([f64; 2], egui::Color32, f32, String)> {
        self.poll_auto();
        let d = data();
        let mut out = vec![];
        let f = self.filter.to_lowercase();
        if self.prefs.show_pets || self.selected.is_some() {
            let npcs: HashSet<&str> = match self.selected.map(|i| &d.pets[i]) {
                Some(p) => p.npcs.iter().map(|n| n.as_str()).collect(),
                None => d.pets.iter().filter(|p| self.passes(p, &f)).flat_map(|p| p.npcs.iter().map(|n| n.as_str())).collect(),
            };
            for g in d.spawns.get(map_id).into_iter().flatten().filter(|g| npcs.contains(g.npc.as_str())) {
                let icon = if g.icon.is_empty() { String::new() } else { format!("{CDN}{}", g.icon) };
                out.extend(g.pos.chunks(2).map(|c| ([c[0], c[1]], PET_COLOR, 4.0, icon.clone())));
            }
        }
        // Cubes cachés présents en ce moment (vus dans le trafic) : toujours affichés.
        let cube_icon = d.resources.get(map_id).into_iter().flatten().find(|r| r.kind == "cube").map(|r| format!("{CDN}{}", r.icon)).unwrap_or_default();
        for c in crate::cubes::active().iter().filter(|c| c.map_id == map_id) {
            out.push(([c.pos[0], c.pos[1]], egui::Color32::from_rgb(255, 214, 90), 9.0, cube_icon.clone()));
        }
        for r in d.resources.get(map_id).into_iter().flatten().filter(|r| self.prefs.resources.contains(&r.name)) {
            let c = resource_color(&r.name);
            let icon = format!("{CDN}{}", r.icon);
            out.extend(r.pos.chunks(2).map(|p| ([p[0], p[1]], c, 5.0, icon.clone())));
        }
        out
    }

    /// Panneau de filtres posé à droite de la carte du jeu.
    /// Carte choisie à la main dans le panneau (None = automatique).
    pub fn forced_map(&self) -> Option<String> {
        (!self.prefs.force_map.is_empty()).then(|| self.prefs.force_map.clone())
    }

    pub fn ingame_filters(&mut self, ui: &mut egui::Ui, map_id: &str) {
        let d = data();
        ui.heading("Filtres de la carte");
        ui.label("Carte :");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.prefs.force_map, String::new(), "Auto");
            for m in d.maps.iter().filter(|m| d.spawns.get(&m.id).is_some_and(|v| !v.is_empty()) || d.resources.get(&m.id).is_some_and(|v| v.len() > 3)) {
                ui.selectable_value(&mut self.prefs.force_map, m.id.clone(), &m.name);
            }
        });
        ui.separator();
        if let Some(p) = self.selected.map(|i| &d.pets[i]) {
            ui.horizontal(|ui| {
                ui.label(format!("Familier : {}", p.name));
                if ui.small_button("✖").on_hover_text("Revenir à tous les familiers filtrés").clicked() {
                    self.selected = None;
                }
            });
        }
        ui.checkbox(&mut self.prefs.show_pets, egui::RichText::new("Monstres à âme").color(PET_COLOR));
        for (label, v) in [("Possédé", &mut self.prefs.owned), ("Niveau max", &mut self.prefs.max)] {
            ui.horizontal(|ui| {
                ui.label(label);
                for t in [Tri::Tous, Tri::Oui, Tri::Non] {
                    ui.selectable_value(v, t, t.label());
                }
            });
        }
        ui.separator();
        let mut names: Vec<&str> = d.resources.get(map_id).into_iter().flatten().map(|r| r.name.as_str()).collect();
        names.sort();
        names.dedup();
        ui.horizontal(|ui| {
            ui.strong("Ressources");
            if ui.small_button("Tout").clicked() {
                for n in &names {
                    if !self.prefs.resources.iter().any(|r| r == n) {
                        self.prefs.resources.push(n.to_string());
                    }
                }
            }
            if ui.small_button("Rien").clicked() {
                self.prefs.resources.retain(|r| !names.contains(&r.as_str()));
            }
        });
        if names.is_empty() {
            ui.weak("Aucune ressource connue ici.");
        }
        let icons: HashMap<&str, &str> = d.resources.get(map_id).into_iter().flatten().map(|r| (r.name.as_str(), r.icon.as_str())).collect();
        egui::ScrollArea::vertical().max_height(ui.available_height() - 4.0).show(ui, |ui| {
            for n in names {
                ui.horizontal(|ui| {
                    let url = icons.get(n).map(|i| format!("{CDN}{i}"));
                    self.icons.icon(ui, url.as_deref(), 18.0);
                    let mut on = self.prefs.resources.iter().any(|r| r == n);
                    if ui.checkbox(&mut on, n).changed() {
                        if on {
                            self.prefs.resources.push(n.to_string());
                        } else {
                            self.prefs.resources.retain(|r| r != n);
                        }
                    }
                });
            }
        });
        if self.prefs != self.saved_prefs && crate::storage::save_json("map_prefs.json", &self.prefs).is_ok() {
            self.saved_prefs = self.prefs.clone();
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, ingame_status: &str) {
        self.poll_auto();
        let d = data();
        egui::SidePanel::left("pets_list").resizable(true).default_width(340.0).show(ctx, |ui| self.list_ui(ui));

        egui::CentralPanel::default().show(ctx, |ui| {
            // Carte et calques.
            let info = d.maps.iter().find(|m| m.id == self.prefs.map).unwrap_or(&d.maps[0]);
            let res_names: BTreeMap<String, String> = d
                .resources
                .get(&info.id)
                .map(|rs| rs.iter().map(|r| (r.name.clone(), r.icon.clone())).collect())
                .unwrap_or_default();
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("map").selected_text(&info.name).show_ui(ui, |ui| {
                    for m in &d.maps {
                        let n = d.spawns.get(&m.id).map_or(0, |v| v.len()) + d.resources.get(&m.id).map_or(0, |v| v.len());
                        if n > 0 && ui.selectable_label(m.id == info.id, &m.name).clicked() {
                            self.prefs.map = m.id.clone();
                        }
                    }
                });
                ui.checkbox(&mut self.prefs.show_pets, egui::RichText::new("Monstres à âme").color(PET_COLOR));
                ui.menu_button(format!("Ressources ({}) ⏷", self.prefs.resources.iter().filter(|r| res_names.contains_key(*r)).count()), |ui| {
                    ui.horizontal(|ui| {
                        if ui.small_button("Tout").clicked() {
                            for n in res_names.keys() {
                                if !self.prefs.resources.contains(n) {
                                    self.prefs.resources.push(n.clone());
                                }
                            }
                        }
                        if ui.small_button("Rien").clicked() {
                            self.prefs.resources.retain(|r| !res_names.contains_key(r));
                        }
                    });
                    if res_names.is_empty() {
                        ui.weak("Pas de ressources connues sur cette carte.");
                    }
                    for (name, icon) in &res_names {
                        ui.horizontal(|ui| {
                            self.icons.icon(ui, Some(&format!("{CDN}{icon}")), 18.0);
                            let mut on = self.prefs.resources.contains(name);
                            if ui.checkbox(&mut on, name).changed() {
                                if on {
                                    self.prefs.resources.push(name.clone());
                                } else {
                                    self.prefs.resources.retain(|r| r != name);
                                }
                            }
                        });
                    }
                });
                if !ingame_status.is_empty() {
                    ui.separator();
                    ui.label(egui::RichText::new(format!("Carte en jeu : {ingame_status}")).weak());
                }
                ui.hyperlink_to("Données : aion2.gaming.tools", "https://aion2.gaming.tools/fr/map");
                ui.weak(format!("({})", d.fetched));
            });

            // Familier choisi : sa fiche.
            let selected = self.selected.map(|i| &d.pets[i]);
            if let Some(p) = selected {
                ui.horizontal(|ui| {
                    self.icons.icon(ui, Some(&format!("{CDN}{}", p.icon)), 40.0);
                    ui.vertical(|ui| {
                        ui.strong(format!("{} · {} · {} / {} âmes", p.name, p.genus, self.owned_souls(p), p.souls));
                        let mut v: Vec<String> = d
                            .spawns
                            .values()
                            .flatten()
                            .filter(|g| p.npcs.contains(&g.npc))
                            .map(|g| format!("{}{}", g.name, g.level.map_or(String::new(), |l| format!(" (niv. {l})"))))
                            .collect();
                        v.sort();
                        v.dedup();
                        if v.is_empty() {
                            ui.weak("Âme non obtenue sur des monstres de zone (boutique, événement ou donjon).");
                        } else {
                            let maps: Vec<String> = Self::maps_for(p).iter().map(|(m, n)| format!("{} ({n})", m.name)).collect();
                            ui.label(format!("Âme sur : {} — {}", v.join(", "), maps.join(", ")));
                        }
                    });
                });
            }

            if self.map.as_ref().map_or(true, |v| v.info.id != info.id) {
                self.map = Some(MapView::new(info.clone(), ctx));
                // Centre la vue sur les apparitions du familier choisi.
                if let Some(p) = selected {
                    let pts: Vec<egui::Pos2> = d
                        .spawns
                        .get(&info.id)
                        .map(|gs| gs.iter().filter(|g| p.npcs.contains(&g.npc)).flat_map(|g| g.pos.chunks(2).map(|c| info.to_pixel(c[0], c[1]))).collect())
                        .unwrap_or_default();
                    if !pts.is_empty() {
                        let c = pts.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / pts.len() as f32;
                        self.map.as_mut().unwrap().focus(c.to_pos2());
                    }
                }
            }

            // Points à dessiner : (position monde, texte, icône éventuelle).
            let f = self.filter.to_lowercase();
            let mut pet_pts: Vec<(&SpawnGroup, String)> = vec![];
            if self.prefs.show_pets || selected.is_some() {
                let pets: Vec<&Pet> = match selected {
                    Some(p) => vec![p],
                    None => d.pets.iter().filter(|p| self.passes(p, &f)).collect(),
                };
                let mut by_npc: HashMap<&str, Vec<&str>> = HashMap::new();
                for p in &pets {
                    for n in &p.npcs {
                        by_npc.entry(n.as_str()).or_default().push(&p.name);
                    }
                }
                for g in d.spawns.get(&info.id).into_iter().flatten() {
                    if let Some(names) = by_npc.get(g.npc.as_str()) {
                        let lvl = g.level.map_or(String::new(), |l| format!(" · niv. {l}"));
                        pet_pts.push((g, format!("{}{lvl}\nÂme : {}", g.name, names.join(", "))));
                    }
                }
            }
            let res: Vec<(&Resource, Option<egui::TextureHandle>)> = d
                .resources
                .get(&info.id)
                .into_iter()
                .flatten()
                .filter(|r| self.prefs.resources.contains(&r.name))
                .map(|r| (r, self.icons.get(ctx, &format!("{CDN}{}", r.icon))))
                .collect();

            let Some(view) = self.map.as_mut() else { return };
            let hover = ui.input(|i| i.pointer.hover_pos());
            view.show(ui, |painter, to_screen, scale| {
                let mut near: Option<(f32, String)> = None;
                let mut check = |s: egui::Pos2, text: &dyn Fn() -> String| {
                    if let Some(h) = hover {
                        let dist = h.distance(s);
                        if dist < 12.0 && near.as_ref().map_or(true, |(d0, _)| dist < *d0) {
                            near = Some((dist, text()));
                        }
                    }
                };
                let rad = (2.0 + scale * 12.0).clamp(2.0, 7.0);
                for (g, text) in &pet_pts {
                    for c in g.pos.chunks(2) {
                        let s = to_screen(info.to_pixel(c[0], c[1]));
                        painter.circle(s, rad, PET_COLOR, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(30, 20, 10)));
                        check(s, &|| text.clone());
                    }
                }
                let size = (8.0 + scale * 40.0).clamp(12.0, 22.0);
                for (r, tex) in &res {
                    for c in r.pos.chunks(2) {
                        let s = to_screen(info.to_pixel(c[0], c[1]));
                        match tex {
                            Some(t) => {
                                painter.image(t.id(), egui::Rect::from_center_size(s, egui::vec2(size, size)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                            }
                            None => {
                                painter.circle_filled(s, 4.0, egui::Color32::from_rgb(90, 200, 255));
                            }
                        }
                        check(s, &|| format!("{} ({})", r.name, r.kind));
                    }
                }
                if let (Some((_, text)), Some(h)) = (near, hover) {
                    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(14.0), egui::Color32::WHITE);
                    let rect = egui::Rect::from_min_size(h + egui::vec2(12.0, -10.0), galley.size() + egui::vec2(10.0, 6.0));
                    painter.rect_filled(rect, 4.0, egui::Color32::from_black_alpha(220));
                    painter.galley(rect.min + egui::vec2(5.0, 3.0), galley, egui::Color32::WHITE);
                }
            });
        });

        if self.progress != self.saved && crate::storage::save_json("pets_progress.json", &self.progress).is_ok() {
            self.saved = self.progress.clone();
        }
        if self.prefs != self.saved_prefs && crate::storage::save_json("map_prefs.json", &self.prefs).is_ok() {
            self.saved_prefs = self.prefs.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    /// Capture de connexion de l'utilisateur (18/10) : 57 familiers possédés.
    #[test]
    fn reads_owned_pets_from_login() {
        let Some(dir) = std::env::var_os("APPDATA") else { return };
        let path = std::path::Path::new(&dir).join("aion2-companion").join("captures").join("2026-10-18_07-34-10_5min.a2cap");
        let Ok(cap) = crate::capfile::Capture::load(&path) else { return };
        let mut found = None;
        for (_, s) in cap.streams.iter().filter(|(k, _)| k.1 == crate::capfile::S2C) {
            if let Some((msgs, _)) = crate::protocol::split(s) {
                let mut out = vec![];
                for m in msgs {
                    crate::protocol::decode(m, &mut out, 0);
                }
            }
            if let Some(a) = super::AUTO.lock().unwrap().take() {
                found = Some(a);
            }
        }
        let a = found.expect("message 0090 décodé");
        assert_eq!(a.owned.len(), 57);
        assert_eq!(a.owned.get("1204"), Some(&3)); // Pagati niveau 3
        assert_eq!(a.souls.get("1002"), Some(&2)); // Ouvrier Krall : 2 âmes
    }

    #[test]
    fn parses_live_pet_messages() {
        use super::*;
        let soul = [0x0d, 0x90, 2, 0xf7, 3, 0, 0, 1, 0, 0, 0, 0x60, 4, 0, 0, 1, 0, 0, 0];
        assert_eq!(parse_pet_event(OP_PET_SOUL, &soul), vec![PetEvent::Soul(1015, 1), PetEvent::Soul(1120, 1)]);
        let total = [0x0e, 0x90, 1, 0xb2, 4, 0, 0, 5, 0, 0, 0];
        assert_eq!(parse_pet_event(OP_PET_SOULS_TOTAL, &total), vec![PetEvent::SoulsTotal(1202, 5)]);
        let gained = [0x09, 0x90, 0xd3, 0x38, 0xb2, 4, 0, 0, 1, 0, 0, 0, 2, 5, 0, 0, 0];
        assert_eq!(parse_pet_event(OP_PET_GAINED, &gained), vec![PetEvent::Gained(1202, 1)]);
    }
}
