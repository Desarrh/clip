//! Thread de veille : une fenêtre cachée (jamais affichée) qui reçoit
//! - WM_CLIPBOARDUPDATE (AddClipboardFormatListener, sans sondage),
//! - les raccourcis globaux (RegisterHotKey),
//! - l'icône de la zone de notification et son menu,
//! - le changement d'app au premier plan (SetWinEventHook) : Alt+V est relâché quand l'app au premier
//!   plan est dans la liste « laisser Alt+V », pour ne jamais lui voler son raccourci.

use crate::clip;
use socle::tr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::AddClipboardFormatListener;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub enum Event {
    Copied(clip::Copied),
    ShowHistory,
    Capture,
    Capture3s,
    /// fenêtre rapide : l'ouvrir (ou la fermer), une touche pour elle, un clic ou une appli ailleurs
    Rapide,
    Frappe(crate::clavier::Frappe),
    RapideFermer,
    /// touches déjà prises par une autre appli : la fenêtre rapide doit prendre le focus
    RapideFocus,
    /// coller l'élément suivant de la file
    CollerSuivant,
    /// « File de collage » dans le menu de l'icône
    File,
    Quit,
    TogglePause,
    /// « Cacher aux partages d'écran » dans le menu de l'icône (visible même à travers un partage)
    ToggleCache,
    /// « Mettre à jour » dans le menu de l'icône
    Update,
    /// le presse-papiers est resté tenu par une autre appli : une copie manque
    NonLue,
    /// raccourci refusé par Windows (déjà pris) : message pour l'utilisateur
    Warn(String),
}

pub struct Config {
    pub history: String,
    pub fallback: String,
    pub capture: String,
    pub rapide: String,
    pub file: String,
    /// exe pour lesquels Alt+V (le raccourci d'historique) est laissé à l'app
    pub passthrough: Vec<String>,
}

type Sink = Box<dyn Fn(Event) + Send>;
static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static CONFIG: Mutex<Option<Config>> = Mutex::new(None);
/// fenêtre de veille (pour PostMessage depuis l'interface)
pub static HWND_WATCH: AtomicIsize = AtomicIsize::new(0);

const WM_TRAY: u32 = WM_APP + 1;
/// wParam = numéro de séquence du presse-papiers à effacer dans 30 s
pub const WM_CLEAR_LATER: u32 = WM_APP + 2;
/// la langue a changé : réécrire l'infobulle de l'icône
pub const WM_LANG: u32 = WM_APP + 3;
/// wParam = 1 : raccourcis suspendus (saisie d'un raccourci dans les réglages) ; 0 : repris
/// selon la config
const WM_RACCOURCIS: u32 = WM_APP + 4;
static SUSPENDU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const HK_HISTORY: i32 = 1;
const HK_CAPTURE: i32 = 2;
const HK_RAPIDE: i32 = 3;
const HK_FILE: i32 = 4;
/// wParam = 1 : la fenêtre rapide vient de s'ouvrir, réserver la frappe ; 0 : la rendre
const WM_RAPIDE: u32 = WM_APP + 5;
/// bulle de l'icône : le texte attend dans `BULLE`
const WM_BULLE: u32 = WM_APP + 6;
const TIMER_CLIC: usize = 8;
const TIMER_RENDRE: usize = 9;
const TIMER_RELIRE: usize = 10;
/// copie dont le presse-papiers est tenu par une autre appli : d'où elle vient, essais restants
static A_RELIRE: Mutex<Option<(clip::Origine, u32)>> = Mutex::new(None);
static BULLE: Mutex<Option<String>> = Mutex::new(None);
/// fenêtre rapide ouverte (0 : fermée)
static RAPIDE: AtomicIsize = AtomicIsize::new(0);
/// historique en pause (coche du menu et infobulle de l'icône)
static PAUSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const TIMER_CLEAR: usize = 7;
static CLEAR_SEQ: AtomicIsize = AtomicIsize::new(0);
/// version à installer (`v0.12.0`), pour l'entrée « Mettre à jour » du menu de l'icône
static MAJ: Mutex<Option<String>> = Mutex::new(None);
/// Clip est caché aux partages d'écran (coche du menu de l'icône)
pub static CACHE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static HISTORY_ON: AtomicIsize = AtomicIsize::new(0);

