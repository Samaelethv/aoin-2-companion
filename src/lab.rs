//! Labo : retrouver où sont les dégâts dans les captures.
//!
//! Méthode : sur un mannequin, tu tapes, tu appuies sur la touche de repère et
//! tu notes le chiffre affiché. Le Labo cherche ce nombre dans le trafic reçu
//! juste avant le repère, sous tous les encodages courants (u32, varint…), puis
//! compare les octets autour des occurrences de plusieurs repères : ce qui est
//! identique partout est l'en-tête (opcode) du paquet de dégâts.

use crate::capfile::{self, Capture, Marker, S2C};
use eframe::egui;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Hit {
    pub flow: u32,
    pub dir: u8,
    pub off: usize,
    pub len: usize,
    pub enc: &'static str,
    pub ts_us: u64,
    pub marker: Option<(u32, f64)>,
}

pub struct Signature {
    pub enc: &'static str,
    pub dir: u8,
    pub markers_hit: usize,
    pub markers_total: usize,
    pub pattern: String,
}

fn varint(mut v: u64) -> Vec<u8> {
    let mut out = vec![];
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

pub fn encodings(v: u64, with_u16: bool) -> Vec<(&'static str, Vec<u8>)> {
    let mut e = vec![];
    if with_u16 && v <= 0xffff {
        e.push(("u16 LE", (v as u16).to_le_bytes().to_vec()));
        e.push(("u16 BE", (v as u16).to_be_bytes().to_vec()));
    }
    if v <= u32::MAX as u64 {
        e.push(("u32 LE", (v as u32).to_le_bytes().to_vec()));
        e.push(("u32 BE", (v as u32).to_be_bytes().to_vec()));
        e.push(("f32 LE", (v as f32).to_le_bytes().to_vec()));
    }
    e.push(("u64 LE", v.to_le_bytes().to_vec()));
    e.push(("f64 LE", (v as f64).to_le_bytes().to_vec()));
    if v >= 128 {
        // En dessous de 128, un varint fait 1 octet : beaucoup trop de faux positifs.
        e.push(("varint", varint(v)));
        e.push(("varint zigzag", varint(v << 1)));
    }
    e
}

pub fn parse_value(s: &str) -> Option<u64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn find_all(hay: &[u8], needle: &[u8]) -> Vec<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return vec![];
    }
    let first = needle[0];
    let mut out = vec![];
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        match hay[i..=hay.len() - needle.len()].iter().position(|&b| b == first) {
            Some(p) => {
                i += p;
                if &hay[i..i + needle.len()] == needle {
                    out.push(i);
                }
                i += 1;
            }
            None => break,
        }
    }
    out
}

pub fn search(cap: &Capture, markers: &[Marker], value: u64, with_u16: bool, s2c_only: bool) -> Vec<Hit> {
    let mut hits = vec![];
    for (enc, pat) in encodings(value, with_u16) {
        for (&(flow, dir), stream) in &cap.streams {
            if s2c_only && dir != S2C {
                continue;
            }
            for off in find_all(stream, &pat) {
                let ts_us = cap.ts_at(flow, dir, off);
                let marker = markers
                    .iter()
                    .map(|m| (m.id, (m.ts_us as f64 - ts_us as f64) / 1e6))
                    .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
                hits.push(Hit { flow, dir, off, len: pat.len(), enc, ts_us, marker });
            }
        }
    }
    hits.sort_by_key(|h| h.ts_us);
    hits
}

