//! Trouve le processus du jeu et ses connexions TCP (table IP Helper de Windows),
//! pour ne capturer QUE le trafic d'AION 2.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_ALL};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

/// (ip locale, port local, ip distante, port distant)
pub type ConnKey = ([u8; 4], u16, [u8; 4], u16);

#[derive(Clone, Debug)]
pub struct ProcConns {
    pub pid: u32,
    pub name: String,
    pub conns: Vec<ConnKey>,
}

#[repr(C)]
struct Row {
    state: u32,
    local_addr: u32,
    local_port: u32,
    remote_addr: u32,
    remote_port: u32,
    pid: u32,
}

fn tcp_rows() -> Vec<Row> {
    unsafe {
        let mut size = 0u32;
        GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0);
        if size == 0 {
            return vec![];
        }
        let mut buf = vec![0u32; (size as usize).div_ceil(4) + 16];
        size = (buf.len() * 4) as u32;
        if GetExtendedTcpTable(buf.as_mut_ptr() as *mut c_void, &mut size, 0, 2, TCP_TABLE_OWNER_PID_ALL, 0) != 0 {
            return vec![];
        }
        let n = buf[0] as usize;
        let rows = buf.as_ptr().add(1) as *const Row;
        (0..n).map(|i| std::ptr::read_unaligned(rows.add(i))).collect()
    }
}

pub fn process_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.insert(e.th32ProcessID, String::from_utf16_lossy(&e.szExeFile[..len]));
                if Process32NextW(snap, &mut e) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// Tous les processus ayant des connexions TCP établies vers l'extérieur.
pub fn snapshot() -> Vec<ProcConns> {
    let names = process_names();
    let mut by_pid: HashMap<u32, Vec<ConnKey>> = HashMap::new();
    for r in tcp_rows() {
        let remote = r.remote_addr.to_ne_bytes();
        // 5 = ESTABLISHED ; on ignore l'écoute et le loopback.
        if r.state != 5 || remote == [0; 4] || remote[0] == 127 {
            continue;
        }
        let port = |p: u32| u16::from_be((p & 0xffff) as u16);
        by_pid.entry(r.pid).or_default().push((
            r.local_addr.to_ne_bytes(),
            port(r.local_port),
            remote,
            port(r.remote_port),
        ));
    }
    let mut v: Vec<ProcConns> = by_pid
        .into_iter()
        .map(|(pid, conns)| ProcConns { pid, name: names.get(&pid).cloned().unwrap_or_else(|| format!("pid {pid}")), conns })
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

/// Connexions des processus dont le nom contient `pattern` (insensible à la casse).
pub fn game_conns(pattern: &str) -> (Vec<String>, HashSet<ConnKey>) {
    let pat = pattern.to_lowercase();
    let mut names = vec![];
    let mut set = HashSet::new();
    for p in snapshot() {
        if !pat.is_empty() && p.name.to_lowercase().contains(&pat) {
            names.push(format!("{} (pid {})", p.name, p.pid));
            set.extend(p.conns);
        }
    }
    (names, set)
}