/// Dit au menu de l'icône quelle version attend (aucune : `None`).
pub fn version_maj(v: Option<String>) {
    *MAJ.lock().unwrap_or_else(|e| e.into_inner()) = v;
}

fn send(e: Event) {
    if let Ok(s) = SINK.lock() {
        if let Some(f) = s.as_ref() {
            f(e);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// « Ctrl+Maj+S », « Alt+V », « Win+F2 » → (modificateurs, touche virtuelle)
pub fn parse_hotkey(s: &str) -> Option<(u32, u32)> {
    let mut m = MOD_NOREPEAT;
    let mut key = None;
    for p in s.split('+').map(|p| p.trim().to_lowercase()) {
        match p.as_str() {
            "ctrl" | "control" => m |= MOD_CONTROL,
            "alt" => m |= MOD_ALT,
            "maj" | "shift" => m |= MOD_SHIFT,
            "win" => m |= MOD_WIN,
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => key = Some(k.to_ascii_uppercase().as_bytes()[0] as u32),
            k if k.starts_with('f') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => key = Some(VK_F1 as u32 + k[1..].parse::<u32>().ok()? - 1),
            "espace" | "space" => key = Some(VK_SPACE as u32),
            "impr" | "printscreen" => key = Some(VK_SNAPSHOT as u32),
            _ => return None,
        }
    }
    Some((m, key?))
}

fn register(hwnd: HWND, id: i32, s: &str) -> bool {
    parse_hotkey(s).is_some_and(|(m, k)| unsafe { RegisterHotKey(hwnd, id, m, k) } != 0)
}

/// (Ré)enregistre les raccourcis selon la config et l'app au premier plan.
fn apply_hotkeys(hwnd: HWND, warn: bool) {
    if SUSPENDU.load(Ordering::Relaxed) {
        return;
    }
    let Ok(c) = CONFIG.lock() else { return };
    let Some(c) = c.as_ref() else { return };
    let fg = clip::exe_of_window(unsafe { GetForegroundWindow() });
    let leave = !fg.is_empty() && c.passthrough.iter().any(|p| p.eq_ignore_ascii_case(&fg));
    unsafe { UnregisterHotKey(hwnd, HK_HISTORY) };
    HISTORY_ON.store(0, Ordering::Relaxed);
    if !leave {
        if register(hwnd, HK_HISTORY, &c.history) {
            HISTORY_ON.store(1, Ordering::Relaxed);
        } else if register(hwnd, HK_HISTORY, &c.fallback) {
            if warn {
                send(Event::Warn(tr!("{a} déjà pris : historique sur {b}", a = socle::i18n::keys(&c.history), b = socle::i18n::keys(&c.fallback))));
            }
            HISTORY_ON.store(1, Ordering::Relaxed);
        } else if warn {
            send(Event::Warn(tr!("{a} et {b} déjà pris", a = socle::i18n::keys(&c.history), b = socle::i18n::keys(&c.fallback))));
        }
    }
    if warn {
        for (id, s, actif) in [(HK_RAPIDE, &c.rapide, true), (HK_FILE, &c.file, FILE.load(Ordering::Relaxed))] {
            unsafe { UnregisterHotKey(hwnd, id) };
            if actif && !s.is_empty() && !register(hwnd, id, s) {
                send(Event::Warn(tr!("{a} déjà pris", a = socle::i18n::keys(s))));
            }
        }
        unsafe { UnregisterHotKey(hwnd, HK_CAPTURE) };
        if !register(hwnd, HK_CAPTURE, &c.capture) {
            send(Event::Warn(tr!("{a} déjà pris", a = socle::i18n::keys(&c.capture))));
        }
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, fg: HWND, _: i32, _: i32, _: u32, _: u32) {
    crate::coller::noter(fg);
    let h = HWND_WATCH.load(Ordering::Relaxed) as HWND;
    let r = RAPIDE.load(Ordering::Relaxed);
    if r != 0 && fg as isize != r {
        send(Event::RapideFermer);
    }
    let has_pass = CONFIG.lock().ok().is_some_and(|c| c.as_ref().is_some_and(|c| !c.passthrough.is_empty()));
    if has_pass {
        apply_hotkeys(h, false);
    }
}

fn tray(hwnd: HWND, op: NOTIFY_ICON_MESSAGE) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        // icône n° 1 de l'exe à la petite taille de la zone de notification (16, 20 ou 24 px selon
        // l'échelle, chaque taille est dessinée dans l'ico)
        let t = GetSystemMetrics(SM_CXSMICON);
        nid.hIcon = LoadImageW(GetModuleHandleW(std::ptr::null()), 1 as _, IMAGE_ICON, t, t, LR_SHARED) as HICON;
        if nid.hIcon.is_null() {
            nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        }
        let tip = wide(if PAUSE.load(Ordering::Relaxed) { tr!("Clip (pause)") } else { "Clip" });
        nid.szTip[..tip.len().min(127)].copy_from_slice(&tip[..tip.len().min(127)]);
        Shell_NotifyIconW(op, &nid);
    }
}

fn menu(hwnd: HWND) {
    unsafe {
        let m = CreatePopupMenu();
        let (hist, cap) = CONFIG.lock().ok().and_then(|c| c.as_ref().map(|c| (c.history.clone(), c.capture.clone()))).unwrap_or_default();
        AppendMenuW(m, MF_STRING, 1, wide(&format!("{}\t{}", tr!("Historique"), socle::i18n::keys(&hist))).as_ptr());
        AppendMenuW(m, MF_STRING, 2, wide(&format!("{}\t{}", tr!("Capture"), socle::i18n::keys(&cap))).as_ptr());
        AppendMenuW(m, MF_STRING, 8, wide(tr!("Capture dans 3 s")).as_ptr());
        AppendMenuW(m, if FILE.load(Ordering::Relaxed) { MF_STRING | MF_CHECKED } else { MF_STRING }, 7, wide(tr!("File de collage")).as_ptr());
        AppendMenuW(m, if PAUSE.load(Ordering::Relaxed) { MF_STRING | MF_CHECKED } else { MF_STRING }, 3, wide(tr!("Pause")).as_ptr());
        AppendMenuW(m, if CACHE.load(Ordering::Relaxed) { MF_STRING | MF_CHECKED } else { MF_STRING }, 6, wide(tr!("Cacher aux partages d'écran")).as_ptr());
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        if let Some(v) = MAJ.lock().ok().and_then(|v| v.clone()) {
            AppendMenuW(m, MF_STRING, 5, wide(&tr!("Mettre à jour ({v})", v = v)).as_ptr());
        }
        AppendMenuW(m, MF_STRING, 4, wide(tr!("Quitter Clip")).as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd); // nécessaire pour que le menu se ferme au clic à côté
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, std::ptr::null());
        DestroyMenu(m);
        match cmd {
            1 => send(Event::ShowHistory),
            2 => send(Event::Capture),
            3 => send(Event::TogglePause),
            4 => send(Event::Quit),
            5 => send(Event::Update),
            6 => send(Event::ToggleCache),
            7 => send(Event::File),
            8 => send(Event::Capture3s),
            _ => {}
        }
    }
}

/// fenêtres à nous dont les copies sont ignorées (l'interface y ajoute la sienne)
pub static OWN: Mutex<Vec<isize>> = Mutex::new(Vec::new());

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    static TASKBAR: AtomicIsize = AtomicIsize::new(0);
    match msg {
        WM_CLIPBOARDUPDATE => {
            let own: Vec<HWND> = OWN.lock().map(|v| v.iter().map(|&h| h as HWND).collect()).unwrap_or_default();
            unsafe { KillTimer(hwnd, TIMER_RELIRE) };
            *A_RELIRE.lock().unwrap_or_else(|e| e.into_inner()) = clip::origine(&own).map(|o| (o, RELECTURES));
            relire(hwnd);
            0
        }
        WM_TIMER if wp == TIMER_RELIRE => {
            unsafe { KillTimer(hwnd, TIMER_RELIRE) };
            relire(hwnd);
            0
        }
        WM_HOTKEY => {
            match wp as i32 {
                HK_HISTORY => send(Event::ShowHistory),
                HK_CAPTURE => send(Event::Capture),
                HK_RAPIDE => send(Event::Rapide),
                HK_FILE => send(Event::CollerSuivant),
                id if id >= crate::clavier::BASE => {
                    if let Some(f) = crate::clavier::traduire(id) {
                        send(Event::Frappe(f));
                    }
                }
                _ => {}
            }
            0
        }
        WM_TRAY => {
            match (lp as u32) & 0xffff {
                WM_LBUTTONUP => send(Event::ShowHistory),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                _ => {}
            }
            0
        }
        WM_CLEAR_LATER => {
            CLEAR_SEQ.store(wp as isize, Ordering::Relaxed);
            unsafe { SetTimer(hwnd, TIMER_CLEAR, 30_000, None) };
            0
        }
        WM_TIMER if wp == TIMER_CLEAR => {
            unsafe { KillTimer(hwnd, TIMER_CLEAR) };
            clip::clear_if(hwnd, CLEAR_SEQ.swap(0, Ordering::Relaxed) as u32);
            0
        }
        WM_RAPIDE => {
            unsafe {
                KillTimer(hwnd, TIMER_CLIC);
                KillTimer(hwnd, TIMER_RENDRE);
            }
            if wp == 0 {
                rendre_frappe(hwnd);
            } else if crate::clavier::reserver(hwnd) {
                clic_ailleurs(); // oublie les clics d'avant l'ouverture
                unsafe { SetTimer(hwnd, TIMER_CLIC, 30, None) };
            } else {
                send(Event::RapideFocus);
            }
            0
        }
        // un clic dans l'appli en cours ne change pas la fenêtre au premier plan : sans cette
        // vérification, la frappe continuerait d'aller à la fenêtre rapide
        WM_TIMER if wp == TIMER_CLIC => {
            if clic_ailleurs() {
                send(Event::RapideFermer);
            }
            0
        }
        WM_TIMER if wp == TIMER_RENDRE => {
            unsafe { KillTimer(hwnd, TIMER_RENDRE) };
            rendre_frappe(hwnd);
            0
        }
        WM_BULLE => {
            if let Some(m) = BULLE.lock().ok().and_then(|mut b| b.take()) {
                unsafe {
                    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                    (nid.cbSize, nid.hWnd, nid.uID, nid.uFlags) = (size_of::<NOTIFYICONDATAW>() as u32, hwnd, 1, NIF_INFO);
                    let t = wide(&m);
                    let n = t.len().min(nid.szInfo.len() - 1);
                    nid.szInfo[..n].copy_from_slice(&t[..n]);
                    nid.szInfoTitle[..5].copy_from_slice(&wide("Clip"));
                    nid.dwInfoFlags = NIIF_NONE | NIIF_NOSOUND;
                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }
            0
        }
        WM_LANG => {
            tray(hwnd, NIM_MODIFY);
            0
        }
        WM_RACCOURCIS => {
            SUSPENDU.store(wp == 1, Ordering::Relaxed);
            unsafe {
                UnregisterHotKey(hwnd, HK_HISTORY);
                UnregisterHotKey(hwnd, HK_CAPTURE);
                UnregisterHotKey(hwnd, HK_RAPIDE);
                UnregisterHotKey(hwnd, HK_FILE);
            }
            HISTORY_ON.store(0, Ordering::Relaxed);
            apply_hotkeys(hwnd, true);
            0
        }
        _ => {
            // l'Explorateur a redémarré : remettre l'icône
            if msg != 0 && msg as isize == TASKBAR.load(Ordering::Relaxed) {
                tray(hwnd, NIM_ADD);
            }
            if msg == WM_CREATE {
                TASKBAR.store(unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) } as isize, Ordering::Relaxed);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
    }
}

/// Essais (un toutes les 250 ms) tant qu'une autre appli tient le presse-papiers.
const RELECTURES: u32 = 20;

/// Lit la copie en attente, ou réessaie plus tard si le presse-papiers est tenu par une autre appli.
fn relire(hwnd: HWND) {
    let Some((o, reste)) = A_RELIRE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    match clip::read(hwnd) {
        Ok(Some(data)) => {
            let empreinte = if let clip::Data::Image { rgba, w, h } = &data { crate::store::hash_image(rgba, *w, *h) } else { 0 };
            send(Event::Copied(clip::Copied { data, src: o.src, title: o.title, empreinte }))
        }
        Ok(None) => {}
        Err(clip::Occupe) if reste == 0 => send(Event::NonLue),
        Err(clip::Occupe) => {
            *A_RELIRE.lock().unwrap_or_else(|e| e.into_inner()) = Some((o, reste - 1));
            unsafe { SetTimer(hwnd, TIMER_RELIRE, 250, None) };
        }
    }
}

/// Rend la frappe aux applis, mais pas tant qu'Entrée ou Échap est tenue : sa répétition arriverait
/// dans l'appli (un message envoyé, une boîte fermée).
fn rendre_frappe(hwnd: HWND) {
    if crate::coller::touches_enfoncees() {
        unsafe { SetTimer(hwnd, TIMER_RENDRE, 10, None) };
    } else {
        crate::clavier::rendre(hwnd);
    }
}

/// Un bouton de la souris a-t-il été pressé hors de la fenêtre rapide depuis la dernière visite ?
fn clic_ailleurs() -> bool {
    let presse = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().fold(false, |a, b| a | (unsafe { GetAsyncKeyState(b as i32) } != 0));
    let mut p = POINT { x: 0, y: 0 };
    presse && unsafe { GetCursorPos(&mut p) != 0 && GetAncestor(WindowFromPoint(p), GA_ROOT) as isize != RAPIDE.load(Ordering::Relaxed) }
}

/// Fenêtre rapide ouverte (son handle) ou fermée (0) : la frappe lui est réservée ou est rendue.
pub fn rapide(hwnd: isize) {
    if RAPIDE.swap(hwnd, Ordering::Relaxed) != hwnd {
        post(WM_RAPIDE, (hwnd != 0) as usize);
    }
}

/// L'historique passe en pause ou reprend : l'infobulle de l'icône le dit.
pub fn en_pause(oui: bool) {
    PAUSE.store(oui, Ordering::Relaxed);
    post(WM_LANG, 0);
}

/// La file de collage s'ouvre ou se ferme : son raccourci est pris ou rendu.
pub fn file_ouverte(oui: bool) {
    FILE.store(oui, Ordering::Relaxed);
    post(WM_RACCOURCIS, SUSPENDU.load(Ordering::Relaxed) as usize);
}

/// Message près de l'horloge, quand aucune fenêtre de Clip n'est là pour le dire.
pub fn bulle(m: String) {
    *BULLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(m);
    post(WM_BULLE, 0);
}

/// Démarre le thread de veille. `sink` reçoit les événements (depuis ce thread).
pub fn start(cfg: Config, sink: Sink) {
    *SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink);
    *CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
    std::thread::Builder::new()
        .name("veille".into())
        .spawn(|| unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let class = wide("MemoireVeille");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            // fenêtre de premier niveau jamais affichée (une fenêtre « message-only » ne reçoit pas TaskbarCreated)
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), wide("Clip").as_ptr(), WS_POPUP, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
            if hwnd.is_null() {
                send(Event::Warn(tr!("Presse-papiers non surveillé").into()));
                return;
            }
            HWND_WATCH.store(hwnd as isize, Ordering::Relaxed);
            if let Ok(mut o) = OWN.lock() {
                o.push(hwnd as isize);
            }
            AddClipboardFormatListener(hwnd);
            apply_hotkeys(hwnd, true);
            tray(hwnd, NIM_ADD);
            PostMessageW(hwnd, WM_BULLE, 0, 0); // une erreur d'avant l'icône attend peut-être
            crate::coller::noter(GetForegroundWindow());
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, std::ptr::null_mut(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            tray(hwnd, NIM_DELETE);
        })
        .ok();
}

