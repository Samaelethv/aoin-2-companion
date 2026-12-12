//! Noms des monstres, par numéro de modèle (envoyé par le jeu à l'apparition).
//! 773 monstres de terrain relevés sur Shugo.GG (14/10/2026), traduits en
//! français (termes du jeu quand on les connaît : « Papis terni », « Jeune
//! Kailin »). Les boss de donjon n'y sont pas : on peut tout renommer dans le
//! meter (sauvegardé dans monster_names.json).

use std::collections::HashMap;
use std::sync::OnceLock;

fn builtin() -> &'static HashMap<u32, &'static str> {
    static MAP: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        include_str!("monsters.tsv")
            .lines()
            .filter_map(|l| {
                let (id, name) = l.split_once('\t')?;
                Some((id.trim().parse().ok()?, name.trim()))
            })
            .collect()
    })
}

/// Nom par défaut d'un modèle de monstre.
pub fn default_name(template: u32) -> String {
    builtin().get(&template).map_or_else(|| format!("Monstre {template}"), |n| n.to_string())
}

/// Noms personnalisés par l'utilisateur (modèle → nom).
#[derive(Default)]
pub struct Names {
    pub custom: HashMap<u32, String>,
}

impl Names {
    pub fn load() -> Self {
        let m: HashMap<String, String> = crate::storage::load_json("monster_names.json");
        Self { custom: m.into_iter().filter_map(|(k, v)| Some((k.parse().ok()?, v))).collect() }
    }

    pub fn label(&self, template: u32) -> String {
        self.custom.get(&template).cloned().unwrap_or_else(|| default_name(template))
    }

    /// Nom vide = revenir au nom par défaut.
    pub fn set(&mut self, template: u32, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == default_name(template) {
            self.custom.remove(&template);
        } else {
            self.custom.insert(template, name.to_string());
        }
        let m: HashMap<String, &String> = self.custom.iter().map(|(k, v)| (k.to_string(), v)).collect();
        let _ = crate::storage::save_json("monster_names.json", &m);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_monsters() {
        assert_eq!(super::default_name(2000929), "Papis terni");
        assert_eq!(super::default_name(2400906), "Jeune Kailin");
        assert_eq!(super::default_name(1), "Monstre 1");
        assert_eq!(super::builtin().len(), 773);
    }
}
