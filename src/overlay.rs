//! Overlays : petites fenêtres sans bordure, toujours au-dessus du jeu.
//! - `Overlay` : dégâts du combat en cours (moi, puis mes alliés) ;
//! - `BuildOverlay` : le build sélectionné, pour l'avoir sous les yeux en jeu.
//!
//! Déverrouillées, on les déplace en les faisant glisser ; verrouillées, les
//! clics les traversent (jusqu'au jeu). Le jeu doit être en « fenêtré » ou
//! « plein écran fenêtré » pour qu'elles restent visibles par-dessus.
//!
//! Transparence : le contexte OpenGL ne gère pas l'alpha sur toutes les cartes,
//! donc chaque fenêtre passe en « layered » Windows avec le noir pur comme
//! couleur transparente : verrouillée, le fond est noir donc invisible et il ne
//! reste que le texte (opaque, avec un contour sombre). Le fond translucide est
//! une 2e fenêtre placée dessous (voir backdrop.rs).

use crate::build::Build;
use crate::meter::{fmt_num, Meter};
use eframe::egui;

/// Au-delà, l'overlay deviendrait trop haut (groupe de 4 + quelques autres).
const MAX_ALLIES: usize = 5;

const WHITE: egui::Color32 = egui::Color32::from_rgb(245, 245, 245);
const ORANGE: egui::Color32 = egui::Color32::from_rgb(255, 170, 60);
const BLUE: egui::Color32 = egui::Color32::from_rgb(140, 200, 255);

/// Déplacement / redimensionnement suivis à la souris par l'app elle-même.
/// (Le glisser de Windows déclenche l'ancrage « Aero Snap » près des bords de
/// l'écran, qui agrandit la fenêtre.)
#[derive(Default)]
struct Dragger {
    state: Option<(bool, [i32; 2], egui::Pos2, egui::Vec2)>,
}

impl Dragger {
    /// Renvoie vrai pendant que l'utilisateur déplace ou redimensionne.
    fn update(&mut self, ctx: &egui::Context, mv: &egui::Response, resize: Option<&egui::Response>) -> bool {
        let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
        if let (Some(o), Some(i)) = (outer, inner) {
            if resize.is_some_and(|r| r.drag_started()) {
                self.state = Some((true, crate::gamewin::cursor(), o.min, i.size()));
            } else if mv.drag_started() {
                self.state = Some((false, crate::gamewin::cursor(), o.min, i.size()));
            }
        }
        let Some((is_resize, c0, pos0, size0)) = self.state else { return false };
        if !ctx.input(|i| i.pointer.primary_down()) {
            self.state = None;
            return false;
        }
        let c = crate::gamewin::cursor();
        let d = egui::vec2((c[0] - c0[0]) as f32, (c[1] - c0[1]) as f32) / ctx.pixels_per_point();
        if is_resize {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize((size0 + d).max(egui::vec2(120.0, 120.0))));
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos0 + d));
        }
        ctx.request_repaint();
        true
    }
}

/// Une fenêtre overlay générique (position, transparence, fond translucide).
struct Panel {
    title: &'static str,
    /// Position au lancement (fixe pendant la session, pour ne pas gêner le glissé).
    start_pos: Option<[f32; 2]>,
    /// Dernière position connue, à sauvegarder.
    pos: Option<[f32; 2]>,
    backdrop: Option<crate::backdrop::Backdrop>,
    /// Hauteur réellement occupée au dernier affichage (prime sur l'estimation).
    measured: Option<f32>,
    drag: Dragger,
}

impl Panel {
    fn new(title: &'static str, pos: Option<[f32; 2]>) -> Self {
        Self { title, start_pos: pos, pos, backdrop: None, measured: None, drag: Dragger::default() }
    }

