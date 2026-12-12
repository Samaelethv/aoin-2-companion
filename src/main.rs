#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aion2run;
mod backdrop;
mod build;
mod capfile;
mod capture;
mod charpage;
mod cubes;
mod daeread;
mod dailies;
mod gamemap;
mod gamewin;
mod guides;
mod hotkey;
mod idlib;
mod images;
mod lab;
mod meter;
mod monsters;
mod net;
mod netconn;
mod npcap;
mod official;
mod overlay;
mod petspage;
mod protocol;
mod sitedata;
mod skillread;
mod skills;
mod storage;
mod worldmap;

use eframe::egui;
use protocol::Protocol;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct Settings {
    process_pattern: String,
    marker_key: String,
    /// Écoute le jeu dès l'ouverture de l'app.
    auto_listen: bool,
    /// Écrit aussi le trafic dans un .a2cap (pour le Labo / un futur patch).
    record: bool,
    overlay: bool,
    overlay_locked: bool,
    overlay_pos: Option<[f32; 2]>,
    /// Opacité du fond de l'overlay verrouillé (0 = invisible, 1 = opaque).
    overlay_bg: f32,
    /// Overlay du build sélectionné.
    build_overlay: bool,
    build_overlay_pos: Option<[f32; 2]>,
    /// Chemin Daevanion superposé au plateau du jeu.
    dae_overlay: bool,
    dae_rect: Option<[f32; 4]>,
    dae_board: String,
    /// Caler la grille Daevanion automatiquement sur la fenêtre du jeu.
    dae_auto: bool,
    /// Niveaux visés posés sur la fenêtre Compétences du jeu.
    skills_overlay: bool,
    /// Mon personnage (API officielle).
    my_char: Option<official::CharRef>,
    /// Touche qui affiche l'app par-dessus le jeu (voir hotkey.rs).
    toggle_key: String,
    /// Points (familiers, ressources) sur la carte du jeu.
    map_overlay: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { process_pattern: "aion2".into(), marker_key: "F8".into(), auto_listen: true, record: false, overlay: false, overlay_locked: false, overlay_pos: None, overlay_bg: 0.55, build_overlay: false, build_overlay_pos: None, dae_overlay: false, dae_rect: None, dae_board: "34".into(), dae_auto: true, skills_overlay: false, my_char: None, toggle_key: "Début".into(), map_overlay: true }
    }
}

const MARKER_KEYS: [(&str, i32); 5] = [("F8", 0x77), ("F9", 0x78), ("F10", 0x79), ("F11", 0x7A), ("Pause", 0x13)];

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Builds,
    Meter,
    Capture,
    Lab,
    Perso,
    Pets,
    Dailies,
}

struct App {
    page: Page,
    store: build::BuildStore,
    saved_store: String,
    settings: Settings,
    saved_settings: Settings,
    build_ui: build::BuildUi,
    npcap: Result<Arc<npcap::Npcap>, String>,
    session: Option<capture::Session>,
    capture_error: Option<String>,
    last_capture: Option<std::path::PathBuf>,
    procs: Vec<netconn::ProcConns>,
    marker_note: String,
    meter: meter::Meter,
    protocol_name: &'static str,
    lab: lab::Lab,
    char_page: charpage::CharPage,
    pets_page: Option<petspage::PetsPage>,
    dailies: dailies::DailiesPage,
    images: images::Images,
    overlay: overlay::Overlay,
    build_overlay: overlay::BuildOverlay,
    dae_overlay: overlay::DaevOverlay,
    /// Fenêtre du jeu (pixels physiques) et moment du dernier relevé.
    game_rect: Option<[i32; 4]>,
    game_rect_at: std::time::Instant,
    /// Cases acquises lues à l'écran (plateau Daevanion du jeu).
    dae_reading: Option<daeread::Reading>,
    /// Plateau reconnu à l'écran (mode Auto).
    dae_detected: Option<daeread::Detected>,
    /// Fenêtre Compétences reconnue à l'écran.
    skills_detected: Option<skillread::Detected>,
    skills_read_at: std::time::Instant,
    /// (onglet, case → compétence reconnue, lectures ratées d'affilée).
    skills_cache: (&'static str, std::collections::HashMap<usize, (String, String)>, u32),
    dae_read_at: std::time::Instant,
    /// Le jeu (ou l'app elle-même) est au premier plan : sinon les overlays se cachent.
    game_front: bool,
    game_front_at: std::time::Instant,
    game_pids: (std::collections::HashSet<u32>, std::time::Instant),
    /// Touche réellement enregistrée auprès de Windows (et si elle a été acceptée).
    hotkey: (String, bool),
    /// Calage de la carte du jeu (fil de fond, voir gamemap.rs).
    gamemap: std::sync::Arc<gamemap::Shared>,
    gamemap_started: bool,
    idlib_saved: std::time::Instant,
}

impl App {
    /// Vrai si la fenêtre au premier plan est le jeu ou cette app (overlays, mode
    /// par-dessus le jeu). Les overlays ne s'affichent pas sur le bureau ou les autres pages.
    fn update_game_front(&mut self) {
        if self.game_front_at.elapsed() < std::time::Duration::from_millis(250) {
            return;
        }
        self.game_front_at = std::time::Instant::now();
        if self.game_pids.1.elapsed() > std::time::Duration::from_secs(5) {
            self.game_pids = (gamewin::game_pids(&self.settings.process_pattern), std::time::Instant::now());
        }
        let fg = gamewin::foreground_pid();
        self.game_front = fg == std::process::id() || self.game_pids.0.contains(&fg);
    }

