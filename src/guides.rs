//! Builds recommandés d'aion2.run (guides de classe en français).
//!
//! Les pages `https://aion2.run/classes/<classe>` sont rendues côté serveur :
//! la section « Builds recommandés » contient un `<article>` par activité avec
//! badges (activité, fiabilité), titre, description, puis des blocs `<h4>`
//! (Compétences clés, Stigmas, Statistiques à viser, Conseils) et leurs `<li>`.

use crate::build::{Build, Entry};
use std::sync::{Arc, Mutex};

pub fn class_slug(class: &str) -> &'static str {
    match class {
        "Gladiateur" => "gladiateur",
        "Templier" => "templier",
        "Assassin" => "assassin",
        "Rôdeur" => "rodeur",
        "Sorcier" => "sorcier",
        "Spiritualiste" => "spiritualiste",
        "Clerc" => "clerc",
        _ => "aede",
    }
}

#[derive(Clone, Debug, Default)]
pub struct GuideBuild {
    pub activity: String,
    pub reliability: String,
    pub title: String,
    pub description: String,
    /// (titre du bloc, éléments) dans l'ordre de la page.
    pub sections: Vec<(String, Vec<String>)>,
}

impl GuideBuild {
    pub fn section(&self, name: &str) -> &[String] {
        self.sections
            .iter()
            .find(|(h, _)| h.to_lowercase().starts_with(&name.to_lowercase()))
            .map_or(&[], |(_, v)| v.as_slice())
    }

    pub fn to_build(&self, class: &str) -> Build {
        // Si le site a ce build dans ses données, on prend sa version complète
        // (compétences, passifs, chemins Daevanion calculés comme sur le site).
        let slug = class_slug(class);
        if let Some(r) = crate::sitedata::class(slug).and_then(|c| c.builds.iter().find(|r| r.name_fr == self.title)) {
            let mut b = crate::aion2run::reco_to_build(slug, r, None);
            b.summary = self.summary_text();
            return b;
        }
        self.plain_build(class)
    }

    fn summary_text(&self) -> String {
        let mut summary = format!("{} · {}\n\n{}", self.activity, self.reliability, self.description);
        let tips = self.section("Conseils");
        if !tips.is_empty() {
            summary.push_str("\n\nConseils :");
            for t in tips {
                summary.push_str("\n• ");
                summary.push_str(t);
            }
        }
        summary.push_str("\n\nSource : aion2.run (guide de classe)");
        summary
    }

    fn plain_build(&self, class: &str) -> Build {
        let entries = |v: &[String]| v.iter().map(|s| Entry { name: s.clone(), ..Default::default() }).collect::<Vec<_>>();
        let summary = self.summary_text();
        Build {
            name: self.title.clone(),
            class: class.to_string(),
            summary,
            skills: entries(self.section("Compétences")),
            stigmas: entries(self.section("Stigmas")),
            priorities: entries(self.section("Statistiques")),
            ..Default::default()
        }
    }
}

fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

/// Texte visible d'un fragment HTML (balises retirées, espaces fusionnés).
fn text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_entities(&out).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Contenu des balises `<tag …>…</tag>` dans `html`, dans l'ordre.
fn inner_all<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut out = vec![];
    let mut rest = html;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i..];
        // « <p » ne doit pas attraper « <path » : le nom de balise doit s'arrêter là.
        if !matches!(after.as_bytes().get(open.len()), Some(b' ' | b'>')) {
            rest = &after[open.len()..];
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(&body[..end]);
        rest = &body[end + close.len()..];
    }
    out
}

pub fn parse(html: &str) -> Result<Vec<GuideBuild>, String> {
    // Le titre apparaît aussi dans le sommaire : on veut celui du <h2> de la section.
    let start = html
        .match_indices(">Builds recommandés")
        .map(|(i, _)| i)
        .find(|&i| html[i + 1..].split('<').nth(1).is_some_and(|t| t.starts_with("/h2")))
        .ok_or("section « Builds recommandés » introuvable (page modifiée ?)")?;
    let section = &html[start..];
    let section = &section[..section[1..].find("<h2").map_or(section.len(), |i| i + 1)];
    let mut builds = vec![];
    for art in section.split("<article").skip(1) {
        let art = art.split("</article>").next().unwrap_or(art);
        let header = art.split("</header>").next().unwrap_or(art);
        let badges: Vec<String> = header
            .split("class=\"a2-badge")
            .skip(1)
            .map(|b| text(&b[b.find('>').map_or(0, |i| i + 1)..b.find("</span></span>").unwrap_or(b.len())]))
            .filter(|t| !t.is_empty())
            .collect();
        let mut b = GuideBuild {
            activity: badges.first().cloned().unwrap_or_default(),
            reliability: badges.get(1).cloned().unwrap_or_default(),
            title: inner_all(header, "h3").first().map(|s| text(s)).unwrap_or_default(),
            description: inner_all(header, "p").first().map(|s| text(s)).unwrap_or_default(),
            sections: vec![],
        };
        for block in art.split("<h4").skip(1) {
            let head = text(&block[block.find('>').map_or(0, |i| i + 1)..block.find("</h4>").unwrap_or(0).max(1)]);
            let items: Vec<String> = inner_all(block, "li")
                .into_iter()
                .map(|li| {
                    let t = text(li);
                    // « 1. ATQ » → « ATQ » : l'ordre de la liste suffit.
                    match t.split_once(". ") {
                        Some((n, rest)) if n.chars().all(|c| c.is_ascii_digit()) => rest.to_string(),
                        _ => t,
                    }
                })
                .filter(|t| !t.is_empty())
                .collect();
            if !head.is_empty() {
                b.sections.push((head, items));
            }
        }
        if !b.title.is_empty() {
            builds.push(b);
        }
    }
    if builds.is_empty() {
        return Err("aucun build trouvé sur la page".into());
    }
    Ok(builds)
}