    fn show(&mut self, ctx: &egui::Context, locked: bool, bg_opacity: f32, size: [f32; 2], mut add: impl FnMut(&mut egui::Ui)) {
        let height = self.measured.unwrap_or(size[1] + if locked { 0.0 } else { 28.0 });
        let mut builder = egui::ViewportBuilder::default()
            .with_title(self.title)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_resizable(false)
            .with_taskbar(false)
            .with_inner_size([size[0], height]);
        // Toujours explicite : sinon, une fois verrouillé, la fenêtre restait
        // traversée par la souris même déverrouillée (plus moyen de la déplacer).
        builder = builder.with_mouse_passthrough(locked);
        if let Some(p) = self.start_pos {
            builder = builder.with_position(p);
        }
        let mut new_pos = None;
        let mut used = None;
        let dragger = &mut self.drag;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(self.title), builder, |ctx, _| {
            // Verrouillé : fond noir pur = invisible (le fond translucide est dessous).
            // Déverrouillé : fond gris visible, pour pouvoir l'attraper et le déplacer.
            let frame = egui::Frame::none()
                .fill(if locked { egui::Color32::BLACK } else { egui::Color32::from_rgb(40, 40, 48) })
                .rounding(8.0)
                .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                .stroke(if locked { egui::Stroke::NONE } else { egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(255, 150, 40)) });
            egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                let drag = ui.interact(ui.max_rect(), egui::Id::new("overlay_drag"), egui::Sense::drag());
                if !locked {
                    dragger.update(ctx, &drag, None);
                }
                // On mesure le contenu seul : le panneau, lui, remplit toute la fenêtre
                // (le mesurer ferait grandir la fenêtre à chaque image).
                let content = ui.scope(|ui| {
                    add(ui);
                    if !locked {
                        ui.label(
                            egui::RichText::new("glisse pour déplacer · coche 🔒 Verrouiller dans l'app\npour le fond translucide")
                                .size(10.0)
                                .color(egui::Color32::GRAY),
                        );
                    }
                });
                // + marge intérieure du bas (8) + un peu d'air.
                used = Some((content.response.rect.bottom() + 12.0).ceil());
            });
            if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
                new_pos = Some([r.min.x, r.min.y]);
            }
        });
        if new_pos.is_some() {
            self.pos = new_pos;
        }
        if let Some(h) = used {
            // Évite d'osciller d'un pixel à chaque image.
            if self.measured.map_or(true, |m| (m - h).abs() > 2.0) {
                self.measured = Some(h);
            }
        }
        match make_layered(self.title) {
            Some(h) if locked => {
                if self.backdrop.is_none() {
                    self.backdrop = crate::backdrop::Backdrop::new();
                }
                if let Some(b) = self.backdrop.as_mut() {
                    b.follow(h, (bg_opacity.clamp(0.0, 1.0) * 255.0) as u8);
                }
            }
            _ => self.hide(),
        }
    }

    fn hide(&self) {
        if let Some(b) = &self.backdrop {
            b.hide();
        }
    }
}

pub struct Overlay {
    panel: Panel,
}

impl Overlay {
    pub fn new(pos: Option<[f32; 2]>) -> Self {
        Self { panel: Panel::new("AION 2 Companion — Overlay", pos) }
    }

    pub fn pos(&self) -> Option<[f32; 2]> {
        self.panel.pos
    }

    pub fn hide_backdrop(&self) {
        self.panel.hide();
    }

    pub fn show(&mut self, ctx: &egui::Context, meter: &Meter, locked: bool, bg_opacity: f32, listening: bool, images: &mut crate::images::Images) {
        let stats = meter.overlay_stats();
        // Verrouillé et pas de combat de ma part depuis 15 s : rien à l'écran.
        if stats.is_none() && locked {
            self.panel.hide();
            // Réapparaîtra là où tu l'as laissé.
            if self.panel.pos.is_some() {
                self.panel.start_pos = self.panel.pos;
            }
            return;
        }
        let rows = stats.as_ref().map_or(0, |s| s.allies.len().min(MAX_ALLIES));
        let height = 78.0 + if rows > 0 { 8.0 + 22.0 * rows as f32 } else { 0.0 };
        let mut icon = |ui: &mut egui::Ui, class: Option<u32>, size: f32| {
            let url = class.and_then(crate::meter::class_icon);
            match url.and_then(|u| images.get(ui.ctx(), &u)) {
                Some(t) => {
                    ui.add(egui::Image::new(&t).fit_to_exact_size(egui::vec2(size, size)));
                }
                None => {
                    ui.add_space(size);
                }
            }
        };
        self.panel.show(ctx, locked, bg_opacity, [300.0, height], |ui| match &stats {
            Some(s) => {
                ui.horizontal(|ui| {
                    icon(ui, s.my_class, 26.0);
                    outlined(ui, &format!("{} dégâts", fmt_num(s.total as f64)), 26.0, ORANGE);
                });
                outlined(ui, &format!("{} DPS · {:.0} s · {}", fmt_num(s.dps), s.duration_s, s.target), 15.0, WHITE);
                if !s.allies.is_empty() {
                    ui.add_space(4.0);
                    egui::Grid::new("allies").num_columns(4).spacing([8.0, 2.0]).show(ui, |ui| {
                        for (name, total, dps, class) in s.allies.iter().take(MAX_ALLIES) {
                            icon(ui, *class, 18.0);
                            outlined(ui, name, 14.0, BLUE);
                            outlined(ui, &fmt_num(*total as f64), 14.0, WHITE);
                            outlined(ui, &format!("{} DPS", fmt_num(*dps)), 13.0, WHITE);
                            ui.end_row();
                        }
                    });
                }
            }
            None => outlined(ui, if listening { "En attente d'un combat…" } else { "Écoute arrêtée" }, 16.0, WHITE),
        });
    }
}

