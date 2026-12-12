//! DPS meter : regroupe les événements de dégâts en combats, calcule le DPS
//! par compétence / cible, et peut rattacher un combat à un build.

use crate::build::{BuildStore, DpsRecord};
use crate::protocol::DamageEvent;
use eframe::egui;
use std::collections::HashMap;

pub fn fmt_num(v: f64) -> String {
    let n = v.round() as i64;
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(' '); // l'espace fine (U+202F) n'existe pas dans la police d'egui
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[derive(Clone, Default)]
pub struct Encounter {
    pub events: Vec<DamageEvent>,
    pub linked: bool,
}

#[derive(Default, Clone)]
struct Agg {
    hits: u32,
    crits: u32,
    total: u64,
    max: u64,
}

impl Encounter {
    fn start(&self) -> u64 {
        self.events.first().map_or(0, |e| e.ts_us)
    }
    fn end(&self) -> u64 {
        self.events.last().map_or(0, |e| e.ts_us)
    }
    pub fn duration_s(&self) -> f64 {
        ((self.end() - self.start()) as f64 / 1e6).max(1.0)
    }
    pub fn total(&self) -> u64 {
        self.events.iter().map(|e| e.amount).sum()
    }
    pub fn dps(&self) -> f64 {
        self.total() as f64 / self.duration_s()
    }
    /// Garde seulement mes coups si on sait qui je suis.
    fn mine(&self) -> Encounter {
        if self.events.iter().any(|e| e.source == "Moi") {
            Encounter { events: self.events.iter().filter(|e| e.source == "Moi").cloned().collect(), linked: self.linked }
        } else {
            self.clone()
        }
    }
    pub fn main_target(&self) -> String {
        let mut m: HashMap<&str, u64> = HashMap::new();
        for e in &self.events {
            *m.entry(&e.target).or_default() += e.amount;
        }
        m.into_iter().max_by_key(|(_, v)| *v).map(|(k, _)| k.to_string()).unwrap_or_default()
    }
    fn by<F: Fn(&DamageEvent) -> String>(&self, key: F) -> Vec<(String, Agg)> {
        let mut m: HashMap<String, Agg> = HashMap::new();
        for e in &self.events {
            let a = m.entry(key(e)).or_default();
            a.hits += 1;
            a.crits += e.crit as u32;
            a.total += e.amount;
            a.max = a.max.max(e.amount);
        }
        let mut v: Vec<_> = m.into_iter().collect();
        v.sort_by(|a, b| b.1.total.cmp(&a.1.total));
        v
    }
}

pub struct OverlayStats {
    /// Mes dégâts (ou ceux de tout le monde si je ne suis pas encore identifié).
    pub total: u64,
    pub dps: f64,
    pub duration_s: f64,
    pub target: String,
    /// Joueurs qui ont frappé les mêmes cibles que moi : (nom, total, DPS, classe).
    pub allies: Vec<(String, u64, f64, Option<u32>)>,
    /// Ma classe (préfixe des numéros de compétence : 11 Gladiateur … 18 Aède).
    pub my_class: Option<u32>,
}

/// Classe d'après les compétences utilisées (préfixe du numéro : 14050000 → 14).
pub fn class_of(events: &[&DamageEvent]) -> Option<u32> {
    let mut c: HashMap<u32, usize> = HashMap::new();
    for e in events {
        let k = e.skill_id / 1_000_000;
        if (11..=18).contains(&k) {
            *c.entry(k).or_default() += 1;
        }
    }
    c.into_iter().max_by_key(|x| x.1).map(|x| x.0)
}

/// Icône de classe (gaming.tools) d'après le préfixe.
pub fn class_icon(k: u32) -> Option<String> {
    let n = match k {
        11 => "gladiator",
        12 => "templar",
        13 => "assassin",
        14 => "ranger",
        15 => "sorcerer",
        16 => "elementalist",
        17 => "cleric",
        18 => "chanter",
        _ => return None,
    };
    Some(format!("https://cdn-hosted.gaming.tools/aion2/images/ui/resource/texture/icon/ut_class_{n}_large.webp"))
}

/// L'overlay disparaît après ce délai sans dégâts de ma part.
pub const OVERLAY_IDLE_S: f64 = 15.0;

pub struct Meter {
    pub current: Option<Encounter>,
    pub history: Vec<Encounter>,
    /// Secondes sans dégâts avant de clore un combat.
    pub idle_s: f64,
    view: Option<usize>,
    group: Group,
    only_me: bool,
    replay_files: Vec<std::path::PathBuf>,
    replay_msg: String,
    me_id: Option<u64>,
    names: crate::skills::Names,
    /// Compétence en cours de renommage (base, texte).
    editing: Option<(u32, String)>,
    edit_focus: bool,
    /// Icônes des compétences.
    icons: crate::images::Images,
    monsters: crate::monsters::Names,
    /// Monstre en cours de renommage (modèle, texte).
    editing_target: Option<(u32, String)>,
    /// Joueurs dont le pseudo est déjà connu (renommage des coups « #id »).
    named: std::collections::HashSet<u64>,
}

#[derive(PartialEq, Clone, Copy)]
enum Group {
    Skill,
    Target,
    Player,
}

impl Default for Meter {
    fn default() -> Self {
        Self { current: None, history: vec![], idle_s: 10.0, view: None, group: Group::Skill, only_me: true, replay_files: vec![], replay_msg: String::new(), me_id: None, names: crate::skills::Names::load(), editing: None, edit_focus: false, icons: Default::default(), monsters: crate::monsters::Names::load(), editing_target: None, named: Default::default() }
    }
}

impl Meter {
    pub fn push(&mut self, mut ev: DamageEvent) {
        if ev.target_tpl != 0 {
            ev.target = self.monsters.label(ev.target_tpl);
        }
        // Le personnage local n'est identifié qu'en cours de route : on renomme
        // en « Moi » ses coups reçus avant.
        if ev.source == "Moi" && self.me_id != Some(ev.source_id) {
            self.me_id = Some(ev.source_id);
            let old = format!("#{}", ev.source_id);
            for enc in self.history.iter_mut().chain(self.current.iter_mut()) {
                for e in enc.events.iter_mut().filter(|e| e.source == old) {
                    e.source = "Moi".into();
                }
            }
        } else if Some(ev.source_id) == self.me_id {
            ev.source = "Moi".into();
        } else if !ev.source.starts_with('#') && self.named.insert(ev.source_id) {
            // Pseudo appris en cours de combat : on renomme les coups d'avant.
            let old = format!("#{}", ev.source_id);
            for enc in self.history.iter_mut().chain(self.current.iter_mut()) {
                for e in enc.events.iter_mut().filter(|e| e.source == old) {
                    e.source = ev.source.clone();
                }
            }
        }
        if let Some(c) = &self.current {
            if ev.ts_us.saturating_sub(c.end()) as f64 / 1e6 > self.idle_s {
                self.close();
            }
        }
        self.current.get_or_insert_with(Encounter::default).events.push(ev);
    }

    pub fn tick(&mut self, now_us: u64) {
        if let Some(c) = &self.current {
            if now_us.saturating_sub(c.end()) as f64 / 1e6 > self.idle_s {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        if let Some(c) = self.current.take() {
            if !c.events.is_empty() {
                self.history.insert(0, c);
                self.history.truncate(100);
            }
        }
    }

    /// Nom d'un monstre, avec ✏ pour le renommer (Entrée valide, Échap annule).
    fn target_cell(&mut self, ui: &mut egui::Ui, tpl: u32) {
        let mut finish = None;
        if let Some((t, txt)) = self.editing_target.as_mut().filter(|(t, _)| *t == tpl) {
            let r = ui.add(egui::TextEdit::singleline(txt).desired_width(170.0));
            if self.edit_focus {
                r.request_focus();
                self.edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.editing_target = None;
            } else if r.lost_focus() {
                finish = Some((*t, txt.clone()));
            }
        } else {
            ui.horizontal(|ui| {
                ui.label(self.monsters.label(tpl)).on_hover_text(format!("Modèle {tpl}"));
                if ui.small_button("✏").on_hover_text("Renommer (vide = nom par défaut)").clicked() {
                    self.editing_target = Some((tpl, self.monsters.label(tpl)));
                    self.edit_focus = true;
                }
            });
        }
        if let Some((t, name)) = finish {
            self.monsters.set(t, &name);
            self.editing_target = None;
            // Les combats déjà affichés prennent le nouveau nom.
            let label = self.monsters.label(t);
            for enc in self.history.iter_mut().chain(self.current.iter_mut()) {
                for e in enc.events.iter_mut().filter(|e| e.target_tpl == t) {
                    e.target = label.clone();
                }
            }
        }
    }

    /// Nom d'une compétence, avec ✏ pour le renommer (Entrée valide, Échap annule).
    fn skill_cell(&mut self, ui: &mut egui::Ui, base: u32) {
        let mut finish = None;
        if let Some((b, txt)) = self.editing.as_mut().filter(|(b, _)| *b == base) {
            let r = ui.add(egui::TextEdit::singleline(txt).desired_width(170.0));
            if self.edit_focus {
                r.request_focus();
                self.edit_focus = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.editing = None;
            } else if r.lost_focus() {
                finish = Some((*b, txt.clone()));
            }
        } else {
            ui.horizontal(|ui| {
                let url = crate::official::skill_icon(base);
                self.icons.icon(ui, url.as_deref(), 18.0);
                ui.label(self.names.label(base)).on_hover_text(format!("ID {base}"));
                if ui.small_button("✏").on_hover_text("Renommer (vide = nom par défaut)").clicked() {
                    self.editing = Some((base, self.names.label(base)));
                    self.edit_focus = true;
                }
            });
        }
        if let Some((b, t)) = finish {
            self.names.set(b, &t);
            self.editing = None;
        }
    }

    /// Rejoue une capture : découpe ses événements en combats.
    pub fn load_replay(&mut self, path: &std::path::Path) {
        match crate::protocol::replay(path) {
            Ok(evs) => {
                self.close();
                let n = evs.len();
                for e in evs {
                    self.push(e);
                }
                self.close();
                self.view = (n > 0).then_some(0);
                self.replay_msg = format!("{n} coups décodés dans {}", path.file_name().unwrap_or_default().to_string_lossy());
            }
            Err(e) => self.replay_msg = format!("Erreur : {e}"),
        }
    }

    /// Résumé pour l'overlay : combat en cours, sinon le dernier terminé.
    /// Ne compte que mes coups si je suis identifié.
    pub fn overlay_stats(&self) -> Option<OverlayStats> {
        let enc = self.current.as_ref().or(self.history.first())?;
        // Seulement quand je tape : rien tant que je ne suis pas identifié, et plus
        // rien 15 s après mon dernier coup.
        let last_mine = enc.events.iter().filter(|e| e.source == "Moi").map(|e| e.ts_us).max()?;
        if crate::capture::now_us().saturating_sub(last_mine) as f64 / 1e6 > OVERLAY_IDLE_S {
            return None;
        }
        let mine = enc.mine();
        let dur = enc.duration_s();
        // Les autres joueurs seulement sur les cibles que je frappe aussi.
        let targets: std::collections::HashSet<&str> = mine.events.iter().map(|e| e.target.as_str()).collect();
        let mut per: HashMap<&str, Vec<&DamageEvent>> = HashMap::new();
        for e in enc.events.iter().filter(|e| e.source != "Moi" && targets.contains(e.target.as_str())) {
            per.entry(&e.source).or_default().push(e);
        }
        let mut allies: Vec<(String, u64, f64, Option<u32>)> = per
            .into_iter()
            .map(|(n, ev)| {
                let t: u64 = ev.iter().map(|e| e.amount).sum();
                (n.to_string(), t, t as f64 / dur, class_of(&ev))
            })
            .collect();
        allies.sort_by(|a, b| b.1.cmp(&a.1));
        let my_events: Vec<&DamageEvent> = mine.events.iter().collect();
        Some(OverlayStats {
            total: mine.total(),
            dps: mine.total() as f64 / dur,
            duration_s: dur,
            target: mine.main_target(),
            allies,
            my_class: class_of(&my_events),
        })
    }

    /// Combat factice pour vérifier l'affichage sans le jeu.
    pub fn simulate(&mut self) {
        let skills = [(14050000u32, 3200u64), (14010000, 5100), (14270000, 8800), (14800000, 15400)];
        let t0 = crate::capture::now_us();
        let mut seed = t0;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut enc = Encounter::default();
        for i in 0..240u64 {
            let (s, base) = skills[(rnd() % 4) as usize];
            let crit = rnd() % 100 < 25;
            let amount = base + rnd() % (base / 3) ;
            enc.events.push(DamageEvent {
                ts_us: t0 + i * 250_000,
                source: "Moi".into(),
                source_id: 0,
                target: "Mannequin d'entraînement".into(),
                skill_id: s,
                target_tpl: 0,
                amount: if crit { amount * 2 } else { amount },
                crit,
            });
        }
        self.close();
        self.history.insert(0, enc);
        self.view = Some(0);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, store: &mut BuildStore, protocol_name: &str, capturing: bool) {
        ui.horizontal(|ui| {
            ui.label(format!("Décodeur : {protocol_name}"));
            ui.separator();
            ui.label(if capturing { "🟢 écoute du jeu active" } else { "⏸ écoute arrêtée (onglet Capture)" });
            ui.separator();
            ui.label("Fin de combat après");
            ui.add(egui::DragValue::new(&mut self.idle_s).range(3.0..=60.0).suffix(" s"));
            if ui.button("Simuler un combat").on_hover_text("Données factices pour tester l'affichage").clicked() {
                self.simulate();
            }
        });
        ui.horizontal(|ui| {
            let mut pick = None;
            egui::ComboBox::from_id_salt("replay").selected_text("📂 Rejouer une capture…").width(220.0).show_ui(ui, |ui| {
                for f in &self.replay_files {
                    if ui.selectable_label(false, f.file_name().unwrap_or_default().to_string_lossy()).clicked() {
                        pick = Some(f.clone());
                    }
                }
            });
            if let Some(p) = pick {
                self.load_replay(&p);
            }
            if ui.button("⟳").on_hover_text("Rafraîchir la liste des captures").clicked() || self.replay_files.is_empty() {
                let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(crate::storage::captures_dir())
                    .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "a2cap")).collect())
                    .unwrap_or_default();
                v.sort();
                v.reverse();
                self.replay_files = v;
            }
            ui.label(&self.replay_msg);
        });
        ui.separator();

        egui::SidePanel::left("enc_list").resizable(true).default_width(220.0).show_inside(ui, |ui| {
            ui.strong("Combats");
            if let Some(c) = &self.current {
                if ui.selectable_label(self.view.is_none(), format!("▶ En cours · {} DPS", fmt_num(c.dps()))).clicked() {
                    self.view = None;
                }
            }
            egui::ScrollArea::vertical().id_salt("encs").show(ui, |ui| {
                for (i, e) in self.history.iter().enumerate() {
                    let label = format!("{} · {:.0} s · {} DPS", e.main_target(), e.duration_s(), fmt_num(e.dps()));
                    if ui.selectable_label(self.view == Some(i), label).clicked() {
                        self.view = Some(i);
                    }
                }
            });
        });

        let enc = match self.view {
            None => self.current.as_mut(),
            Some(i) => self.history.get_mut(i),
        };
        let Some(enc_full) = enc else {
            ui.centered_and_justified(|ui| ui.weak("Aucun combat. Tape quelque chose, ou « Simuler un combat »."));
            return;
        };
        let has_me = enc_full.events.iter().any(|e| e.source == "Moi");
        let mut enc_view = if self.only_me && has_me { enc_full.mine() } else { enc_full.clone() };
        let enc = &mut enc_view;

        ui.horizontal(|ui| {
            ui.heading(enc.main_target());
            ui.label(format!(
                "{:.1} s · total {} · {} DPS",
                enc.duration_s(), fmt_num(enc.total() as f64), fmt_num(enc.dps())
            ));
        });
        ui.horizontal(|ui| {
            let sel = store.selected_build().map(|b| format!("{} ({})", b.name, b.class));
            match sel {
                Some(name) if !enc.linked => {
                    if ui.button(format!("🔗 Lier au build « {name} »")).clicked() {
                        let id = store.selected.unwrap();
                        store.records.push(DpsRecord {
                            build_id: id,
                            date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                            target: enc.main_target(),
                            duration_s: enc.duration_s(),
                            total: enc.total(),
                            dps: enc.dps(),
                        });
                        enc.linked = true;
                        enc_full.linked = true;
                    }
                }
                Some(_) => {
                    ui.label("✔ lié au build");
                }
                None => {
                    ui.weak("Sélectionne un build (onglet Builds) pour y lier ce combat.");
                }
            }
            if ui.button("📋 Copier le résumé").clicked() {
                ui.ctx().copy_text(format!(
                    "{} : {} DPS ({:.0} s, {} dégâts)",
                    enc.main_target(), fmt_num(enc.dps()), enc.duration_s(), fmt_num(enc.total() as f64)
                ));
            }
            ui.separator();
            ui.selectable_value(&mut self.group, Group::Skill, "Par compétence");
            ui.selectable_value(&mut self.group, Group::Target, "Par cible");
            ui.selectable_value(&mut self.group, Group::Player, "Par joueur");
            if has_me {
                ui.checkbox(&mut self.only_me, "Seulement moi");
            }
        });

        // DPS seconde par seconde.
        let start = enc.start();
        let secs = enc.duration_s().ceil() as usize + 1;
        let mut bins = vec![0u64; secs];
        for e in &enc.events {
            let i = ((e.ts_us - start) / 1_000_000) as usize;
            if let Some(b) = bins.get_mut(i) {
                *b += e.amount;
            }
        }
        let pts: egui_plot::PlotPoints = bins.iter().enumerate().map(|(i, v)| [i as f64, *v as f64]).collect();
        egui_plot::Plot::new("dps_plot")
            .height(140.0)
            .allow_scroll(false)
            .show(ui, |p| p.line(egui_plot::Line::new(pts).name("Dégâts / s")));

        let total = enc.total().max(1) as f64;
        let rows = match self.group {
            Group::Skill => enc.by(|e| crate::skills::base(e.skill_id).to_string()),
            // Les monstres connus sont regroupés par modèle (renommables).
            Group::Target => enc.by(|e| if e.target_tpl != 0 { format!("tpl:{}", e.target_tpl) } else { e.target.clone() }),
            Group::Player => enc.by(|e| e.source.clone()),
        };
        let col = match self.group {
            Group::Skill => "Compétence",
            Group::Target => "Cible",
            Group::Player => "Joueur",
        };
        egui::ScrollArea::vertical().id_salt("agg").show(ui, |ui| {
            egui::Grid::new("agg_grid").striped(true).num_columns(7).show(ui, |ui| {
                for h in [col, "Coups", "Total", "%", "DPS", "Crit.", "Max"] {
                    ui.strong(h);
                }
                ui.end_row();
                for (key, a) in rows {
                    if self.group == Group::Skill {
                        self.skill_cell(ui, key.parse().unwrap_or(0));
                    } else if let Some(tpl) = key.strip_prefix("tpl:").and_then(|t| t.parse().ok()) {
                        self.target_cell(ui, tpl);
                    } else {
                        ui.label(key);
                    }
                    ui.label(a.hits.to_string());
                    ui.label(fmt_num(a.total as f64));
                    ui.add(egui::ProgressBar::new((a.total as f64 / total) as f32)
                        .desired_width(90.0)
                        .text(format!("{:.1} %", a.total as f64 / total * 100.0)));
                    ui.label(fmt_num(a.total as f64 / enc.duration_s()));
                    ui.label(format!("{:.0} %", a.crits as f64 / a.hits.max(1) as f64 * 100.0));
                    ui.label(fmt_num(a.max as f64));
                    ui.end_row();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: u64, src: &str, id: u64, target: &str, amount: u64) -> DamageEvent {
        // Horodatage récent : l'overlay ignore les combats de plus de 15 s.
        let base = crate::capture::now_us().saturating_sub(10_000_000);
        DamageEvent { ts_us: base + t * 1_000_000, source: src.into(), source_id: id, target: target.into(), target_tpl: 0, skill_id: 14050000, amount, crit: false }
    }

    #[test]
    fn overlay_shows_me_and_allies_only() {
        let mut m = Meter::default();
        m.push(ev(0, "#5817", 5817, "Boss", 100)); // avant que je sois identifié
        m.push(ev(1, "Moi", 5817, "Boss", 300));
        m.push(ev(2, "Lyra", 42, "Boss", 1000)); // alliée sur le même boss
        m.push(ev(3, "Inconnu", 7, "Autre mob", 5000)); // joueur à côté, autre cible
        let s = m.overlay_stats().unwrap();
        assert_eq!(s.total, 400);
        assert_eq!(s.allies.len(), 1);
        assert_eq!((s.allies[0].0.as_str(), s.allies[0].1), ("Lyra", 1000));
        assert_eq!(s.allies[0].3, Some(14)); // compétence 14050000 : Rôdeur
    }

    #[test]
    fn overlay_hides_after_15s_without_my_damage() {
        let mut m = Meter::default();
        let old = crate::capture::now_us().saturating_sub(20_000_000);
        m.push(DamageEvent { ts_us: old, source: "Moi".into(), source_id: 1, target: "Boss".into(), target_tpl: 0, skill_id: 14050000, amount: 10, crit: false });
        assert!(m.overlay_stats().is_none());
        // Seuls les autres tapent : rien non plus.
        let mut m = Meter::default();
        m.push(ev(1, "Lyra", 42, "Boss", 1000));
        assert!(m.overlay_stats().is_none());
    }
}
