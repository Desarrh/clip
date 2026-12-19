//! Coller directement dans la fenêtre d'où l'on vient : la veille note la dernière fenêtre au premier
//! plan qui n'est pas à nous ; on lui rend la main puis on envoie Ctrl+V. Jamais en mode test.

use socle::tr;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Dernière fenêtre au premier plan qui n'est ni à nous, ni la barre des tâches ou le menu Démarrer.
static CIBLE: AtomicIsize = AtomicIsize::new(0);

fn pid_de(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}

/// Fenêtres de Windows qui passent devant sans être « l'app où l'on travaille ».
fn classe_ignoree(c: &str) -> bool {
    matches!(c, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland" | "XamlExplorerHostIslandWindow" | "MultitaskingViewFrame" | "ForegroundStaging" | "Windows.UI.Core.CoreWindow" | "TaskListThumbnailWnd")
}

/// Appelé par la veille à chaque changement de fenêtre au premier plan.
pub fn noter(h: HWND) {
    if h.is_null() || pid_de(h) == unsafe { GetCurrentProcessId() } {
        return;
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
    if !classe_ignoree(&String::from_utf16_lossy(&buf[..n.max(0) as usize])) {
        CIBLE.store(h as isize, Ordering::Relaxed);
    }
}

pub fn derniere() -> isize {
    CIBLE.load(Ordering::Relaxed)
}

/// Niveau d'intégrité d'un processus ; `None` si Windows refuse de le dire (appli protégée).
fn niveau(pid: u32) -> Option<u32> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return None;
        }
        let mut t = std::ptr::null_mut();
        let ouvert = OpenProcessToken(p, TOKEN_QUERY, &mut t) != 0;
        CloseHandle(p);
        if !ouvert {
            return None;
        }
        let mut buf = [0u64; 16]; // aligné ; un label de niveau tient en moins de 40 octets
        let mut n = 0;
        let ok = GetTokenInformation(t, TokenIntegrityLevel, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut n) != 0;
        CloseHandle(t);
        if !ok {
            return None;
        }
        let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let nb = *GetSidSubAuthorityCount(sid);
        (nb > 0).then(|| *GetSidSubAuthority(sid, nb as u32 - 1))
    }
}

/// Windows jette les touches envoyées à une appli plus privilégiée, sans prévenir : on vérifie avant.
fn accessible(pid: u32) -> bool {
    matches!((niveau(pid), niveau(unsafe { GetCurrentProcessId() })), (Some(lui), Some(nous)) if lui <= nous)
}

/// Fenêtre où coller, ou la raison du refus.
pub fn cible() -> Result<isize, String> {
    verifier(CIBLE.load(Ordering::Relaxed))
}

fn verifier(c: isize) -> Result<isize, String> {
    let h = c as HWND;
    if c == 0 || unsafe { IsWindow(h) == 0 || IsWindowVisible(h) == 0 || IsIconic(h) != 0 } {
        return Err(tr!("Copié, mais pas collé : la fenêtre d'avant n'est plus là").into());
    }
    if !accessible(pid_de(h)) {
        return Err(tr!("Copié, mais pas collé : cette appli tourne en administrateur. Faites Ctrl+V dedans.").into());
    }
    Ok(c)
}

/// Touches du geste (Entrée, Alt+1…9) et modificateurs encore enfoncés ?
pub fn touches_enfoncees() -> bool {
    let bas = |k: u16| unsafe { GetAsyncKeyState(k as i32) } < 0;
    [VK_ESCAPE, VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN, VK_RETURN].into_iter().any(bas) || bas(VK_V) || (b'1'..=b'9').any(|k| bas(k as u16)) || (VK_NUMPAD1..=VK_NUMPAD9).any(bas)
}

fn attendre(ms: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while !f() {
        if t.elapsed() >= Duration::from_millis(ms) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    true
}

/// Rend la main à `cible` et y envoie Ctrl+V, sur un fil à part ; `fin` reçoit le résultat.
/// `repos` : délai avant `fin`, pour que l'appli ait lu le presse-papiers avant qu'on le change (file).
pub fn lancer(cible: isize, repos: Duration, fin: impl FnOnce(Result<(), String>) + Send + 'static) {
    std::thread::spawn(move || {
        let r = coller(cible);
        std::thread::sleep(repos);
        fin(r)
    });
}

fn coller(cible: isize) -> Result<(), String> {
    let h = cible as HWND;
    // sinon la répétition d'Entrée, ou un Alt encore tenu, arriverait dans l'autre appli
    if !attendre(2000, || !touches_enfoncees()) {
        return Err(tr!("Copié, mais pas collé : une touche est restée enfoncée").into());
    }
    let devant = || pid_de(unsafe { GetForegroundWindow() }) == pid_de(h);
    unsafe { SetForegroundWindow(h) };
    if !attendre(500, devant) {
        return Err(tr!("Copié, mais pas collé : la fenêtre d'avant n'a pas repris la main").into());
    }
    std::thread::sleep(Duration::from_millis(30)); // le temps que l'appli redonne le focus à son champ
    let touche = |vk: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
    };
    let suite = [touche(VK_CONTROL, 0), touche(VK_V, 0), touche(VK_V, KEYEVENTF_KEYUP), touche(VK_CONTROL, KEYEVENTF_KEYUP)];
    if unsafe { SendInput(suite.len() as u32, suite.as_ptr(), size_of::<INPUT>() as i32) } != suite.len() as u32 {
        return Err(tr!("Copié, mais pas collé : Windows a refusé la touche").into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Notre propre niveau se lit ; un processus du système n'est jamais jugé accessible.
    #[test]
    fn appli_plus_privilegiee_refusee() {
        let moi = unsafe { GetCurrentProcessId() };
        assert!(niveau(moi).is_some_and(|n| n >= 0x1000), "{:?}", niveau(moi));
        assert!(accessible(moi));
        assert!(!accessible(4), "processus System");
        assert!(!accessible(0));
        assert!(verifier(0).is_err() && verifier(0x7fff_fff0).is_err(), "fenêtre absente");
    }

    #[test]
    fn barre_des_taches_ignoree() {
        assert!(classe_ignoree("Shell_TrayWnd") && !classe_ignoree("Notepad"));
        // nos propres fenêtres ne deviennent jamais la cible
        noter(std::ptr::null_mut());
        assert_eq!(CIBLE.load(Ordering::Relaxed), 0);
    }
}
