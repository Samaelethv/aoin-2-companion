//! Capture passive : Npcap lit les paquets, on ne garde que les connexions TCP
//! du processus du jeu, on réassemble chaque flux et on l'écrit dans un .a2cap.
//! Rien n'est jamais envoyé au jeu ni à ses serveurs.

use crate::capfile::{self, Marker, C2S, S2C};
use crate::netconn::{self, ConnKey};
use crate::npcap::{Next, Npcap};
use crate::protocol::{DamageEvent, Protocol};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

#[derive(Default, Clone)]
pub struct Stats {
    pub packets_seen: u64,
    pub packets_game: u64,
    pub bytes_s2c: u64,
    pub bytes_c2s: u64,
    pub flows: u32,
    pub gaps: u64,
    pub game_procs: Vec<String>,
    pub devices: Vec<String>,
    pub errors: Vec<String>,
}

pub struct Session {
    /// Fichier .a2cap, seulement si l'enregistrement est activé.
    pub path: Option<PathBuf>,
    pub stats: Arc<Mutex<Stats>>,
    pub markers: Arc<Mutex<Vec<Marker>>>,
    pub events: Receiver<DamageEvent>,
    /// Demande de sauvegarde des dernières minutes (tampon en mémoire).
    dump_request: Arc<AtomicBool>,
    pub last_dump: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    stop: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

struct Segment {
    ts_us: u64,
    key: ConnKey,
    dir: u8,
    seq: u32,
    syn: bool,
    payload: Vec<u8>,
}

pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

impl Session {
    pub fn start(np: Arc<Npcap>, process_pattern: String, marker_key: i32, protocol: Box<dyn Protocol>, record: bool) -> Result<Session, String> {
        let devices = np.devices()?;
        let devices: Vec<_> = devices
            .into_iter()
            .filter(|d| !d.name.to_lowercase().contains("loopback"))
            .collect();
        if devices.is_empty() {
            return Err("aucune carte réseau visible par Npcap".into());
        }
        // Sans enregistrement, rien n'est écrit sur le disque : on décode seulement.
        let (path, mut writer) = if record {
            let path = crate::storage::captures_dir()
                .join(format!("{}.a2cap", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
            let w = capfile::Writer::create(&path).map_err(|e| e.to_string())?;
            (Some(path), Some(w))
        } else {
            (None, None)
        };

        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(Mutex::new(Stats {
            devices: devices.iter().map(|d| if d.description.is_empty() { d.name.clone() } else { d.description.clone() }).collect(),
            ..Default::default()
        }));
        let markers = Arc::new(Mutex::new(Vec::<Marker>::new()));
        let dump_request = Arc::new(AtomicBool::new(false));
        let last_dump: Arc<Mutex<Option<Result<PathBuf, String>>>> = Arc::default();
        let conns: Arc<RwLock<HashSet<ConnKey>>> = Arc::default();
        let (seg_tx, seg_rx) = mpsc::channel::<Segment>();
        let (ev_tx, ev_rx) = mpsc::channel::<DamageEvent>();
        let mut threads = vec![];

        // 1. Rafraîchit la liste des connexions du jeu chaque seconde.
        {
            let (stop, conns, stats) = (stop.clone(), conns.clone(), stats.clone());
            threads.push(std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let (names, set) = netconn::game_conns(&process_pattern);
                    *conns.write().unwrap() = set;
                    stats.lock().unwrap().game_procs = names;
                    std::thread::sleep(Duration::from_secs(1));
                }
            }));
        }

        // 2. Un thread de capture par carte réseau.
        for d in devices {
            let (stop, conns, stats, tx, np) = (stop.clone(), conns.clone(), stats.clone(), seg_tx.clone(), np.clone());
            threads.push(std::thread::spawn(move || {
                let mut h = match np.open(&d.name, "tcp") {
                    Ok(h) => h,
                    Err(e) => {
                        stats.lock().unwrap().errors.push(format!("{} : {e}", d.description));
                        return;
                    }
                };
                let link = h.datalink;
                while !stop.load(Ordering::Relaxed) {
                    match h.next() {
                        Next::Packet { ts_us, data } => {
                            let seg = parse_packet(link, ts_us, data, &conns.read().unwrap());
                            let mut s = stats.lock().unwrap();
                            s.packets_seen += 1;
                            if let Some(seg) = seg {
                                s.packets_game += 1;
                                drop(s);
                                let _ = tx.send(seg);
                            }
                        }
                        Next::Timeout => {}
                        Next::Error(e) => {
                            stats.lock().unwrap().errors.push(format!("{} : {e}", d.description));
                            return;
                        }
                    }
                }
            }));
        }
        drop(seg_tx);

