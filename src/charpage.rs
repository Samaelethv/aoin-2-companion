//! Page « Personnage » : fiche officielle du personnage (API NCSoft) avec
//! équipement, compétences (icônes et niveaux comparés au build), Daevanion.

use crate::build::Build;
use crate::images::Images;
use crate::official::{self, CharData, CharRef, Task};
use eframe::egui;

#[derive(Default)]
pub struct CharPage {
    name: String,
    region: String,
    /// Serveur choisi (None = toute la région) et liste chargée pour `servers_region`.
    server: Option<u32>,
    servers: Vec<official::Server>,
    servers_region: String,
    servers_task: Task<Vec<official::Server>>,
    search: Task<Vec<CharRef>>,
    hits: Vec<CharRef>,
    load: Task<CharData>,
    pub data: Option<CharData>,
    err: Option<String>,
    started: bool,
}

/// Objectif du build pour une compétence (nom français) : texte et atteint ?
pub fn build_target(build: &Build, name: &str, category: &str, level: u32) -> Option<(String, bool)> {
    let num = |v: &str| v.split(|c: char| !c.is_ascii_digit()).filter(|t| !t.is_empty()).last()?.parse::<u32>().ok();
    if let Some(e) = build.skills.iter().find(|e| e.name == name) {
        return num(&e.value).map(|t| (format!("Obj. {t}"), level >= t));
    }
    if let Some(i) = build.passives.iter().position(|e| e.name == name) {
        return Some((format!("Prio {}", i + 1), true));
    }
    if let Some(e) = build.stigmas.iter().find(|e| e.name == name) {
        return Some(if e.value == "principal" { ("Obj. 20".into(), level >= 20) } else { ("Au choix".into(), true) });
    }
    let _ = category;
    None
}

fn grade_color(g: &str) -> egui::Color32 {
    match g {
        "Rare" => egui::Color32::from_rgb(110, 210, 110),
        "Legend" => egui::Color32::from_rgb(90, 160, 255),
        "Unique" => egui::Color32::from_rgb(240, 200, 70),
        "Epic" => egui::Color32::from_rgb(255, 140, 50),
        "Mythic" | "Myth" => egui::Color32::from_rgb(200, 110, 255),
        _ => egui::Color32::from_rgb(210, 210, 210),
    }
}

impl CharPage {
    /// Lance le chargement au démarrage si un personnage est déjà choisi.
    pub fn autoload(&mut self, ctx: &egui::Context, me: &Option<CharRef>) {
        if self.started {
            return;
        }
        self.started = true;
        if let Some(c) = me.clone() {
            self.load.start(ctx, move || official::load(&c));
        }
    }

