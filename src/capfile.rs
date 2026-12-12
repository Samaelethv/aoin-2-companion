//! Format des captures (.a2cap) : flux TCP déjà réassemblés, par connexion et sens.
//!
//! En-tête `A2CAP\x01`, puis des enregistrements :
//!   1 = Flux    : id u32, ip locale [4], port u16, ip distante [4], port u16
//!   2 = Données : ts_us u64, flux u32, sens u8, longueur u32, octets
//! Les repères (touche F8) sont à côté, dans `<capture>.markers.json`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8; 6] = b"A2CAP\x01";

/// 0 = serveur → client, 1 = client → serveur
pub const S2C: u8 = 0;
pub const C2S: u8 = 1;

pub fn dir_label(d: u8) -> &'static str {
    if d == S2C { "S→C" } else { "C→S" }
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Marker {
    pub id: u32,
    pub ts_us: u64,
    /// Ce que tu as vu à l'écran (ex : dégâts affichés), saisi après coup.
    pub value: String,
    pub note: String,
}

pub fn markers_path(cap: &Path) -> PathBuf {
    cap.with_extension("markers.json")
}

pub fn save_markers(cap: &Path, m: &[Marker]) -> std::io::Result<()> {
    std::fs::write(markers_path(cap), serde_json::to_string_pretty(m).map_err(std::io::Error::other)?)
}

pub fn load_markers(cap: &Path) -> Vec<Marker> {
    std::fs::read_to_string(markers_path(cap))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub struct Writer {
    w: std::io::BufWriter<std::fs::File>,
}

impl Writer {
    pub fn create(path: &Path) -> std::io::Result<Self> {
        let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
        w.write_all(MAGIC)?;
        Ok(Self { w })
    }
    pub fn flow(&mut self, id: u32, k: &crate::netconn::ConnKey) -> std::io::Result<()> {
        self.w.write_all(&[1])?;
        self.w.write_all(&id.to_le_bytes())?;
        self.w.write_all(&k.0)?;
        self.w.write_all(&k.1.to_le_bytes())?;
        self.w.write_all(&k.2)?;
        self.w.write_all(&k.3.to_le_bytes())
    }
    pub fn data(&mut self, ts_us: u64, flow: u32, dir: u8, data: &[u8]) -> std::io::Result<()> {
        self.w.write_all(&[2])?;
        self.w.write_all(&ts_us.to_le_bytes())?;
        self.w.write_all(&flow.to_le_bytes())?;
        self.w.write_all(&[dir])?;
        self.w.write_all(&(data.len() as u32).to_le_bytes())?;
        self.w.write_all(data)
    }
    pub fn flush(&mut self) -> std::io::Result<()> {
        self.w.flush()
    }
}

#[derive(Clone, Debug)]
pub struct Record {
    pub ts_us: u64,
    pub flow: u32,
    pub dir: u8,
    /// Position du début de ce morceau dans le flux (flow, dir) concaténé.
    pub stream_off: usize,
    pub len: usize,
}

#[derive(Default)]
pub struct Capture {
    pub flows: HashMap<u32, crate::netconn::ConnKey>,
    pub records: Vec<Record>,
    /// Flux concaténés par (flux, sens).
    pub streams: HashMap<(u32, u8), Vec<u8>>,
    /// (position dans le flux, horodatage) de chaque morceau, trié.
    index: HashMap<(u32, u8), Vec<(usize, u64)>>,
}

impl Capture {
    pub fn load(path: &Path) -> Result<Capture, String> {
        let mut buf = vec![];
        std::fs::File::open(path)
            .and_then(|mut f| f.read_to_end(&mut buf))
            .map_err(|e| e.to_string())?;
        if buf.len() < 6 || &buf[..6] != MAGIC {
            return Err("pas un fichier .a2cap".into());
        }
        let mut c = Capture::default();
        let mut i = 6;
        fn rd(b: &[u8], i: usize, n: usize) -> Result<&[u8], String> {
            b.get(i..i + n).ok_or_else(|| "fichier tronqué".to_string())
        }
        while i < buf.len() {
            match buf[i] {
                1 => {
                    let r = rd(&buf, i + 1, 16)?;
                    let id = u32::from_le_bytes(r[0..4].try_into().unwrap());
                    let key = (
                        r[4..8].try_into().unwrap(),
                        u16::from_le_bytes([r[8], r[9]]),
                        r[10..14].try_into().unwrap(),
                        u16::from_le_bytes([r[14], r[15]]),
                    );
                    c.flows.insert(id, key);
                    i += 17;
                }
                2 => {
                    let r = rd(&buf, i + 1, 17)?;
                    let ts_us = u64::from_le_bytes(r[0..8].try_into().unwrap());
                    let flow = u32::from_le_bytes(r[8..12].try_into().unwrap());
                    let dir = r[12];
                    let len = u32::from_le_bytes(r[13..17].try_into().unwrap()) as usize;
                    // Une capture coupée net (crash) : on garde ce qui est complet.
                    let Ok(data) = rd(&buf, i + 18, len) else { break };
                    let s = c.streams.entry((flow, dir)).or_default();
                    c.index.entry((flow, dir)).or_default().push((s.len(), ts_us));
                    c.records.push(Record { ts_us, flow, dir, stream_off: s.len(), len });
                    s.extend_from_slice(data);
                    i += 18 + len;
                }
                _ => break,
            }
        }
        Ok(c)
    }

    /// Horodatage de l'octet `off` du flux (flow, dir).
    pub fn ts_at(&self, flow: u32, dir: u8, off: usize) -> u64 {
        let Some(idx) = self.index.get(&(flow, dir)) else { return 0 };
        match idx.partition_point(|&(o, _)| o <= off) {
            0 => 0,
            n => idx[n - 1].1,
        }
    }

    pub fn duration_s(&self) -> f64 {
        match (self.records.first(), self.records.last()) {
            (Some(a), Some(b)) => (b.ts_us - a.ts_us) as f64 / 1e6,
            _ => 0.0,
        }
    }
}
