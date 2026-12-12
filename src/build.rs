//! Suivi de builds : les 9 onglets d'aion2.run (Synthèse, Arbre de compétences,
//! Équipement, Priorités, Stigmas, Passifs, Daevanion, Arcanas, Stats), plusieurs
//! builds par personnage, historique de progression et records DPS liés.

use eframe::egui;
use serde::{Deserialize, Serialize};

pub const CLASSES: [&str; 8] = [
    "Gladiateur", "Templier", "Assassin", "Rôdeur", "Sorcier", "Spiritualiste", "Clerc", "Aède",
];

const GEAR_SLOTS: [&str; 16] = [
    "Arme principale", "Arme secondaire / Bouclier", "Casque", "Épaulières", "Plastron",
    "Gants", "Jambières", "Bottes", "Cape", "Collier", "Boucle d'oreille 1",
    "Boucle d'oreille 2", "Bague 1", "Bague 2", "Bracelet", "Ceinture",
];

const DEFAULT_STATS: [&str; 14] = [
    "Puissance de combat", "Attaque", "Attaque magique", "Précision", "Critique",
    "Dégâts critiques", "Vitesse d'attaque", "Vitesse d'incantation", "PV", "Défense",
    "Esquive", "Parade", "Blocage", "Résistance magique",
];

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub value: String,
    pub notes: String,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Gear {
    pub slot: String,
    pub item: String,
    pub enchant: String,
    pub notes: String,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub date: String,
    pub combat_power: u32,
    pub note: String,
    pub stats: Vec<Entry>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Build {
    pub id: u64,
    pub name: String,
    pub character: String,
    pub class: String,
    pub level: u32,
    pub combat_power: u32,
    pub summary: String,
    pub skills: Vec<Entry>,
    pub gear: Vec<Gear>,
    pub priorities: Vec<Entry>,
    pub stigmas: Vec<Entry>,
    pub passives: Vec<Entry>,
    pub daevanion: Vec<Entry>,
    pub arcanas: Vec<Entry>,
    pub stats: Vec<Entry>,
    pub history: Vec<Snapshot>,
    /// Chemin Daevanion d'aion2.run : plateau → ids de cases dans l'ordre.
    pub daevanion_path: std::collections::BTreeMap<String, Vec<u32>>,
    /// Cases visées (les autres cases du chemin servent juste à y arriver).
    pub daevanion_targets: std::collections::BTreeMap<String, Vec<u32>>,
}

impl Default for Build {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Nouveau build".into(),
            character: String::new(),
            class: CLASSES[0].into(),
            level: 1,
            combat_power: 0,
            summary: String::new(),
            skills: vec![],
            gear: GEAR_SLOTS
                .iter()
                .map(|s| Gear { slot: (*s).into(), ..Default::default() })
                .collect(),
            priorities: vec![],
            stigmas: vec![],
            passives: vec![],
            daevanion: vec![],
            arcanas: vec![],
            stats: DEFAULT_STATS
                .iter()
                .map(|s| Entry { name: (*s).into(), ..Default::default() })
                .collect(),
            history: vec![],
            daevanion_path: Default::default(),
            daevanion_targets: Default::default(),
        }
    }
}

/// Un résultat du DPS meter rattaché à un build.
#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
pub struct DpsRecord {
    pub build_id: u64,
    pub date: String,
    pub target: String,
    pub duration_s: f64,
    pub total: u64,
    pub dps: f64,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(default)]
pub struct BuildStore {
    pub builds: Vec<Build>,
    pub records: Vec<DpsRecord>,
    pub next_id: u64,
    pub selected: Option<u64>,
}

impl BuildStore {
    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }
    pub fn selected_build(&self) -> Option<&Build> {
        self.selected.and_then(|id| self.builds.iter().find(|b| b.id == id))
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Synthese, Arbre, Equipement, Priorites, Stigmas, Passifs, Daevanion, Arcanas, Stats,
}

const TABS: [(Tab, &str); 9] = [
    (Tab::Synthese, "Synthèse"),
    (Tab::Arbre, "Arbre de compétences"),
    (Tab::Equipement, "Équipement"),
    (Tab::Priorites, "Priorités"),
    (Tab::Stigmas, "Stigmas"),
    (Tab::Passifs, "Passifs"),
    (Tab::Daevanion, "Daevanion"),
    (Tab::Arcanas, "Arcanas"),
    (Tab::Stats, "Stats"),
];