    /// Cube caché apparu autour de toi : bip, bandeau (distance et direction si la
    /// mini-carte est calée) ; disparaît quand le cube est ouvert.
    fn cube_alert(&mut self, ctx: &egui::Context, front: bool) {
        if cubes::take_new() > 0 {
            unsafe {
                windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK);
            }
        }
        let list = cubes::active();
        if list.is_empty() || !front {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        // Ma position : centre de la mini-carte calée.
        let me = self.gamemap.mini.lock().unwrap().clone().and_then(|m| {
            let info = petspage::data().maps.iter().find(|i| i.id == m.map_id)?;
            let c = [(m.area[0] + m.area[2] / 2.0 - m.origin[0]) / m.scale, (m.area[1] + m.area[3] / 2.0 - m.origin[1]) / m.scale];
            Some((m.map_id.clone(), info.to_world(c[0], c[1])))
        });
        let mut lines: Vec<String> = list
            .iter()
            .take(3)
            .map(|c| match &me {
                Some((map, p)) if *map == c.map_id => {
                    let (dx, dy) = (c.pos[0] - p[0], c.pos[1] - p[1]);
                    format!("Cube caché à {:.0} m — {}", dx.hypot(dy) / 100.0, cubes::direction(dx, dy))
                }
                _ => "Cube caché tout près !".to_string(),
            })
            .collect();
        lines.dedup();
        let Some(g) = gamewin::game_client_rect(&self.settings.process_pattern) else { return };
        let f = g[3] as f32 / 1080.0;
        let rect = [g[0] as f32 + g[2] as f32 / 2.0 - 260.0 * f, g[1] as f32 + 6.0 * f, 520.0 * f, (34.0 * lines.len() as f32 + 10.0) * f];
        overlay::show_alert(ctx, rect, &lines);
    }