/// Le build sélectionné, en résumé : stigmas, compétences clés, stats à viser.
fn names(v: &[crate::build::Entry]) -> Vec<&str> {
    v.iter().map(|e| e.name.trim()).filter(|n| !n.is_empty()).collect()
}

pub struct BuildOverlay {
    panel: Panel,
}

const BUILD_WIDTH: f32 = 360.0;
const BUILD_WRAP: f32 = BUILD_WIDTH - 26.0;

impl BuildOverlay {
    pub fn new(pos: Option<[f32; 2]>) -> Self {
        Self { panel: Panel::new("AION 2 Companion — Build", pos) }
    }

    pub fn pos(&self) -> Option<[f32; 2]> {
        self.panel.pos
    }

    pub fn hide_backdrop(&self) {
        self.panel.hide();
    }

    pub fn show(&mut self, ctx: &egui::Context, build: Option<&Build>, locked: bool, bg_opacity: f32) {
        let lines: Vec<(&str, String)> = match build {
            Some(b) => {
                let stats: Vec<String> = names(&b.priorities).iter().enumerate().map(|(i, s)| format!("{}. {s}", i + 1)).collect();
                [("Stigmas", names(&b.stigmas).join(" · ")), ("Compétences", names(&b.skills).join(" · ")), ("Stats", stats.join("  "))]
                    .into_iter()
                    .filter(|(_, v)| !v.is_empty())
                    .collect()
            }
            None => vec![],
        };
        // Hauteur : titre + chaque bloc (≈ 48 caractères par ligne à cette largeur).
        let height = 44.0 + lines.iter().map(|(_, v)| 20.0 + 18.0 * (v.chars().count() as f32 / 48.0).ceil()).sum::<f32>();
        let title = build.map_or("Aucun build sélectionné".to_string(), |b| format!("{} · {}", b.name, b.class));
        self.panel.show(ctx, locked, bg_opacity, [BUILD_WIDTH, height], |ui| {
            outlined_wrap(ui, &title, 16.0, ORANGE);
            for (head, text) in &lines {
                ui.add_space(3.0);
                outlined(ui, head, 12.0, BLUE);
                outlined_wrap(ui, text, 14.0, WHITE);
            }
        });
    }
}

/// Chemin Daevanion d'aion2.run superposé au plateau du jeu : déverrouillé,
/// une grille à aligner sur les cases (glisser pour déplacer, coin bas-droit
/// pour redimensionner) ; verrouillé, seulement les pastilles numérotées.
pub struct DaevOverlay {
    /// Position et taille au lancement [x, y, largeur, hauteur].
    start: Option<[f32; 4]>,
    pub rect: Option<[f32; 4]>,
    drag: Dragger,
}

/// Plateau Daevanion du jeu, relevé sur des captures 1920×1080 : centre de la
/// case de départ (toujours au milieu) et taille de la grille. Le jeu étire
/// chaque plateau sur la même surface : 13 × 72,67 px (Triniel) = 11 × 85,9 px
/// (Nezekan). L'interface suit la hauteur de la fenêtre, centrée horizontalement.
const DAE_START_DX: f32 = -204.0;
const DAE_START_Y: f32 = 589.0;
const DAE_SIZE: f32 = 13.0 * 72.67;

