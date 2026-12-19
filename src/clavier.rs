//! Frappe vers la fenêtre rapide sans lui donner le focus. Pas de crochet clavier (`WH_KEYBOARD_LL`) :
//! chaque touche utile est réservée par `RegisterHotKey` tant que la fenêtre est ouverte, puis rendue.
//! Windows avale alors la touche et la poste à la veille, quelle que soit l'appli au premier plan.

use egui::Key;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Premier identifiant des touches réservées (les raccourcis globaux ont les leurs, plus petits).
pub const BASE: i32 = 1000;

#[derive(Debug, PartialEq, Clone)]
pub enum Frappe {
    Texte(String),
    Touche(Key),
    /// Alt+1…9
    Rang(usize),
}

const FONCTION: [(u16, Key); 12] = [(VK_RETURN, Key::Enter), (VK_ESCAPE, Key::Escape), (VK_UP, Key::ArrowUp), (VK_DOWN, Key::ArrowDown), (VK_LEFT, Key::ArrowLeft), (VK_RIGHT, Key::ArrowRight), (VK_BACK, Key::Backspace), (VK_DELETE, Key::Delete), (VK_HOME, Key::Home), (VK_END, Key::End), (VK_PRIOR, Key::PageUp), (VK_NEXT, Key::PageDown)];

/// Touches réservées : (modificateurs, touche virtuelle). L'ordre donne l'identifiant.
fn liste() -> Vec<(u32, u16)> {
    let lettres = (b'A'..=b'Z').chain(b'0'..=b'9').map(u16::from);
    let signes = [VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_8, VK_OEM_102, VK_OEM_PLUS, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD];
    let mut v: Vec<(u32, u16)> = lettres.chain(signes).flat_map(|k| [(0, k), (MOD_SHIFT, k), (MOD_CONTROL | MOD_ALT, k)]).collect();
    v.extend([(0, VK_SPACE), (MOD_SHIFT, VK_SPACE)]);
    v.extend((VK_NUMPAD0..=VK_DIVIDE).map(|k| (0, k)));
    v.extend(FONCTION.iter().map(|f| (0, f.0)));
    v.extend((b'1'..=b'9').map(|k| (MOD_ALT, k as u16)));
    v
}

/// Réserve les touches pour `hwnd` (son fil les reçoit). Faux si une touche indispensable est déjà
/// prise par une autre appli : rien n'est gardé, la fenêtre doit prendre le focus.
pub fn reserver(hwnd: HWND) -> bool {
    let mut ok = true;
    for (i, (m, k)) in liste().into_iter().enumerate() {
        let pris = unsafe { RegisterHotKey(hwnd, BASE + i as i32, m, k as u32) } != 0;
        // les combinaisons AltGr peuvent manquer (raccourci d'une autre appli), pas la frappe simple
        ok &= pris || m != 0;
    }
    if !ok {
        rendre(hwnd);
    }
    ok
}

pub fn rendre(hwnd: HWND) {
    for i in 0..liste().len() as i32 {
        unsafe { UnregisterHotKey(hwnd, BASE + i) };
    }
}

/// Touche réservée reçue (`WM_HOTKEY`) : ce qu'elle écrit avec la disposition de l'appli au premier plan.
pub fn traduire(id: i32) -> Option<Frappe> {
    let (m, k) = *liste().get((id - BASE) as usize)?;
    let disposition = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut())) };
    let majuscules = unsafe { GetKeyState(VK_CAPITAL as i32) } & 1 != 0;
    traduire_avec(m, k, disposition, majuscules)
}

fn traduire_avec(m: u32, k: u16, disposition: HKL, majuscules: bool) -> Option<Frappe> {
    if m == MOD_ALT {
        return Some(Frappe::Rang((k - b'1' as u16) as usize));
    }
    if let Some(f) = FONCTION.iter().find(|f| f.0 == k) {
        return Some(Frappe::Touche(f.1));
    }
    let mut etat = [0u8; 256];
    if m & MOD_SHIFT != 0 {
        etat[VK_SHIFT as usize] = 0x80;
    }
    if m & MOD_CONTROL != 0 {
        (etat[VK_CONTROL as usize], etat[VK_MENU as usize]) = (0x80, 0x80);
    }
    etat[VK_CAPITAL as usize] = majuscules as u8;
    let mut buf = [0u16; 8];
    // une touche morte (^, ¨) rend -1 et s'ajoute à la lettre suivante : Windows la garde pour ce fil
    let n = unsafe { ToUnicodeEx(k as u32, MapVirtualKeyExW(k as u32, MAPVK_VK_TO_VSC, disposition), etat.as_ptr(), buf.as_mut_ptr(), buf.len() as i32, 0, disposition) };
    let t = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    (n > 0 && !t.chars().any(char::is_control)).then_some(Frappe::Texte(t))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Traduction sans réserver ni simuler aucune touche. Les accents ne sont vérifiés que si la
    /// disposition française est déjà installée (jamais ajoutée ici).
    #[test]
    fn frappe_traduite() {
        let d = unsafe { GetKeyboardLayout(0) };
        assert_eq!(traduire_avec(0, b'A' as u16, d, false), Some(Frappe::Texte("a".into())));
        assert_eq!(traduire_avec(MOD_SHIFT, b'A' as u16, d, false), Some(Frappe::Texte("A".into())));
        assert_eq!(traduire_avec(0, VK_RETURN, d, false), Some(Frappe::Touche(Key::Enter)));
        assert_eq!(traduire_avec(MOD_ALT, b'3' as u16, d, false), Some(Frappe::Rang(2)));
        let l = liste();
        let uniques: std::collections::HashSet<_> = l.iter().collect();
        assert_eq!(uniques.len(), l.len(), "touche réservée deux fois");
        let mut dispo = [std::ptr::null_mut(); 16];
        let n = unsafe { GetKeyboardLayoutList(16, dispo.as_mut_ptr()) };
        let Some(fr) = dispo[..n as usize].iter().copied().find(|h| (*h as usize >> 16) & 0xffff == 0x040c) else {
            eprintln!("pas de clavier français installé : accents non vérifiés");
            return;
        };
        assert_eq!(traduire_avec(0, b'2' as u16, fr, false), Some(Frappe::Texte("é".into())));
        assert_eq!(traduire_avec(MOD_SHIFT, b'2' as u16, fr, false), Some(Frappe::Texte("2".into())));
        assert_eq!(traduire_avec(MOD_CONTROL | MOD_ALT, b'0' as u16, fr, false), Some(Frappe::Texte("@".into())));
        assert_eq!(traduire_avec(0, VK_OEM_6, fr, false), None, "accent circonflexe : touche morte");
        assert_eq!(traduire_avec(0, b'E' as u16, fr, false), Some(Frappe::Texte("ê".into())));
        eprintln!("accents français vérifiés");
    }
}
