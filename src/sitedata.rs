//! Données d'aion2.run embarquées (instantané : `python tools/fetch_aion2run.py`)
//! et calcul du chemin Daevanion, repris à l'identique du site :
//!
//! 1. Chaque case reçoit un score selon le build (compétence principale 9,
//!    compétence visée 6, case unique 8 à 12, stat utile 4, sinon 0) — ou, si le
//!    build a des cases choisies à la main, 10 pour celles-ci et 0 sinon.
//! 2. Depuis la case de départ, on répète : Dijkstra (coût = coût des cases),
//!    on prend la case à score > 0 qui maximise score / distance, et on ajoute
//!    tout le chemin pour l'atteindre. La numérotation est l'ordre d'ajout.

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Deserialize)]
struct Root {
    classes: HashMap<String, ClassData>,
}

#[derive(Deserialize)]
pub struct ClassData {
    pub skills: Vec<SkillRef>,
    pub builds: Vec<Reco>,
    pub boards: Vec<Board>,
}

#[derive(Deserialize)]
pub struct SkillRef {
    pub id: String,
    #[serde(rename = "ncId")]
    pub nc_id: Option<u32>,
    pub fr: String,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Reco {
    pub id: String,
    pub name_fr: String,
    pub activities: Vec<String>,
    pub core_skills: Vec<String>,
    pub skill_targets: Vec<Target>,
    pub stigmas: Stigmas,
    pub passives: Passives,
    pub stats: Vec<String>,
    pub daevanion_order: Vec<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub struct Target {
    pub skill: String,
    pub level: u32,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub struct Stigmas {
    pub core: Vec<String>,
    pub flex: Vec<String>,
}

#[derive(Deserialize, Clone, Default)]
#[serde(default)]
pub struct Passives {
    pub order: Vec<String>,
}

#[derive(Deserialize)]
pub struct Board {
    pub id: String,
    pub nodes: Vec<Node>,
}

#[derive(Deserialize)]
pub struct Node {
    pub id: String,
    pub r: u32,
    pub c: u32,
    pub g: String,
    pub cost: u32,
    pub skill: Option<String>,
    pub stat: Option<String>,
}

impl Node {
    pub fn num(&self) -> u32 {
        self.id.parse().unwrap_or(0)
    }
}

fn root() -> &'static Root {
    static R: OnceLock<Root> = OnceLock::new();
    R.get_or_init(|| serde_json::from_str(include_str!("data/aion2run.json")).expect("data/aion2run.json invalide"))
}

/// Données d'une classe (id du site : « rodeur », « aede »…).
pub fn class(id: &str) -> Option<&'static ClassData> {
    root().classes.get(id)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Dps,
    Tank,
    Pvp,
}

pub fn role(class_id: &str, b: &Reco) -> Role {
    let name = b.name_fr.to_lowercase();
    if b.activities.iter().any(|a| a.contains("arene") || a.contains("abyss") || a.contains("bg")) {
        Role::Pvp
    } else if (class_id == "templier" && !(name.contains("dps") || name.contains("offensif"))) || b.id.contains("sous-tank") {
        Role::Tank
    } else {
        Role::Dps
    }
}

fn target_skills(b: &Reco) -> HashSet<&str> {
    b.core_skills
        .iter()
        .chain(b.skill_targets.iter().map(|t| &t.skill))
        .chain(b.passives.order.iter())
        .map(|s| s.as_str())
        .collect()
}

#[derive(PartialEq)]
enum Cat {
    Prio,
    Ok,
    Skip,
}

fn category(n: &Node, role: Role, targets: &HashSet<&str>, class_id: &str) -> Cat {
    if let Some(s) = &n.skill {
        return if targets.contains(s.as_str()) { Cat::Prio } else { Cat::Ok };
    }
    if n.g == "start" || n.g == "unique" {
        return Cat::Prio;
    }
    let st = n.stat.as_deref().unwrap_or("");
    if st.starts_with("pvp") || st.starts_with("abnormal") {
        return if role == Role::Pvp { Cat::Prio } else { Cat::Skip };
    }
    match role {
        Role::Pvp => {
            if st == "mpmax" {
                Cat::Skip
            } else {
                Cat::Ok
            }
        }
        Role::Tank => {
            if st.contains("mpmax") || st.contains("criticalresist") {
                Cat::Skip
            } else {
                Cat::Ok
            }
        }
        Role::Dps => match st {
            "mpmax" if class_id != "aede" => Cat::Skip,
            "criticalresist" => Cat::Skip,
            _ => Cat::Ok,
        },
    }
}

fn score(n: &Node, role: Role, targets: &HashSet<&str>, core: &HashSet<&str>, class_id: &str) -> f64 {
    if let Some(s) = &n.skill {
        return if core.contains(s.as_str()) {
            9.0
        } else if targets.contains(s.as_str()) {
            6.0
        } else {
            0.0
        };
    }
    if n.g == "unique" {
        let decrease = n.stat.as_deref().unwrap_or("").contains("decrease");
        return match (decrease, role == Role::Tank) {
            (true, true) => 12.0,
            (true, false) => 8.0,
            (false, true) => 8.0,
            (false, false) => 12.0,
        };
    }
    if n.g != "start" && category(n, role, targets, class_id) == Cat::Prio {
        4.0
    } else {
        0.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub id: u32,
    pub target: bool,
}

/// Chemin d'acquisition (algorithme `Pe` du site), depuis la case de départ.
pub fn plan(nodes: &[Node], score: impl Fn(&Node) -> f64) -> Vec<Step> {
    let by_pos: HashMap<(u32, u32), usize> = nodes.iter().enumerate().map(|(i, n)| ((n.r, n.c), i)).collect();
    let neighbors = |i: usize| -> Vec<usize> {
        let n = &nodes[i];
        [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .filter_map(|(dr, dc)| by_pos.get(&((n.r as i32 + dr) as u32, (n.c as i32 + dc) as u32)).copied())
            .collect()
    };
    let Some(start) = nodes.iter().position(|n| n.g == "start") else { return vec![] };
    let mut owned = vec![false; nodes.len()];
    owned[start] = true;
    let mut pending: Vec<usize> = (0..nodes.len()).filter(|&i| !owned[i] && score(&nodes[i]) > 0.0).collect();
    let mut steps = vec![];
    while !pending.is_empty() {
        let mut dist = vec![f64::INFINITY; nodes.len()];
        let mut prev: Vec<Option<usize>> = vec![None; nodes.len()];
        let mut queue: Vec<(f64, usize)> = vec![];
        for i in 0..nodes.len() {
            if owned[i] {
                dist[i] = 0.0;
                queue.push((0.0, i));
            }
        }
        while !queue.is_empty() {
            // Tri stable puis on prend le premier, exactement comme le site.
            queue.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (d, u) = queue.remove(0);
            if d > dist[u] {
                continue;
            }
            for v in neighbors(u) {
                if owned[v] {
                    continue;
                }
                let nd = d + nodes[v].cost as f64;
                if nd < dist[v] {
                    dist[v] = nd;
                    prev[v] = Some(u);
                    queue.push((nd, v));
                }
            }
        }
        let mut best: Option<usize> = None;
        let mut best_val = -1.0;
        for &p in &pending {
            if dist[p].is_infinite() {
                continue;
            }
            let val = score(&nodes[p]) / dist[p].max(1.0);
            if val > best_val {
                best_val = val;
                best = Some(p);
            }
        }
        let Some(goal) = best else { break };
        let mut path = vec![];
        let mut cur = Some(goal);
        while let Some(i) = cur {
            if owned[i] {
                break;
            }
            path.push(i);
            cur = prev[i];
        }
        path.reverse();
        for i in path {
            owned[i] = true;
            let target = pending.contains(&i);
            pending.retain(|&p| p != i);
            steps.push(Step { id: nodes[i].num(), target });
        }
    }
    steps
}

/// Chemins de tous les plateaux pour un build : (plateau, étapes).
/// `custom` = cases choisies à la main dans le build (lien aion2.run), sinon scores du build.
pub fn board_plans(class_id: &str, b: &Reco, custom: Option<&std::collections::BTreeMap<String, Vec<u32>>>) -> Vec<(String, Vec<Step>)> {
    let Some(cd) = class(class_id) else { return vec![] };
    let role = role(class_id, b);
    let targets = target_skills(b);
    let core: HashSet<&str> = b.core_skills.iter().map(|s| s.as_str()).collect();
    cd.boards
        .iter()
        .map(|board| {
            let steps = match custom.and_then(|c| c.get(&board.id)) {
                Some(chosen) => {
                    let set: HashSet<u32> = chosen.iter().copied().collect();
                    plan(&board.nodes, |n| if set.contains(&n.num()) { 10.0 } else { 0.0 })
                }
                None => plan(&board.nodes, |n| score(n, role, &targets, &core, class_id)),
            };
            (board.id.clone(), steps)
        })
        .collect()
}

/// Nom français d'une compétence de la classe (slug du site).
pub fn skill_fr(class_id: &str, slug: &str) -> Option<&'static str> {
    class(class_id)?.skills.iter().find(|s| s.id == slug).map(|s| s.fr.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranger_dungeon_plan_matches_site_shape() {
        let cd = class("rodeur").unwrap();
        let b = cd.builds.iter().find(|b| b.id == "donjon-dps").unwrap();
        assert_eq!(role("rodeur", b), Role::Dps);
        let plans = board_plans("rodeur", b, None);
        let triniel = &plans.iter().find(|(id, _)| id == "34").unwrap().1;
        assert!(triniel.len() > 30, "{}", triniel.len());
        // La 1re case est voisine du départ (8,8) et les numéros sont uniques.
        let (r, c) = crate::aion2run::node_cell(triniel[0].id);
        assert_eq!((r as i32 - 8).abs() + (c as i32 - 8).abs(), 1);
        let uniq: HashSet<u32> = triniel.iter().map(|s| s.id).collect();
        assert_eq!(uniq.len(), triniel.len());
        assert!(triniel.iter().any(|s| s.target));
    }

    /// Chemins calculés par le site lui-même (fonctions du site lancées dans un
    /// navigateur le 18/10/2026) : l'app doit trouver exactement les mêmes.
    #[test]
    fn identical_to_site_for_ranger_dungeon() {
        let expected: HashMap<String, String> = serde_json::from_str(include_str!("data/site_plans_rodeur_donjon.json")).unwrap();
        let cd = class("rodeur").unwrap();
        let b = cd.builds.iter().find(|b| b.id == "donjon-dps").unwrap();
        for (board, steps) in board_plans("rodeur", b, None) {
            let got = steps.iter().map(|s| format!("{}{}", s.id, if s.target { "*" } else { "" })).collect::<Vec<_>>().join(",");
            assert_eq!(got, expected[&board], "plateau {board}");
        }
    }

    #[test]
    fn custom_targets_only() {
        let cd = class("rodeur").unwrap();
        let board = cd.boards.iter().find(|b| b.id == "34").unwrap();
        let goal = board.nodes.iter().find(|n| n.r == 2 && n.c == 2).unwrap().num();
        let mut m = std::collections::BTreeMap::new();
        m.insert("34".to_string(), vec![goal]);
        let plans = board_plans("rodeur", &cd.builds[0], Some(&m));
        let t = &plans.iter().find(|(id, _)| id == "34").unwrap().1;
        // Seule la case visée est une cible, en dernier ; chaque pas touche le précédent.
        assert_eq!(t.last().map(|s| (s.id, s.target)), Some((goal, true)));
        assert!(t[..t.len() - 1].iter().all(|s| !s.target));
        let mut prev = (8, 8);
        for s in t {
            let (r, c) = crate::aion2run::node_cell(s.id);
            assert_eq!((r as i32 - prev.0 as i32).abs() + (c as i32 - prev.1 as i32).abs(), 1, "{t:?}");
            prev = (r, c);
        }
    }

}