pub fn dae_rect_in_game(g: [i32; 4], _board: &str, _nodes: &[u32]) -> [f32; 4] {
    let s = g[3] as f32 / 1080.0;
    let size = DAE_SIZE * s;
    let cx = g[0] as f32 + g[2] as f32 / 2.0 + DAE_START_DX * s;
    let cy = g[1] as f32 + DAE_START_Y * s;
    [cx - size / 2.0, cy - size / 2.0, size, size]
}

const DAE_TITLE: &str = "AION 2 Companion — Daevanion";

impl DaevOverlay {
    pub fn new(rect: Option<[f32; 4]>) -> Self {
        Self { start: rect, rect, drag: Dragger::default() }
    }

    /// `auto` = rectangle voulu (pixels physiques), calé sur le jeu. Renvoie vrai
    /// si l'utilisateur a déplacé ou redimensionné la grille à la main.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        board: &str,
        nodes: &[u32],
        targets: &[u32],
        locked: bool,
        auto: Option<[f32; 4]>,
        reading: Option<&crate::daeread::Reading>,
    ) -> bool {
        let (lo, hi) = crate::aion2run::board_extent(board, nodes);
        let n = (hi - lo + 1) as f32;
        let mut builder = egui::ViewportBuilder::default()
            .with_title(DAE_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(!locked)
            .with_min_inner_size([120.0, 120.0]);
        builder = match self.start {
            Some(r) => builder.with_position([r[0], r[1]]).with_inner_size([r[2], r[3]]),
            None => builder.with_inner_size([560.0, 560.0]),
        };
        if locked {
            builder = builder.with_mouse_passthrough(true);
        }
        let mut rect_out = None;
        let mut manual = false;
        let dragger = &mut self.drag;
        let current = self.rect;
        let title = format!("{} · {} cases", crate::aion2run::board_name(board), nodes.len());
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(DAE_TITLE), builder, |ctx, _| {
            // Calage automatique : on déplace la fenêtre si elle n'est pas au bon endroit.
            if let Some(a) = auto {
                let ppp = ctx.pixels_per_point();
                let want = [a[0] / ppp, a[1] / ppp, a[2] / ppp, a[3] / ppp];
                let off = current.map_or(true, |c| (0..4).any(|k| (c[k] - want[k]).abs() > 1.0));
                if off {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(want[0], want[1])));
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(want[2], want[3])));
                }
            }
            let fill = if locked { egui::Color32::BLACK } else { egui::Color32::from_rgb(22, 22, 28) };
            egui::CentralPanel::default().frame(egui::Frame::none().fill(fill)).show(ctx, |ui| {
                let full = ui.max_rect();
                let cell = egui::vec2(full.width() / n, full.height() / n);
                let center = |r: u32, c: u32| full.min + egui::vec2((c - lo) as f32 + 0.5, (r - lo) as f32 + 0.5) * cell;
                if !locked {
                    let grip = egui::Rect::from_min_size(full.max - egui::vec2(26.0, 26.0), egui::vec2(26.0, 26.0));
                    let drag = ui.interact(full, egui::Id::new("dae_drag"), egui::Sense::drag());
                    let g = ui.interact(grip, egui::Id::new("dae_grip"), egui::Sense::drag());
                    manual = dragger.update(ctx, &drag, Some(&g));
                    let line = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(255, 150, 40));
                    for i in 0..=(n as usize) {
                        let x = full.min.x + i as f32 * cell.x;
                        let y = full.min.y + i as f32 * cell.y;
                        ui.painter().line_segment([egui::pos2(x, full.min.y), egui::pos2(x, full.max.y)], line);
                        ui.painter().line_segment([egui::pos2(full.min.x, y), egui::pos2(full.max.x, y)], line);
                    }
                    ui.painter().add(egui::Shape::convex_polygon(
                        vec![grip.right_top(), grip.right_bottom(), grip.left_bottom()],
                        egui::Color32::from_rgb(255, 150, 40),
                        egui::Stroke::NONE,
                    ));
                    ui.painter().text(
                        full.min + egui::vec2(6.0, 4.0),
                        egui::Align2::LEFT_TOP,
                        format!("{title}\nCalée automatiquement sur le jeu (« Auto » dans l'app). Pour ajuster :\nglisse pour déplacer, coin orange pour redimensionner, puis 🔒 Verrouiller."),
                        egui::FontId::proportional(13.0),
                        WHITE,
                    );
                }
                let rad = (cell.x.min(cell.y) * 0.27).max(6.0);
                // Plateau pas à l'écran (Daevanion fermé) : on n'affiche rien.
                let hide_all = locked && reading.is_some_and(|r| !r.open);
                let acquired = |id: &u32| reading.is_some_and(|r| r.acquired.contains(id));
                let next = reading.and_then(|_| nodes.iter().position(|id| !acquired(id)));
                // Plus rien à prendre : on le dit clairement plutôt que d'afficher une grille vide.
                if !hide_all && reading.is_some() && next.is_none() {
                    let done = if reading.is_some_and(|r| r.complete) {
                        format!("✔ {} terminé en entier", crate::aion2run::board_name(board))
                    } else {
                        format!("✔ Chemin du build terminé sur {}", crate::aion2run::board_name(board))
                    };
                    let font = egui::FontId::proportional((cell.y * 0.5).clamp(18.0, 34.0));
                    let pos = egui::pos2(full.center().x, full.min.y + cell.y * 0.5);
                    let edge = egui::Color32::from_rgb(14, 14, 14);
                    for (dx, dy) in [(-2.0, 0.0), (2.0, 0.0), (0.0, -2.0), (0.0, 2.0), (-1.5, -1.5), (1.5, 1.5), (-1.5, 1.5), (1.5, -1.5)] {
                        ui.painter().text(pos + egui::vec2(dx, dy), egui::Align2::CENTER_CENTER, &done, font.clone(), edge);
                    }
                    ui.painter().text(pos, egui::Align2::CENTER_CENTER, &done, font, egui::Color32::from_rgb(110, 230, 120));
                }
                for (i, &id) in nodes.iter().enumerate() {
                    let (r, c) = crate::aion2run::node_cell(id);
                    if hide_all || r < lo || r > hi || c < lo || c > hi || acquired(&id) {
                        continue;
                    }
                    let p = center(r, c);
                    match next {
                        // La prochaine case : grand cercle jaune bien visible.
                        Some(n) if n == i => {
                            let big = rad * 1.35;
                            ui.painter().circle_stroke(p, cell.x.min(cell.y) * 0.47, egui::Stroke::new(4.0_f32, egui::Color32::from_rgb(255, 225, 40)));
                            ui.painter().circle(p, big, egui::Color32::from_rgb(235, 115, 25), egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 225, 40)));
                            ui.painter().text(p, egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::proportional(big * 1.05), WHITE);
                            continue;
                        }
                        // Au-delà des 5 suivantes : petite pastille discrète.
                        Some(n) if i > n + 5 => {
                            let small = rad * 0.6;
                            ui.painter().circle(p, small, egui::Color32::from_rgb(120, 120, 128), egui::Stroke::NONE);
                            ui.painter().text(p, egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::proportional(small * 1.1), egui::Color32::from_rgb(240, 240, 240));
                            continue;
                        }
                        _ => {}
                    }
                    // Comme le site : case visée en orange, case de passage en clair.
                    let (bg, fg) = if targets.contains(&id) {
                        (egui::Color32::from_rgb(235, 115, 25), WHITE)
                    } else {
                        (egui::Color32::from_rgb(235, 235, 235), egui::Color32::from_rgb(20, 20, 20))
                    };
                    ui.painter().circle(p, rad, bg, egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(20, 20, 20)));
                    ui.painter().text(p, egui::Align2::CENTER_CENTER, (i + 1).to_string(), egui::FontId::proportional(rad * 1.05), fg);
                }
            });
            let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
            if let (Some(o), Some(i)) = (outer, inner) {
                rect_out = Some([o.min.x, o.min.y, i.width(), i.height()]);
            }
        });
        if rect_out.is_some() {
            self.rect = rect_out;
        }
        make_layered(DAE_TITLE);
        manual
    }
}

