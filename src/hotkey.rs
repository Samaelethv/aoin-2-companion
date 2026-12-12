//! Touche globale qui affiche/cache l'app par-dessus le jeu.
//!
//! Le jeu lit son clavier en « raw input » sans raccourcis globaux
//! (RegisterHotKey ne reçoit rien quand il a le focus) : on lit donc l'état de
//! la touche toutes les 30 ms, puis on force le premier plan en s'attachant au
//! fil de la fenêtre active (sinon Windows refuse SetForegroundWindow).

use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, SetWindowPos,
    ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
};

pub const TITLE: &str = "AION 2 Companion";

pub const KEYS: [(&str, u32); 7] =
    [("Début", 0x24), ("Fin", 0x23), ("Inser", 0x2D), ("F6", 0x75), ("F7", 0x76), ("F12", 0x7B), ("²", 0xDE)];

/// Touche surveillée (code virtuel ; 0 = aucune).
static VK: AtomicU32 = AtomicU32::new(0);

/// Choisit la touche ; le fil de surveillance démarre au premier appel.
pub fn start(name: &str) -> bool {
    let Some(vk) = KEYS.iter().find(|k| k.0 == name).map(|k| k.1) else { return false };
    if VK.swap(vk, Ordering::SeqCst) == 0 {
        std::thread::spawn(|| {
            let mut down = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(30));
                let vk = VK.load(Ordering::Relaxed);
                let now = vk != 0 && unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0;
                if now && !down {
                    toggle();
                }
                down = now;
            }
        });
    }
    true
}

/// Affiche l'app au premier plan par-dessus le jeu, ou la renvoie dans la barre
/// des tâches si elle y est déjà (le jeu reprend alors la main).
fn toggle() {
    let wide: Vec<u16> = TITLE.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = FindWindowW(std::ptr::null(), wide.as_ptr());
        if h.is_null() {
            return;
        }
        let fg = GetForegroundWindow();
        if fg == h && IsIconic(h) == 0 {
            SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            ShowWindow(h, SW_MINIMIZE);
            return;
        }
        ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        // Windows n'autorise le premier plan qu'au fil qui a reçu la dernière
        // entrée : on s'attache le temps de l'appel au fil de la fenêtre active.
        let me = GetCurrentThreadId();
        let other = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        if other != 0 && other != me {
            AttachThreadInput(me, other, 1);
        }
        BringWindowToTop(h);
        SetForegroundWindow(h);
        if other != 0 && other != me {
            AttachThreadInput(me, other, 0);
        }
    }
}

/// La fenêtre principale de l'app est-elle au premier plan ?
pub fn main_in_front() -> bool {
    let wide: Vec<u16> = TITLE.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = FindWindowW(std::ptr::null(), wide.as_ptr());
        !h.is_null() && GetForegroundWindow() == h
    }
}