/// Nouveaux raccourcis (réglages) : repris tout de suite.
pub fn reconfigurer(cfg: Config) {
    *CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
    post(WM_RACCOURCIS, SUSPENDU.load(Ordering::Relaxed) as usize);
}

/// Suspend les raccourcis globaux (pendant la saisie d'un raccourci) ou les reprend.
pub fn suspendre(oui: bool) {
    post(WM_RACCOURCIS, oui as usize);
}

pub fn post(msg: u32, wp: usize) {
    let h = HWND_WATCH.load(Ordering::Relaxed);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, msg, wp, 0) };
    }
}

/// Efface tout de suite un secret copié qui attendait ses 30 s (sauf si autre chose l'a remplacé).
fn effacer_secret() {
    let s = CLEAR_SEQ.swap(0, Ordering::Relaxed);
    if s != 0 {
        clip::clear_if(std::ptr::null_mut(), s as u32);
    }
}

/// À la fermeture : un secret qui attendait ses 30 s est effacé, l'icône retirée tout de suite.
pub fn stop() {
    let h = HWND_WATCH.load(Ordering::Relaxed);
    if h != 0 {
        effacer_secret();
        tray(h as HWND, NIM_DELETE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn raccourcis() {
        assert_eq!(parse_hotkey("Alt+V"), Some((MOD_NOREPEAT | MOD_ALT, b'V' as u32)));
        assert_eq!(parse_hotkey("Ctrl+Maj+S"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, b'S' as u32)));
        assert_eq!(parse_hotkey("Win+F2").map(|x| x.1), Some(VK_F2 as u32));
        assert_eq!(parse_hotkey("Ctrl+"), None);
        assert_eq!(parse_hotkey("Hyper+V"), None);
    }
}

#[cfg(test)]
mod tests_station {
    use super::*;
    use windows_sys::Win32::System::DataExchange::*;
    use windows_sys::Win32::System::StationsAndDesktops::*;

    /// D3, D24, D25 dans une station de fenêtres à part : le presse-papiers de l'utilisateur n'est ni lu
    /// ni touché. À lancer seul : `cargo test station_isolee -- --exact --ignored`.
    #[test]
    #[ignore]
    fn station_isolee() {
        unsafe {
            let vrai = GetClipboardSequenceNumber();
            let origine = GetProcessWindowStation();
            let nom = || {
                let mut nom = [0u16; 64];
                assert!(GetUserObjectInformationW(GetProcessWindowStation(), UOI_NAME, nom.as_mut_ptr() as _, 128, std::ptr::null_mut()) != 0);
                String::from_utf16_lossy(&nom).trim_end_matches('\0').to_string()
            };
            let avant = nom();
            let st = CreateWindowStationW(std::ptr::null(), 0, 0x37F, std::ptr::null());
            assert!(!st.is_null() && SetProcessWindowStation(st) != 0);
            let bureau = CreateDesktopW(wide("essai").as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1FF, std::ptr::null());
            assert!(!bureau.is_null() && SetThreadDesktop(bureau) != 0);
            // chaque station a son presse-papiers ; WinSta0 est celle de l'utilisateur
            let ici = nom();
            assert!(!ici.is_empty() && !ici.eq_ignore_ascii_case("WinSta0"), "station non isolée : arrêt");
            let fenetre = || CreateWindowExW(0, wide("STATIC").as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            let (moi, autre) = (fenetre(), fenetre());
            assert!(!moi.is_null() && !autre.is_null());

            static VUES: Mutex<Vec<String>> = Mutex::new(Vec::new());
            *SINK.lock().unwrap() = Some(Box::new(|e| {
                VUES.lock().unwrap().push(match e {
                    Event::Copied(clip::Copied { data: clip::Data::Text(t), .. }) => t,
                    Event::NonLue => "non lue".into(),
                    _ => "?".into(),
                })
            }));
            clip::poser_essai(autre, "copié ailleurs");
            assert!(matches!(clip::lire_essai(moi), Some(clip::Data::Text(t)) if t == "copié ailleurs"), "D3 : Ctrl+V");

            // D24 : le presse-papiers est tenu, puis rendu : la copie arrive quand même
            let attente = |n| *A_RELIRE.lock().unwrap() = Some((clip::Origine { src: "x.exe".into(), title: String::new() }, n));
            assert!(OpenClipboard(autre) != 0);
            attente(RELECTURES);
            relire(moi);
            assert!(VUES.lock().unwrap().is_empty() && A_RELIRE.lock().unwrap().is_some());
            CloseClipboard();
            relire(moi);
            assert_eq!(std::mem::take(&mut *VUES.lock().unwrap()), ["copié ailleurs"]);
            assert!(OpenClipboard(autre) != 0);
            attente(0);
            relire(moi);
            CloseClipboard();
            assert_eq!(std::mem::take(&mut *VUES.lock().unwrap()), ["non lue"], "dit après cinq secondes");

            // D25 : quitter avant 30 s efface le secret, mais pas ce qui l'a remplacé
            clip::poser_essai(autre, "secret");
            CLEAR_SEQ.store(clip::seq() as isize, Ordering::Relaxed);
            effacer_secret();
            assert_eq!(CountClipboardFormats(), 0);
            clip::poser_essai(autre, "secret");
            CLEAR_SEQ.store(clip::seq() as isize, Ordering::Relaxed);
            clip::poser_essai(autre, "autre chose");
            effacer_secret();
            assert!(CountClipboardFormats() > 0);

            *SINK.lock().unwrap() = None;
            SetProcessWindowStation(origine);
            assert!(avant == ici || GetClipboardSequenceNumber() == vrai, "le vrai presse-papiers n'a pas bougé");
        }
    }
}