const SK_TITLE: &str = "AION 2 Companion — Compétences";

/// Pastilles posées sur la fenêtre Compétences du jeu : `region` = zone couverte
/// [x, y, largeur, hauteur], `labels` = (point à l'écran, texte, couleur), en
/// pixels physiques. Toujours transparente et traversée par les clics.
pub fn show_skill_labels(ctx: &egui::Context, region: [f32; 4], scale: f32, labels: &[([f32; 2], String, egui::Color32)]) {
    let ppp = ctx.pixels_per_point();
    let builder = egui::ViewportBuilder::default()
        .with_title(SK_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_mouse_passthrough(true)
        .with_position([region[0] / ppp, region[1] / ppp])
        .with_inner_size([region[2] / ppp, region[3] / ppp]);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(SK_TITLE), builder, |ctx, _| {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(egui::Color32::BLACK)).show(ctx, |ui| {
            let origin = ui.max_rect().min;
            let font = egui::FontId::proportional((13.0 * scale / ppp).max(9.0));
            for (p, text, color) in labels {
                let pos = origin + egui::vec2((p[0] - region[0]) / ppp, (p[1] - region[1]) / ppp);
                let galley = ui.painter().layout_no_wrap(text.clone(), font.clone(), WHITE);
                let rect = egui::Rect::from_center_size(pos, galley.size() + egui::vec2(8.0, 2.0));
                ui.painter().rect(rect, 4.0, *color, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(20, 20, 20)));
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, WHITE);
            }
        });
    });
    make_layered(SK_TITLE);
}

