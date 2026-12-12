//! Décodage du protocole d'AION 2 → événements de dégâts.
//!
//! Retrouvé à partir de captures (octobre 2026) — peut changer avec un patch :
//!
//! * Flux serveur → client en clair (client → serveur chiffré, ignoré).
//! * Message = varint `L` puis `L - 4` octets ; les 2 premiers = opcode.
//! * Opcode `FF FF` = conteneur : u32 LE taille décompressée + bloc LZ4,
//!   qui contient d'autres messages au même format.
//! * `04 38` = résultat d'une action :
//!   cible varint · drapeaux u16 · source varint · compétence u32 · seq u8 · type u8
//!   (3 = critique) · [3 octets si drapeaux & 0x02] · u32 · n° de coup u32 · varint ·
//!   [dégâts varint si drapeaux & 0x04] · …
//! * `41 36` = apparition : entité varint · type u8 · drapeaux u16 · puis nom
//!   (varint + UTF-8, drapeau 0x0100) ou numéro de modèle u32 (monstres).
//! * `4A 36` = stats du personnage local : entité varint en tête → c'est « moi ».

use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct DamageEvent {
    pub ts_us: u64,
    pub source: String,
    /// Identifiant d'entité de la source (0 si inconnu).
    pub source_id: u64,
    pub target: String,
    /// Numéro de modèle du monstre visé (0 si inconnu ou joueur).
    pub target_tpl: u32,
    /// ID complet de la compétence (voir skills.rs pour le nom).
    pub skill_id: u32,
    pub amount: u64,
    pub crit: bool,
}

pub trait Protocol: Send {
    fn name(&self) -> &'static str;
    /// Reçoit les octets TCP réassemblés, dans l'ordre, d'un flux et d'un sens.
    fn feed(&mut self, ts_us: u64, flow: u32, dir: u8, data: &[u8]) -> Vec<DamageEvent>;
}

pub const OP_CONTAINER: u16 = 0xFFFF;
pub const OP_ACTION: u16 = 0x3804;
pub const OP_PLAYER_SPAWN: u16 = 0x3641;
pub const OP_SELF_STATS: u16 = 0x364A;
/// Résultat d'une récolte (objet obtenu, bonus « abondante »).
pub const OP_GATHER_RESULT: u16 = 0x8D33;
/// Apparition d'un autre joueur : entité varint, quelques octets, puis le pseudo.
pub const OP_PC_SPAWN: u16 = 0x3645;
/// Infos d'un joueur (répétées) : varint, u32, entité varint, serveur u16, pseudo.
pub const OP_PC_INFO: u16 = 0x8D04;

pub fn varint(b: &[u8], p: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let c = *b.get(*p)?;
        *p += 1;
        v |= ((c & 0x7f) as u64) << shift;
        if c < 0x80 {
            return Some(v);
        }
    }
    None
}

fn u16le(b: &[u8], p: &mut usize) -> Option<u16> {
    let v = u16::from_le_bytes(b.get(*p..*p + 2)?.try_into().ok()?);
    *p += 2;
    Some(v)
}

fn u32le(b: &[u8], p: &mut usize) -> Option<u32> {
    let v = u32::from_le_bytes(b.get(*p..*p + 4)?.try_into().ok()?);
    *p += 4;
    Some(v)
}