pub struct BuildUi {
    tab: Tab,
    filter: String,
    import_text: String,
    import_error: Option<String>,
    confirm_delete: Option<u64>,
    show_guides: bool,
    guide_class: String,
    guides: crate::guides::Loader,
    /// Demande d'afficher le build sélectionné en jeu (lue par l'app).
    pub request_in_game: bool,
    icons: crate::images::Images,
}

impl Default for BuildUi {
    fn default() -> Self {
        Self {
            tab: Tab::Synthese,
            filter: String::new(),
            import_text: String::new(),
            import_error: None,
            confirm_delete: None,
            show_guides: false,
            guide_class: "Rôdeur".into(),
            guides: Default::default(),
            request_in_game: false,
            icons: Default::default(),
        }
    }
}

impl BuildUi {
    pub fn show(&mut self, ctx: &egui::Context, store: &mut BuildStore) {
        if self.show_guides {
            self.guides_window(ctx, store);
        }
        egui::SidePanel::left("builds_list").resizable(true).default_width(230.0).show(ctx, |ui| {
            self.list_panel(ui, store);
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(id) = store.selected else {
                ui.centered_and_justified(|ui| ui.label("Crée ou sélectionne un build à gauche."));
                return;
            };
            let records: Vec<DpsRecord> = store.records.iter().filter(|r| r.build_id == id).cloned().collect();
            let Some(build) = store.builds.iter_mut().find(|b| b.id == id) else {
                store.selected = None;
                return;
            };
            ui.horizontal_wrapped(|ui| {
                for (t, label) in TABS {
                    ui.selectable_value(&mut self.tab, t, label);
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| match self.tab {
                Tab::Synthese => {
                    if synthese(ui, build, &records) {
                        self.request_in_game = true;
                    }
                }
                Tab::Arbre => entry_list(ui, "skills", &mut build.skills, Some(&mut self.icons),
                    ["Compétence", "Niveau / points", "Notes (spécialisation, rotation)"]),
                Tab::Equipement => gear_list(ui, &mut build.gear),
                Tab::Priorites => priorities(ui, &mut build.priorities),
                Tab::Stigmas => entry_list(ui, "stigmas", &mut build.stigmas, Some(&mut self.icons),
                    ["Stigma", "Niveau / emplacement", "Notes"]),
                Tab::Passifs => entry_list(ui, "passives", &mut build.passives, Some(&mut self.icons),
                    ["Passif", "Niveau", "Notes"]),
                Tab::Daevanion => entry_list(ui, "daevanion", &mut build.daevanion, None,
                    ["Plateau", "Nœuds activés", "Notes"]),
                Tab::Arcanas => entry_list(ui, "arcanas", &mut build.arcanas, None,
                    ["Arcana", "Niveau / rang", "Notes"]),
                Tab::Stats => entry_list(ui, "stats", &mut build.stats, None,
                    ["Stat", "Valeur", "Objectif / notes"]),
            });
        });
    }

    fn guides_window(&mut self, ctx: &egui::Context, store: &mut BuildStore) {
        let mut open = self.show_guides;
        let mut import: Option<(crate::guides::GuideBuild, bool)> = None;
        egui::Window::new("Builds recommandés — aion2.run")
            .open(&mut open)
            .default_width(600.0)
            .default_height(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("guide_class").selected_text(self.guide_class.clone()).show_ui(ui, |ui| {
                        for c in CLASSES {
                            ui.selectable_value(&mut self.guide_class, c.to_string(), c);
                        }
                    });
                    let loading = *self.guides.loading.lock().unwrap();
                    if ui.add_enabled(!loading, egui::Button::new(if loading { "Chargement…" } else { "Charger" })).clicked() {
                        let class = self.guide_class.clone();
                        self.guides.start(&class, ctx);
                    }
                    ui.weak("Source : guides de classe d'aion2.run");
                });
                ui.separator();
                let res = self.guides.result.lock().unwrap().clone();
                match res {
                    None => {
                        ui.weak("Choisis une classe puis « Charger ».");
                    }
                    Some(Err(e)) => {
                        ui.colored_label(egui::Color32::LIGHT_RED, e);
                    }
                    Some(Ok(list)) => {
                        ui.label(format!("{} build(s) pour {}", list.len(), self.guides.class));
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (i, g) in list.iter().enumerate() {
                                egui::CollapsingHeader::new(format!("{} — {}", g.activity, g.title))
                                    .id_salt(("guide", i))
                                    .default_open(i == 0)
                                    .show(ui, |ui| {
                                        ui.weak(&g.reliability);
                                        ui.label(&g.description);
                                        for (head, items) in &g.sections {
                                            ui.add_space(4.0);
                                            ui.strong(head);
                                            if head.starts_with("Conseils") {
                                                for it in items {
                                                    ui.label(format!("• {it}"));
                                                }
                                            } else if head.starts_with("Statistiques") {
                                                let v: Vec<String> = items.iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)).collect();
                                                ui.label(v.join("   "));
                                            } else {
                                                ui.label(items.join(" · "));
                                            }
                                        }
                                        ui.horizontal(|ui| {
                                            if ui.button("📥 Importer dans mes builds").clicked() {
                                                import = Some((g.clone(), false));
                                            }
                                            if ui.button("🎮 Importer et afficher en jeu").clicked() {
                                                import = Some((g.clone(), true));
                                            }
                                        });
                                    });
                            }
                        });
                    }
                }
            });
        if let Some((g, in_game)) = import {
            let mut b = g.to_build(&self.guides.class);
            b.id = store.new_id();
            store.selected = Some(b.id);
            store.builds.push(b);
            self.tab = Tab::Synthese;
            if in_game {
                self.request_in_game = true;
            }
        }
        self.show_guides = open;
    }

    fn list_panel(&mut self, ui: &mut egui::Ui, store: &mut BuildStore) {
        ui.heading("Mes builds");
        ui.horizontal(|ui| {
            if ui.button("➕ Nouveau").clicked() {
                let id = store.new_id();
                store.builds.push(Build { id, ..Default::default() });
                store.selected = Some(id);
                self.tab = Tab::Synthese;
            }
            if let Some(b) = store.selected_build().cloned() {
                if ui.button("⧉ Dupliquer").on_hover_text("Copie le build pour tester une variante").clicked() {
                    let id = store.new_id();
                    store.builds.push(Build { id, name: format!("{} (copie)", b.name), history: vec![], ..b });
                    store.selected = Some(id);
                }
            }
        });
        if ui.button("📥 Builds recommandés (aion2.run)").on_hover_text("Lire les builds des guides de classe d'aion2.run").clicked() {
            if let Some(b) = store.selected_build() {
                self.guide_class = b.class.clone();
            }
            self.show_guides = true;
        }
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filtrer…"));
        ui.separator();

        // Regroupé par personnage.
        let mut chars: Vec<String> = store.builds.iter().map(|b| b.character.clone()).collect();
        chars.sort();
        chars.dedup();
        let f = self.filter.to_lowercase();
        egui::ScrollArea::vertical().id_salt("blist").max_height(ui.available_height() - 190.0).show(ui, |ui| {
            for c in &chars {
                let title = if c.is_empty() { "(sans personnage)" } else { c.as_str() };
                ui.label(egui::RichText::new(title).strong());
                for b in store.builds.iter().filter(|b| &b.character == c) {
                    if !f.is_empty() && !format!("{} {}", b.name, b.class).to_lowercase().contains(&f) {
                        continue;
                    }
                    let label = format!("{} · {}", b.name, b.class);
                    if ui.selectable_label(store.selected == Some(b.id), label).clicked() {
                        store.selected = Some(b.id);
                    }
                }
            }
        });

        ui.separator();
        if let Some(b) = store.selected_build().cloned() {
            ui.horizontal(|ui| {
                if ui.button("📋 Exporter").on_hover_text("Copie le build en JSON dans le presse-papiers").clicked() {
                    ui.ctx().copy_text(serde_json::to_string_pretty(&b).unwrap_or_default());
                }
                if self.confirm_delete == Some(b.id) {
                    if ui.button("Confirmer ?").clicked() {
                        store.builds.retain(|x| x.id != b.id);
                        store.selected = None;
                        self.confirm_delete = None;
                    }
                } else if ui.button("🗑 Supprimer").clicked() {
                    self.confirm_delete = Some(b.id);
                }
            });
        }
        ui.label("Importer (lien de build aion2.run ou JSON) :");
        ui.add(egui::TextEdit::multiline(&mut self.import_text).desired_rows(2).hint_text("https://aion2.run/builds/importer#b=…"));
        if ui.button("Importer").clicked() {
            let parsed = if self.import_text.contains("b=") || !self.import_text.trim_start().starts_with('{') {
                crate::aion2run::decode_link(&self.import_text).map(|r| r.to_build())
            } else {
                serde_json::from_str::<Build>(&self.import_text).map_err(|e| format!("JSON invalide : {e}"))
            };
            match parsed {
                Ok(mut b) => {
                    b.id = store.new_id();
                    store.selected = Some(b.id);
                    store.builds.push(b);
                    self.import_text.clear();
                    self.import_error = None;
                }
                Err(e) => self.import_error = Some(e),
            }
        }
        if let Some(e) = &self.import_error {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
    }
}