pub const MAP_TITLE: &str = "AION 2 Companion — Carte";
pub const MINI_TITLE: &str = "AION 2 Companion — Mini-carte";

/// Points posés sur la carte du jeu : `region` = zone de la carte à l'écran,
/// `points` = (position écran, couleur, rayon) en pixels physiques.
/// Point posé sur une carte : position écran, couleur, rayon, icône éventuelle.
pub type MapPoint = ([f32; 2], egui::Color32, f32, Option<egui::TextureId>);

pub fn show_map_points(ctx: &egui::Context, title: &str, region: [f32; 4], points: &[MapPoint]) {
    let ppp = ctx.pixels_per_point();
    let builder = egui::ViewportBuilder::default()
        .with_title(title)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_mouse_passthrough(true)
        .with_position([region[0] / ppp, region[1] / ppp])
        .with_inner_size([region[2] / ppp, region[3] / ppp]);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(title), builder, |ctx, _| {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(egui::Color32::BLACK)).show(ctx, |ui| {
            let origin = ui.max_rect().min;
            let edge = egui::Color32::from_rgb(20, 20, 20);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            for (p, color, r, icon) in points {
                let pos = origin + egui::vec2((p[0] - region[0]) / ppp, (p[1] - region[1]) / ppp);
                match icon {
                    // Icône sur une pastille sombre cerclée de la couleur du filtre (le noir
                    // pur serait transparent : la pastille ne l'est pas).
                    Some(t) => {
                        ui.painter().circle(pos, r / ppp + 1.5, egui::Color32::from_rgb(24, 26, 32), egui::Stroke::new(2.0_f32, *color));
                        let half = r / ppp * 0.85;
                        ui.painter().image(*t, egui::Rect::from_center_size(pos, egui::vec2(half * 2.0, half * 2.0)), uv, egui::Color32::WHITE);
                    }
                    None => {
                        ui.painter().circle(pos, r / ppp, *color, egui::Stroke::new(1.5_f32, edge));
                    }
                }
            }
        });
    });
    make_layered(title);
}

const ALERT_TITLE: &str = "AION 2 Companion — Alerte";

/// Bandeau d'alerte (texte doré bien lisible) posé sur le jeu, `rect` en pixels physiques.
pub fn show_alert(ctx: &egui::Context, rect: [f32; 4], lines: &[String]) {
    let ppp = ctx.pixels_per_point();
    let builder = egui::ViewportBuilder::default()
        .with_title(ALERT_TITLE)
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_mouse_passthrough(true)
        .with_position([rect[0] / ppp, rect[1] / ppp])
        .with_inner_size([rect[2] / ppp, rect[3] / ppp]);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(ALERT_TITLE), builder, |ctx, _| {
        egui::CentralPanel::default().frame(egui::Frame::none().fill(egui::Color32::BLACK)).show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                for l in lines {
                    outlined(ui, l, 20.0, egui::Color32::from_rgb(255, 214, 90));
                }
            });
        });
    });
    make_layered(ALERT_TITLE);
}

const FILTERS_TITLE: &str = "AION 2 Companion — Filtres carte";

