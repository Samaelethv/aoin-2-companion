//! Noms des compétences. L'ID réseau vaut `base * 10000 + variante` (niveau,
//! spécialisation…) ; on nomme la base. Noms des 8 classes : noms français officiels
//! repris des guides d'aion2.run (199 compétences), les autres traduits
//! littéralement de l'anglais (fichiers publics de Shugo.GG, 14/10/2026), et chacun peut les
//! renommer dans le meter (sauvegardé dans skill_names.json).

use std::collections::HashMap;
use std::sync::OnceLock;

fn builtin() -> &'static HashMap<u32, &'static str> {
    static MAP: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        include_str!("skills.tsv")
            .lines()
            .filter_map(|l| {
                let (id, name) = l.split_once('\t')?;
                Some((id.trim().parse::<u32>().ok()? / 10_000, name.trim()))
            })
            .collect()
    })
}

pub fn base(id: u32) -> u32 {
    id / 10_000
}

/// Noms personnalisés par l'utilisateur (base → nom).
#[derive(Default)]
pub struct Names {
    pub custom: HashMap<u32, String>,
}

impl Names {
    pub fn load() -> Self {
        let m: HashMap<String, String> = crate::storage::load_json("skill_names.json");
        Self { custom: m.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect() }
    }

    pub fn save(&self) {
        let m: HashMap<String, &String> = self.custom.iter().map(|(k, v)| (k.to_string(), v)).collect();
        let _ = crate::storage::save_json("skill_names.json", &m);
    }

    pub fn label(&self, base: u32) -> String {
        if let Some(n) = self.custom.get(&base) {
            return n.clone();
        }
        builtin().get(&base).map_or_else(|| format!("Compétence {base}"), |n| n.to_string())
    }

    /// Nom vide = revenir au nom par défaut.
    pub fn set(&mut self, base: u32, name: &str) {
        let name = name.trim();
        if name.is_empty() || builtin().get(&base).is_some_and(|b| *b == name) {
            self.custom.remove(&base);
        } else {
            self.custom.insert(base, name.to_string());
        }
        self.save();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_ranger_skills() {
        let n = super::Names::default();
        assert_eq!(n.label(super::base(14050340)), "Flèche perçante");
        assert_eq!(n.label(1480), "Âme du chasseur");
        assert_eq!(n.label(300), "Compétence 300");
        assert_eq!(super::builtin().len(), 369);
    }
}
