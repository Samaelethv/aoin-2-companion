//! Liaison dynamique à Npcap (wpcap.dll), chargée à l'exécution :
//! pas besoin du SDK pour compiler, et l'app démarre même sans Npcap
//! (le suivi de build reste utilisable).

use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::sync::Arc;

#[repr(C)]
struct PcapIf {
    next: *mut PcapIf,
    name: *mut c_char,
    description: *mut c_char,
    addresses: *mut c_void,
    flags: c_uint,
}

#[repr(C)]
struct Timeval {
    tv_sec: i32,
    tv_usec: i32,
}

#[repr(C)]
struct PktHdr {
    ts: Timeval,
    caplen: u32,
    len: u32,
}

#[repr(C)]
struct BpfProgram {
    bf_len: c_uint,
    bf_insns: *mut c_void,
}

type FindAllDevs = unsafe extern "C" fn(*mut *mut PcapIf, *mut c_char) -> c_int;
type FreeAllDevs = unsafe extern "C" fn(*mut PcapIf);
type OpenLive = unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, *mut c_char) -> *mut c_void;
type NextEx = unsafe extern "C" fn(*mut c_void, *mut *mut PktHdr, *mut *const u8) -> c_int;
type Datalink = unsafe extern "C" fn(*mut c_void) -> c_int;
type Close = unsafe extern "C" fn(*mut c_void);
type GetErr = unsafe extern "C" fn(*mut c_void) -> *mut c_char;
type Compile = unsafe extern "C" fn(*mut c_void, *mut BpfProgram, *const c_char, c_int, u32) -> c_int;
type SetFilter = unsafe extern "C" fn(*mut c_void, *mut BpfProgram) -> c_int;
type FreeCode = unsafe extern "C" fn(*mut BpfProgram);

pub struct Npcap {
    _lib: libloading::Library,
    findalldevs: FindAllDevs,
    freealldevs: FreeAllDevs,
    open_live: OpenLive,
    next_ex: NextEx,
    datalink: Datalink,
    close: Close,
    geterr: GetErr,
    compile: Compile,
    setfilter: SetFilter,
    freecode: FreeCode,
}

#[derive(Clone, Debug)]
pub struct Device {
    pub name: String,
    pub description: String,
}

pub struct Handle {
    np: Arc<Npcap>,
    p: *mut c_void,
    pub datalink: i32,
}

// Un handle pcap n'est utilisé que par le thread qui le possède.
unsafe impl Send for Handle {}

pub enum Next<'a> {
    Packet { ts_us: u64, data: &'a [u8] },
    Timeout,
    Error(String),
}

impl Npcap {
    pub fn load() -> Result<Arc<Npcap>, String> {
        let sysdir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let path = format!(r"{sysdir}\System32\Npcap\wpcap.dll");
        // LOAD_WITH_ALTERED_SEARCH_PATH : Packet.dll est résolu à côté de wpcap.dll.
        let lib: libloading::Library = unsafe {
            libloading::os::windows::Library::load_with_flags(&path, 0x0000_0008)
                .map_err(|e| format!("Npcap introuvable ({path}) : {e}. Installe-le depuis npcap.com."))?
                .into()
        };
        unsafe {
            macro_rules! sym {
                ($n:literal) => {
                    *lib.get($n).map_err(|e| format!("symbole Npcap manquant : {e}"))?
                };
            }
            Ok(Arc::new(Npcap {
                findalldevs: sym!(b"pcap_findalldevs\0"),
                freealldevs: sym!(b"pcap_freealldevs\0"),
                open_live: sym!(b"pcap_open_live\0"),
                next_ex: sym!(b"pcap_next_ex\0"),
                datalink: sym!(b"pcap_datalink\0"),
                close: sym!(b"pcap_close\0"),
                geterr: sym!(b"pcap_geterr\0"),
                compile: sym!(b"pcap_compile\0"),
                setfilter: sym!(b"pcap_setfilter\0"),
                freecode: sym!(b"pcap_freecode\0"),
                _lib: lib,
            }))
        }
    }

    pub fn devices(&self) -> Result<Vec<Device>, String> {
        let mut errbuf = [0 as c_char; 256];
        let mut head: *mut PcapIf = std::ptr::null_mut();
        unsafe {
            if (self.findalldevs)(&mut head, errbuf.as_mut_ptr()) != 0 {
                return Err(CStr::from_ptr(errbuf.as_ptr()).to_string_lossy().into_owned());
            }
            let mut out = vec![];
            let mut cur = head;
            while !cur.is_null() {
                let d = &*cur;
                let s = |p: *mut c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
                out.push(Device { name: s(d.name), description: s(d.description) });
                cur = d.next;
            }
            (self.freealldevs)(head);
            Ok(out)
        }
    }

    pub fn open(self: &Arc<Self>, device: &str, filter: &str) -> Result<Handle, String> {
        let mut errbuf = [0 as c_char; 256];
        let dev = CString::new(device).map_err(|e| e.to_string())?;
        unsafe {
            // snaplen 65535, pas de mode promiscuité, timeout 200 ms.
            let p = (self.open_live)(dev.as_ptr(), 65535, 0, 200, errbuf.as_mut_ptr());
            if p.is_null() {
                return Err(CStr::from_ptr(errbuf.as_ptr()).to_string_lossy().into_owned());
            }
            let h = Handle { np: self.clone(), p, datalink: (self.datalink)(p) };
            let f = CString::new(filter).map_err(|e| e.to_string())?;
            let mut prog = BpfProgram { bf_len: 0, bf_insns: std::ptr::null_mut() };
            if (self.compile)(p, &mut prog, f.as_ptr(), 1, 0xffff_ffff) == 0 {
                (self.setfilter)(p, &mut prog);
                (self.freecode)(&mut prog);
            }
            Ok(h)
        }
    }
}

impl Handle {
    pub fn next(&mut self) -> Next<'_> {
        let mut hdr: *mut PktHdr = std::ptr::null_mut();
        let mut data: *const u8 = std::ptr::null();
        unsafe {
            match (self.np.next_ex)(self.p, &mut hdr, &mut data) {
                1 => {
                    let h = &*hdr;
                    let ts_us = h.ts.tv_sec as u32 as u64 * 1_000_000 + h.ts.tv_usec as u32 as u64;
                    Next::Packet { ts_us, data: std::slice::from_raw_parts(data, h.caplen as usize) }
                }
                0 => Next::Timeout,
                _ => Next::Error(CStr::from_ptr((self.np.geterr)(self.p)).to_string_lossy().into_owned()),
            }
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.np.close)(self.p) }
    }
}