/// Pour chaque repère qui porte une valeur, cherche la valeur dans la fenêtre
/// [repère - avant, repère + 0,5 s], puis cherche les octets communs autour.
pub fn correlate(cap: &Capture, markers: &[Marker], before_s: f64, with_u16: bool) -> Vec<Signature> {
    let valued: Vec<(&Marker, u64)> = markers.iter().filter_map(|m| Some((m, parse_value(&m.value)?))).collect();
    // (encodage, sens) → hits retenus, un par repère (le plus proche du repère).
    let mut groups: BTreeMap<(&'static str, u8), Vec<Hit>> = BTreeMap::new();
    for (m, v) in &valued {
        let mut best: BTreeMap<(&'static str, u8), Hit> = BTreeMap::new();
        for h in search(cap, &[(*m).clone()], *v, with_u16, false) {
            let dt = (m.ts_us as f64 - h.ts_us as f64) / 1e6;
            if dt < -0.5 || dt > before_s {
                continue;
            }
            let k = (h.enc, h.dir);
            if best.get(&k).map_or(true, |b| h.ts_us > b.ts_us) {
                best.insert(k, h);
            }
        }
        for (k, h) in best {
            groups.entry(k).or_default().push(h);
        }
    }

    let mut sigs = vec![];
    for ((enc, dir), hits) in groups {
        if hits.len() < 2 {
            continue;
        }
        let mut pattern = String::new();
        for rel in -24i64..0 {
            pattern.push_str(&common_byte(cap, &hits, rel));
            pattern.push(' ');
        }
        pattern.push_str("[VALEUR] ");
        let after = hits[0].len as i64;
        for rel in after..after + 12 {
            pattern.push_str(&common_byte(cap, &hits, rel));
            pattern.push(' ');
        }
        sigs.push(Signature { enc, dir, markers_hit: hits.len(), markers_total: valued.len(), pattern });
    }
    sigs.sort_by(|a, b| b.markers_hit.cmp(&a.markers_hit));
    sigs
}

fn common_byte(cap: &Capture, hits: &[Hit], rel: i64) -> String {
    let mut seen: Option<u8> = None;
    for h in hits {
        let s = &cap.streams[&(h.flow, h.dir)];
        let i = h.off as i64 + rel;
        let Some(&b) = (i >= 0).then(|| s.get(i as usize)).flatten() else { return "··".into() };
        match seen {
            None => seen = Some(b),
            Some(x) if x != b => return "??".into(),
            _ => {}
        }
    }
    seen.map_or("··".into(), |b| format!("{b:02X}"))
}

/// Dump texte du trafic serveur → client autour de chaque repère (pour analyse).
pub fn export_dump(path: &Path, cap: &Capture, markers: &[Marker], before_s: f64) -> std::io::Result<PathBuf> {
    use std::fmt::Write;
    let t0 = cap.records.first().map_or(0, |r| r.ts_us);
    let mut out = String::new();
    let _ = writeln!(out, "Capture {} — {} flux, {:.1} s\n", path.display(), cap.flows.len(), cap.duration_s());
    for (id, k) in &cap.flows {
        let _ = writeln!(out, "flux {id} : {:?}:{} ↔ {:?}:{}", k.0, k.1, k.2, k.3);
    }
    for m in markers {
        let _ = writeln!(out, "\n===== REPÈRE {} à t={:.3} s · valeur « {} » · {} =====", m.id, (m.ts_us - t0) as f64 / 1e6, m.value, m.note);
        let lo = m.ts_us.saturating_sub((before_s * 1e6) as u64);
        for r in cap.records.iter().filter(|r| r.dir == S2C && r.ts_us >= lo && r.ts_us <= m.ts_us + 500_000) {
            let s = &cap.streams[&(r.flow, r.dir)];
            let _ = writeln!(out, "-- t={:.3} s flux {} off {} ({} o)", (r.ts_us - t0) as f64 / 1e6, r.flow, r.stream_off, r.len);
            for (i, chunk) in s[r.stream_off..r.stream_off + r.len].chunks(16).enumerate() {
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02X}")).collect();
                let asc: String = chunk.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
                let _ = writeln!(out, "{:06X}  {:<48} {asc}", i * 16, hex.join(" "));
            }
        }
    }
    let dump = path.with_extension("dump.txt");
    std::fs::write(&dump, out)?;
    Ok(dump)
}

#[derive(Default)]
pub struct Lab {
    pub path: Option<PathBuf>,
    cap: Option<Capture>,
    pub markers: Vec<Marker>,
    files: Vec<PathBuf>,
    query: String,
    with_u16: bool,
    s2c_only: bool,
    before_s: f64,
    hits: Vec<Hit>,
    selected: Option<usize>,
    sigs: Vec<Signature>,
    msg: String,
    ids: crate::idlib::LibUi,
}

impl Lab {
    pub fn open(&mut self, path: PathBuf) {
        match Capture::load(&path) {
            Ok(c) => {
                self.markers = capfile::load_markers(&path);
                self.msg = format!("{} flux, {} morceaux, {:.1} s, {} repères", c.flows.len(), c.records.len(), c.duration_s(), self.markers.len());
                self.cap = Some(c);
                self.path = Some(path);
                self.hits.clear();
                self.sigs.clear();
                self.selected = None;
            }
            Err(e) => self.msg = format!("Erreur : {e}"),
        }
    }

    fn refresh_files(&mut self) {
        let mut v: Vec<PathBuf> = std::fs::read_dir(crate::storage::captures_dir())
            .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "a2cap")).collect())
            .unwrap_or_default();
        v.sort();
        v.reverse();
        self.files = v;
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Bibliothèque d'identifiants (monstres, objets, récoltes…)").default_open(true).show(ui, |ui| self.ids.show(ui));
        ui.separator();
        if self.before_s == 0.0 {
            self.before_s = 3.0;
            self.s2c_only = true;
            self.refresh_files();
        }
        ui.horizontal(|ui| {
            let cur = self.path.as_ref().and_then(|p| p.file_name()).map_or("— choisir une capture —".into(), |n| n.to_string_lossy().into_owned());
            let mut pick = None;
            egui::ComboBox::from_id_salt("capfiles").width(280.0).selected_text(cur).show_ui(ui, |ui| {
                for f in &self.files {
                    if ui.selectable_label(false, f.file_name().unwrap_or_default().to_string_lossy()).clicked() {
                        pick = Some(f.clone());
                    }
                }
            });
            if let Some(p) = pick {
                self.open(p);
            }
            if ui.button("⟳").on_hover_text("Rafraîchir la liste").clicked() {
                self.refresh_files();
            }
            ui.label(&self.msg);
        });
        let Some(cap) = &self.cap else {
            ui.weak("Fais d'abord une capture (onglet Capture), puis ouvre-la ici.");
            return;
        };
        let path = self.path.clone().unwrap();
        let t0 = cap.records.first().map_or(0, |r| r.ts_us);
        ui.separator();

        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.strong("Repères (note ce que tu as vu à l'écran)");
            egui::ScrollArea::vertical().id_salt("mk").max_height(180.0).show(ui, |ui| {
                egui::Grid::new("mk_grid").striped(true).show(ui, |ui| {
                    ui.label("#");
                    ui.label("t (s)");
                    ui.label("Valeur vue");
                    ui.label("Note");
                    ui.end_row();
                    for m in self.markers.iter_mut() {
                        ui.label(m.id.to_string());
                        ui.label(format!("{:.2}", (m.ts_us as f64 - t0 as f64) / 1e6));
                        ui.add(egui::TextEdit::singleline(&mut m.value).desired_width(90.0));
                        ui.add(egui::TextEdit::singleline(&mut m.note).desired_width(160.0));
                        ui.end_row();
                    }
                });
            });
            ui.horizontal(|ui| {
                if ui.button("💾 Enregistrer les repères").clicked() {
                    self.msg = match capfile::save_markers(&path, &self.markers) {
                        Ok(_) => "Repères enregistrés.".into(),
                        Err(e) => format!("Erreur : {e}"),
                    };
                }
                if ui.button("📄 Exporter un dump texte").on_hover_text("Hex du trafic reçu autour de chaque repère").clicked() {
                    self.msg = match export_dump(&path, cap, &self.markers, self.before_s) {
                        Ok(p) => format!("Dump : {}", p.display()),
                        Err(e) => format!("Erreur : {e}"),
                    };
                }
            });

            let ui = &mut cols[1];
            ui.strong("Recherche");
            ui.horizontal(|ui| {
                ui.label("Nombre :");
                ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(110.0).hint_text("ex : 12345"));
                if ui.button("🔍 Chercher").clicked() {
                    match parse_value(&self.query) {
                        Some(v) => {
                            self.hits = search(cap, &self.markers, v, self.with_u16, self.s2c_only);
                            self.selected = None;
                        }
                        None => self.msg = "Entre un nombre.".into(),
                    }
                }
            });
            ui.checkbox(&mut self.s2c_only, "Seulement serveur → client");
            ui.checkbox(&mut self.with_u16, "Inclure u16 (beaucoup de faux positifs)");
            ui.horizontal(|ui| {
                ui.label("Fenêtre avant repère");
                ui.add(egui::DragValue::new(&mut self.before_s).range(0.5..=15.0).speed(0.1).suffix(" s"));
            });
            if ui.button("Analyse auto des repères").on_hover_text("Cherche l'en-tête commun aux paquets contenant les valeurs notées").clicked() {
                self.sigs = correlate(cap, &self.markers, self.before_s, self.with_u16);
                if self.sigs.is_empty() {
                    let valued = self.markers.iter().filter(|m| parse_value(&m.value).is_some()).count();
                    self.msg = if valued < 2 {
                        format!("Cette capture a {} repère(s) dont {valued} avec une valeur : il en faut au moins 2.                                  (Le meter n'a plus besoin du Labo, il ne sert qu'après un patch qui casse le décodage.)", self.markers.len())
                    } else {
                        "Aucune valeur retrouvée dans le trafic juste avant les repères : agrandis la fenêtre « avant repère ».".into()
                    };
                }
            }
        });

        if !self.sigs.is_empty() {
            ui.separator();
            ui.strong("Signatures candidates (octets identiques autour de la valeur ; ?? = varie, ·· = hors flux)");
            for s in &self.sigs {
                ui.label(format!("{} · {} · {}/{} repères", s.enc, capfile::dir_label(s.dir), s.markers_hit, s.markers_total));
                ui.monospace(&s.pattern);
            }
        }

        ui.separator();
        ui.strong(format!("{} occurrence(s)", self.hits.len()));
        egui::ScrollArea::vertical().id_salt("hits").max_height(170.0).show(ui, |ui| {
            for (i, h) in self.hits.iter().enumerate().take(2000) {
                let mk = h.marker.map_or(String::new(), |(id, dt)| format!(" · repère {id} à {dt:+.2} s"));
                let label = format!(
                    "t={:.3} s · {} · flux {} {} · off {}{mk}",
                    (h.ts_us as f64 - t0 as f64) / 1e6, h.enc, h.flow, capfile::dir_label(h.dir), h.off
                );
                if ui.selectable_label(self.selected == Some(i), label).clicked() {
                    self.selected = Some(i);
                }
            }
        });
        if let Some(h) = self.selected.and_then(|i| self.hits.get(i)) {
            ui.separator();
            hex_view(ui, &cap.streams[&(h.flow, h.dir)], h.off, h.len);
        }
    }
}