/// Décompression d'un bloc LZ4 (format « block », sans en-tête de trame).
pub fn lz4_block(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    let mut p = 0;
    while p < src.len() {
        let tok = src[p];
        p += 1;
        let mut lit = (tok >> 4) as usize;
        if lit == 15 {
            loop {
                let c = *src.get(p)?;
                p += 1;
                lit += c as usize;
                if c != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(src.get(p..p + lit)?);
        p += lit;
        if p >= src.len() {
            break;
        }
        let off = u16::from_le_bytes([*src.get(p)?, *src.get(p + 1)?]) as usize;
        p += 2;
        let mut ml = (tok & 15) as usize;
        if ml == 15 {
            loop {
                let c = *src.get(p)?;
                p += 1;
                ml += c as usize;
                if c != 255 {
                    break;
                }
            }
        }
        ml += 4;
        if off == 0 || off > out.len() || out.len() + ml > size {
            return None;
        }
        let start = out.len() - off;
        for i in 0..ml {
            out.push(out[start + i]);
        }
    }
    (out.len() == size).then_some(out)
}

/// Découpe `buf` en messages complets ; renvoie (messages, octets consommés).
/// `None` si le flux est incohérent (désynchronisé).
pub fn split(buf: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    let mut p = 0;
    let mut out = vec![];
    while p < buf.len() {
        let mut q = p;
        let Some(l) = varint(buf, &mut q) else { break }; // varint incomplet : attendre
        if !(6..=4 * 1024 * 1024).contains(&l) {
            return None;
        }
        let end = q + l as usize - 4;
        if end > buf.len() {
            break;
        }
        out.push(&buf[q..end]);
        p = end;
    }
    Some((out, p))
}

/// Un message décodé utile au meter.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    Action { target: u64, source: u64, skill: u32, crit: bool, damage: Option<u64> },
    /// `rest` = octets après le nom (contient le propriétaire pour une invocation).
    PlayerSpawn { entity: u64, name: String, rest: Vec<u8> },
    /// Monstre, piège ou invocation sans nom : numéro de modèle. `kind` 0x1f =
    /// invocation d'un joueur (son propriétaire est plus loin dans `rest`).
    NpcSpawn { entity: u64, kind: u8, template: u32, rest: Vec<u8> },
    SelfStats { entity: u64 },
    /// Pseudo d'un joueur.
    PcName { entity: u64, name: String },
}

/// Pseudo (longueur u8 + UTF-8) dans les `scan` octets à partir de `p`.
fn find_name(m: &[u8], p: usize, scan: usize) -> Option<String> {
    (p..(p + scan).min(m.len())).find_map(|i| {
        let len = *m.get(i)? as usize;
        if !(2..=24).contains(&len) {
            return None;
        }
        let s = std::str::from_utf8(m.get(i + 1..i + 1 + len)?).ok()?;
        (s.chars().next()?.is_alphabetic() && s.chars().all(|c| c.is_alphanumeric())).then(|| s.to_string())
    })
}

pub fn parse_action(m: &[u8]) -> Option<Msg> {
    let mut p = 2;
    let target = varint(m, &mut p)?;
    let flags = u16le(m, &mut p)?;
    let source = varint(m, &mut p)?;
    let skill = u32le(m, &mut p)?;
    let _seq = *m.get(p)?;
    let kind = *m.get(p + 1)?;
    p += 2;
    if flags & 0x02 != 0 {
        p += 3;
    }
    u32le(m, &mut p)?;
    u32le(m, &mut p)?; // n° de coup
    varint(m, &mut p)?;
    let damage = if flags & 0x04 != 0 { Some(varint(m, &mut p)?) } else { None };
    Some(Msg::Action { target, source, skill, crit: kind == 3, damage })
}

/// Décode un message ; les conteneurs compressés sont dépliés dans `out`.
pub fn decode(m: &[u8], out: &mut Vec<Msg>, depth: u8) {
    let Some(op) = m.get(..2).map(|b| u16::from_le_bytes([b[0], b[1]])) else { return };
    match op {
        OP_CONTAINER if depth < 4 => {
            let mut p = 2;
            let Some(size) = u32le(m, &mut p) else { return };
            if size as usize > 16 * 1024 * 1024 {
                return;
            }
            if let Some(raw) = lz4_block(&m[p..], size as usize) {
                if let Some((msgs, _)) = split(&raw) {
                    for x in msgs {
                        decode(x, out, depth + 1);
                    }
                }
            }
        }
        OP_ACTION => {
            if let Some(a) = parse_action(m) {
                out.push(a);
            }
        }
        OP_PLAYER_SPAWN => {
            // entité varint · type u8 · drapeaux u16 · puis soit un nom (drapeau
            // 0x0100 : joueur, ou invocation qui porte le nom de son lanceur),
            // soit un numéro de modèle u32 (monstres, objets…).
            let mut p = 2;
            let Some(entity) = varint(m, &mut p) else { return };
            let Some(&kind) = m.get(p) else { return };
            let Some(flags) = m.get(p + 1..p + 3).map(|b| u16::from_le_bytes([b[0], b[1]])) else { return };
            p += 3;
            if flags & 0x0100 == 0 {
                if let Some(template) = u32le(m, &mut p) {
                    if kind != 0x1f {
                        let name = crate::monsters::default_name(template);
                        let name = (!name.starts_with("Monstre ")).then_some(name);
                        crate::idlib::record("monstre", template, name, None, None);
                    }
                    out.push(Msg::NpcSpawn { entity, kind, template, rest: m[p..].to_vec() });
                }
                return;
            }
            let Some(len) = varint(m, &mut p) else { return };
            if let Some(name) = m.get(p..p + len as usize).and_then(|b| std::str::from_utf8(b).ok()) {
                if !name.is_empty() && len <= 32 {
                    let rest = m[p + len as usize..].to_vec();
                    out.push(Msg::PlayerSpawn { entity, name: name.to_string(), rest });
                }
            }
        }
        // Familiers du compte (connexion) : possédés + niveau, âmes récoltées.
        crate::petspage::OP_PETS => {
            if let Some(a) = crate::petspage::parse_pets(m) {
                crate::petspage::publish_auto(a);
            }
        }
        // Âmes / familier obtenu en cours de jeu.
        crate::petspage::OP_PET_SOUL | crate::petspage::OP_PET_SOULS_TOTAL | crate::petspage::OP_PET_GAINED => {
            let ev = crate::petspage::parse_pet_event(op, m);
            if !ev.is_empty() {
                crate::petspage::publish_events(ev);
            }
        }
        // Objets posés dans le monde : apparition (cubes cachés…) et retrait.
        crate::cubes::OP_OBJECT_SPAWN => {
            let mut p = 2;
            if let Some(entity) = varint(m, &mut p) {
                let f = |o: usize| m.get(o..o + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap()) as f64);
                if let (Some(x), Some(y), Some(z)) = (f(p + 6), f(p + 10), f(p + 14)) {
                    crate::cubes::on_spawn(entity, x, y, z);
                    if let Some(t) = m.get(p + 2..p + 6).map(|b| u32::from_le_bytes(b.try_into().unwrap())) {
                        let (kind, name, map) = crate::idlib::name_object(t, x, y);
                        crate::idlib::record(&kind, t, Some(name), map, Some([x, y, z]));
                    }
                }
            }
        }
        crate::cubes::OP_OBJECT_GONE => {
            let mut p = 2;
            if let Some(entity) = varint(m, &mut p) {
                if m.get(p..p + 3) == Some(&[4, 3, 0][..]) {
                    crate::cubes::on_gone(entity);
                }
            }
        }
        // Résultat d'une récolte : 00 3a, entité varint, objet u32, quantité u32, abondante u32.
        OP_GATHER_RESULT => {
            let mut p = 4;
            if varint(m, &mut p).is_some() {
                if let Some(item) = u32le(m, &mut p) {
                    crate::idlib::record("objet obtenu", item, crate::idlib::item_name(item).map(String::from), None, None);
                }
            }
        }
        // Compteurs du compte (connexion) : passés directement à la page Journaliers.
        crate::dailies::OP_COUNTERS => {
            if let Some(c) = crate::dailies::parse_counters(m) {
                crate::dailies::publish(c);
            }
        }
        OP_PC_SPAWN => {
            let mut p = 2;
            if let Some(entity) = varint(m, &mut p) {
                if let Some(name) = find_name(m, p, 8) {
                    out.push(Msg::PcName { entity, name });
                }
            }
        }
        OP_PC_INFO => {
            let mut p = 2;
            if varint(m, &mut p).is_none() {
                return;
            }
            p += 4;
            let Some(entity) = varint(m, &mut p) else { return };
            if let Some(name) = find_name(m, p + 2, 1) {
                out.push(Msg::PcName { entity, name });
            }
        }
        OP_SELF_STATS => {
            let mut p = 2;
            if let Some(entity) = varint(m, &mut p) {
                out.push(Msg::SelfStats { entity });
            }
        }
        _ => {}
    }
}

