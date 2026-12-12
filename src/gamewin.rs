//! Fenêtre du jeu et souris, en pixels physiques de l'écran.

use std::collections::HashSet;
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

/// Processus dont le nom contient `pattern` (le jeu).
pub fn game_pids(pattern: &str) -> HashSet<u32> {
    let pat = pattern.to_lowercase();
    if pat.is_empty() {
        return HashSet::new();
    }
    crate::netconn::process_names().into_iter().filter(|(_, n)| n.to_lowercase().contains(&pat)).map(|(p, _)| p).collect()
}

/// Processus de la fenêtre au premier plan.
pub fn foreground_pid() -> u32 {
    let mut pid = 0u32;
    unsafe {
        let h = GetForegroundWindow();
        if !h.is_null() {
            GetWindowThreadProcessId(h, &mut pid);
        }
    }
    pid
}

struct Search {
    pids: HashSet<u32>,
    best: Option<(i64, [i32; 4])>,
}

unsafe extern "system" fn visit(h: HWND, l: LPARAM) -> BOOL {
    let s = &mut *(l as *mut Search);
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if !s.pids.contains(&pid) || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
        return 1;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetClientRect(h, &mut r) == 0 {
        return 1;
    }
    let mut p = POINT { x: 0, y: 0 };
    ClientToScreen(h, &mut p);
    let (w, hgt) = (r.right - r.left, r.bottom - r.top);
    let area = w as i64 * hgt as i64;
    // La plus grande fenêtre du processus = la fenêtre de jeu (pas les popups).
    if area > 200 * 200 && s.best.map_or(true, |(a, _)| area > a) {
        s.best = Some((area, [p.x, p.y, w, hgt]));
    }
    1
}

/// Zone de dessin du jeu [x, y, largeur, hauteur] : processus dont le nom contient `pattern`.
pub fn game_client_rect(pattern: &str) -> Option<[i32; 4]> {
    let pids = game_pids(pattern);
    if pids.is_empty() {
        return None;
    }
    let mut s = Search { pids, best: None };
    unsafe {
        EnumWindows(Some(visit), &mut s as *mut Search as LPARAM);
    }
    s.best.map(|(_, r)| r)
}

/// Position de la souris à l'écran (pixels physiques).
pub fn cursor() -> [i32; 2] {
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut p);
    }
    [p.x, p.y]
}

/// Copie d'une zone de l'écran (sans les fenêtres « layered » : nos overlays
/// n'y apparaissent pas).
pub struct Shot {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}

impl Shot {
    /// Capture en mémoire (tests) : pixels BGRA ligne par ligne.
    #[cfg(test)]
    pub fn from_bgra(w: i32, h: i32, data: Vec<u8>) -> Shot {
        Shot { w, h, data }
    }

    /// Couleur [R, G, B] au pixel (x, y) de la zone.
    pub fn rgb(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = ((y * self.w + x) * 4) as usize;
        Some([self.data[i + 2], self.data[i + 1], self.data[i]])
    }

    /// Valeur max des canaux R, G, B au pixel (x, y) de la zone.
    pub fn level(&self, x: i32, y: i32) -> Option<u8> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let i = ((y * self.w + x) * 4) as usize;
        Some(self.data[i].max(self.data[i + 1]).max(self.data[i + 2]))
    }
}

pub fn grab(x: i32, y: i32, w: i32, h: i32) -> Option<Shot> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
    };
    if w <= 0 || h <= 0 || w > 8000 || h > 8000 {
        return None;
    }
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        // Sans CAPTUREBLT : les fenêtres « layered » (nos overlays) sont ignorées.
        let ok = BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY) != 0;
        SelectObject(mem, old);
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h; // de haut en bas
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut data = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, data.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS);
        DeleteObject(bmp);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        (ok && lines == h).then_some(Shot { w, h, data })
    }
}
