//! Page « Journaliers » : compteurs d'entrées lus dans le trafic du jeu et liste
//! de tâches quotidiennes / hebdomadaires qui se décoche toute seule.
//!
//! Message 0b61 (envoyé à la connexion) : nombre varint, puis par compteur
//! type u8 · numéro u32 · valeur (type 4 = varint, 1 = u64, 0 = rien).
//! 60000001 = Énergie Od ; 6000xxyy = récompenses de boss restantes de
//! l'expédition xx (noms : aion2.gaming.tools, `tools/fetch_dailies.py`).

use crate::images::Images;
use chrono::{Datelike, Local, TimeZone};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub const OP_COUNTERS: u16 = 0x610b;
const CDN: &str = "https://cdn-hosted.gaming.tools/aion2";
pub const OD_ENERGY: u32 = 60000001;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Counter {
    pub kind: u8,
    pub id: u32,
    pub value: Option<u64>,
}

pub fn parse_counters(m: &[u8]) -> Option<Vec<Counter>> {
    let mut p = 2;
    let n = crate::protocol::varint(m, &mut p)? as usize;
    if n > 2000 {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let kind = *m.get(p)?;
        let id = u32::from_le_bytes(m.get(p + 1..p + 5)?.try_into().ok()?);
        p += 5;
        let value = match kind {
            4 => Some(crate::protocol::varint(m, &mut p)?),
            1 => {
                let v = u64::from_le_bytes(m.get(p..p + 8)?.try_into().ok()?);
                p += 8;
                Some(v)
            }
            0 => None,
            _ => return None,
        };
        out.push(Counter { kind, id, value });
    }
    Some(out)
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Snapshot {
    /// Horodatage local (secondes Unix) du relevé.
    pub at: i64,
    pub counters: Vec<Counter>,
}

/// Dernier relevé reçu par le décodeur réseau (lu par la page).
static LATEST: Mutex<Option<Snapshot>> = Mutex::new(None);

pub fn publish(counters: Vec<Counter>) {
    *LATEST.lock().unwrap() = Some(Snapshot { at: Local::now().timestamp(), counters });
}

#[derive(Deserialize)]
pub struct Named {
    pub name: String,
    #[serde(default)]
    pub difficulty: String,
    pub group: String,
    #[serde(default)]
    pub cost: u32,
    #[serde(default)]
    pub icon: String,
}

#[derive(Deserialize)]
struct NamesFile {
    counters: HashMap<String, Named>,
}

fn names() -> &'static HashMap<String, Named> {
    static N: OnceLock<HashMap<String, Named>> = OnceLock::new();
    N.get_or_init(|| serde_json::from_str::<NamesFile>(include_str!("data/dailies.json")).map(|f| f.counters).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Task {
    pub label: String,
    pub weekly: bool,
    /// Moment (secondes Unix) où la case a été cochée.
    pub done_at: Option<i64>,
}

fn default_tasks() -> Vec<Task> {
    let t = |label: &str, weekly| Task { label: label.into(), weekly, done_at: None };
    vec![
        t("Dépenser l'Énergie Od (expéditions)", false),
        t("Donjon quotidien", false),
        t("Cauchemar", false),
        t("Épreuve d'éveil", false),
        t("Arène", false),
        t("Quêtes quotidiennes", false),
        t("Transcendance (Base de Recherche Deus, Arkanis Fragmenté)", true),
        t("Donjons de groupe : récompenses de boss", true),
        t("Points d'Abysse", true),
    ]
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct State {
    pub tasks: Vec<Task>,
    /// Heure de la réinitialisation quotidienne (heure locale).
    pub daily_hour: u32,
    /// Réinitialisation hebdomadaire : mercredi à cette heure (gaming.tools : 16 h).
    pub weekly_hour: u32,
    pub last: Option<Snapshot>,
    /// Noms donnés à la main aux compteurs pas encore identifiés.
    pub labels: HashMap<u32, String>,
}

impl Default for State {
    fn default() -> Self {
        Self { tasks: default_tasks(), daily_hour: 6, weekly_hour: 16, last: None, labels: HashMap::new() }
    }
}

impl PartialEq for Snapshot {
    fn eq(&self, o: &Self) -> bool {
        self.at == o.at && self.counters == o.counters
    }
}

/// Dernière réinitialisation (secondes Unix) avant `now`.
fn last_reset(now: chrono::DateTime<Local>, hour: u32, weekly: bool) -> i64 {
    let mut d = now.date_naive();
    loop {
        let ok = !weekly || d.weekday() == chrono::Weekday::Wed;
        if ok {
            if let Some(t) = Local.from_local_datetime(&d.and_hms_opt(hour.min(23), 0, 0).unwrap()).earliest() {
                if t <= now {
                    return t.timestamp();
                }
            }
        }
        d = d.pred_opt().unwrap();
    }
}

fn fmt_left(secs: i64) -> String {
    let (h, m) = (secs / 3600, secs / 60 % 60);
    if h >= 24 { format!("{} j {} h", h / 24, h % 24) } else { format!("{h} h {m:02}") }
}

pub struct DailiesPage {
    state: State,
    saved: State,
    new_task: String,
    icons: Images,
}

impl Default for DailiesPage {
    fn default() -> Self {
        let state: State = crate::storage::load_json("dailies.json");
        Self { saved: state.clone(), state, new_task: String::new(), icons: Images::default() }
    }
}

impl DailiesPage {
    /// À appeler à chaque image, même page fermée : garde le dernier relevé.
    pub fn poll(&mut self) {
        if let Some(s) = LATEST.lock().unwrap().take() {
            self.state.last = Some(s);
        }
        let now = Local::now();
        let (d, w) = (last_reset(now, self.state.daily_hour, false), last_reset(now, self.state.weekly_hour, true));
        for t in &mut self.state.tasks {
            if t.done_at.is_some_and(|at| at < if t.weekly { w } else { d }) {
                t.done_at = None;
            }
        }
        if self.state != self.saved && crate::storage::save_json("dailies.json", &self.state).is_ok() {
            self.saved = self.state.clone();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, capturing: bool) {
        let now = Local::now();
        let next = |hour, weekly| last_reset(now, hour, weekly) + if weekly { 7 * 86400 } else { 86400 } - now.timestamp();
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.heading("Compteurs du compte (lus dans le jeu)");
            match &self.state.last {
                None => {
                    ui.label(if capturing {
                        "En attente : les compteurs arrivent quand tu te connectes (choix du personnage → entrer en jeu)."
                    } else {
                        "Lance l'écoute (onglet Capture) puis connecte ton personnage : le jeu envoie alors ses compteurs."
                    });
                }
                Some(s) => {
                    let when = Local.timestamp_opt(s.at, 0).single().map_or(String::new(), |t| t.format("%d/%m à %H:%M").to_string());
                    ui.weak(format!("Relevé du {when} (à la connexion ; reconnecte-toi pour actualiser)."));
                    self.counters_ui(ui, s.clone());
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.heading("À faire");
            ui.horizontal(|ui| {
                ui.label(format!("Journalier : réinit. dans {}", fmt_left(next(self.state.daily_hour, false))));
                ui.add(egui::DragValue::new(&mut self.state.daily_hour).range(0..=23).suffix(" h"));
                ui.separator();
                ui.label(format!("Hebdo (mercredi) : dans {}", fmt_left(next(self.state.weekly_hour, true))));
                ui.add(egui::DragValue::new(&mut self.state.weekly_hour).range(0..=23).suffix(" h"));
            });
            let mut remove = None;
            for weekly in [false, true] {
                ui.strong(if weekly { "Chaque semaine" } else { "Chaque jour" });
                for (i, t) in self.state.tasks.iter_mut().enumerate().filter(|(_, t)| t.weekly == weekly) {
                    ui.horizontal(|ui| {
                        let mut done = t.done_at.is_some();
                        if ui.checkbox(&mut done, &t.label).changed() {
                            t.done_at = done.then(|| now.timestamp());
                        }
                        if ui.small_button("✖").on_hover_text("Retirer").clicked() {
                            remove = Some(i);
                        }
                    });
                }
            }
            if let Some(i) = remove {
                self.state.tasks.remove(i);
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_task).hint_text("Nouvelle tâche…").desired_width(260.0));
                for (weekly, label) in [(false, "+ Journalière"), (true, "+ Hebdo")] {
                    if ui.button(label).clicked() && !self.new_task.trim().is_empty() {
                        self.state.tasks.push(Task { label: self.new_task.trim().into(), weekly, done_at: None });
                        self.new_task.clear();
                    }
                }
            });
            ui.add_space(8.0);
            ui.hyperlink_to("Noms des contenus : aion2.gaming.tools", "https://aion2.gaming.tools/fr/activities");
        });
    }

    fn counters_ui(&mut self, ui: &mut egui::Ui, s: Snapshot) {
        let n = names();
        let value = |id: u32| s.counters.iter().find(|c| c.id == id).and_then(|c| c.value);
        if let Some(od) = value(OD_ENERGY) {
            ui.horizontal(|ui| {
                let icon = n.get(&OD_ENERGY.to_string()).map(|x| format!("{CDN}{}", x.icon));
                self.icons.icon(ui, icon.as_deref(), 32.0);
                ui.label(egui::RichText::new(format!("Énergie Od : {od}")).size(20.0).strong());
            });
        }
        // Récompenses de boss restantes, par type de contenu.
        let mut groups: Vec<(&str, Vec<(&Named, u64)>)> = vec![];
        for c in &s.counters {
            if c.id == OD_ENERGY {
                continue;
            }
            let (Some(x), Some(v)) = (n.get(&c.id.to_string()), c.value) else { continue };
            match groups.iter_mut().find(|g| g.0 == x.group) {
                Some(g) => g.1.push((x, v)),
                None => groups.push((&x.group, vec![(x, v)])),
            }
        }
        for (group, rows) in groups {
            ui.add_space(4.0);
            ui.strong(format!("{group} — récompenses de boss restantes"));
            egui::Grid::new(("dg", group)).striped(true).num_columns(4).spacing([10.0, 3.0]).show(ui, |ui| {
                for (x, v) in rows {
                    self.icons.icon(ui, Some(&format!("{CDN}{}", x.icon)), 22.0);
                    ui.label(&x.name);
                    ui.weak(format!("{} · {} Od", x.difficulty, x.cost));
                    let color = if v == 0 { egui::Color32::GRAY } else { egui::Color32::from_rgb(110, 210, 110) };
                    ui.label(egui::RichText::new(v.to_string()).strong().color(color));
                    ui.end_row();
                }
            });
        }
        let unknown: Vec<&Counter> = s.counters.iter().filter(|c| c.value.is_some() && !n.contains_key(&c.id.to_string())).collect();
        egui::CollapsingHeader::new(format!("Autres compteurs ({}) — pas encore identifiés", unknown.len())).show(ui, |ui| {
            ui.weak("Compare avec le jeu et nomme-les : le nom est gardé (et dis-le moi pour que je les ajoute).");
            egui::Grid::new("unk").striped(true).num_columns(3).show(ui, |ui| {
                for c in unknown {
                    ui.monospace(c.id.to_string());
                    let v = c.value.unwrap_or(0);
                    // Type 1 : durée en millisecondes (minuteur de recharge).
                    ui.label(if c.kind == 1 && v >= 60_000 { format!("{} (≈ {})", v, fmt_left((v / 1000) as i64)) } else { v.to_string() });
                    let label = self.state.labels.entry(c.id).or_default();
                    ui.add(egui::TextEdit::singleline(label).hint_text("nom…").desired_width(200.0));
                    ui.end_row();
                }
            });
        });
        self.state.labels.retain(|_, v| !v.trim().is_empty());
    }
}

#[cfg(test)]
mod tests {
    /// Capture réelle de connexion (Samael, 18/10) si présente.
    #[test]
    fn reads_login_counters() {
        let Some(dir) = std::env::var_os("APPDATA") else { return };
        let path = std::path::Path::new(&dir).join("aion2-companion").join("captures").join("2026-10-18_07-34-10_5min.a2cap");
        let Ok(cap) = crate::capfile::Capture::load(&path) else { return };
        for (_, s) in cap.streams.iter().filter(|(k, _)| k.1 == crate::capfile::S2C) {
            if let Some((msgs, _)) = crate::protocol::split(s) {
                let mut out = vec![];
                for m in msgs {
                    crate::protocol::decode(m, &mut out, 0);
                }
            }
        }
        let found = super::LATEST.lock().unwrap().take().map(|s| s.counters);
        let c = found.expect("message 0b61 décodé");
        assert_eq!(c.len(), 73);
        assert_eq!(c.iter().find(|x| x.id == super::OD_ENERGY).and_then(|x| x.value), Some(430));
        assert!(super::names().contains_key("60000201"));
    }

    #[test]
    fn weekly_reset_is_wednesday() {
        use chrono::{Datelike, TimeZone, Timelike};
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 18, 12, 0, 0).unwrap(); // dimanche
        let w = chrono::Local.timestamp_opt(super::last_reset(now, 16, true), 0).unwrap();
        assert_eq!((w.weekday(), w.day(), w.hour()), (chrono::Weekday::Wed, 14, 16));
        let d = chrono::Local.timestamp_opt(super::last_reset(now, 6, false), 0).unwrap();
        assert_eq!((d.day(), d.hour()), (18, 6));
    }
}