    pub fn poll(&mut self) {
        if let Some(r) = self.load.take() {
            match r {
                Ok(d) => {
                    official::set_skill_icons(&d.skills);
                    self.data = Some(d);
                    self.err = None;
                }
                Err(e) => self.err = Some(e),
            }
        }
        if let Some(Ok(v)) = self.servers_task.take() {
            self.servers = v;
        }
        if let Some(r) = self.search.take() {
            match r {
                Ok(h) => {
                    self.err = if h.is_empty() { Some("aucun personnage trouvé".into()) } else { None };
                    self.hits = h;
                }
                Err(e) => self.err = Some(e),
            }
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, me: &mut Option<CharRef>, images: &mut Images, build: Option<&Build>) {
        let ctx = ui.ctx().clone();
        if self.region.is_empty() {
            self.region = me.as_ref().map_or("eu".into(), |c| c.region.clone());
            self.server = me.as_ref().map(|c| c.server_id);
        }
        if self.servers_region != self.region && !self.servers_task.busy() {
            self.servers_region = self.region.clone();
            self.servers.clear();
            let reg = self.region.clone();
            self.servers_task.start(&ctx, move || official::servers(&reg));
        }
        ui.horizontal(|ui| {
            ui.label("Personnage :");
            let r = ui.add(egui::TextEdit::singleline(&mut self.name).hint_text("nom en jeu").desired_width(160.0));
            egui::ComboBox::from_id_salt("region")
                .selected_text(official::REGIONS.iter().find(|x| x.0 == self.region).map_or("?", |x| x.1))
                .show_ui(ui, |ui| {
                    for (id, label) in official::REGIONS {
                        if ui.selectable_value(&mut self.region, id.to_string(), label).changed() {
                            self.server = None;
                        }
                    }
                });
            let race = |r: u32| if r == 2 { "Asmodiens" } else { "Elyséens" };
            let current = self
                .server
                .and_then(|id| self.servers.iter().find(|s| s.server_id == id))
                .map_or("Tous les serveurs".to_string(), |s| format!("{} ({})", s.server_name, race(s.race_id)));
            egui::ComboBox::from_id_salt("server").selected_text(current).height(400.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.server, None, "Tous les serveurs");
                for s in &self.servers {
                    ui.selectable_value(&mut self.server, Some(s.server_id), format!("{} ({})", s.server_name, race(s.race_id)));
                }
            });
            let go = ui.add_enabled(!self.search.busy(), egui::Button::new("🔍 Chercher")).clicked()
                || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go {
                let (n, reg, srv) = (self.name.clone(), self.region.clone(), self.server);
                self.search.start(&ctx, move || official::search(&n, &reg, srv));
            }
            if self.search.busy() {
                ui.spinner();
            }
            if let Some(c) = me.clone() {
                ui.separator();
                if ui.add_enabled(!self.load.busy(), egui::Button::new("🔄 Actualiser")).clicked() {
                    self.load.start(&ctx, move || official::load(&c));
                }
                if self.load.busy() {
                    ui.spinner();
                }
            }
        });
        if let Some(e) = &self.err {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
        if !self.hits.is_empty() {
            ui.label(format!("Choisis ton personnage ({} résultats) :", self.hits.len()));
            let mut pick = None;
            egui::ScrollArea::vertical().id_salt("hits").max_height(170.0).show(ui, |ui| ui.horizontal_wrapped(|ui| {
                for h in &self.hits {
                    if ui.button(format!("{} · niv. {} · {}", h.name, h.level, h.server_name)).clicked() {
                        pick = Some(h.clone());
                    }
                }
            }));
            if let Some(c) = pick {
                *me = Some(c.clone());
                self.hits.clear();
                self.load.start(&ctx, move || official::load(&c));
            }
        }
        ui.separator();
        let Some(d) = &self.data else {
            ui.weak("Cherche ton personnage (comme sur le site officiel) : sa fiche, son équipement et ses compétences s'affichent ici.");
            return;
        };

        ui.horizontal(|ui| {
            images.icon(ui, Some(&d.profile.profile_image), 64.0);
            ui.vertical(|ui| {
                ui.heading(format!("{} — {} niv. {}", d.profile.character_name, d.profile.class_name, d.profile.character_level));
                ui.label(format!(
                    "Puissance de combat {} · {} · {} · titre « {} » ({}/{} titres)",
                    crate::meter::fmt_num(d.profile.combat_power as f64),
                    d.profile.server_name,
                    d.profile.race_name,
                    d.profile.title_name,
                    d.titles_owned,
                    d.titles_total
                ));
                ui.horizontal(|ui| {
                    for (label, v) in [("Familier", &d.pet), ("Ailes", &d.wing)] {
                        if let Some((n, icon)) = v {
                            images.icon(ui, Some(icon), 22.0);
                            ui.label(format!("{label} : {n}"));
                        }
                    }
                });
            });
        });
        ui.separator();

        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            ui.columns(2, |cols| {
                let ui = &mut cols[0];
                ui.strong("Équipement");
                egui::Grid::new("equip").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    for it in &d.items {
                        images.icon(ui, Some(&it.icon), 30.0);
                        let ench = if it.enchant_level > 0 { format!(" +{}", it.enchant_level) } else { String::new() };
                        ui.label(egui::RichText::new(format!("{}{ench}", it.name)).color(grade_color(&it.grade)));
                        ui.end_row();
                    }
                });

                let ui = &mut cols[1];
                ui.strong("Daevanion");
                for b in &d.boards {
                    let p = if b.total_node_count > 0 { b.open_node_count as f32 / b.total_node_count as f32 } else { 0.0 };
                    ui.horizontal(|ui| {
                        images.icon(ui, Some(&b.icon), 20.0);
                        ui.add(egui::ProgressBar::new(p).desired_width(220.0).text(format!("{} : {}/{}", b.name, b.open_node_count, b.total_node_count)));
                    });
                }
                ui.add_space(6.0);
                ui.strong("Stats");
                egui::Grid::new("stats").striped(true).num_columns(2).show(ui, |ui| {
                    for s in &d.stats {
                        ui.label(&s.name).on_hover_text(s.stat_second_list.clone().unwrap_or_default().join("\n"));
                        ui.label(s.value.to_string());
                        ui.end_row();
                    }
                });
            });

            ui.separator();
            let mut cats: Vec<&str> = vec![];
            for s in &d.skills {
                if !cats.contains(&s.category.as_str()) {
                    cats.push(&s.category);
                }
            }
            if let Some(b) = build {
                ui.weak(format!("Objectifs du build « {} » : vert = atteint, orange = à monter.", b.name));
            }
            for cat in cats {
                let title = match cat {
                    "Active" => "Compétences actives",
                    "Passive" => "Passifs",
                    "Stigma" => "Stigmas",
                    other => other,
                };
                ui.strong(title);
                ui.horizontal_wrapped(|ui| {
                    for s in d.skills.iter().filter(|s| s.category == cat) {
                        ui.group(|ui| {
                            ui.set_width(150.0);
                            ui.horizontal(|ui| {
                                images.icon(ui, Some(&s.icon), 36.0);
                                ui.vertical(|ui| {
                                    let name = egui::RichText::new(&s.name).size(12.0);
                                    ui.label(if s.acquired == 1 { name } else { name.weak() });
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(format!("Niv. {}", s.skill_level)).size(11.0));
                                        if let Some((t, ok)) = build.and_then(|b| build_target(b, &s.name, cat, s.skill_level)) {
                                            let c = if ok { egui::Color32::from_rgb(110, 210, 110) } else { egui::Color32::from_rgb(255, 160, 60) };
                                            ui.label(egui::RichText::new(t).size(11.0).color(c));
                                        }
                                    });
                                });
                            });
                        });
                    }
                });
            }
        });
    }
}
