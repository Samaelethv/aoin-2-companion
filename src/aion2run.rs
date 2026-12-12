//! Import des liens de build d'aion2.run.
//!
//! Le bouton de partage du planificateur donne un lien
//! `https://aion2.run/builds/importer#b=<code>` où `<code>` vaut
//! `z` + base64url(deflate brut(JSON)) — ou `j` + base64url(JSON) sans
//! compression. Le JSON contient notamment :
//! `classId`, `name`, `description`, `skills.core` / `skills.targets`,
//! `stigmas.core` / `.flex`, `passives`, `stats.priority`, `gear` et surtout
//! `daevanion` : { "<plateau>": [id de case, …] } dans l'ordre d'acquisition.
//! Un id de case vaut `plateau × 10000 + (ligne − 1) × 15 + colonne`.

use crate::build::{Build, Entry, Gear};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::OnceLock;

#[derive(Deserialize, Default, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct RunBuild {
    pub class_id: String,
    /// Build recommandé dont celui-ci est dérivé (« donjon-dps »…).
    pub base: Option<String>,
    pub activities: Vec<String>,
    pub name: String,
    pub description: String,
    pub skills: Option<RunSkills>,
    pub stigmas: Option<RunStigmas>,
    pub passives: Option<Vec<String>>,
    pub daevanion: Option<BTreeMap<String, Vec<u32>>>,
    pub stats: Option<RunStats>,
    pub gear: Option<BTreeMap<String, RunGear>>,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct RunSkills {
    pub core: Vec<String>,
    pub targets: Vec<RunTarget>,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct RunTarget {
    pub skill: String,
    pub level: u32,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct RunStigmas {
    pub core: Vec<String>,
    pub flex: Vec<String>,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct RunStats {
    pub priority: Vec<String>,
}

#[derive(Deserialize, Default, Debug)]
#[serde(default)]
pub struct RunGear {
    pub name: String,
    pub grade: String,
    pub enchant: Option<u32>,
    pub note: String,
}

/// Plateaux Daevanion : (id, nom, première ligne/colonne, dernière).
pub const BOARDS: [(&str, &str, u32, u32); 5] = [
    ("31", "Nezekan", 3, 13),
    ("32", "Zikel", 3, 13),
    ("33", "Vaizel", 3, 13),
    ("34", "Triniel", 2, 14),
    ("36", "Azphel", 1, 15),
];

pub fn board_name(id: &str) -> String {
    BOARDS.iter().find(|b| b.0 == id).map_or_else(|| format!("Plateau {id}"), |b| b.1.to_string())
}

/// Étendue (première, dernière ligne/colonne) du plateau, ou celle des cases choisies.
pub fn board_extent(id: &str, nodes: &[u32]) -> (u32, u32) {
    if let Some(b) = BOARDS.iter().find(|b| b.0 == id) {
        return (b.2, b.3);
    }
    let cells: Vec<(u32, u32)> = nodes.iter().map(|&n| node_cell(n)).collect();
    let lo = cells.iter().map(|&(r, c)| r.min(c)).min().unwrap_or(1);
    let hi = cells.iter().map(|&(r, c)| r.max(c)).max().unwrap_or(15);
    (lo, hi)
}

/// (ligne, colonne) d'une case, à partir de son id.
pub fn node_cell(id: u32) -> (u32, u32) {
    let n = id % 10_000;
    ((n - 1) / 15 + 1, (n - 1) % 15 + 1)
}

fn slug_names() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| include_str!("skill_slugs.tsv").lines().filter_map(|l| l.split_once('\t')).collect())
}

/// « drill-dart » → « Flèche perçante » (ou « Drill dart » si inconnu).
pub fn skill_name(slug: &str) -> String {
    if let Some(n) = slug_names().get(slug) {
        return n.to_string();
    }
    let s = slug.replace('-', " ");
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

pub fn class_name(id: &str) -> &'static str {
    match id {
        "gladiateur" => "Gladiateur",
        "templier" => "Templier",
        "assassin" => "Assassin",
        "rodeur" => "Rôdeur",
        "sorcier" => "Sorcier",
        "spiritualiste" => "Spiritualiste",
        "clerc" => "Clerc",
        _ => "Aède",
    }
}

pub fn b64url(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for ch in s.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return Err("lien de build invalide (caractère inattendu)".into()),
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// Accepte le lien complet, ou seulement le code après `b=`.
pub fn decode_link(text: &str) -> Result<RunBuild, String> {
    let t = text.trim();
    let code = match t.find("b=") {
        Some(i) => &t[i + 2..],
        None => t,
    };
    let code: String = code.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if code.len() < 2 {
        return Err("colle le lien de partage d'aion2.run (…/builds/importer#b=…)".into());
    }
    let raw = b64url(&code[1..])?;
    let json = match &code[..1] {
        "z" => {
            let mut s = String::new();
            flate2::read::DeflateDecoder::new(&raw[..])
                .take(2_000_000)
                .read_to_string(&mut s)
                .map_err(|e| format!("lien de build illisible : {e}"))?;
            s
        }
        "j" => String::from_utf8(raw).map_err(|e| e.to_string())?,
        _ => return Err("ce n'est pas un lien de build aion2.run".into()),
    };
    serde_json::from_str(&json).map_err(|e| format!("contenu du build inattendu : {e}"))
}

impl RunBuild {
    /// Le build tel que le site l'affiche : le build recommandé de base
    /// (`base`, sinon le premier de la classe) dont chaque partie présente dans
    /// le lien remplace celle de la base (fonction `tj` du site).
    pub fn effective(&self) -> crate::sitedata::Reco {
        let cd = crate::sitedata::class(&self.class_id);
        let base = cd
            .and_then(|c| self.base.as_ref().and_then(|b| c.builds.iter().find(|x| &x.id == b)).or(c.builds.first()))
            .cloned()
            .unwrap_or_default();
        let known: Option<std::collections::HashSet<&str>> = cd.map(|c| c.skills.iter().map(|s| s.id.as_str()).collect());
        let keep = |v: &[String]| -> Vec<String> {
            v.iter().filter(|s| known.as_ref().map_or(true, |k| k.contains(s.as_str()))).cloned().collect()
        };
        crate::sitedata::Reco {
            id: base.id.clone(),
            name_fr: if self.name.is_empty() { base.name_fr.clone() } else { self.name.clone() },
            activities: if self.activities.is_empty() { base.activities.clone() } else { self.activities.clone() },
            core_skills: self.skills.as_ref().map_or(base.core_skills.clone(), |s| keep(&s.core)),
            skill_targets: self.skills.as_ref().map_or(base.skill_targets.clone(), |s| {
                s.targets
                    .iter()
                    .filter(|t| !keep(std::slice::from_ref(&t.skill)).is_empty())
                    .map(|t| crate::sitedata::Target { skill: t.skill.clone(), level: t.level })
                    .collect()
            }),
            stigmas: self.stigmas.as_ref().map_or(base.stigmas.clone(), |s| crate::sitedata::Stigmas { core: keep(&s.core), flex: keep(&s.flex) }),
            passives: self.passives.as_ref().map_or(base.passives.clone(), |p| crate::sitedata::Passives { order: keep(p) }),
            stats: self.stats.as_ref().map_or(base.stats.clone(), |s| s.priority.clone()),
            daevanion_order: base.daevanion_order.clone(),
        }
    }

    pub fn to_build(&self) -> Build {
        let mut b = reco_to_build(&self.class_id, &self.effective(), self.daevanion.as_ref());
        b.summary = format!("{}\n\nSource : lien de build aion2.run", self.description).trim().to_string();
        if let Some(gear) = &self.gear {
            b.gear = gear
                .iter()
                .map(|(slot, g)| Gear {
                    slot: slot.clone(),
                    item: g.name.clone(),
                    enchant: g.enchant.map_or(String::new(), |e| format!("+{e}")),
                    notes: [g.grade.as_str(), g.note.as_str()].iter().filter(|s| !s.is_empty()).cloned().collect::<Vec<_>>().join(" · "),
                })
                .collect();
        }
        b
    }
}

/// Build de l'app à partir d'un build du site, avec ses chemins Daevanion calculés.
pub fn reco_to_build(class_id: &str, r: &crate::sitedata::Reco, custom: Option<&BTreeMap<String, Vec<u32>>>) -> Build {
    let entry = |name: String, value: String| Entry { name, value, notes: String::new() };
    let fr = |slug: &str| crate::sitedata::skill_fr(class_id, slug).map_or_else(|| skill_name(slug), |s| s.to_string());
    let levels: HashMap<&str, u32> = r.skill_targets.iter().map(|t| (t.skill.as_str(), t.level)).collect();
    let mut skills: Vec<Entry> = vec![];
    for slug in r.core_skills.iter().chain(r.skill_targets.iter().map(|t| &t.skill)) {
        let name = fr(slug);
        if !skills.iter().any(|e| e.name == name) {
            let lvl = levels.get(slug.as_str()).map_or(String::new(), |l| format!("niv. {l}"));
            skills.push(entry(name, lvl));
        }
    }
    let stigmas = r
        .stigmas
        .core
        .iter()
        .map(|x| (x, "principal"))
        .chain(r.stigmas.flex.iter().map(|x| (x, "au choix")))
        .map(|(x, kind)| entry(fr(x), kind.into()))
        .collect();
    let passives = r.passives.order.iter().map(|x| entry(fr(x), String::new())).collect();
    let mut path = BTreeMap::new();
    let mut targets = BTreeMap::new();
    let mut daevanion = vec![];
    for (board, steps) in crate::sitedata::board_plans(class_id, r, custom) {
        if steps.is_empty() {
            continue;
        }
        let t: Vec<u32> = steps.iter().filter(|s| s.target).map(|s| s.id).collect();
        daevanion.push(entry(board_name(&board), format!("{} cases dont {} visées", steps.len(), t.len())));
        path.insert(board.clone(), steps.iter().map(|s| s.id).collect());
        targets.insert(board, t);
    }
    Build {
        name: if r.name_fr.is_empty() { "Build aion2.run".into() } else { r.name_fr.clone() },
        class: class_name(class_id).into(),
        summary: "Source : aion2.run".into(),
        skills,
        stigmas,
        passives,
        daevanion,
        daevanion_path: path,
        daevanion_targets: targets,
        priorities: r.stats.iter().map(|p| entry(p.clone(), String::new())).collect(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_ids_to_cells() {
        assert_eq!(node_cell(310033), (3, 3));
        assert_eq!(node_cell(310048), (4, 3));
        assert_eq!(node_cell(340107), (8, 2));
    }

    #[test]
    fn decodes_plain_and_compressed_links() {
        let json = r#"{"v":1,"classId":"rodeur","name":"Test","skills":{"core":["drill-dart"],"targets":[{"skill":"drill-dart","level":20,"specs":[]}]},"daevanion":{"34":[340017,340018]}}"#;
        let b64 = |b: &[u8]| {
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut s = String::new();
            for ch in b.chunks(3) {
                let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
                for i in 0..=ch.len() {
                    s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                }
            }
            s
        };
        let plain = format!("https://aion2.run/builds/importer#b=j{}", b64(json.as_bytes()));
        let b = decode_link(&plain).unwrap();
        assert_eq!(b.class_id, "rodeur");
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut z, json.as_bytes()).unwrap();
        let comp = format!("z{}", b64(&z.finish().unwrap()));
        let b = decode_link(&comp).unwrap();
        let build = b.to_build();
        assert_eq!(build.class, "Rôdeur");
        assert_eq!(build.skills[0].name, "Flèche perçante");
        assert_eq!(build.skills[0].value, "niv. 20");
        // Le lien donne des cases visées : le chemin calculé les contient toutes.
        for id in [340017, 340018] {
            assert!(build.daevanion_path["34"].contains(&id), "{:?}", build.daevanion_path["34"]);
            assert!(build.daevanion_targets["34"].contains(&id));
        }
        assert!(build.daevanion.iter().any(|e| e.name == "Triniel"));
    }
}
