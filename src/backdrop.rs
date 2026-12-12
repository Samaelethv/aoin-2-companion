//! Fond translucide de l'overlay.
//!
//! Une seule fenêtre Windows ne peut pas avoir un fond à 50 % et un texte à
//! 100 % (la carte graphique refuse l'alpha OpenGL, et la transparence
//! « layered » s'applique à toute la fenêtre). On empile donc deux fenêtres :
//! ce fond, une simple fenêtre Win32 semi-transparente et traversée par les
//! clics, placée juste SOUS l'overlay, dont le fond noir pur est invisible.

use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, CreateSolidBrush, SetWindowRgn};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, RegisterClassW, SetLayeredWindowAttributes,
    SetWindowPos, ShowWindow, LWA_ALPHA, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

pub struct Backdrop {
    hwnd: HWND,
    size: (i32, i32),
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

impl Backdrop {
    pub fn new() -> Option<Self> {
        let class = wide("A2CompanionBackdrop");
        unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(DefWindowProcW),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                // COLORREF = 0x00BBGGRR : gris-bleu très sombre (surtout pas noir pur).
                hbrBackground: CreateSolidBrush(0x0018_1412),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc); // échoue sans gravité si déjà enregistrée
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            (!hwnd.is_null()).then_some(Self { hwnd, size: (0, 0) })
        }
    }

    /// Se cale exactement sous la fenêtre `over`, avec l'opacité donnée (0–255).
    pub fn follow(&mut self, over: HWND, alpha: u8) {
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(over, &mut r) == 0 {
                return;
            }
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if (w, h) != self.size {
                // Coins arrondis comme le panneau de l'overlay.
                SetWindowRgn(self.hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, 16, 16), 1);
                self.size = (w, h);
            }
            SetLayeredWindowAttributes(self.hwnd, 0, alpha, LWA_ALPHA);
            // Insérée « après » l'overlay = juste en dessous dans l'ordre d'affichage.
            SetWindowPos(self.hwnd, over, r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }

    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}