/// Renvoie vrai si l'utilisateur demande d'afficher ce build en jeu.
fn synthese(ui: &mut egui::Ui, b: &mut Build, records: &[DpsRecord]) -> bool {
    let in_game = ui
        .button("🎮 Afficher ce build en jeu")
        .on_hover_text("Ouvre l'overlay « Build en jeu » avec ce build")
        .clicked();
    egui::Grid::new("synth").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Nom du build");
        ui.text_edit_singleline(&mut b.name);
        ui.end_row();
        ui.label("Personnage");
        ui.text_edit_singleline(&mut b.character);
        ui.end_row();
        ui.label("Classe");
        egui::ComboBox::from_id_salt("class").selected_text(b.class.clone()).show_ui(ui, |ui| {
            for c in CLASSES {
                ui.selectable_value(&mut b.class, c.to_string(), c);
            }
        });
        ui.end_row();
        ui.label("Niveau");
        ui.add(egui::DragValue::new(&mut b.level).range(1..=99));
        ui.end_row();
        ui.label("Puissance de combat");
        ui.add(egui::DragValue::new(&mut b.combat_power).speed(10));
        ui.end_row();
    });
    ui.add_space(6.0);
    ui.label("Notes / idée du build :");
    ui.add(egui::TextEdit::multiline(&mut b.summary).desired_rows(4).desired_width(f32::INFINITY));

    ui.add_space(6.0);
    ui.label(format!(
        "Contenu : {} compétences · {} stigmas · {} passifs · {} plateaux Daevanion · {} arcanas · {} pièces renseignées",
        b.skills.len(), b.stigmas.len(), b.passives.len(), b.daevanion.len(), b.arcanas.len(),
        b.gear.iter().filter(|g| !g.item.is_empty()).count()
    ));

    ui.separator();
    ui.heading("Progression");
    ui.horizontal(|ui| {
        if ui.button("📌 Enregistrer un relevé").on_hover_text("Sauvegarde la PC et les stats actuelles avec la date").clicked() {
            b.history.push(Snapshot {
                date: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
                combat_power: b.combat_power,
                note: String::new(),
                stats: b.stats.clone(),
            });
        }
    });
    if b.history.is_empty() {
        ui.weak("Aucun relevé : enregistre-en un après chaque amélioration pour suivre ta progression.");
    } else {
        let mut remove = None;
        egui::Grid::new("hist").striped(true).num_columns(5).show(ui, |ui| {
            ui.strong("Date");
            ui.strong("PC");
            ui.strong("Écart");
            ui.strong("Note");
            ui.label("");
            ui.end_row();
            let mut prev: Option<u32> = None;
            for (i, s) in b.history.iter_mut().enumerate() {
                ui.label(&s.date);
                ui.label(s.combat_power.to_string());
                match prev {
                    Some(p) => {
                        let d = s.combat_power as i64 - p as i64;
                        let col = if d >= 0 { egui::Color32::LIGHT_GREEN } else { egui::Color32::LIGHT_RED };
                        ui.colored_label(col, format!("{d:+}"));
                    }
                    None => {
                        ui.label("—");
                    }
                }
                ui.text_edit_singleline(&mut s.note);
                if ui.small_button("✖").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
                prev = Some(s.combat_power);
            }
        });
        if let Some(i) = remove {
            b.history.remove(i);
        }
        if let Some(last) = b.history.last() {
            let diffs: Vec<String> = b.stats.iter().filter_map(|s| {
                let old = last.stats.iter().find(|o| o.name == s.name)?;
                let (a, n) = (old.value.trim().parse::<f64>().ok()?, s.value.trim().parse::<f64>().ok()?);
                (a != n).then(|| format!("{} {:+}", s.name, n - a))
            }).collect();
            if !diffs.is_empty() {
                ui.label(format!("Depuis le dernier relevé : {}", diffs.join(" · ")));
            }
        }
    }

    ui.separator();
    ui.heading("Records DPS avec ce build");
    if records.is_empty() {
        ui.weak("Aucun : dans l'onglet DPS Meter, « Lier au build » enregistre un combat ici.");
    } else {
        let mut sorted = records.to_vec();
        sorted.sort_by(|a, c| c.dps.total_cmp(&a.dps));
        egui::Grid::new("recs").striped(true).show(ui, |ui| {
            ui.strong("Date");
            ui.strong("Cible");
            ui.strong("Durée");
            ui.strong("Total");
            ui.strong("DPS");
            ui.end_row();
            for r in sorted.iter().take(20) {
                ui.label(&r.date);
                ui.label(&r.target);
                ui.label(format!("{:.1} s", r.duration_s));
                ui.label(crate::meter::fmt_num(r.total as f64));
                ui.label(crate::meter::fmt_num(r.dps));
                ui.end_row();
            }
        });
    }
    in_game
}

