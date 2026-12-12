//! Bibliothèque d'identifiants : tout ce que le jeu envoie avec un numéro
//! (monstres, objets posés, récoltes, cubes, objets obtenus, familiers) est noté
//! au fil du jeu avec son nom quand on le connaît, la carte, quelques positions
//! et le nombre de fois vu. Sauvegardée dans ids_lib.json (exportable en CSV).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Entry {
    pub kind: String,
    pub id: u32,
    pub name: String,
    pub count: u64,
    pub maps: BTreeSet<String>,
    /// Quelques positions (x, y, z arrondis), 20 au plus.
    pub positions: Vec<[i32; 3]>,
    pub first: String,
    pub last: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Lib {
    /// Clé « type:numéro ».
    pub entries: BTreeMap<String, Entry>,
}

static LIB: Mutex<Option<Lib>> = Mutex::new(None);
static DIRTY: Mutex<bool> = Mutex::new(false);

fn with<R>(f: impl FnOnce(&mut Lib) -> R) -> R {
    let mut g = LIB.lock().unwrap();
    let lib = g.get_or_insert_with(|| crate::storage::load_json("ids_lib.json"));
    f(lib)
}

/// Note un identifiant vu (nom et position facultatifs).
pub fn record(kind: &str, id: u32, name: Option<String>, map: Option<String>, pos: Option<[f64; 3]>) {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    with(|lib| {
        let e = lib.entries.entry(format!("{kind}:{id}")).or_insert_with(|| Entry { kind: kind.into(), id, first: now.clone(), ..Default::default() });
        e.count += 1;
        e.last = now;
        if let Some(n) = name.filter(|n| !n.is_empty()) {
            e.name = n;
        }
        if let Some(m) = map {
            e.maps.insert(m);
        }
        if let Some(p) = pos {
            let p = [p[0].round() as i32, p[1].round() as i32, p[2].round() as i32];
            if e.positions.len() < 20 && !e.positions.iter().any(|q| (q[0] - p[0]).abs() < 50 && (q[1] - p[1]).abs() < 50) {
                e.positions.push(p);
            }
        }
    });
    *DIRTY.lock().unwrap() = true;
}

/// Sauvegarde si quelque chose a changé (appelé régulièrement par l'app).
pub fn save_if_dirty() {
    let mut d = DIRTY.lock().unwrap();
    if *d {
        with(|lib| {
            let _ = crate::storage::save_json("ids_lib.json", lib);
        });
        *d = false;
    }
}

pub fn snapshot() -> Vec<Entry> {
    with(|lib| lib.entries.values().cloned().collect())
}

/// Export CSV (tableur) à côté de ids_lib.json ; renvoie le chemin.
pub fn export_csv() -> std::io::Result<std::path::PathBuf> {
    let path = crate::storage::data_dir().join("ids_lib.csv");
    let mut s = String::from("type;id;nom;vu;cartes;positions (x y z);premier;dernier\n");
    for e in snapshot() {
        let pos: Vec<String> = e.positions.iter().map(|p| format!("{} {} {}", p[0], p[1], p[2])).collect();
        let maps: Vec<String> = e.maps.iter().cloned().collect();
        s += &format!("{};{};{};{};{};{};{};{}\n", e.kind, e.id, e.name.replace(';', ","), e.count, maps.join(" "), pos.join(" | "), e.first, e.last);
    }
    // BOM : Excel ouvre alors les accents correctement.
    std::fs::write(&path, [b"\xEF\xBB\xBF".as_slice(), s.as_bytes()].concat())?;
    Ok(path)
}

/// Nom et carte d'un objet posé d'après sa position (récolte, cube, repère connus).
pub fn name_object(template: u32, x: f64, y: f64) -> (String, String, Option<String>) {
    let d = crate::petspage::data();
    if let Some(g) = d.gatherables.get(&template.to_string()) {
        let map = d.resources.iter().find(|(_, rs)| rs.iter().any(|r| r.pos.chunks(2).any(|c| (c[0] - x).hypot(c[1] - y) < 80.0))).map(|(m, _)| m.clone());
        return ("récolte".into(), format!("{} ({})", g.name, g.kind), map);
    }
    for (map, rs) in &d.resources {
        for r in rs {
            if r.pos.chunks(2).any(|c| (c[0] - x).hypot(c[1] - y) < 80.0) {
                let kind = if r.kind == "cube" { "cube" } else { "récolte" };
                return (kind.into(), r.name.clone(), Some(map.clone()));
            }
        }
    }
    for (map, ps) in &d.points {
        if let Some(p) = ps.iter().find(|p| (p.x - x).hypot(p.y - y) < 150.0) {
            return ("objet".into(), format!("{} ({})", p.name, p.kind), Some(map.clone()));
        }
    }
    ("objet".into(), String::new(), None)
}