pub fn fetch(class: &str) -> Result<Vec<GuideBuild>, String> {
    let url = format!("https://aion2.run/classes/{}", class_slug(class));
    let html = ureq::get(&url)
        .set("User-Agent", "AION2-Companion/0.1 (lecteur de guides)")
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| format!("téléchargement impossible : {e}"))?
        .into_string()
        .map_err(|e| e.to_string())?;
    parse(&html)
}

/// Chargement en arrière-plan pour ne pas figer l'interface.
#[derive(Default)]
pub struct Loader {
    pub class: String,
    pub result: Arc<Mutex<Option<Result<Vec<GuideBuild>, String>>>>,
    pub loading: Arc<Mutex<bool>>,
}

impl Loader {
    pub fn start(&mut self, class: &str, ctx: &eframe::egui::Context) {
        self.class = class.to_string();
        *self.result.lock().unwrap() = None;
        *self.loading.lock().unwrap() = true;
        let (res, loading, class, ctx) = (self.result.clone(), self.loading.clone(), class.to_string(), ctx.clone());
        std::thread::spawn(move || {
            let r = fetch(&class);
            *res.lock().unwrap() = Some(r);
            *loading.lock().unwrap() = false;
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_article() {
        let html = r#"<h2 class="x">Builds recommandés </h2><p>intro</p><div><article class="a2-card"><header><div>
<span class="a2-badge max-w-full"><span class="min-w-0">Montée 1 à 45</span></span>
<span class="a2-badge max-w-full a2-badge--ok"><span class="flex-none"><svg><path d="m9 12"></path></svg></span><span class="min-w-0">Fiabilité élevée</span></span></div>
<h3 class="t">Leveling 1–45 : clics au maximum</h3><p class="d">Le consensus &amp; les drains.</p></header>
<div><h4 class="eyebrow">Compétences clés</h4><ul><li><button><span class="sk"><img src="/a.webp"></span> Tir précis</button></li><li><button> Tir rapide</button></li></ul></div>
<div><h4 class="eyebrow">Statistiques à viser</h4><ol><li><span>1.</span> <span>ATQ</span></li><li><span>2.</span> <span>Précision</span></li></ol></div>
</article></div><h2>Compétences</h2>"#;
        let b = super::parse(html).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].activity, "Montée 1 à 45");
        assert_eq!(b[0].reliability, "Fiabilité élevée");
        assert_eq!(b[0].title, "Leveling 1–45 : clics au maximum");
        assert_eq!(b[0].description, "Le consensus & les drains.");
        assert_eq!(b[0].section("Compétences"), ["Tir précis", "Tir rapide"]);
        assert_eq!(b[0].section("Statistiques"), ["ATQ", "Précision"]);
        // Titre connu des données du site : build complet avec chemins Daevanion.
        let mut known = b[0].clone();
        known.title = "Donjon à 5 : DPS à distance, burst sous Minutie".into();
        let build = known.to_build("Rôdeur");
        assert_eq!(build.daevanion_path["34"].len(), 72);
        assert!(build.summary.contains("Montée 1 à 45"));
    }

    /// Vraie page (réseau) : lancer avec `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn fetches_ranger_guide() {
        let b = super::fetch("Rôdeur").unwrap_or_else(|e| panic!("{e}"));
        assert!(b.len() >= 3, "{b:?}");
        assert!(b.iter().any(|x| x.section("Stigmas").iter().any(|s| s == "Pouvoir de Vaizel")));
        for x in &b {
            println!("{} | {} | {} | {:?}", x.activity, x.reliability, x.title, x.sections.iter().map(|s| (&s.0, s.1.len())).collect::<Vec<_>>());
        }
    }
}