        // 3. Réassemblage TCP, écriture du fichier, décodage en direct.
        {
            let (stop, stats, mut protocol) = (stop.clone(), stats.clone(), protocol);
            let (dump_request, last_dump) = (dump_request.clone(), last_dump.clone());
            threads.push(std::thread::spawn(move || {
                let mut flow_ids: HashMap<ConnKey, u32> = HashMap::new();
                let mut streams: HashMap<(u32, u8), Reassembler> = HashMap::new();
                let mut ring: std::collections::VecDeque<(u64, u32, u8, Vec<u8>)> = Default::default();
                let mut last_flush = now_us();
                loop {
                    if dump_request.swap(false, Ordering::Relaxed) {
                        *last_dump.lock().unwrap() = Some(dump_ring(&ring, &flow_ids));
                    }
                    let seg = match seg_rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(s) => s,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            continue;
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    let n = flow_ids.len() as u32;
                    let id = *flow_ids.entry(seg.key).or_insert_with(|| {
                        if let Some(w) = writer.as_mut() {
                            let _ = w.flow(n, &seg.key);
                        }
                        stats.lock().unwrap().flows = n + 1;
                        n
                    });
                    let r = streams.entry((id, seg.dir)).or_default();
                    for chunk in r.push(seg.seq, seg.syn, seg.payload) {
                        {
                            let mut s = stats.lock().unwrap();
                            if seg.dir == S2C { s.bytes_s2c += chunk.len() as u64 } else { s.bytes_c2s += chunk.len() as u64 }
                        }
                        if let Some(w) = writer.as_mut() {
                            let _ = w.data(seg.ts_us, id, seg.dir, &chunk);
                        }
                        // Le serveur → client suffit pour l'analyse (le reste est chiffré).
                        if seg.dir == S2C {
                            ring.push_back((seg.ts_us, id, seg.dir, chunk.clone()));
                            while ring.front().is_some_and(|f| seg.ts_us.saturating_sub(f.0) > RING_US) {
                                ring.pop_front();
                            }
                        }
                        for ev in protocol.feed(seg.ts_us, id, seg.dir, &chunk) {
                            let _ = ev_tx.send(ev);
                        }
                    }
                    stats.lock().unwrap().gaps = streams.values().map(|r| r.gaps).sum();
                    if seg.ts_us.saturating_sub(last_flush) > 2_000_000 {
                        if let Some(w) = writer.as_mut() {
                            let _ = w.flush();
                        }
                        last_flush = seg.ts_us;
                    }
                }
                if let Some(w) = writer.as_mut() {
                    let _ = w.flush();
                }
            }));
        }

        // 4. Touche de repère, lue même quand le jeu est au premier plan.
        {
            let (stop, markers) = (stop.clone(), markers.clone());
            threads.push(std::thread::spawn(move || {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
                let mut was_down = false;
                while !stop.load(Ordering::Relaxed) {
                    let down = unsafe { GetAsyncKeyState(marker_key) } as u16 & 0x8000 != 0;
                    if down && !was_down {
                        let mut m = markers.lock().unwrap();
                        let id = m.len() as u32 + 1;
                        m.push(Marker { id, ts_us: now_us(), ..Default::default() });
                    }
                    was_down = down;
                    std::thread::sleep(Duration::from_millis(15));
                }
            }));
        }

        Ok(Session { path, stats, markers, events: ev_rx, dump_request, last_dump, stop, threads })
    }

    /// Écrit les 5 dernières minutes de trafic dans un .a2cap (résultat dans `last_dump`).
    pub fn request_dump(&self) {
        *self.last_dump.lock().unwrap() = None;
        self.dump_request.store(true, Ordering::Relaxed);
    }

    pub fn add_marker(&self, note: &str) {
        let mut m = self.markers.lock().unwrap();
        let id = m.len() as u32 + 1;
        m.push(Marker { id, ts_us: now_us(), note: note.into(), ..Default::default() });
    }

    pub fn stop(self) -> Option<PathBuf> {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads {
            let _ = t.join();
        }
        if let Some(p) = &self.path {
            let _ = capfile::save_markers(p, &self.markers.lock().unwrap());
        }
        self.path
    }
}

/// Durée gardée en mémoire pour « Sauver les 5 dernières minutes ».
const RING_US: u64 = 5 * 60 * 1_000_000;