/// Noms connus des objets obtenus en récoltant (message 338d).
pub fn item_name(id: u32) -> Option<&'static str> {
    Some(match id {
        610610013 => "Od",
        610610014 => "Od d'une grande pureté",
        610610015 => "Od pur",
        610610016 => "Od éclatant",
        610900001 => "Clé : Cube caché",
        _ => return None,
    })
}

/// Affichage dans le Labo : recherche, compteurs, export, import des captures.
#[derive(Default)]
pub struct LibUi {
    query: String,
    kind: String,
    msg: std::sync::Arc<Mutex<String>>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl LibUi {
    pub fn show(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        use std::sync::atomic::Ordering;
        let all = snapshot();
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for e in &all {
            *kinds.entry(e.kind.clone()).or_default() += 1;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} identifiants", all.len()));
            ui.selectable_value(&mut self.kind, String::new(), "Tous");
            for (k, n) in &kinds {
                ui.selectable_value(&mut self.kind, k.clone(), format!("{k} ({n})"));
            }
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("Chercher un nom ou un numéro…").desired_width(240.0));
            if ui.button("Exporter en CSV").on_hover_text("ids_lib.csv, s'ouvre dans Excel").clicked() {
                *self.msg.lock().unwrap() = match export_csv() {
                    Ok(p) => format!("Exporté : {}", p.display()),
                    Err(e) => format!("Erreur : {e}"),
                };
            }
            let busy = self.busy.load(Ordering::Relaxed);
            if ui.add_enabled(!busy, egui::Button::new("Importer mes captures")).on_hover_text("Relit toutes les captures enregistrées pour remplir la bibliothèque").clicked() {
                let (msg, flag, ctx) = (self.msg.clone(), self.busy.clone(), ui.ctx().clone());
                flag.store(true, Ordering::Relaxed);
                std::thread::spawn(move || {
                    let files: Vec<std::path::PathBuf> = std::fs::read_dir(crate::storage::captures_dir())
                        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "a2cap")).collect())
                        .unwrap_or_default();
                    for (i, f) in files.iter().enumerate() {
                        *msg.lock().unwrap() = format!("Lecture {}/{}…", i + 1, files.len());
                        ctx.request_repaint();
                        let _ = crate::protocol::replay(f);
                    }
                    save_if_dirty();
                    *msg.lock().unwrap() = format!("{} captures relues.", files.len());
                    flag.store(false, Ordering::Relaxed);
                    ctx.request_repaint();
                });
            }
            ui.weak(self.msg.lock().unwrap().clone());
        });
        let q = self.query.to_lowercase();
        let rows: Vec<&Entry> = all
            .iter()
            .filter(|e| (self.kind.is_empty() || e.kind == self.kind) && (q.is_empty() || e.name.to_lowercase().contains(&q) || e.id.to_string().contains(&q)))
            .collect();
        egui::ScrollArea::vertical().id_salt("idlib").max_height(320.0).show(ui, |ui| {
            egui::Grid::new("idlib_grid").striped(true).num_columns(6).show(ui, |ui| {
                for h in ["Type", "Numéro", "Nom", "Vu", "Cartes", "Position"] {
                    ui.strong(h);
                }
                ui.end_row();
                for e in rows.iter().take(500) {
                    ui.label(&e.kind);
                    ui.monospace(e.id.to_string());
                    ui.label(if e.name.is_empty() { "?" } else { &e.name });
                    ui.label(e.count.to_string());
                    ui.label(e.maps.iter().cloned().collect::<Vec<_>>().join(" "));
                    ui.label(e.positions.first().map_or(String::new(), |p| format!("{} {} {}", p[0], p[1], p[2])));
                    ui.end_row();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    /// Remplit la bibliothèque de l'utilisateur avec toutes ses captures :
    /// `cargo test --release fills_library -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn fills_library_from_captures() {
        let files: Vec<std::path::PathBuf> = std::fs::read_dir(crate::storage::captures_dir())
            .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "a2cap")).collect())
            .unwrap_or_default();
        for f in &files {
            let _ = crate::protocol::replay(f);
        }
        super::save_if_dirty();
        let all = super::snapshot();
        let mut kinds = std::collections::BTreeMap::new();
        for e in &all {
            *kinds.entry(e.kind.clone()).or_insert(0) += 1;
        }
        println!("{} captures, {} identifiants : {kinds:?}", files.len(), all.len());
        for e in all.iter().filter(|e| e.kind != "monstre").take(25) {
            println!("  {} {} {} ×{} {:?}", e.kind, e.id, e.name, e.count, e.maps);
        }
    }
}