enum Action {
    Up(usize),
    Down(usize),
    Remove(usize),
}

fn apply<T>(list: &mut Vec<T>, a: Option<Action>) {
    match a {
        Some(Action::Up(i)) if i > 0 => list.swap(i, i - 1),
        Some(Action::Down(i)) if i + 1 < list.len() => list.swap(i, i + 1),
        Some(Action::Remove(i)) => {
            list.remove(i);
        }
        _ => {}
    }
}

fn row_buttons(ui: &mut egui::Ui, i: usize, action: &mut Option<Action>) {
    if ui.small_button("⏶").clicked() {
        *action = Some(Action::Up(i));
    }
    if ui.small_button("⏷").clicked() {
        *action = Some(Action::Down(i));
    }
    if ui.small_button("✖").clicked() {
        *action = Some(Action::Remove(i));
    }
}

fn entry_list(ui: &mut egui::Ui, id: &str, list: &mut Vec<Entry>, mut icons: Option<&mut crate::images::Images>, cols: [&str; 3]) {
    let mut action = None;
    let with_icons = icons.is_some();
    egui::Grid::new(id).striped(true).num_columns(if with_icons { 5 } else { 4 }).show(ui, |ui| {
        if with_icons {
            ui.label("");
        }
        for c in cols {
            ui.strong(c);
        }
        ui.label("");
        ui.end_row();
        for (i, e) in list.iter_mut().enumerate() {
            if let Some(ic) = icons.as_deref_mut() {
                let url = crate::official::skill_icon_by_name(&e.name);
                ic.icon(ui, url.as_deref(), 24.0);
            }
            ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(200.0));
            ui.add(egui::TextEdit::singleline(&mut e.value).desired_width(120.0));
            ui.add(egui::TextEdit::singleline(&mut e.notes).desired_width(320.0));
            ui.horizontal(|ui| row_buttons(ui, i, &mut action));
            ui.end_row();
        }
    });
    apply(list, action);
    if ui.button("➕ Ajouter une ligne").clicked() {
        list.push(Entry::default());
    }
}