fn hex_view(ui: &mut egui::Ui, s: &[u8], off: usize, len: usize) {
    use egui::text::{LayoutJob, TextFormat};
    let start = off.saturating_sub(64) / 16 * 16;
    let end = (off + len + 64).min(s.len());
    let font = egui::FontId::monospace(13.0);
    let normal = ui.visuals().text_color();
    let mark: HashSet<usize> = (off..off + len).collect();
    let mut job = LayoutJob::default();
    let mut row = start;
    while row < end {
        job.append(&format!("{:+6}  ", row as i64 - off as i64), 0.0, TextFormat { font_id: font.clone(), color: egui::Color32::GRAY, ..Default::default() });
        for i in row..(row + 16).min(end) {
            let col = if mark.contains(&i) { egui::Color32::from_rgb(255, 170, 60) } else { normal };
            job.append(&format!("{:02X} ", s[i]), 0.0, TextFormat { font_id: font.clone(), color: col, ..Default::default() });
        }
        job.append("\n", 0.0, TextFormat { font_id: font.clone(), ..Default::default() });
        row += 16;
    }
    ui.label(job);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Capture synthétique : du bruit + des « paquets de dégâts » [A7 3C ?? ?? valeur u32 LE 00 01],
    /// un repère 1 s après chacun. L'analyse auto doit retrouver l'en-tête A7 3C.
    #[test]
    fn correlate_finds_header() {
        let dir = std::env::temp_dir().join("a2cap_test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("t.a2cap");
        let key: crate::netconn::ConnKey = ([10, 0, 0, 2], 50000, [1, 2, 3, 4], 7777);
        let mut w = capfile::Writer::create(&path).unwrap();
        w.flow(0, &key).unwrap();
        let mut seed = 12345u64;
        let mut rnd = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; seed };
        let values = [48213u64, 91877, 15502, 230004, 77001];
        let mut markers = vec![];
        let mut t = 1_000_000_000u64;
        for (i, v) in values.iter().enumerate() {
            let noise: Vec<u8> = (0..300).map(|_| rnd() as u8).collect();
            w.data(t, 0, S2C, &noise).unwrap();
            let mut pkt = vec![0xA7, 0x3C, rnd() as u8, rnd() as u8];
            pkt.extend_from_slice(&(*v as u32).to_le_bytes());
            pkt.extend_from_slice(&[0x00, 0x01]);
            w.data(t + 100_000, 0, S2C, &pkt).unwrap();
            markers.push(Marker { id: i as u32 + 1, ts_us: t + 1_100_000, value: format!("{v}"), note: String::new() });
            t += 5_000_000;
        }
        w.flush().unwrap();
        drop(w);

        let cap = Capture::load(&path).unwrap();
        assert_eq!(cap.records.len(), 10);
        let hits = search(&cap, &markers, 91877, false, true);
        assert!(hits.iter().any(|h| h.enc == "u32 LE"));
        let sigs = correlate(&cap, &markers, 3.0, false);
        let s = sigs.iter().find(|s| s.enc == "u32 LE").expect("signature u32 LE");
        assert_eq!(s.markers_hit, 5);
        assert!(s.pattern.contains("A7 3C ?? ?? [VALEUR] 00 01"), "{}", s.pattern);
    }

    #[test]
    fn varint_encoding() {
        assert_eq!(varint(300), vec![0xAC, 0x02]);
        assert_eq!(parse_value("12 345"), Some(12345));
        assert_eq!(parse_value("1.234.567"), Some(1234567));
    }
}