#[derive(Default)]
pub struct Aion2 {
    buffers: HashMap<u32, Vec<u8>>,
    names: HashMap<u64, String>,
    /// Monstres apparus : entité → numéro de modèle.
    npcs: HashMap<u64, u32>,
    me: Option<u64>,
    /// Invocations (pièges, esprits…) → entité propriétaire.
    owner: HashMap<u64, u64>,
    /// Entités déjà vues en train d'attaquer (propriétaires possibles).
    known: std::collections::HashSet<u64>,
    /// Apparitions dont le propriétaire n'est pas encore identifiable.
    pending: Vec<(u64, Vec<u8>)>,
    pub desyncs: u64,
}

/// Pseudo de mon personnage (réglages de l'app) : sert à me reconnaître.
pub static OWN_NAME: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

impl Aion2 {
    fn set_me(&mut self, entity: u64) {
        if self.me != Some(entity) {
            self.me = Some(entity);
            // Des invocations apparues avant qu'on sache qui je suis.
            for (e, rest) in std::mem::take(&mut self.pending) {
                if !self.link_owner(e, &rest) {
                    self.pending.push((e, rest));
                }
            }
        }
    }

    /// Remonte d'une invocation à son propriétaire.
    fn resolve(&self, mut e: u64) -> u64 {
        for _ in 0..4 {
            match self.owner.get(&e) {
                Some(&o) => e = o,
                None => break,
            }
        }
        e
    }