    /// Carte du jeu : lance le fil de calage et dessine les points par-dessus.
    fn gamemap_frame(&mut self, ctx: &egui::Context, front: bool) {
        use std::sync::atomic::Ordering;
        if !self.gamemap_started {
            self.gamemap_started = true;
            let d = petspage::data();
            let maps = d
                .maps
                .iter()
                .filter(|m| d.spawns.get(&m.id).is_some_and(|v| !v.is_empty()) || d.resources.get(&m.id).is_some_and(|v| !v.is_empty()))
                .cloned()
                .collect();
            gamemap::spawn(self.gamemap.clone(), maps, ctx.clone());
        }
        self.gamemap.enabled.store(self.settings.map_overlay, Ordering::Relaxed);
        // La fenêtre principale de l'app au premier plan cache la carte du jeu ;
        // le panneau de filtres (aussi à l'app), lui, ne compte pas.
        let game_fg = front && !hotkey::main_in_front();
        self.gamemap.game_front.store(game_fg, Ordering::Relaxed);
        *self.gamemap.pattern.lock().unwrap() = self.settings.process_pattern.clone();
        if !self.settings.map_overlay || !game_fg {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
        self.gamemap.drawn.lock().unwrap().clear();
        // Mini-carte (grande carte fermée) : mêmes points, plus petits.
        let mini = self.gamemap.mini.lock().unwrap().clone();
        if let Some(m) = mini {
            let page = self.pets_page.get_or_insert_with(Default::default);
            if let Some(info) = petspage::data().maps.iter().find(|i| i.id == m.map_id).cloned() {
                let a = m.area;
                let raw = page.ingame_points(&m.map_id);
                let images = &mut self.images;
                let pts: Vec<overlay::MapPoint> = raw
                    .into_iter()
                    .filter_map(|(w, c, _, icon)| {
                        let px = info.to_pixel(w[0], w[1]);
                        let s = [m.origin[0] + px.x * m.scale, m.origin[1] + px.y * m.scale];
                        let inside = s[0] >= a[0] + 6.0 && s[1] >= a[1] + 6.0 && s[0] < a[0] + a[2] - 6.0 && s[1] < a[1] + a[3] - 6.0;
                        inside.then(|| (s, c, 7.0, images.get(ctx, &icon).map(|t| t.id())))
                    })
                    .collect();
                *self.gamemap.drawn.lock().unwrap() = pts.iter().map(|(p, _, r, _)| [p[0], p[1], *r + 2.0]).collect();
                overlay::show_map_points(ctx, overlay::MINI_TITLE, a, &pts);
            }
        }
        let forced = self.pets_page.get_or_insert_with(Default::default).forced_map();
        *self.gamemap.forced.lock().unwrap() = forced.clone();
        let lock = self.gamemap.lock.lock().unwrap().clone();
        if lock.is_none() && self.gamemap.map_open.load(Ordering::Relaxed) {
            // Carte ouverte mais pas encore calée : le panneau (choix de la carte) reste là.
            if let Some(g) = gamewin::game_client_rect(&self.settings.process_pattern) {
                let a = gamemap::map_area(g).map(|v| v as f32);
                let f = a[3] / 950.0;
                let panel = [a[0] + a[2] - (gamemap::PANEL_W - 10.0) * f, a[1] + 60.0 * f, (gamemap::PANEL_W - 20.0) * f, 660.0 * f];
                let map_id = forced.unwrap_or_default();
                let page = self.pets_page.get_or_insert_with(Default::default);
                overlay::show_map_filters(ctx, panel, |ui| page.ingame_filters(ui, &map_id));
            }
        }
        let Some(lock) = lock else { return };
        let page = self.pets_page.get_or_insert_with(Default::default);
        let info = petspage::data().maps.iter().find(|m| m.id == lock.map_id).cloned();
        let Some(info) = info else { return };
        let a = lock.area;
        // Panneau de filtres à droite de la carte.
        let f = a[3] / 950.0;
        let panel = [a[0] + a[2] - (gamemap::PANEL_W - 10.0) * f, a[1] + 60.0 * f, (gamemap::PANEL_W - 20.0) * f, 660.0 * f];
        let map_id = lock.map_id.clone();
        overlay::show_map_filters(ctx, panel, |ui| page.ingame_filters(ui, &map_id));
        let raw = page.ingame_points(&lock.map_id);
        let images = &mut self.images;
        let pts: Vec<overlay::MapPoint> = raw
            .into_iter()
            .filter_map(|(w, c, _, icon)| {
                let px = info.to_pixel(w[0], w[1]);
                let s = [lock.origin[0] + px.x * lock.scale, lock.origin[1] + px.y * lock.scale];
                let in_panel = s[0] >= panel[0] - 12.0 && s[1] >= panel[1] - 12.0 && s[0] < panel[0] + panel[2] + 12.0 && s[1] < panel[1] + panel[3] + 12.0;
                let inside = s[0] >= a[0] + 12.0 && s[1] >= a[1] + 12.0 && s[0] < a[0] + a[2] - 12.0 && s[1] < a[1] + a[3] - 12.0;
                (!in_panel && inside).then(|| (s, c, 11.0, images.get(ctx, &icon).map(|t| t.id())))
            })
            .collect();
        *self.gamemap.drawn.lock().unwrap() = pts.iter().map(|(p, _, r, _)| [p[0], p[1], *r + 2.0]).collect();
        overlay::show_map_points(ctx, overlay::MAP_TITLE, a, &pts);
    }

    fn new() -> Self {
        let store: build::BuildStore = storage::load_json("builds.json");
        let settings: Settings = storage::load_json("settings.json");
        let settings_pos = settings.overlay_pos;
        let build_pos = settings.build_overlay_pos;
        let dae_rect = settings.dae_rect;
        // Pour les captures de vérification : AION2_START_PAGE=perso|pets.
        let page = match std::env::var("AION2_START_PAGE").as_deref() {
            Ok("perso") => Page::Perso,
            Ok("pets") => Page::Pets,
            Ok("dailies") => Page::Dailies,
            _ => Page::Builds,
        };
        let mut app = Self {
            page,
            saved_store: serde_json::to_string(&store).unwrap_or_default(),
            store,
            saved_settings: settings.clone(),
            settings,
            build_ui: Default::default(),
            npcap: npcap::Npcap::load(),
            session: None,
            capture_error: None,
            last_capture: None,
            procs: vec![],
            marker_note: String::new(),
            meter: Default::default(),
            protocol_name: protocol::Aion2::default().name(),
            lab: Default::default(),
            char_page: Default::default(),
            pets_page: None,
            dailies: Default::default(),
            game_front: true,
            hotkey: (String::new(), false),
            gamemap: Default::default(),
            gamemap_started: false,
            idlib_saved: std::time::Instant::now(),
            game_front_at: std::time::Instant::now(),
            game_pids: (Default::default(), std::time::Instant::now() - std::time::Duration::from_secs(60)),
            images: Default::default(),
            overlay: overlay::Overlay::new(settings_pos),
            build_overlay: overlay::BuildOverlay::new(build_pos),
            dae_overlay: overlay::DaevOverlay::new(dae_rect),
            game_rect: None,
            dae_reading: None,
            dae_detected: None,
            skills_detected: None,
            skills_read_at: std::time::Instant::now(),
            skills_cache: ("", Default::default(), 0),
            dae_read_at: std::time::Instant::now(),
            game_rect_at: std::time::Instant::now() - std::time::Duration::from_secs(10),
        };
        if app.settings.auto_listen {
            app.start_session();
        }
        app
    }

    fn start_session(&mut self) {
        let Ok(np) = &self.npcap else { return };
        let key = MARKER_KEYS.iter().find(|(k, _)| *k == self.settings.marker_key).map_or(0x77, |(_, v)| *v);
        match capture::Session::start(np.clone(), self.settings.process_pattern.clone(), key, Box::new(protocol::Aion2::default()), self.settings.record) {
            Ok(s) => {
                self.session = Some(s);
                self.capture_error = None;
            }
            Err(e) => self.capture_error = Some(e),
        }
    }

    fn autosave(&mut self) {
        let s = serde_json::to_string(&self.store).unwrap_or_default();
        if s != self.saved_store && storage::save_json("builds.json", &self.store).is_ok() {
            self.saved_store = s;
        }
        if self.settings != self.saved_settings && storage::save_json("settings.json", &self.settings).is_ok() {
            self.saved_settings = self.settings.clone();
        }
    }

    /// Fenêtre Compétences du jeu : reconnaît les icônes et pose les niveaux visés.
    fn skills_frame(&mut self, ctx: &egui::Context) {
        if !self.settings.skills_overlay {
            return;
        }
        let Some(build) = self.store.selected_build() else { return };
        let class_id = guides::class_slug(&build.class);
        if self.skills_read_at.elapsed() > std::time::Duration::from_millis(700) {
            if self.game_rect_at.elapsed() > std::time::Duration::from_secs(1) {
                self.game_rect = gamewin::game_client_rect(&self.settings.process_pattern);
                self.game_rect_at = std::time::Instant::now();
            }
            match self.game_rect.and_then(|g| skillread::detect(g, class_id)) {
                Some(d) => {
                    // Mémoire par case : une icône mal lue une fois ne fait pas
                    // clignoter sa pastille ; vidée au changement d'onglet.
                    if self.skills_cache.0 != d.tab {
                        self.skills_cache = (d.tab, Default::default(), 0);
                    }
                    for (i, (_, st)) in d.slots.iter().enumerate() {
                        match st {
                            skillread::SlotState::Empty => {
                                self.skills_cache.1.remove(&i);
                            }
                            skillread::SlotState::Skill { slug, kind } => {
                                self.skills_cache.1.insert(i, (slug.clone(), kind.clone()));
                            }
                            skillread::SlotState::Unknown => {}
                        }
                    }
                    self.skills_cache.2 = 0;
                    self.skills_detected = Some(d);
                }
                None => {
                    // Deux lectures ratées d'affilée : la fenêtre est fermée.
                    self.skills_cache.2 += 1;
                    if self.skills_cache.2 >= 2 {
                        self.skills_cache = ("", Default::default(), 2);
                        self.skills_detected = None;
                    }
                }
            }
            self.skills_read_at = std::time::Instant::now();
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let (Some(det), Some(g)) = (&self.skills_detected, self.game_rect) else { return };
        let s = det.scale;
        let mut labels = vec![];
        for (i, (center, _)) in det.slots.iter().enumerate() {
            let Some((slug, kind)) = self.skills_cache.1.get(&i) else { continue };
            let fr = sitedata::skill_fr(class_id, slug).unwrap_or_default();
            // Juste au-dessus du « Niv. » affiché en bas de l'icône.
            let at = [center[0], center[1] + 8.0 * s];
            match kind.as_str() {
                "active" => {
                    let lvl = build.skills.iter().find(|e| e.name == fr).and_then(|e| {
                        e.value.split(|c: char| !c.is_ascii_digit()).filter(|t| !t.is_empty()).last()?.parse::<u32>().ok()
                    });
                    if let Some(l) = lvl {
                        labels.push((at, format!("Obj. {l}"), egui::Color32::from_rgb(235, 115, 25)));
                    }
                }
                "passive" => {
                    if let Some(i) = build.passives.iter().position(|e| e.name == fr) {
                        labels.push((at, format!("Prio {}", i + 1), egui::Color32::from_rgb(40, 110, 200)));
                    }
                }
                "stigma" => {
                    if let Some(e) = build.stigmas.iter().find(|e| e.name == fr) {
                        // Le site ne chiffre pas les stigmas : niveau 20 = plafond du
                        // Global, visé pour les stigmas principaux du build.
                        let (text, color) = if e.value == "principal" {
                            ("Obj. 20", egui::Color32::from_rgb(235, 115, 25))
                        } else {
                            ("Au choix", egui::Color32::from_rgb(40, 110, 200))
                        };
                        labels.push((at, text.to_string(), color));
                    }
                }
                _ => {}
            }
        }
        let region = [(g[0] + g[2]) as f32 - 400.0 * s, g[1] as f32 + 200.0 * s, 380.0 * s, 430.0 * s];
        overlay::show_skill_labels(ctx, region, s, &labels);
    }

    fn capture_page(&mut self, ui: &mut egui::Ui) {
        ui.heading("Capture du trafic d'AION 2");
        ui.label(
            "Lecture passive via Npcap : seules les connexions TCP du processus du jeu sont enregistrées. \
             Rien n'est envoyé au jeu ni modifié. Outil non officiel : NCSoft peut sanctionner son usage.",
        );
        ui.separator();
        match &self.npcap {
            Ok(_) => {}
            Err(e) => {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
                ui.label("Installe Npcap (npcap.com) en cochant « WinPcap API-compatible Mode », puis clique Réessayer.");
                if ui.button("Réessayer").clicked() {
                    self.npcap = npcap::Npcap::load();
                    if self.npcap.is_ok() && self.settings.auto_listen {
                        self.start_session();
                    }
                }
                return;
            }
        }

        if let Some(s) = &self.session {
            let st = s.stats.lock().unwrap().clone();
            match &s.path {
                Some(p) => ui.colored_label(egui::Color32::from_rgb(255, 90, 90), format!("🔴 Écoute + enregistrement → {}", p.display())),
                None => ui.colored_label(egui::Color32::from_rgb(120, 200, 120), "🟢 Écoute en direct (rien n'est enregistré sur le disque)"),
            };
            if st.game_procs.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(230, 180, 80),
                    format!("Aucun processus contenant « {} » avec des connexions : lance le jeu ou corrige le nom.", self.settings.process_pattern));
            } else {
                ui.label(format!("Jeu détecté : {}", st.game_procs.join(", ")));
            }
            ui.label(format!(
                "Paquets vus : {} · du jeu : {} · flux : {} · reçu : {} o · envoyé : {} o · trous : {}",
                st.packets_seen, st.packets_game, st.flows, st.bytes_s2c, st.bytes_c2s, st.gaps
            ));
            ui.weak(format!("Cartes réseau écoutées : {}", st.devices.join(" · ")));
            for e in &st.errors {
                ui.colored_label(egui::Color32::LIGHT_RED, e);
            }
            ui.horizontal(|ui| {
                ui.label(format!("Repère : touche {} en jeu, ou", self.settings.marker_key));
                ui.add(egui::TextEdit::singleline(&mut self.marker_note).hint_text("note").desired_width(160.0));
                if ui.button("📍 Repère maintenant").clicked() {
                    s.add_marker(&self.marker_note);
                    self.marker_note.clear();
                }
            });
            {
                let mut m = s.markers.lock().unwrap();
                ui.label(format!("{} repère(s). Note la valeur vue à l'écran pour chacun :", m.len()));
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    egui::Grid::new("live_mk").striped(true).show(ui, |ui| {
                        for mk in m.iter_mut().rev() {
                            ui.label(format!("#{}", mk.id));
                            ui.label(chrono::DateTime::from_timestamp_micros(mk.ts_us as i64)
                                .map(|d| d.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
                                .unwrap_or_default());
                            ui.add(egui::TextEdit::singleline(&mut mk.value).hint_text("dégâts vus").desired_width(100.0));
                            ui.add(egui::TextEdit::singleline(&mut mk.note).hint_text("compétence, crit…").desired_width(200.0));
                            ui.end_row();
                        }
                    });
                });
            }
            if ui.button("⏹ Arrêter l'écoute").clicked() {
                if let Some(path) = self.session.take().unwrap().stop() {
                    self.last_capture = Some(path);
                }
            }
            return;
        }