/// Petit panneau cliquable (filtres) posé sur le jeu, `rect` en pixels physiques.
pub fn show_map_filters(ctx: &egui::Context, rect: [f32; 4], mut add: impl FnMut(&mut egui::Ui)) {
    let ppp = ctx.pixels_per_point();
    let builder = egui::ViewportBuilder::default()
        .with_title(FILTERS_TITLE)
        .with_active(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(false)
        .with_position([rect[0] / ppp, rect[1] / ppp])
        .with_inner_size([rect[2] / ppp, rect[3] / ppp]);
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(FILTERS_TITLE), builder, |ctx, _| {
        let frame = egui::Frame::none().fill(egui::Color32::from_rgb(22, 24, 30)).inner_margin(8.0).stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(70, 75, 90)));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| add(ui));
    });
}

/// Texte avec un contour sombre, lisible sur n'importe quel décor du jeu.
/// Le contour n'est pas noir pur, sinon il deviendrait transparent lui aussi.
fn outlined(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32) {
    paint_outlined(ui, text, size, color, f32::INFINITY);
}

fn outlined_wrap(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32) {
    paint_outlined(ui, text, size, color, BUILD_WRAP);
}

fn paint_outlined(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32, wrap: f32) {
    let font = egui::FontId::proportional(size);
    let edge = egui::Color32::from_rgb(14, 14, 14);
    let main = ui.painter().layout(text.to_owned(), font.clone(), color, wrap);
    let shadow = ui.painter().layout(text.to_owned(), font, edge, wrap);
    let (rect, _) = ui.allocate_exact_size(main.size() + egui::vec2(2.0, 2.0), egui::Sense::hover());
    let origin = rect.min + egui::vec2(1.0, 1.0);
    for (dx, dy) in [(-1.5, 0.0), (1.5, 0.0), (0.0, -1.5), (0.0, 1.5), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0), (1.0, -1.0)] {
        ui.painter().galley(origin + egui::vec2(dx, dy), shadow.clone(), edge);
    }
    ui.painter().galley(origin, main, color);
}

fn make_layered(title: &str) -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowLongW, SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE, LWA_COLORKEY,
        WS_EX_LAYERED,
    };
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if h.is_null() {
            return None;
        }
        // winit retire parfois le style en changeant le clic-traversant : on le remet.
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_LAYERED == 0 {
            SetWindowLongW(h, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
        }
        // Seul le noir pur devient invisible ; le texte reste opaque à 100 %.
        SetLayeredWindowAttributes(h, 0x000000, 255, LWA_COLORKEY);
        Some(h)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn triniel_grid_matches_1080p_screenshot() {
        // Capture du jeu en 1920×1080 : centres des cases (2,2) ≈ (320,153) et (14,14) ≈ (1192,1025).
        let r = super::dae_rect_in_game([0, 0, 1920, 1080], "34", &[]);
        let pitch = r[2] / 13.0;
        let first = (r[0] + pitch / 2.0, r[1] + pitch / 2.0);
        let last = (r[0] + r[2] - pitch / 2.0, r[1] + r[3] - pitch / 2.0);
        assert!((first.0 - 320.0).abs() < 2.0 && (first.1 - 153.0).abs() < 2.0, "{first:?}");
        assert!((last.0 - 1192.0).abs() < 2.0 && (last.1 - 1025.0).abs() < 2.0, "{last:?}");
    }

    #[test]
    fn nezekan_is_stretched_to_the_same_area() {
        // Capture Nezekan 1080p : 11 cases sur la même largeur, ≈ 85,9 px par case.
        let r = super::dae_rect_in_game([0, 0, 1920, 1080], "31", &[]);
        let (lo, hi) = crate::aion2run::board_extent("31", &[]);
        let pitch = r[2] / (hi - lo + 1) as f32;
        assert!((pitch - 85.9).abs() < 0.5, "{pitch}");
        // La case de départ reste au même endroit.
        let start = (r[0] + (8 - lo) as f32 * pitch + pitch / 2.0, r[1] + (8 - lo) as f32 * pitch + pitch / 2.0);
        assert!((start.0 - 756.0).abs() < 1.0 && (start.1 - 589.0).abs() < 1.0, "{start:?}");
    }

    /// Avec le jeu lancé : `cargo test -- --ignored --nocapture finds_game`.
    #[test]
    #[ignore]
    fn finds_game_window() {
        println!("fenêtre du jeu : {:?}", crate::gamewin::game_client_rect("aion2"));
    }
}