fn dump_ring(ring: &std::collections::VecDeque<(u64, u32, u8, Vec<u8>)>, flows: &HashMap<ConnKey, u32>) -> Result<PathBuf, String> {
    if ring.is_empty() {
        return Err("rien en mémoire : le jeu n'a encore rien envoyé".into());
    }
    let path = crate::storage::captures_dir().join(format!("{}_5min.a2cap", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
    let mut w = capfile::Writer::create(&path).map_err(|e| e.to_string())?;
    for (k, id) in flows {
        w.flow(*id, k).map_err(|e| e.to_string())?;
    }
    for (ts, id, dir, data) in ring {
        w.data(*ts, *id, *dir, data).map_err(|e| e.to_string())?;
    }
    w.flush().map_err(|e| e.to_string())?;
    Ok(path)
}

fn parse_packet(link: i32, ts_us: u64, d: &[u8], conns: &HashSet<ConnKey>) -> Option<Segment> {
    // Trouve le début de l'en-tête IPv4 selon le type de lien.
    let ip = match link {
        1 => {
            let mut off = 14;
            let mut et = u16::from_be_bytes([*d.get(12)?, *d.get(13)?]);
            while et == 0x8100 || et == 0x88a8 {
                et = u16::from_be_bytes([*d.get(off + 2)?, *d.get(off + 3)?]);
                off += 4;
            }
            if et != 0x0800 {
                return None;
            }
            d.get(off..)?
        }
        12 | 101 | 228 => d,
        _ => return None,
    };
    if ip.len() < 20 || ip[0] >> 4 != 4 || ip[9] != 6 {
        return None;
    }
    let ihl = (ip[0] & 0x0f) as usize * 4;
    let total = (u16::from_be_bytes([ip[2], ip[3]]) as usize).min(ip.len());
    let src: [u8; 4] = ip[12..16].try_into().ok()?;
    let dst: [u8; 4] = ip[16..20].try_into().ok()?;
    let tcp = ip.get(ihl..total)?;
    if tcp.len() < 20 {
        return None;
    }
    let sport = u16::from_be_bytes([tcp[0], tcp[1]]);
    let dport = u16::from_be_bytes([tcp[2], tcp[3]]);
    let seq = u32::from_be_bytes(tcp[4..8].try_into().ok()?);
    let doff = (tcp[12] >> 4) as usize * 4;
    let syn = tcp[13] & 0x02 != 0;
    let payload = tcp.get(doff..)?.to_vec();

    let s2c: ConnKey = (dst, dport, src, sport);
    let c2s: ConnKey = (src, sport, dst, dport);
    let (key, dir) = if conns.contains(&s2c) {
        (s2c, S2C)
    } else if conns.contains(&c2s) {
        (c2s, C2S)
    } else {
        return None;
    };
    if payload.is_empty() && !syn {
        return None;
    }
    Some(Segment { ts_us, key, dir, seq, syn, payload })
}

/// Remet les segments TCP dans l'ordre (retransmissions, désordre, doublons).
#[derive(Default)]
struct Reassembler {
    next: Option<u32>,
    pending: HashMap<u32, Vec<u8>>,
    gaps: u64,
}

impl Reassembler {
    fn push(&mut self, seq: u32, syn: bool, data: Vec<u8>) -> Vec<Vec<u8>> {
        if syn {
            self.next = Some(seq.wrapping_add(1));
            self.pending.clear();
            return vec![];
        }
        let next = *self.next.get_or_insert(seq);
        let mut out = vec![];
        let d = seq.wrapping_sub(next) as i32;
        if d == 0 {
            self.next = Some(next.wrapping_add(data.len() as u32));
            out.push(data);
        } else if d < 0 {
            let skip = (-d) as usize;
            if skip < data.len() {
                self.next = Some(next.wrapping_add((data.len() - skip) as u32));
                out.push(data[skip..].to_vec());
            }
        } else if self.pending.len() < 1024 {
            self.pending.insert(seq, data);
        } else {
            // Trou jamais comblé (paquet perdu par la capture) : on saute.
            self.gaps += 1;
            self.pending.clear();
            self.next = Some(seq.wrapping_add(data.len() as u32));
            out.push(data);
        }
        while let Some(n) = self.next {
            match self.pending.remove(&n) {
                Some(p) => {
                    self.next = Some(n.wrapping_add(p.len() as u32));
                    out.push(p);
                }
                None => break,
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Reassembler;

    #[test]
    fn reorders_and_dedups() {
        let mut r = Reassembler::default();
        assert!(r.push(1000, true, vec![]).is_empty()); // SYN → prochain = 1001
        assert_eq!(r.push(1001, false, b"abc".to_vec()), vec![b"abc".to_vec()]);
        assert!(r.push(1007, false, b"ghi".to_vec()).is_empty()); // en avance : attend
        assert_eq!(r.push(1004, false, b"def".to_vec()), vec![b"def".to_vec(), b"ghi".to_vec()]);
        assert!(r.push(1001, false, b"abc".to_vec()).is_empty()); // retransmission
        assert_eq!(r.push(1008, false, b"hijk".to_vec()), vec![b"jk".to_vec()]); // recouvrement
        // Passage du numéro de séquence par 0.
        let mut r = Reassembler::default();
        r.push(u32::MAX - 1, false, b"xy".to_vec());
        assert_eq!(r.push(0, false, b"z".to_vec()), vec![b"z".to_vec()]);
    }
}