    /// Une invocation porte le nom de son lanceur et, plus loin, son ID en u32 LE
    /// (ex. Piège explosif du Rôdeur). Renvoie vrai si le propriétaire est trouvé.
    fn link_owner(&mut self, entity: u64, rest: &[u8]) -> bool {
        let found = rest.windows(4).find_map(|w| {
            let v = u32::from_le_bytes([w[0], w[1], w[2], w[3]]) as u64;
            (v != entity && v != 0 && (Some(v) == self.me || self.known.contains(&v))).then_some(v)
        });
        if let Some(o) = found {
            self.owner.insert(entity, o);
            self.names.remove(&entity);
        }
        found.is_some()
    }

    fn who(&self, e: u64) -> String {
        if Some(e) == self.me {
            return "Moi".into();
        }
        self.names.get(&e).cloned().unwrap_or_else(|| format!("#{e}"))
    }
}

impl Protocol for Aion2 {
    fn name(&self) -> &'static str {
        "AION 2 (oct. 2026)"
    }

    fn feed(&mut self, ts_us: u64, flow: u32, dir: u8, data: &[u8]) -> Vec<DamageEvent> {
        if dir != crate::capfile::S2C {
            return vec![];
        }
        let buf = self.buffers.entry(flow).or_default();
        buf.extend_from_slice(data);
        let mut msgs = vec![];
        match split(buf) {
            Some((list, used)) => {
                for m in list {
                    decode(m, &mut msgs, 0);
                }
                buf.drain(..used);
            }
            None => {
                // Flux désynchronisé (paquet perdu) : on repart du prochain morceau.
                buf.clear();
                self.desyncs += 1;
            }
        }
        let mut events = vec![];
        for m in msgs {
            match m {
                Msg::PlayerSpawn { entity, name, rest } => {
                    self.names.insert(entity, name);
                    if !self.link_owner(entity, &rest) {
                        self.pending.push((entity, rest));
                        if self.pending.len() > 64 {
                            self.pending.remove(0);
                        }
                    }
                }
                Msg::NpcSpawn { entity, kind, template, rest } => {
                    // Invocation d'un joueur (type 0x1f) : ses dégâts vont au lanceur.
                    if kind == 0x1f {
                        if !self.link_owner(entity, &rest) {
                            self.pending.push((entity, rest));
                            if self.pending.len() > 64 {
                                self.pending.remove(0);
                            }
                        }
                    } else {
                        self.npcs.insert(entity, template);
                    }
                }
                Msg::PcName { entity, name } => {
                    if !self.npcs.contains_key(&entity) && !self.owner.contains_key(&entity) {
                        // Mon pseudo (personnage choisi dans l'app) : c'est moi, même si
                        // l'app a été lancée après la connexion.
                        let own = OWN_NAME.lock().unwrap().clone();
                        if !own.is_empty() && name.eq_ignore_ascii_case(&own) {
                            self.set_me(entity);
                        }
                        self.names.insert(entity, name);
                    }
                }
                Msg::SelfStats { entity } => self.set_me(entity),
                // Dégâts subis (coups d'un monstre, ou sur moi / un joueur) : pas comptés.
                Msg::Action { target, source, skill, crit, damage: Some(amount) }
                    if source != target
                        && amount > 0
                        && !self.npcs.contains_key(&source)
                        && Some(target) != self.me
                        && !self.names.contains_key(&target) =>
                {
                    self.known.insert(source);
                    let src = self.resolve(source);
                    let target_tpl = self.npcs.get(&target).copied().unwrap_or(0);
                    let target_name = match target_tpl {
                        0 => self.names.get(&target).cloned().unwrap_or_else(|| format!("Cible #{target}")),
                        t => crate::monsters::default_name(t),
                    };
                    events.push(DamageEvent {
                        ts_us,
                        source: self.who(src),
                        source_id: src,
                        target: target_name,
                        target_tpl,
                        skill_id: skill,
                        amount,
                        crit,
                    });
                }
                _ => {}
            }
        }
        events
    }
}

