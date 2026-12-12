//! API officielle d'AION 2 (site aion2.plaync.com, lecture publique) :
//! - recherche : api-search.plaync.com/aion2global/search/v2/character
//! - fiche     : /api/character/info       (profil, stats, Daevanion, titres)
//! - équipement: /api/character/equipment  (objets, familier, ailes, compétences)
//! Paramètres attendus par le site : region (eu, nae…), lang (fr-FR), serverId,
//! characterId (déjà encodé tel que renvoyé par la recherche).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

pub const REGIONS: [(&str, &str); 5] = [("eu", "Europe"), ("nae", "Amérique Est"), ("naw", "Amérique Ouest"), ("la", "Amérique latine"), ("as", "Asie")];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct CharRef {
    /// Tel que renvoyé par la recherche (déjà encodé pour une URL).
    pub character_id: String,
    pub name: String,
    pub level: u32,
    pub server_id: u32,
    pub server_name: String,
    pub region: String,
}

#[derive(Deserialize)]
struct SearchResp {
    list: Vec<CharRef>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pagination {
    end_page: u32,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub server_id: u32,
    pub server_name: String,
    /// 1 = Elyséens, 2 = Asmodiens.
    pub race_id: u32,
}

/// Serveurs d'une région (ex. Atiel = 2322, Asmodiens, en Europe).
pub fn servers(region: &str) -> Result<Vec<Server>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Resp {
        server_list: Vec<Server>,
    }
    let r: Resp = crate::net::get_json(&format!("https://aion2.plaync.com/fr-fr/api/gameinfo/servers?lang=fr-FR&region={region}"))?;
    let mut v = r.server_list;
    v.sort_by(|a, b| a.server_name.cmp(&b.server_name).then(a.race_id.cmp(&b.race_id)));
    Ok(v)
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in s.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Recherche par nom, toutes les pages (30 résultats par page), sur un serveur
/// ou sur toute la région ; nom exact en premier.
pub fn search(name: &str, region: &str, server: Option<u32>) -> Result<Vec<CharRef>, String> {
    let kw: String = name.trim().chars().filter(|c| c.is_alphanumeric()).collect();
    if kw.is_empty() {
        return Err("entre un nom de personnage".into());
    }
    let sid = server.map_or(String::new(), |s| s.to_string());
    let mut all = vec![];
    let mut page = 1;
    loop {
        let url = format!(
            "https://api-search.plaync.com/aion2global/search/v2/character?keyword={kw}&page={page}&size=30&localeInfo=fr-FR&region={region}&serverId={sid}"
        );
        let r: SearchResp = crate::net::get_json(&url)?;
        let end = r.pagination.map_or(1, |p| p.end_page);
        all.extend(r.list);
        page += 1;
        if page > end || page > 20 {
            break;
        }
    }
    for c in &mut all {
        c.name = strip_tags(&c.name);
        c.region = region.to_string();
    }
    let low = kw.to_lowercase();
    all.sort_by_key(|c| (c.name.to_lowercase() != low, std::cmp::Reverse(c.level)));
    Ok(all)
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub character_name: String,
    pub character_level: u32,
    pub class_name: String,
    pub combat_power: u32,
    pub race_name: String,
    pub server_name: String,
    pub title_name: String,
    pub profile_image: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Stat {
    pub name: String,
    pub value: i64,
    pub stat_second_list: Option<Vec<String>>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Board {
    pub id: u32,
    pub name: String,
    pub open_node_count: u32,
    pub total_node_count: u32,
    pub icon: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Item {
    pub name: String,
    pub grade: String,
    pub enchant_level: u32,
    pub icon: String,
    pub slot_pos_name: String,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Skill {
    pub id: u32,
    pub name: String,
    pub category: String,
    pub skill_level: u32,
    pub acquired: u32,
    pub equip: u32,
    pub icon: String,
}

#[derive(Default, Clone)]
pub struct CharData {
    pub profile: Profile,
    pub stats: Vec<Stat>,
    pub boards: Vec<Board>,
    pub titles_owned: u32,
    pub titles_total: u32,
    pub items: Vec<Item>,
    pub skills: Vec<Skill>,
    /// (Familier, Ailes) : nom et icône.
    pub pet: Option<(String, String)>,
    pub wing: Option<(String, String)>,
}

fn parse<T: serde::de::DeserializeOwned + Default>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap_or_default()
}

fn api(path: &str, c: &CharRef) -> String {
    format!(
        "https://aion2.plaync.com/api/character/{path}?region={}&lang=fr-FR&characterId={}&serverId={}",
        c.region, c.character_id, c.server_id
    )
}

pub fn load(c: &CharRef) -> Result<CharData, String> {
    let info: serde_json::Value = crate::net::get_json(&api("info", c))?;
    let eq: serde_json::Value = crate::net::get_json(&api("equipment", c))?;
    let get = |v: &serde_json::Value, ptr: &str| v.pointer(ptr).cloned().unwrap_or_default();
    let named = |v: serde_json::Value| -> Option<(String, String)> {
        let name = v.get("name")?.as_str()?.to_string();
        let icon = v.get("icon").and_then(|i| i.as_str()).unwrap_or_default().to_string();
        (!name.is_empty()).then_some((name, icon))
    };
    Ok(CharData {
        profile: parse(get(&info, "/profile")),
        stats: parse(get(&info, "/stat/statList")),
        boards: parse(get(&info, "/daevanion/boardList")),
        titles_owned: get(&info, "/title/ownedCount").as_u64().unwrap_or(0) as u32,
        titles_total: get(&info, "/title/totalCount").as_u64().unwrap_or(0) as u32,
        items: parse(get(&eq, "/equipment/equipmentList")),
        skills: parse(get(&eq, "/skill/skillList")),
        pet: named(get(&eq, "/petwing/pet")),
        wing: named(get(&eq, "/petwing/wing")),
    })
}

/// Icônes officielles des compétences du personnage chargé, par numéro de
/// base (id / 10 000) : utilisées partout dans l'app (meter, builds).
static SKILL_ICONS: RwLock<Option<HashMap<u32, String>>> = RwLock::new(None);
static SKILL_ICONS_BY_NAME: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

pub fn set_skill_icons(skills: &[Skill]) {
    *SKILL_ICONS.write().unwrap() = Some(skills.iter().map(|s| (s.id / 10_000, s.icon.clone())).collect());
    *SKILL_ICONS_BY_NAME.write().unwrap() = Some(skills.iter().map(|s| (s.name.clone(), s.icon.clone())).collect());
}

/// Icône d'une compétence d'après son nom français (onglets des builds).
pub fn skill_icon_by_name(name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return None;
    }
    if let Some(u) = SKILL_ICONS_BY_NAME.read().unwrap().as_ref().and_then(|m| m.get(name).cloned()) {
        return Some(u);
    }
    for cls in ["aede", "gladiateur", "templier", "clerc", "assassin", "rodeur", "sorcier", "spiritualiste"] {
        if let Some(nc) = crate::sitedata::class(cls).and_then(|c| c.skills.iter().find(|s| s.fr == name)).and_then(|s| s.nc_id) {
            return skill_icon(nc);
        }
    }
    None
}

/// Icône d'une compétence (numéro réseau complet ou de base) : officielle si le
/// personnage est chargé, sinon celle d'aion2.run.
pub fn skill_icon(id: u32) -> Option<String> {
    let base = if id >= 10_000_000 { id / 10_000 } else { id };
    if let Some(m) = SKILL_ICONS.read().unwrap().as_ref() {
        if let Some(u) = m.get(&base) {
            return Some(u.clone());
        }
    }
    crate::skillread::icon_url_by_base(base)
}

/// Chargement en arrière-plan (recherche ou fiche).
pub struct Task<T> {
    pub result: Arc<Mutex<Option<Result<T, String>>>>,
    pub running: Arc<Mutex<bool>>,
}

impl<T> Default for Task<T> {
    fn default() -> Self {
        Self { result: Arc::default(), running: Arc::default() }
    }
}

impl<T: Send + 'static> Task<T> {
    pub fn start(&self, ctx: &eframe::egui::Context, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
        *self.running.lock().unwrap() = true;
        let (res, running, ctx) = (self.result.clone(), self.running.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = f();
            *res.lock().unwrap() = Some(r);
            *running.lock().unwrap() = false;
            ctx.request_repaint();
        });
    }
    pub fn busy(&self) -> bool {
        *self.running.lock().unwrap()
    }
    pub fn take(&self) -> Option<Result<T, String>> {
        self.result.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    /// Réseau : `cargo test -- --ignored --nocapture official`.
    #[test]
    #[ignore]
    fn official_search_and_load() {
        let atiel = super::servers("eu").unwrap().into_iter().find(|s| s.server_name == "Atiel").expect("Atiel");
        assert_eq!(atiel.server_id, 2322);
        let mine = super::search("Samael", "eu", Some(atiel.server_id)).unwrap();
        assert_eq!((mine[0].name.as_str(), mine[0].level), ("Samael", 45));
        let hits = super::search("Samael", "eu", None).unwrap();
        assert!(hits.len() > 30, "toutes les pages : {}", hits.len());
        let c = hits.iter().find(|h| h.server_name == "Fafnir").unwrap_or(&hits[0]);
        let d = super::load(c).unwrap();
        println!(
            "{} niv. {} {} · PC {} · {} objets · {} compétences · {} plateaux",
            d.profile.character_name, d.profile.character_level, d.profile.class_name, d.profile.combat_power,
            d.items.len(), d.skills.len(), d.boards.len()
        );
        assert!(!d.skills.is_empty() && !d.items.is_empty());
    }
}