        egui::Grid::new("cap_cfg").num_columns(2).show(ui, |ui| {
            ui.label("Nom du processus du jeu contient");
            ui.text_edit_singleline(&mut self.settings.process_pattern);
            ui.end_row();
            ui.label("Touche de repère");
            egui::ComboBox::from_id_salt("mkkey").selected_text(self.settings.marker_key.clone()).show_ui(ui, |ui| {
                for (k, _) in MARKER_KEYS {
                    ui.selectable_value(&mut self.settings.marker_key, k.to_string(), k);
                }
            });
            ui.end_row();
            ui.label("Écouter dès l'ouverture de l'app");
            ui.checkbox(&mut self.settings.auto_listen, "");
            ui.end_row();
            ui.label("Enregistrer aussi dans un fichier");
            ui.checkbox(&mut self.settings.record, "").on_hover_text("Utile seulement pour le Labo, si un patch casse le décodage");
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("▶ Démarrer l'écoute").clicked() {
                self.start_session();
            }
            if ui.button("🔎 Lister les processus réseau").on_hover_text("Pour trouver le nom exact de l'exécutable du jeu").clicked() {
                self.procs = netconn::snapshot();
            }
        });
        if let Some(e) = &self.capture_error {
            ui.colored_label(egui::Color32::LIGHT_RED, e);
        }
        if let Some(p) = self.last_capture.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("Dernière capture : {}", p.display()));
                if ui.button("Ouvrir dans le Labo").clicked() {
                    self.lab.open(p);
                    self.page = Page::Lab;
                }
            });
        }
        if !self.procs.is_empty() {
            ui.separator();
            egui::ScrollArea::vertical().id_salt("procs").max_height(220.0).show(ui, |ui| {
                for p in self.procs.clone() {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} (pid {}) · {} connexion(s)", p.name, p.pid, p.conns.len()));
                        if ui.small_button("Utiliser").clicked() {
                            self.settings.process_pattern = p.name.trim_end_matches(".exe").to_string();
                        }
                    });
                }
            });
        }
        ui.separator();
        ui.strong("Procédure pour décoder les dégâts");
        ui.label(
            "1. Lance AION 2, va devant un mannequin d'entraînement.\n\
             2. Démarre la capture ici.\n\
             3. Utilise UNE compétence, regarde le chiffre de dégâts, appuie sur la touche de repère.\n\
             4. Recommence 10 à 20 fois, avec des compétences différentes (et quelques critiques).\n\
             5. Écris la valeur vue pour chaque repère, arrête la capture, ouvre-la dans le Labo.\n\
             6. « Analyse auto des repères » cherche l'en-tête commun : c'est ce qui permet d'écrire le décodeur.",
        );
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(s) = &self.session {
            while let Ok(ev) = s.events.try_recv() {
                self.meter.push(ev);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        self.meter.tick(capture::now_us());

        // Fiche officielle du personnage : chargée au démarrage (icônes officielles partout).
        self.char_page.autoload(ctx, &self.settings.my_char);
        self.char_page.poll();
        self.dailies.poll();
        // Familiers : relevés du jeu (connexion, âmes, familier obtenu) appliqués et gardés.
        self.pets_page.get_or_insert_with(Default::default).poll_auto();

        egui::TopBottomPanel::top("nav").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("AION 2 Companion");
                ui.separator();
                ui.selectable_value(&mut self.page, Page::Perso, "👤 Personnage");
                ui.selectable_value(&mut self.page, Page::Builds, "Builds");
                ui.selectable_value(&mut self.page, Page::Dailies, "📅 Journaliers");
                ui.selectable_value(&mut self.page, Page::Pets, "🗺 Carte & familiers");
                ui.selectable_value(&mut self.page, Page::Meter, "📈 DPS Meter");
                let cap = if self.session.is_some() { "🟢 Écoute" } else { "📡 Écoute" };
                ui.selectable_value(&mut self.page, Page::Capture, cap);
                ui.selectable_value(&mut self.page, Page::Lab, "Labo");
                ui.separator();
                if let Some(sess) = &self.session {
                    if ui.button("💾 Sauver 5 min").on_hover_text(
                        "Enregistre les 5 dernières minutes de trafic du jeu (ex. une cible sans nom) pour l'analyser",
                    ).clicked() {
                        sess.request_dump();
                    }
                    match &*sess.last_dump.lock().unwrap() {
                        Some(Ok(p)) => {
                            ui.weak(format!("✔ {}", p.file_name().unwrap_or_default().to_string_lossy()));
                        }
                        Some(Err(e)) => {
                            ui.colored_label(egui::Color32::LIGHT_RED, e);
                        }
                        None => {}
                    }
                    ui.separator();
                }
                ui.label("App en jeu :").on_hover_text("Touche qui affiche l'app par-dessus le jeu (et la recache), même quand le jeu est au premier plan");
                egui::ComboBox::from_id_salt("toggle_key").width(60.0).selected_text(self.settings.toggle_key.clone()).show_ui(ui, |ui| {
                    for (k, _) in hotkey::KEYS {
                        ui.selectable_value(&mut self.settings.toggle_key, k.to_string(), k);
                    }
                });
                ui.separator();
                let st = self.gamemap.status.lock().unwrap().clone();
                ui.checkbox(&mut self.settings.map_overlay, "Carte en jeu")
                    .on_hover_text(format!("Familiers et ressources choisis dans « Carte & familiers », posés sur la carte du jeu (touche M).
État : {st}"));
                ui.checkbox(&mut self.settings.overlay, "Overlay dégâts").on_hover_text("Fenêtre des dégâts par-dessus le jeu");
                ui.checkbox(&mut self.settings.build_overlay, "Build en jeu").on_hover_text("Le build sélectionné, par-dessus le jeu");
                ui.checkbox(&mut self.settings.skills_overlay, "Compétences en jeu")
                    .on_hover_text("Niveaux visés par le build sur la fenêtre Compétences du jeu (onglet Maîtrise)");
                ui.checkbox(&mut self.settings.dae_overlay, "Daevanion en jeu")
                    .on_hover_text("Le chemin Daevanion du build (importé d'aion2.run) par-dessus le plateau du jeu");
                if self.settings.dae_overlay {
                    let boards: Vec<String> = self.store.selected_build().map(|b| b.daevanion_path.keys().cloned().collect()).unwrap_or_default();
                    if boards.is_empty() {
                        ui.weak("(build sans chemin : importe un lien aion2.run)");
                    } else {
                        if !boards.contains(&self.settings.dae_board) {
                            self.settings.dae_board = boards[0].clone();
                        }
                        egui::ComboBox::from_id_salt("dae_board").selected_text(aion2run::board_name(&self.settings.dae_board)).show_ui(ui, |ui| {
                            for b in &boards {
                                ui.selectable_value(&mut self.settings.dae_board, b.clone(), aion2run::board_name(b));
                            }
                        });
                        ui.checkbox(&mut self.settings.dae_auto, "Auto")
                            .on_hover_text("Cale la grille sur le plateau dans la fenêtre du jeu (ouvre le Daevanion en jeu)");
                        if self.settings.dae_auto && self.game_rect.is_none() {
                            ui.weak("(jeu introuvable)");
                        } else if self.settings.dae_auto && self.dae_detected.as_ref().is_some_and(|d| !boards.contains(&d.board)) {
                            ui.weak("(ce plateau n'est pas dans le build)");
                        }
                        let path = self.store.selected_build().and_then(|b| b.daevanion_path.get(&self.settings.dae_board));
                        let reading = if self.settings.dae_auto { self.dae_detected.as_ref().map(|d| &d.reading) } else { self.dae_reading.as_ref() };
                        match (reading, path) {
                            (Some(r), Some(path)) if r.open => match path.iter().position(|id| !r.acquired.contains(id)) {
                                Some(i) => ui.label(egui::RichText::new(format!("Prochaine : n° {}", i + 1)).color(egui::Color32::from_rgb(255, 200, 60))),
                                None if r.complete => ui.label(egui::RichText::new("✔ Plateau terminé en entier").color(egui::Color32::from_rgb(110, 230, 120))),
                                None => ui.label(egui::RichText::new("✔ Chemin du build terminé").color(egui::Color32::from_rgb(110, 230, 120))),
                            },
                            _ => ui.weak("(ouvre le Daevanion en jeu)"),
                        };
                    }
                }
                if self.settings.overlay || self.settings.build_overlay || self.settings.dae_overlay || self.settings.skills_overlay {
                    ui.checkbox(&mut self.settings.overlay_locked, "🔒 Verrouiller")
                        .on_hover_text("Verrouillé : les clics traversent les overlays. Déverrouille pour les déplacer.");
                    ui.add(egui::Slider::new(&mut self.settings.overlay_bg, 0.0..=1.0).show_value(false).text("Fond"))
                        .on_hover_text("Opacité du fond derrière les chiffres (overlay verrouillé)");
                }
            });
        });

        match self.page {
            Page::Builds => self.build_ui.show(ctx, &mut self.store),
            Page::Meter => {
                let capturing = self.session.is_some();
                let name = self.protocol_name;
                egui::CentralPanel::default().show(ctx, |ui| self.meter.show(ui, &mut self.store, name, capturing));
            }
            Page::Capture => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.capture_page(ui));
                });
            }
            Page::Perso => {
                let build = self.store.selected_build().cloned();
                egui::CentralPanel::default().show(ctx, |ui| {
                    self.char_page.show(ui, &mut self.settings.my_char, &mut self.images, build.as_ref())
                });
            }
            // Créée au premier affichage (portraits et cartes chargés à la demande).
            Page::Pets => self
                .pets_page
                .get_or_insert_with(|| {
                    let mut p = petspage::PetsPage::default();
                    if let Ok(id) = std::env::var("AION2_TEST_PET") {
                        p.preselect(&id);
                    }
                    p
                })
                .show(ctx, &self.gamemap.status.lock().unwrap().clone()),
            Page::Dailies => {
                let capturing = self.session.is_some();
                egui::CentralPanel::default().show(ctx, |ui| self.dailies.show(ui, capturing));
            }
            Page::Lab => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.lab.show(ui));
                });
            }
        }

        if self.hotkey.0 != self.settings.toggle_key {
            self.hotkey = (self.settings.toggle_key.clone(), hotkey::start(&self.settings.toggle_key));
        }
        self.update_game_front();
        let front = self.game_front;
        self.gamemap_frame(ctx, front);
        self.cube_alert(ctx, front);
        if self.idlib_saved.elapsed() > std::time::Duration::from_secs(10) {
            idlib::save_if_dirty();
            self.idlib_saved = std::time::Instant::now();
        }
        if self.settings.overlay || self.settings.build_overlay || self.settings.dae_overlay {
            // Pour réapparaître dès que le jeu repasse au premier plan.
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if self.settings.overlay && front {
            *protocol::OWN_NAME.lock().unwrap() = self.settings.my_char.as_ref().map_or(String::new(), |c| c.name.clone());
            self.overlay.show(ctx, &self.meter, self.settings.overlay_locked, self.settings.overlay_bg, self.session.is_some(), &mut self.images);
            // L'overlay doit se rafraîchir même si la fenêtre principale est en arrière-plan.
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if !self.settings.overlay || !front {
            self.overlay.hide_backdrop();
        }
        if self.build_ui.request_in_game {
            self.build_ui.request_in_game = false;
            self.settings.build_overlay = true;
        }
        if self.settings.build_overlay && front {
            self.build_overlay.show(ctx, self.store.selected_build(), self.settings.overlay_locked, self.settings.overlay_bg);
        } else {
            self.build_overlay.hide_backdrop();
        }
        let dae = self.store.selected_build().and_then(|b| {
            let nodes = b.daevanion_path.get(&self.settings.dae_board)?.clone();
            let class_id = guides::class_slug(&b.class).to_string();
            Some((nodes, b.daevanion_targets.get(&self.settings.dae_board).cloned().unwrap_or_default(), class_id))
        });
        if let (true, Some((_, _, class_id))) = (self.settings.dae_overlay, &dae) {
            if self.settings.dae_auto && self.dae_read_at.elapsed() > std::time::Duration::from_millis(700) {
                if self.game_rect_at.elapsed() > std::time::Duration::from_secs(1) {
                    self.game_rect = gamewin::game_client_rect(&self.settings.process_pattern);
                    self.game_rect_at = std::time::Instant::now();
                }
                self.dae_detected = self.game_rect.and_then(|g| daeread::detect(g, class_id));
                // L'app suit l'onglet ouvert en jeu.
                if let Some(d) = &self.dae_detected {
                    self.settings.dae_board = d.board.clone();
                }
                self.dae_read_at = std::time::Instant::now();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let dae = self.store.selected_build().and_then(|b| {
            let nodes = b.daevanion_path.get(&self.settings.dae_board)?.clone();
            let class_id = guides::class_slug(&b.class).to_string();
            Some((nodes, b.daevanion_targets.get(&self.settings.dae_board).cloned().unwrap_or_default(), class_id))
        });
        if let (true, Some((nodes, targets, class_id))) = (self.settings.dae_overlay && front, dae) {
            let board = self.settings.dae_board.clone();
            if self.settings.dae_auto {
                // Plateau reconnu à l'écran : grille calée dessus, transparente d'office.
                // Sinon (Daevanion fermé), rien n'est affiché.
                if let Some(d) = self.dae_detected.as_ref().filter(|d| d.board == board) {
                    self.dae_overlay.show(ctx, &board, &nodes, &targets, true, Some(d.rect), Some(&d.reading));
                }
            } else {
                let locked = self.settings.overlay_locked;
                if locked && self.dae_read_at.elapsed() > std::time::Duration::from_millis(500) {
                    let ppp = ctx.pixels_per_point();
                    let rect = self.dae_overlay.rect.map(|r| [r[0] * ppp, r[1] * ppp, r[2] * ppp, r[3] * ppp]);
                    self.dae_reading = rect.and_then(|r| daeread::read(r, &class_id, &board));
                    self.dae_read_at = std::time::Instant::now();
                }
                let reading = if locked { self.dae_reading.as_ref() } else { None };
                self.dae_overlay.show(ctx, &board, &nodes, &targets, locked, None, reading);
            }
        }
        if front {
            self.skills_frame(ctx);
        }
        if !ctx.input(|i| i.pointer.any_down()) {
            if self.dae_overlay.rect != self.settings.dae_rect {
                self.settings.dae_rect = self.dae_overlay.rect;
            }
            if self.overlay.pos() != self.settings.overlay_pos {
                self.settings.overlay_pos = self.overlay.pos();
            }
            if self.build_overlay.pos() != self.settings.build_overlay_pos {
                self.settings.build_overlay_pos = self.build_overlay.pos();
            }
        }

        if ctx.input(|i| !i.events.is_empty()) {
            self.autosave();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        idlib::save_if_dirty();
        self.settings.overlay_pos = self.overlay.pos();
        self.settings.build_overlay_pos = self.build_overlay.pos();
        self.settings.dae_rect = self.dae_overlay.rect;
        self.autosave();
        if let Some(s) = self.session.take() {
            s.stop();
        }
    }
}

fn main() -> eframe::Result {
    // Toute erreur interne est notée dans crash.log (sinon l'app se ferme sans trace).
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let bt = std::backtrace::Backtrace::force_capture();
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(storage::data_dir().join("crash.log")) {
            let _ = writeln!(f, "{} [{thread}] {info}
{bt}
", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"));
        }
    }));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(hotkey::TITLE)
            .with_inner_size([1150.0, 760.0])
            .with_min_inner_size([800.0, 500.0])
            // Captures de vérification : fenêtre hors de l'écran pour ne pas gêner.
            .with_position(if std::env::var_os("AION2_TEST_OFFSCREEN").is_some() { [-5000.0, 0.0] } else { [120.0, 120.0] }),
        ..Default::default()
    };
    eframe::run_native("AION 2 Companion", options, Box::new(|_cc| Ok(Box::new(App::new()))))
}