/// Rejoue une capture enregistrée à travers le décodeur.
pub fn replay(path: &std::path::Path) -> Result<Vec<DamageEvent>, String> {
    let cap = crate::capfile::Capture::load(path)?;
    let mut p = Aion2::default();
    let mut out = vec![];
    for r in &cap.records {
        let s = &cap.streams[&(r.flow, r.dir)];
        out.extend(p.feed(r.ts_us, r.flow, r.dir, &s[r.stream_off..r.stream_off + r.len]));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_damage_message() {
        // Message réel (capture du 17/10/2026) : 25873 ← 10005, 2418 dégâts.
        let m = [
            0x04, 0x38, 0x91, 0xca, 0x01, 0x06, 0x00, 0x95, 0x4e, 0x58, 0xe4, 0xc7, 0x00, 0xc4, 0x02, 0x00, 0x00,
            0x01, 0x8b, 0x03, 0x15, 0x4e, 0x01, 0x00, 0x00, 0x00, 0xee, 0x64, 0xf2, 0x12, 0x01, 0x00,
        ];
        assert_eq!(
            parse_action(&m),
            Some(Msg::Action { target: 25873, source: 10005, skill: 13100120, crit: false, damage: Some(2418) })
        );
    }

    /// Capture réelle si présente sur ce PC : tout doit se décoder sans désynchro.
    #[test]
    fn replays_real_capture() {
        let Some(app) = std::env::var_os("APPDATA") else { return };
        let path = std::path::Path::new(&app).join("aion2-companion/captures/2026-10-17_03-11-04.a2cap");
        if !path.exists() {
            return;
        }
        let ev = replay(&path).unwrap();
        let sum = |id: u64| ev.iter().filter(|e| e.source_id == id).map(|e| e.amount).sum::<u64>();
        assert_eq!(sum(10005), 354_259);
        // 151 570 en direct + 4 914 du Piège explosif (entité « Samael » à moi).
        assert_eq!(sum(5817), 151_570 + 4_914);
        assert_eq!(sum(46943), 0);
        assert!(ev.iter().any(|e| e.source == "Moi" && e.source_id == 5817));
        // Le meter renomme aussi les coups d'avant l'identification.
        let mut m = crate::meter::Meter::default();
        for e in ev {
            m.push(e);
        }
        let all: Vec<_> = m.history.iter().chain(m.current.iter()).flat_map(|c| c.events.iter()).collect();
        assert!(all.iter().all(|e| e.source_id != 5817 || e.source == "Moi"));
    }

    /// Sauvegarde « 5 min » du 18/10/2026 : monstres nommés, coups des monstres ignorés.
    #[test]
    fn names_monsters_in_real_dump() {
        let Some(app) = std::env::var_os("APPDATA") else { return };
        let path = std::path::Path::new(&app).join("aion2-companion/captures/2026-10-18_03-11-03_5min.a2cap");
        if !path.exists() {
            return;
        }
        let ev = replay(&path).unwrap();
        let mut targets: Vec<&str> = ev.iter().map(|e| e.target.as_str()).collect();
        targets.sort();
        targets.dedup();
        println!("cibles : {targets:?}");
        assert!(targets.iter().any(|t| *t == "Papis terni" || *t == "Kailin" || *t == "Jeune Kailin"), "{targets:?}");
        assert!(ev.iter().all(|e| !e.source.starts_with("Cible")));
        // Pseudos des autres joueurs (messages 4536 / 048d).
        let name = |id: u64| ev.iter().rev().find(|e| e.source_id == id).map(|e| e.source.clone());
        assert_eq!(name(213).as_deref(), Some("Lipstickdva"));
        assert_eq!(name(2238).as_deref(), Some("Schwanetta"));
    }

    #[test]
    fn frames_and_lz4() {
        // Deux messages : longueur 0x0e (11 octets au total) puis 0x08 (5 octets).
        let s = [0x0e, 0x00, 0x36, 1, 2, 3, 4, 5, 6, 7, 8, 0x08, 0x3b, 0x38, 0, 0, 0x07];
        let (m, used) = split(&s).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(used, 16);
        // LZ4 : 4 littéraux "abcd" puis copie de 6 octets à distance 4.
        assert_eq!(lz4_block(&[0x42, b'a', b'b', b'c', b'd', 4, 0], 10).unwrap(), b"abcdabcdab");
    }
}