fn gear_list(ui: &mut egui::Ui, list: &mut Vec<Gear>) {
    let mut action = None;
    egui::Grid::new("gear").striped(true).num_columns(5).show(ui, |ui| {
        for c in ["Emplacement", "Objet", "Enchant. / rang", "Pierres de mana / notes", ""] {
            ui.strong(c);
        }
        ui.end_row();
        for (i, g) in list.iter_mut().enumerate() {
            ui.add(egui::TextEdit::singleline(&mut g.slot).desired_width(160.0));
            ui.add(egui::TextEdit::singleline(&mut g.item).desired_width(220.0));
            ui.add(egui::TextEdit::singleline(&mut g.enchant).desired_width(80.0));
            ui.add(egui::TextEdit::singleline(&mut g.notes).desired_width(260.0));
            ui.horizontal(|ui| row_buttons(ui, i, &mut action));
            ui.end_row();
        }
    });
    apply(list, action);
    if ui.button("➕ Ajouter un emplacement").clicked() {
        list.push(Gear::default());
    }
}

fn priorities(ui: &mut egui::Ui, list: &mut Vec<Entry>) {
    ui.weak("Ordre de priorité (stats à monter, compétences à améliorer, objets à farmer…). Le haut = le plus important.");
    let mut action = None;
    egui::Grid::new("prio").striped(true).num_columns(4).show(ui, |ui| {
        for (i, e) in list.iter_mut().enumerate() {
            ui.strong(format!("{}.", i + 1));
            ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(260.0).hint_text("ex : Critique jusqu'à 1500"));
            ui.add(egui::TextEdit::singleline(&mut e.notes).desired_width(300.0).hint_text("pourquoi / où l'obtenir"));
            ui.horizontal(|ui| row_buttons(ui, i, &mut action));
            ui.end_row();
        }
    });
    apply(list, action);
    if ui.button("➕ Ajouter une priorité").clicked() {
        list.push(Entry::default());
    }
}
