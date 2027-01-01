#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod annotate;
mod app;
mod capture;
mod cartes;
mod clavier;
mod clip;
mod coller;
mod crypt;
mod drag;
mod epingle;
mod ocr;
mod qr;
mod recherche;
mod rendu;
mod secrets;
mod snippets;
mod store;
mod tableau;
mod transform;
mod watch;

use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use socle::tr;
use std::num::NonZeroU32;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// Rendu CPU (comme l'Explorateur et Vigie) : pas de contexte GPU, ~0 % au repos.
struct Gfx {
    window: Rc<Window>,
    egui: egui_winit::State,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    /// partagé avec le socle : il redessine le fond pendant que la fenêtre bouge
    renderer: Rc<RefCell<EguiSoftwareRender>>,
}

enum UserEvent {
    RepaintAt(Instant),
    Watch(watch::Event),
    Job(app::Job),
    /// collage direct terminé, ou la raison de l'échec
    Colle(Result<(), String>),
    /// la fenêtre rapide demande une image
    RapideImage(Instant),
    /// une 2e instance a été lancée : montrer l'historique
    Front,
    /// Copper demande la fermeture (mise à jour de toutes les applis) : enregistrer et quitter
    Fermer,
    /// la mise à jour a avancé (fenêtre cachée : egui n'annonce pas les demandes d'image suivantes)
    MajReveil,
}

struct Runner {
    ctx: egui::Context,
    gfx: Option<Gfx>,
    app: Option<app::App>,
    next_repaint: Option<Instant>,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
    visible: bool,
    shown_at: Instant,
    capturing: bool,
    start_hidden: bool,
    /// cachée par perte du focus : un clic sur l'icône juste après doit fermer, pas rouvrir
    hidden_at: Instant,
    /// la fenêtre a le focus clavier ; sinon, depuis quand elle l'a perdu
    focused: bool,
    defocus_at: Instant,
    dragging: bool,
    /// Ctrl, Maj… enfoncés dans la fenêtre principale
    mods: winit::keyboard::ModifiersState,
    /// collage direct en cours (Entrée tenue ne le relance pas)
    collage: bool,
    /// appuis sur « coller la suite » reçus pendant un collage
    suites: u32,
    /// fenêtre rapide et son contexte egui : rien n'existe tant qu'elle est fermée
    rapide: Option<(Gfx, egui::Context)>,
    vignettes: Vec<epingle::Vignette>,
    /// « Capture dans 3 s » : le chiffre montré, quand figer l'écran, secondes affichées
    compte: Option<(Option<epingle::Vignette>, Instant, u64)>,
    /// place donnée à la fenêtre à son ouverture : ce que l'utilisateur en change est retenu
    posee: Option<(String, [i32; 5])>,
    trace_fait: bool,
    cree_a: Instant,
    /// nouvelle version essayée : à confirmer après la première image (ou au démarrage caché)
    essai: bool,
    /// dernière recherche de mise à jour fenêtre cachée
    maj_cache: Instant,
}

/// Fenêtre cachée : écart entre deux visites de la mise à jour.
const MAJ_CACHE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Millisecondes écoulées depuis la création du processus (mesure du démarrage).
fn depuis_creation_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) } == 0 {
        return -1.0;
    }
    let cree = ((c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64) as f64;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let maintenant = unix.as_nanos() as f64 / 100.0 + 116_444_736_000_000_000.0;
    (maintenant - cree) / 10_000.0
}

fn data_dir() -> PathBuf {
    // tests et essais : jamais les données réelles de l'utilisateur
    if let Some(d) = std::env::var_os("MEMOIRE_DIR") {
        return PathBuf::from(d);
    }
    socle::paths::cache_dir(app::nom_reglages())
}

/// Programme lancé sans console : sinon Windows en ouvre une, visible, qui peut prendre le focus.
pub fn sans_console(exe: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new(exe);
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c
}

/// Thread de fond en priorité basse (OCR, encodage).
pub fn low_thread_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

/// Démarrage avec Windows : HKCU\Software\Microsoft\Windows\CurrentVersion\Run, valeur « Memoire ».
pub fn autostart(on: bool) {
    use windows_sys::Win32::System::Registry::*;
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0".encode_utf16().collect();
    let name: Vec<u16> = "Memoire\0".encode_utf16().collect();
    unsafe {
        let mut h = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut h) != 0 {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let v: Vec<u16> = format!("\"{}\" --demarrage", exe.display()).encode_utf16().chain([0]).collect();
                RegSetValueExW(h, name.as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
            }
        } else {
            RegDeleteValueW(h, name.as_ptr());
        }
        RegCloseKey(h);
    }
}

/// L'entrée Run existe.
pub fn autostart_actif() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let z = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (z("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), z("Memoire"));
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0 }
}

/// Au lancement : l'entrée Run fait foi. Absente, elle n'est pas créée (l'utilisateur coche s'il
/// veut) ; présente (installeur Copper, ancienne version), elle est gardée et vise cet exe.
pub fn autostart_au_lancement() -> bool {
    let on = autostart_actif();
    if on {
        autostart(true);
    }
    on
}

fn hwnd_of(w: &Window) -> isize {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

/// Zone de travail de l'écran sous la souris, ou de celui où l'on travaille (`actif` ; pixels physiques).
fn work_area(actif: bool) -> (i32, i32, i32, i32) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        let c = coller::derniere();
        let m = if actif && c != 0 { MonitorFromWindow(c as _, MONITOR_DEFAULTTONEAREST) } else { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut mi);
        let r = mi.rcWork;
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
}

/// Place retenue, ramenée entière dans la zone de travail (l'écran a pu changer de taille).
fn rentrer(p: [i32; 5], (x, y, w, h): (i32, i32, i32, i32)) -> [i32; 5] {
    let (pw, ph) = (p[2].clamp(300, w.max(300)), p[3].clamp(200, h.max(200)));
    // au moins le titre et la moitié de la fenêtre à l'écran
    [p[0].clamp(x - pw / 2, x + w - pw / 2), p[1].clamp(y, y + h - ph / 2), pw, ph, p[4]]
}

/// Ctrl+V, Maj+Inser ou la touche Coller.
fn touche_coller(logique: &winit::keyboard::Key, physique: &winit::keyboard::PhysicalKey, m: winit::keyboard::ModifiersState) -> bool {
    use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
    match logique {
        Key::Named(NamedKey::Paste) => true,
        Key::Named(NamedKey::Insert) => m.shift_key(),
        Key::Character(c) if c.eq_ignore_ascii_case("v") => m.control_key(),
        _ => m.control_key() && *physique == PhysicalKey::Code(KeyCode::KeyV),
    }
}

/// egui ne connaît pas le presse-papiers de Windows : son contenu lui est donné juste avant la touche.
fn donner_collage(egui: &mut egui_winit::State, data: Option<clip::Data>) {
    let texte = match data {
        Some(clip::Data::Text(t)) => t,
        Some(clip::Data::Files(v)) => v.join("\n"),
        Some(clip::Data::Image { rgba, w, h }) => {
            let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
            egui.egui_input_mut().events.push(egui::Event::PasteImage(std::sync::Arc::new(img)));
            String::new()
        }
        None => String::new(),
    };
    egui.set_clipboard_text(texte); // vide : la touche ne colle rien
}

/// Surface et rendu logiciel d'une fenêtre.
fn creer_gfx(window: Rc<Window>, ctx: &egui::Context) -> Gfx {
    let context = softbuffer::Context::new(window.clone()).expect("softbuffer");
    let surface = softbuffer::Surface::new(&context, window.clone()).expect("surface");
    let egui = egui_winit::State::new(ctx.clone(), egui::ViewportId::ROOT, &*window, Some(window.scale_factor() as f32), None, Some(8192));
    Gfx { window, egui, _context: context, surface, renderer: Rc::new(RefCell::new(EguiSoftwareRender::new(ColorFieldOrder::Bgra))) }
}

impl Runner {
    /// Ouvre la fenêtre rapide sur l'écran où l'on travaille, sans lui donner le focus.
    fn ouvrir_rapide(&mut self, el: &ActiveEventLoop) {
        let Some(a) = self.app.as_mut() else { return };
        if self.rapide.is_some() {
            return self.fermer_rapide();
        }
        let (x, y, w, h) = work_area(true);
        let attrs = Window::default_attributes().with_title("Clip").with_decorations(false).with_resizable(false).with_visible(false).with_active(false).with_position(PhysicalPosition::new(x + w / 2, y + h / 2));
        let Ok(window) = el.create_window(attrs) else { return };
        let window = Rc::new(window);
        let sf = window.scale_factor() as f32;
        let t = app::rapide::TAILLE * sf;
        let (tw, th) = ((t.x as i32).min(w), (t.y as i32).min(h));
        let _ = window.request_inner_size(PhysicalSize::new(tw as u32, th as u32));
        window.set_outer_position(PhysicalPosition::new(x + (w - tw) / 2, y + (h - th) / 3));
        let ctx = egui::Context::default();
        let p = self.proxy.clone();
        ctx.set_request_repaint_callback(move |i| {
            let _ = p.send_event(UserEvent::RapideImage(Instant::now() + i.delay));
        });
        a.attendre_base();
        a.ouvrir_rapide(&ctx);
        let hwnd = hwnd_of(&window);
        if let Ok(mut o) = watch::OWN.lock() {
            o.push(hwnd);
        }
        capture::cacher_aux_partages(hwnd, a.s.cacher_partages);
        let g = creer_gfx(window, &ctx);
        self.rapide = Some((g, ctx));
        self.peindre_rapide(); // première image prête avant d'être montrée
        epingle::sans_focus(hwnd);
        if !socle::testmode::enabled() {
            watch::rapide(hwnd);
        }
        self.peindre_rapide();
    }

    fn fermer_rapide(&mut self) {
        watch::rapide(0); // la frappe est rendue aux applis avant tout
        if let Some((g, _)) = self.rapide.take() {
            let h = hwnd_of(&g.window);
            if let Ok(mut o) = watch::OWN.lock() {
                o.retain(|x| *x != h);
            }
        }
        if let Some(a) = self.app.as_mut() {
            a.rapide = None;
        }
    }

    fn peindre_rapide(&mut self) {
        let (Some((g, ctx)), Some(app)) = (self.rapide.as_mut(), self.app.as_mut()) else { return };
        let size = g.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let mut raw = g.egui.take_egui_input(&g.window);
        // jamais le focus de Windows : egui ne garderait pas le curseur dans la recherche
        socle::testmode::force_focus(&mut raw);
        let mut out = ctx.run_ui(raw, |ui| app.frame_rapide(ui));
        g.egui.handle_platform_output(&g.window, out.platform_output);
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        if g.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = g.surface.buffer_mut() else { return };
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
            g.renderer.borrow_mut().render(&mut BufferMutRef::new(px, w.get() as usize, h.get() as usize), &prims, &out.textures_delta, out.pixels_per_point);
        }
        out.textures_delta.clear(); // sinon egui s'arrête en version d'essai
        let _ = buf.present();
        let fermer = app.rapide.as_ref().is_none_or(|r| r.fermer);
        let coller = std::mem::take(&mut app.out.coller);
        let snippet = app.out.snippet.take();
        if fermer {
            self.fermer_rapide();
        }
        if let Some(id) = snippet {
            self.show(true);
            if let Some(a) = self.app.as_mut() {
                a.remplir_snippet(id);
            }
        }
        if coller {
            self.coller(std::time::Duration::ZERO);
        }
    }

    /// Colle l'élément suivant de la file dans la fenêtre au premier plan.
    fn coller_suite(&mut self) {
        if self.collage {
            self.suites += 1;
            return;
        }
        match self.app.as_mut().map(|a| a.file_suivante()) {
            Some(Ok(true)) => self.coller(std::time::Duration::from_millis(150)),
            Some(Err(m)) => self.dire(m),
            _ => {}
        }
        if let (true, Some(g)) = (self.visible, &self.gfx) {
            g.window.request_redraw();
        }
    }

    /// Crée les vignettes demandées par l'interface.
    fn epingler(&mut self, el: &ActiveEventLoop, images: Vec<image::RgbaImage>) {
        let Some(a) = self.app.as_ref() else { return };
        for i in images {
            let rang = self.vignettes.len();
            match epingle::Vignette::nouvelle(el, i, a.bord_vignette(), work_area(false), rang, a.s.cacher_partages) {
                Some(v) => self.vignettes.push(v),
                None => return self.dire(tr!("Non épinglé").into()),
            }
        }
    }

    fn paint(&mut self) {
        let (Some(gfx), Some(app)) = (self.gfx.as_mut(), self.app.as_mut()) else { return };
        let size = gfx.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let gfx_hwnd = hwnd_of(&gfx.window);
        let mut raw = gfx.egui.take_egui_input(&gfx.window);
        socle::testmode::prepare_input(&mut raw);
        let mut out = self.ctx.run_ui(raw, |ui| app.frame(ui));
        app.apres_image(&out.platform_output);
        gfx.egui.handle_platform_output(&gfx.window, out.platform_output);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        if gfx.surface.resize(w, h).is_err() {
            return;
        }
        let Ok(mut buf) = gfx.surface.buffer_mut() else { return };
        // fond d'image et verre (ou couleur unie), puis egui par-dessus
        app.hab.composer(&self.ctx, &mut buf, w.get() as usize, h.get() as usize);
        if !app.hab.avec_image() && app.pal.clear_u32() != app.hab.palette_base().clear_u32() {
            buf.fill(app.pal.clear_u32()); // uni de Mémoire (brun nuit en sombre)
        }
        {
            let px: &mut [[u8; 4]] = bytemuck::cast_slice_mut(&mut buf[..]);
            let mut target = BufferMutRef::new(px, w.get() as usize, h.get() as usize);
            gfx.renderer.borrow_mut().render(&mut target, &prims, &out.textures_delta, out.pixels_per_point);
        }
        out.textures_delta.clear(); // sinon egui s'arrête en version d'essai
        let _ = buf.present();
        self.confirmer_essai();
        self.mesures(&gfx_hwnd);
        self.after_frame();
    }

    /// La nouvelle version tourne : l'essai est réussi (sinon elle serait reprise pour un échec
    /// au 3e démarrage), et les autres noms de l'exe reprennent son contenu.
    fn confirmer_essai(&mut self) {
        if std::mem::take(&mut self.essai) && socle::update::confirm_started() {
            socle::update::accorder_copies(&["Clip.exe", "Memoire.exe"]);
        }
    }

    /// Enregistre et quitte vraiment.
    fn quitter(&mut self) -> ! {
        if let Some(a) = self.app.as_mut() {
            a.oublier_supprimees();
            a.fin();
        }
        watch::stop();
        std::process::exit(0);
    }

    /// Mesures et capture des tests (variables d'environnement, sans effet sinon) :
    /// `MEMOIRE_TRACE=<fichier>` ajoute le temps jusqu'à la 1re image présentée ;
    /// en mode test, `MEMOIRE_CAPTURE=<png>` capture la fenêtre invisible puis quitte.
    fn mesures(&mut self, hwnd: &isize) {
        if !self.trace_fait {
            self.trace_fait = true;
            if let Some(f) = std::env::var_os("MEMOIRE_TRACE") {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                    let _ = writeln!(f, "premiere_image_ms={:.1}", depuis_creation_ms());
                }
            }
        }
        if let (true, Some(png)) = (socle::testmode::enabled(), std::env::var_os("MEMOIRE_CAPTURE")) {
            let attente = std::env::var("MEMOIRE_CAPTURE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500u64);
            if self.cree_a.elapsed().as_millis() as u64 >= attente {
                let mut sortie = PathBuf::from(&png);
                let autres = self.rapide.iter().map(|r| hwnd_of(&r.0.window)).chain(self.vignettes.iter().map(|v| v.hwnd()));
                for (i, h) in std::iter::once(*hwnd).chain(autres).enumerate() {
                    if i > 0 {
                        sortie = PathBuf::from(&png).with_extension(format!("{i}.png")); // fenêtre rapide, vignettes
                    }
                    if let Some((w, h, px)) = socle::testmode::capture(h) {
                        let _ = image::save_buffer(&sortie, &px, w, h, image::ColorType::Rgba8);
                    }
                }
                std::process::exit(0);
            }
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Applique ce que l'interface a demandé (cacher, capturer, redimensionner, quitter).
    fn after_frame(&mut self) {
        let Some(app) = self.app.as_mut() else { return };
        let mut out = std::mem::take(&mut app.out);
        // les vignettes ont besoin de la boucle d'événements : créées juste après (`about_to_wait`)
        app.out.epingler = std::mem::take(&mut out.epingler);
        if out.fermer_vignettes {
            self.vignettes.clear();
        }
        if out.partages {
            self.vignettes.iter().for_each(|v| capture::cacher_aux_partages(v.hwnd(), app.s.cacher_partages));
        }
        if out.quit {
            self.quitter();
        }
        if let Some(sz) = out.resize {
            self.place(Some(sz));
        }
        if out.hide {
            self.hide();
        }
        if out.coller {
            self.coller(std::time::Duration::ZERO);
        }
        if out.capture {
            self.start_capture(out.delai);
        }
        if let (Some(on), Some(g)) = (out.topmost, &self.gfx) {
            g.window.set_window_level(if on { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal });
        }
        if let Some((text, files)) = out.drag {
            self.drag(text, files);
        }
    }

    /// Le contenu choisi est dans le presse-papiers : le coller dans la fenêtre d'avant.
    fn coller(&mut self, repos: std::time::Duration) {
        if self.collage || socle::testmode::enabled() {
            return;
        }
        match coller::cible() {
            Ok(c) => {
                self.collage = true;
                let p = self.proxy.clone();
                coller::lancer(c, repos, move |r| {
                    let _ = p.send_event(UserEvent::Colle(r));
                });
            }
            Err(m) => self.dire(m),
        }
    }

    fn dire(&mut self, m: String) {
        if let Some(a) = self.app.as_mut() {
            a.toast(m, true);
        }
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }

    /// Glisser-déposer OLE (boucle modale de Windows jusqu'au dépôt).
    fn drag(&mut self, text: Option<String>, files: Vec<PathBuf>) {
        if socle::testmode::enabled() {
            return;
        }
        let Some(g) = self.gfx.as_mut() else { return };
        self.dragging = true;
        let res = drag::run(hwnd_of(&g.window), text.as_deref(), &files);
        self.dragging = false;
        // le relâchement du bouton a été pris par la boucle de glisser : egui ne l'a pas vu
        let raw = g.egui.egui_input_mut();
        let pos = self.ctx.pointer_latest_pos().unwrap_or_default();
        raw.events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        raw.events.push(egui::Event::PointerGone);
        g.window.request_redraw();
        if let (Err(m), Some(a)) = (res, self.app.as_mut()) {
            a.toast(tr!("Glisser impossible : {e}", e = m), true);
        }
    }

    fn hide(&mut self) {
        self.retenir_place();
        if let Some(a) = self.app.as_mut() {
            a.oublier_supprimees();
        }
        if let Some(g) = &self.gfx {
            if !socle::testmode::enabled() {
                g.window.set_visible(false);
            }
        }
        self.voir(false);
        if let (Some(a), Some(g)) = (self.app.as_mut().filter(|a| !a.editing() && !socle::testmode::enabled()), &self.gfx) {
            a.cachee();
            // le moteur ne rend les textures qu'à l'image suivante, et Windows n'en demande plus : une image vide
            let mut out = self.ctx.run_ui(egui::RawInput::default(), |_| {});
            if let Ok(mut r) = g.renderer.try_borrow_mut() {
                r.render(&mut BufferMutRef::new(&mut [[0u8; 4]], 1, 1), &[], &out.textures_delta, 1.0);
            }
            out.textures_delta.clear();
        }
    }

    fn voir(&mut self, oui: bool) {
        self.visible = oui;
        if let Some(a) = self.app.as_mut() {
            a.visible = oui || socle::testmode::enabled();
        }
    }

    /// Place la fenêtre au centre de l'écran sous la souris ; `content` = taille voulue (éditeur).
    fn place(&mut self, content: Option<egui::Vec2>) {
        let Some(g) = &self.gfx else { return };
        let (x, y, w, h) = work_area(false);
        let sf = g.window.scale_factor();
        let (cw, ch) = match content {
            Some(v) => ((v.x as f64 + 24.0 * sf).min(w as f64 * 0.92).max(640.0 * sf), (v.y as f64 + 70.0 * sf).min(h as f64 * 0.92).max(320.0 * sf)),
            None => ((1120.0 * sf).min(w as f64 * 0.9), (720.0 * sf).min(h as f64 * 0.85)),
        };
        // captures de test au cadrage des maquettes : `MEMOIRE_TAILLE=1600x1000` (pixels)
        let taille = std::env::var("MEMOIRE_TAILLE").ok().filter(|_| socle::testmode::enabled());
        let (cw, ch) = taille.as_deref().and_then(|t| t.split_once('x')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).unwrap_or((cw, ch));
        let mut r = [x + (w - cw as i32) / 2, y + (h - ch as i32) / 3, cw as i32, ch as i32, 0];
        self.posee = None;
        if content.is_none() && !socle::testmode::enabled() {
            // telle qu'on l'a laissée sur cet écran, ramenée dans ses bords
            let ecran = format!("{x},{y} {w}x{h}");
            if let Some(p) = self.app.as_ref().and_then(|a| a.s.places.get(&ecran)) {
                r = rentrer(*p, (x, y, w, h));
            }
            self.posee = Some((ecran, r));
        }
        if g.window.is_maximized() != (r[4] != 0) {
            g.window.set_maximized(r[4] != 0);
        }
        if r[4] == 0 {
            let _ = g.window.request_inner_size(PhysicalSize::new(r[2] as u32, r[3] as u32));
            g.window.set_outer_position(PhysicalPosition::new(r[0], r[1]));
        }
    }

    /// La fenêtre se cache : retient sa place si l'utilisateur l'a changée.
    fn retenir_place(&mut self) {
        let (Some((ecran, posee)), Some(g), Some(a)) = (self.posee.take(), &self.gfx, self.app.as_mut()) else { return };
        if g.window.is_minimized() == Some(true) {
            return;
        }
        let (Ok(p), t) = (g.window.outer_position(), g.window.inner_size()) else { return };
        let grande = g.window.is_maximized();
        let r = if grande { [posee[0], posee[1], posee[2], posee[3], 1] } else { [p.x, p.y, t.width as i32, t.height as i32, 0] };
        if r.iter().zip(&posee).any(|(a, b)| (a - b).abs() > 2 || grande != (posee[4] != 0)) {
            a.retenir_place(ecran, r);
        }
    }

    fn show(&mut self, history: bool) {
        if history {
            if let Some(a) = self.app.as_mut() {
                if a.editing() {
                    return self.focus();
                }
                a.on_show();
            }
            self.place(None);
        }
        self.focus();
    }

    fn focus(&mut self) {
        let Some(g) = &self.gfx else { return };
        if !socle::testmode::enabled() {
            g.window.set_visible(true);
            g.window.focus_window();
        }
        g.window.request_redraw();
        self.voir(true);
        self.shown_at = Instant::now();
    }

    /// Compte à rebours d'une capture : 3, 2, 1, puis l'écran est figé. Rend l'heure du prochain changement.
    fn rebours(&mut self, el: &ActiveEventLoop) -> Option<Instant> {
        let (v, fin, vu) = self.compte.as_mut()?;
        let reste = fin.saturating_duration_since(Instant::now()).as_millis() as u64;
        // le chiffre part un peu avant : il ne doit pas être sur l'image (et reste caché aux captures)
        if reste <= 150 {
            self.compte = None;
            self.figer(reste);
            return None;
        }
        let n = reste.div_ceil(1000);
        if n != *vu {
            *vu = n;
            let zone = work_area(false);
            let (a, g) = (self.app.as_ref()?, self.gfx.as_ref()?);
            let (fond, encre, bord) = a.couleurs_vignette();
            let img = epingle::image_de_chiffre(n, fond, encre, g.window.scale_factor() as f32);
            match v {
                Some(v) => v.montrer(img),
                None => *v = epingle::Vignette::nouvelle(el, img, bord, zone, 0, true),
            }
        }
        Some(*fin - std::time::Duration::from_millis(((n - 1) * 1000).max(150)))
    }

    /// Capture : on cache la fenêtre, on fige l'écran puis l'overlay de sélection tourne sur son thread.
    /// `delai` : 3 s avant de figer l'écran, le temps d'ouvrir un menu.
    fn start_capture(&mut self, delai: bool) {
        if self.compte.take().is_some() && delai {
            return; // second appui : annulée
        }
        if self.capturing || socle::testmode::enabled() {
            return;
        }
        if self.app.as_ref().is_some_and(|a| a.editeur_ouvert()) {
            return self.focus();
        }
        let was_visible = self.visible;
        self.hide();
        if delai {
            // le chiffre est créé dans la boucle d'événements (`about_to_wait`)
            self.compte = Some((None, Instant::now() + std::time::Duration::from_secs(3), 0));
            return;
        }
        self.figer(if was_visible { 250 } else { 0 });
    }

    /// Fige l'écran dans `ms`, puis laisse choisir la zone.
    fn figer(&mut self, ms: u64) {
        self.capturing = true;
        let p = self.proxy.clone();
        std::thread::spawn(move || {
            // laisser à Windows le temps d'effacer notre fenêtre (animation de fermeture comprise)
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let shot = match capture::grab() {
                Ok(f) => capture::select(&f, capture::Mode::Region),
                Err(e) => {
                    let _ = p.send_event(UserEvent::Job(app::Job::Info(tr!("Capture ratée : {e}", e = e), true)));
                    None
                }
            };
            let _ = p.send_event(UserEvent::Job(app::Job::Shot(shot)));
        });
    }
}

impl ApplicationHandler<UserEvent> for Runner {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let test = socle::testmode::enabled();
        let attrs = Window::default_attributes()
            .with_title("Clip")
            .with_inner_size(LogicalSize::new(1120.0, 720.0))
            .with_min_inner_size(LogicalSize::new(640.0, 320.0))
            .with_window_icon(window_icon())
            .with_visible(false)
            .with_active(false);
        let window = Rc::new(el.create_window(attrs).expect("création de la fenêtre"));
        let hwnd = hwnd_of(&window);
        if test {
            socle::testmode::hide(hwnd);
        }
        if let Ok(mut o) = watch::OWN.lock() {
            o.push(hwnd);
        }
        let gfx = creer_gfx(window, &self.ctx);
        // captures de test au cadrage des maquettes (rendues à 1,25) : `MEMOIRE_ZOOM=1.25`
        if let Some(z) = std::env::var("MEMOIRE_ZOOM").ok().filter(|_| test).and_then(|v| v.parse::<f32>().ok()) {
            self.ctx.set_zoom_factor(z);
        }
        if self.app.is_none() {
            let (s, lecture) = socle::settings::lire::<app::Settings>(app::nom_reglages());
            let px = self.proxy.clone();
            let wake: app::Wake = std::sync::Arc::new(move |j| {
                let _ = px.send_event(UserEvent::Job(j));
            });
            let mut a = app::App::new(&self.ctx, s, data_dir(), wake);
            let px = self.proxy.clone();
            a.reveiller_maj(move || {
                let _ = px.send_event(UserEvent::MajReveil);
            });
            a.hwnd = hwnd;
            a.cacher_partages();
            let r = gfx.renderer.clone();
            a.donner_fenetre(hwnd, move |px, w, h| {
                if let Ok(mut r) = r.try_borrow_mut() {
                    r.blit_canvas_to_buffer(&mut BufferMutRef::new(bytemuck::cast_slice_mut(px), w, h));
                }
            });
            if let Some(m) = lecture.message() {
                a.toast(m, true);
            }
            if let Some(msg) = socle::crash::pending_toast(app::nom_reglages(), "Clip") {
                a.toast(msg, true);
            }
            if !test {
                a.s.demarrage_windows = autostart_au_lancement();
                let px = self.proxy.clone();
                watch::start(
                    a.config_veille(),
                    Box::new(move |e| {
                        let _ = px.send_event(UserEvent::Watch(e));
                    }),
                );
            }
            self.app = Some(a);
        }
        self.gfx = Some(gfx);
        if test || !self.start_hidden {
            self.show(true);
        } else {
            self.confirmer_essai(); // démarrage caché : aucune image ne viendra
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(v) = self.compte.as_mut().and_then(|c| c.0.as_mut()).filter(|v| v.id() == id) {
            if matches!(event, WindowEvent::MouseInput { .. }) {
                self.compte = None; // un clic sur le chiffre annule
            } else if matches!(event, WindowEvent::RedrawRequested) {
                v.evenement(&event);
            }
            return;
        }
        if let Some(i) = self.vignettes.iter().position(|v| v.id() == id) {
            if self.vignettes[i].evenement(&event) {
                self.vignettes.remove(i);
            }
            return;
        }
        if let Some((g, _)) = self.rapide.as_mut().filter(|r| r.0.window.id() == id) {
            let r = g.egui.on_window_event(&g.window, &event);
            match event {
                WindowEvent::RedrawRequested => self.peindre_rapide(),
                WindowEvent::CloseRequested => self.fermer_rapide(),
                _ if r.repaint => g.window.request_redraw(),
                _ => {}
            }
            return;
        }
        let Some(gfx) = self.gfx.as_mut() else { return };
        match &event {
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event: t, .. } if t.state.is_pressed() && touche_coller(&t.logical_key, &t.physical_key, self.mods) => {
                donner_collage(&mut gfx.egui, clip::a_coller(hwnd_of(&gfx.window) as _));
            }
            _ => {}
        }
        let resp = gfx.egui.on_window_event(&gfx.window, &event);
        match event {
            WindowEvent::CloseRequested => {
                if let Some(a) = self.app.as_mut() {
                    a.save_settings();
                }
                self.hide();
            }
            // l'historique reste ouvert quand on clique ailleurs, sauf option « fermer en perdant le focus » (comme Win+V)
            // le fond « Windows » est calé sur le bureau : il se redessine quand la fenêtre bouge
            WindowEvent::Moved(_) => {
                if self.visible && self.app.as_ref().is_some_and(|a| a.suit_le_bureau()) {
                    gfx.window.request_redraw();
                }
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                if let Some(a) = self.app.as_mut().filter(|_| f) {
                    a.relire_reglages(); // « Fichier de réglages » : on revient de l'éditeur
                }
                if !f {
                    self.defocus_at = Instant::now();
                    let editing = self.app.as_ref().is_some_and(|a| a.editing());
                    let ferme = self.app.as_ref().is_some_and(|a| a.ferme_au_focus());
                    if self.visible && !editing && ferme && !self.dragging && !socle::testmode::enabled() && self.shown_at.elapsed().as_millis() > 300 {
                        self.hide();
                        self.hidden_at = Instant::now();
                    }
                }
            }
            WindowEvent::RedrawRequested => self.paint(),
            _ => {
                if resp.repaint {
                    gfx.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::RepaintAt(t) => {
                // fenêtre cachée : la réponse d'une recherche de mise à jour arrive ici
                if !self.visible && !socle::testmode::enabled() && self.app.as_mut().is_some_and(|a| a.maj_tick(&self.ctx)) {
                    self.quitter();
                }
                if t <= Instant::now() {
                    if let Some(g) = &self.gfx {
                        g.window.request_redraw();
                    }
                } else {
                    self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
                }
            }
            UserEvent::Colle(r) => {
                self.collage = false;
                match r {
                    Ok(()) if self.app.as_ref().is_some_and(|a| a.on_top) => {}
                    Ok(()) if self.visible => self.hide(),
                    Ok(()) => {}
                    Err(m) => self.dire(m),
                }
                if self.suites > 0 {
                    self.suites -= 1;
                    self.coller_suite();
                }
            }
            UserEvent::RapideImage(t) => {
                // pas d'animation ni de minuterie ici : seules les images immédiates comptent
                if let (true, Some((g, _))) = (t <= Instant::now() + std::time::Duration::from_millis(50), &self.rapide) {
                    g.window.request_redraw();
                }
            }
            UserEvent::Front => self.show(true),
            UserEvent::Fermer => self.quitter(),
            UserEvent::MajReveil => {
                let Some(a) = self.app.as_mut() else { return };
                if a.maj_tick(&self.ctx) {
                    self.quitter();
                }
                // échec fenêtre cachée : on la montre, le bandeau dit pourquoi
                if !self.visible && a.maj_echec() {
                    self.focus();
                }
            }
            UserEvent::Watch(e) => match e {
                watch::Event::Copied(c) => {
                    if let Some(a) = self.app.as_mut() {
                        a.on_copied(c);
                    }
                    if self.visible {
                        if let Some(g) = &self.gfx {
                            g.window.request_redraw();
                        }
                    }
                }
                watch::Event::ShowHistory => {
                    if self.visible && !self.app.as_ref().is_some_and(|a| a.editing()) {
                        // ouverte : le raccourci ou l'icône la ferme si elle avait le focus (un clic
                        // sur l'icône le lui prend juste avant) ; restée derrière d'autres fenêtres,
                        // elle revient devant
                        if self.focused || self.defocus_at.elapsed().as_millis() < 400 {
                            self.hide();
                        } else {
                            self.focus();
                        }
                    } else if self.hidden_at.elapsed().as_millis() < 400 {
                        // clic sur l'icône : la fenêtre vient de se cacher en perdant le focus, on la laisse fermée
                    } else {
                        self.show(true);
                    }
                }
                watch::Event::Capture => {
                    self.fermer_rapide();
                    self.start_capture(false)
                }
                watch::Event::Capture3s => self.start_capture(true),
                watch::Event::Rapide => self.ouvrir_rapide(el),
                watch::Event::RapideFermer => self.fermer_rapide(),
                watch::Event::RapideFocus => {
                    if let Some((g, _)) = &self.rapide {
                        g.window.focus_window();
                    }
                }
                watch::Event::Frappe(f) => {
                    if let (Some((g, _)), Some(a)) = (self.rapide.as_mut(), self.app.as_mut()) {
                        a.frappe(f, &mut g.egui.egui_input_mut().events);
                        g.window.request_redraw();
                    }
                }
                watch::Event::CollerSuivant => self.coller_suite(),
                watch::Event::File => {
                    if let Some(a) = self.app.as_mut() {
                        a.basculer_file();
                    }
                }
                watch::Event::Quit => self.quitter(),
                watch::Event::Update => {
                    if let Some(a) = self.app.as_ref() {
                        a.installer_maj();
                    }
                    self.focus(); // l'avancement (ou l'échec) se lit en bas de la fenêtre
                }
                watch::Event::TogglePause => {
                    if let Some(a) = self.app.as_mut() {
                        a.pause();
                    }
                    if let (true, Some(g)) = (self.visible, &self.gfx) {
                        g.window.request_redraw();
                    }
                }
                watch::Event::ToggleCache => {
                    if let Some(a) = self.app.as_mut() {
                        a.basculer_partages();
                    }
                    self.after_frame();
                }
                watch::Event::Warn(m) => {
                    if let Some(a) = self.app.as_mut() {
                        a.avertir(m);
                    }
                }
                watch::Event::NonLue => self.dire(tr!("Copie non gardée : presse-papiers occupé").into()),
            },
            UserEvent::Job(j) => {
                let shot = matches!(j, app::Job::Shot(_));
                if shot {
                    self.capturing = false;
                }
                let has = matches!(&j, app::Job::Shot(Some(_)));
                if let Some(a) = self.app.as_mut() {
                    a.on_job(j);
                }
                if self.app.as_ref().is_some_and(|a| a.out.coller) {
                    self.after_frame(); // l'image à coller est prête
                }
                if has {
                    self.after_frame();
                    self.focus();
                } else {
                    if let (true, Some(g)) = (self.visible, &self.gfx) {
                        g.window.request_redraw();
                    }
                    if let Some((g, _)) = &self.rapide {
                        g.window.request_redraw(); // une miniature vient d'arriver
                    }
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let t_compte = self.rebours(el);
        let images = self.app.as_mut().map(|a| std::mem::take(&mut a.out.epingler)).unwrap_or_default();
        if !images.is_empty() {
            self.epingler(el, images);
        }
        // capture de test de la fenêtre rapide
        if socle::testmode::enabled() && self.trace_fait && self.rapide.is_none() && std::env::var("MEMOIRE_SCENE").is_ok_and(|s| s.starts_with("rapide")) {
            self.ouvrir_rapide(el);
        }
        // fenêtre cachée (l'appli vit dans la zone de notification) : la recherche quotidienne part
        // quand même, au plus une fois par heure
        let cache = !self.visible && !socle::testmode::enabled() && self.app.is_some();
        if cache && self.maj_cache.elapsed() >= MAJ_CACHE {
            self.maj_cache = Instant::now();
            if self.app.as_mut().is_some_and(|a| a.maj_tick(&self.ctx)) {
                self.quitter();
            }
        }
        // rétention, fichiers temporaires, écritures refusées par le disque
        let mut t_app = None;
        if let Some(a) = self.app.as_mut().filter(|_| !socle::testmode::enabled()) {
            if a.echeance() <= Instant::now() {
                a.reveil();
            }
            t_app = Some(a.echeance());
        }
        let t_maj = cache.then(|| self.maj_cache + MAJ_CACHE).into_iter().chain(t_app).chain(t_compte).min();
        let fin = |t: Option<Instant>| match (t, t_maj) {
            (Some(a), Some(b)) => ControlFlow::WaitUntil(a.min(b)),
            (Some(a), None) | (None, Some(a)) => ControlFlow::WaitUntil(a),
            (None, None) => ControlFlow::Wait,
        };
        match self.next_repaint {
            Some(t) if t <= Instant::now() => {
                self.next_repaint = None;
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                el.set_control_flow(fin(None));
            }
            t => el.set_control_flow(fin(t)),
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        if let Some(a) = self.app.as_mut() {
            a.fin();
        }
        watch::stop();
    }
}

/// `--chercher` : même recherche que la fenêtre (texte et OCR), sans jamais les secrets.
pub fn cli_search(dir: &std::path::Path, q: &str, max: usize) -> String {
    let entries: Vec<store::Entry> = store::Store::open_read(dir).map(|s| s.entries).unwrap_or_default().into_iter().filter(|e| !e.secret).collect();
    let picked: Vec<&store::Entry> = if q.trim().is_empty() {
        entries.iter().take(max).collect()
    } else {
        recherche::Index::default().chercher(&entries, q).into_iter().take(max).map(|i| &entries[i]).collect()
    };
    let res: Vec<serde_json::Value> = picked
        .iter()
        .map(|e| {
            let line = app::one_line(&e.text);
            let apercu = match e.kind {
                store::Kind::Image if line.is_empty() => tr!("Image {w} × {h}", w = e.w, h = e.h),
                store::Kind::Image => tr!("Image : {t}", t = line),
                _ => line,
            };
            let apercu: String = apercu.chars().take(120).collect();
            let t = if e.kind == store::Kind::Image { "image" } else { "texte" };
            serde_json::json!({"id": e.id.to_string(), "type": t, "apercu": apercu, "quand": e.t})
        })
        .collect();
    serde_json::json!({"v": 1, "resultats": res}).to_string()
}

/// `--copier <id>` : remet l'entrée dans le presse-papiers ; refusé pour un secret.
fn cli_copy(dir: &std::path::Path, id: u64) -> bool {
    let Ok(st) = store::Store::open_read(dir) else { return false };
    let Some(e) = st.get(id).filter(|e| !e.secret) else { return false };
    let data = match e.kind {
        store::Kind::Text => clip::Data::Text(e.text.clone()),
        store::Kind::Files => clip::Data::Files(e.text.lines().map(String::from).collect()),
        store::Kind::Image => match st.load_image(id) {
            Ok((rgba, w, h)) => clip::Data::Image { rgba, w, h },
            Err(_) => return false,
        },
    };
    clip::write(std::ptr::null_mut(), &data, false).is_ok()
}

fn window_icon() -> Option<winit::window::Icon> {
    let img = image::load_from_memory(include_bytes!("../assets/icon64.png")).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    winit::window::Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn main() {
    let args = socle::update::arguments();
    // ancien nom « Mémoire » : réglages et données déplacés vers « Clip » avant toute lecture
    let cli = args.iter().any(|a| a == "--stats-semaine" || a == "--chercher" || a == "--copier");
    let nom = *app::NOM.get_or_init(|| app::resoudre_nom(cli));
    socle::crash::install(nom, env!("CARGO_PKG_VERSION"));
    socle::update::rollback_on_panic();
    // avant tout texte affiché, y compris par les commandes sans fenêtre
    let settings: app::Settings = socle::settings::load(app::nom_reglages());
    socle::i18n::init(&[("en", include_str!("../lang/en.txt"))], &settings.langue);
    // Pour Bilan : statistiques de la semaine, sans contenu, en lecture seule
    if args.iter().any(|a| a == "--stats-semaine") {
        let date = args.iter().position(|a| a == "--semaine").and_then(|i| args.get(i + 1)).map(String::as_str);
        match store::week_json(&data_dir(), date) {
            Ok(j) => {
                println!("{j}");
                std::process::exit(0)
            }
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(2)
            }
        }
    }
    // Pour le Lanceur : snippets (noms seulement ; copie du texte rempli ; import des siens)
    if args.iter().any(|a| a == "--snippets") {
        println!("{}", snippets::cli_liste(&data_dir()));
        std::process::exit(0);
    }
    if let Some(i) = args.iter().position(|a| a == "--snippet") {
        let champs: Vec<(String, String)> = args.windows(2).filter(|w| w[0] == "--champ").filter_map(|w| w[1].split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
        let ok = args.get(i + 1).is_some_and(|n| snippets::cli_copier(&data_dir(), n, &champs));
        std::process::exit(if ok { 0 } else { 2 });
    }
    if args.iter().any(|a| a == "--snippets-importer") {
        let dir = data_dir();
        // illisibles : les réécrire les perdrait
        let Ok(mut v) = snippets::charger(&dir) else { std::process::exit(2) };
        let n = std::fs::read(snippets::reglages_lanceur()).map_or(0, |b| snippets::importer_lanceur(&mut v, &b));
        if n > 0 && snippets::enregistrer(&dir, &v).is_err() {
            std::process::exit(2);
        }
        println!("{}", serde_json::json!({"v": 1, "importes": n}));
        std::process::exit(0);
    }
    // Pour le Lanceur : recherche et copie, en lecture seule, sans fenêtre
    if let Some(i) = args.iter().position(|a| a == "--chercher") {
        let q = args.get(i + 1).map(String::as_str).unwrap_or("");
        let max = args.iter().position(|a| a == "--max").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(20usize);
        println!("{}", cli_search(&data_dir(), q, max));
        std::process::exit(0);
    }
    if let Some(i) = args.iter().position(|a| a == "--copier") {
        let ok = args.get(i + 1).and_then(|v| v.parse::<u64>().ok()).is_some_and(|id| cli_copy(&data_dir(), id));
        std::process::exit(if ok { 0 } else { 2 });
    }
    if socle::update::startup() == socle::update::Startup::RolledBack {
        return;
    }
    socle::update::cleanup_old();
    let apres_maj = socle::update::is_after_update();
    let start_hidden = args.iter().any(|a| a == "--demarrage");
    let mut instance = None;
    if socle::testmode::enabled() {
        socle::testmode::low_priority();
    } else {
        match socle::instance::start(nom, &args) {
            socle::instance::Start::Forwarded if !apres_maj => return,
            socle::instance::Start::Primary(i) => instance = Some(i),
            _ => {}
        }
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event().build().expect("boucle d’événements");
    let proxy = event_loop.create_proxy();
    if let Some(i) = instance {
        let p = proxy.clone();
        i.listen(move |a| {
            if !a.iter().any(|x| x == "--demarrage") {
                let _ = p.send_event(UserEvent::Front);
            }
        });
    }
    // Copper (« Tout mettre à jour ») : l'historique est enregistré par `fin` avant de quitter
    if !socle::testmode::enabled() {
        let p = proxy.clone();
        socle::copper::ecouter(move || {
            let _ = p.send_event(UserEvent::Fermer);
        });
    }
    let ctx = egui::Context::default();
    let p2 = proxy.clone();
    ctx.set_request_repaint_callback(move |info| {
        let _ = p2.send_event(UserEvent::RepaintAt(Instant::now() + info.delay));
    });
    let mut runner = Runner { ctx, gfx: None, app: None, next_repaint: None, proxy, visible: false, shown_at: Instant::now(), capturing: false, start_hidden, hidden_at: Instant::now() - std::time::Duration::from_secs(5), focused: false, defocus_at: Instant::now() - std::time::Duration::from_secs(5), dragging: false, mods: Default::default(), collage: false, suites: 0, rapide: None, vignettes: Vec::new(), compte: None, posee: None, trace_fait: false, cree_a: Instant::now(), essai: true, maj_cache: Instant::now() - MAJ_CACHE };
    let _ = event_loop.run_app(&mut runner);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D3 : la touche qui colle est reconnue, et le contenu de Windows arrive à egui.
    #[test]
    fn coller_depuis_windows() {
        use winit::keyboard::{Key, KeyCode, ModifiersState as M, NamedKey, PhysicalKey};
        let (v, autre) = (PhysicalKey::Code(KeyCode::KeyV), PhysicalKey::Code(KeyCode::KeyB));
        let c = |s: &str| Key::Character(s.into());
        assert!(touche_coller(&c("v"), &v, M::CONTROL) && touche_coller(&c("м"), &v, M::CONTROL));
        assert!(touche_coller(&Key::Named(NamedKey::Insert), &autre, M::SHIFT) && touche_coller(&Key::Named(NamedKey::Paste), &autre, M::empty()));
        assert!(!touche_coller(&c("v"), &v, M::empty()) && !touche_coller(&c("b"), &autre, M::CONTROL));
    }

    #[test]
    fn anglais_complet() {
        let en = include_str!("../lang/en.txt");
        socle::i18n::check(en).unwrap();
        let manque = socle::i18n::missing(std::path::Path::new("src"), en);
        assert!(manque.is_empty(), "textes sans anglais : {manque:#?}");
    }

    /// Vraie mise à jour (après publication) : l'exe de test, copié sous le nom de l'appli dans un
    /// dossier isolé, se remplace par la release publiée. `cargo test --release essai_maj -- --ignored`
    #[test]
    #[ignore]
    fn essai_maj_reelle() {
        let dossier = std::env::temp_dir().join(format!("clip-essai-maj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dossier);
        std::fs::create_dir_all(&dossier).unwrap();
        let copie = dossier.join("Clip.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &copie).unwrap();
        let st = sans_console(&copie).args(["tests::essai_maj_interne", "--ignored", "--exact", "--nocapture"]).env("CLIP_ESSAI_MAJ", "1").status().unwrap();
        assert!(st.success(), "l'exe n'a pas pu se remplacer");
        eprintln!("DOSSIER={}", dossier.display());
    }

    #[test]
    #[ignore]
    fn essai_maj_interne() {
        if std::env::var_os("CLIP_ESSAI_MAJ").is_none() {
            return;
        }
        let u = socle::update::Updater { current: "0.0.1", ..app::UPDATER };
        let r = u.check().expect("recherche").expect("une version plus récente");
        eprintln!("version trouvée : {}", r.tag);
        let nouveau = u.install(&r, &|_| {}).expect("installation");
        eprintln!("installé : {}", nouveau.display());
    }

    /// `--chercher` pour le Lanceur : secrets jamais listés, aperçu sur une ligne, rapide sur 5 000 entrées.
    #[test]
    fn cli_chercher() {
        let dir = store::tests::tmp("cli");
        {
            let mut st = store::Store::open(&dir).unwrap();
            for i in 0..5000u64 {
                let text = format!("note numéro {i}\nsuite {}", "x".repeat(200));
                st.add(store::Entry { text, hash: i + 10, t: store::now(), ..Default::default() });
            }
            st.add(store::Entry { text: "motdepasse ghp_secretabc".into(), secret: true, hash: 1, t: store::now(), ..Default::default() });
            st.add(store::Entry { text: "facture électricité".into(), hash: 2, t: store::now(), ..Default::default() });
        }
        // le meilleur de trois : le PC peut être occupé ailleurs
        let mut ms = u128::MAX;
        let mut out = String::new();
        for _ in 0..3 {
            let t0 = std::time::Instant::now();
            out = cli_search(&dir, "factur", 20);
            ms = ms.min(t0.elapsed().as_millis());
        }
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(v["resultats"][0]["apercu"], "facture électricité");
        assert_eq!(v["resultats"][0]["type"], "texte");
        assert!(!cli_search(&dir, "motdepasse", 20).contains("ghp_"), "secret jamais listé");
        assert!(!cli_search(&dir, "", 5000).contains("ghp_"));
        let a = cli_search(&dir, "note", 3);
        let v: serde_json::Value = serde_json::from_str(&a).unwrap();
        let ap = v["resultats"][0]["apercu"].as_str().unwrap();
        assert!(ap.chars().count() <= 120 && !ap.contains('\n'));
        assert!(ms < 1500, "recherche en {ms} ms");
        eprintln!("cli_chercher : {ms} ms sur 5 002 entrées");
    }
}

#[cfg(test)]
mod essais_demarrage {
    use super::*;

    /// Première installation : rien n'est ajouté au démarrage de Windows ; une entrée déjà là (case
    /// de l'installeur, ancienne version) reste, avec le chemin de cet exe. Ruche à part : le vrai
    /// registre n'est pas touché. Seul, car HKCU est détourné pour tout le processus :
    /// `cargo test demarrage_seulement_si_demande -- --ignored`.
    #[test]
    #[ignore]
    fn demarrage_seulement_si_demande() {
        use windows_sys::Win32::System::Registry::*;
        let z = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let d = std::env::temp_dir().join(format!("copper-ruche-clip-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        unsafe {
            let (mut ruche, mut run) = (std::ptr::null_mut(), std::ptr::null_mut());
            assert_eq!(RegLoadAppKeyW(z(&d.join("r.hiv").to_string_lossy()).as_ptr(), &mut ruche, KEY_ALL_ACCESS, 0, 0), 0);
            assert_eq!(RegCreateKeyW(ruche, z("Software\\Microsoft\\Windows\\CurrentVersion\\Run").as_ptr(), &mut run), 0);
            assert_eq!(RegOverridePredefKey(HKEY_CURRENT_USER, ruche), 0);
            let vide = (autostart_au_lancement(), autostart_actif());
            let v = z("\"C:\\ancien.exe\" --demarrage");
            RegSetValueExW(run, z("Memoire").as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
            let garde = autostart_au_lancement();
            let mut b = [0u16; 1024];
            let mut n = 2048u32;
            RegGetValueW(run, std::ptr::null(), z("Memoire").as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr() as *mut _, &mut n);
            RegOverridePredefKey(HKEY_CURRENT_USER, std::ptr::null_mut());
            RegCloseKey(run);
            RegCloseKey(ruche);
            let _ = std::fs::remove_dir_all(&d);
            assert_eq!(vide, (false, false));
            let lu = String::from_utf16_lossy(&b[..n as usize / 2 - 1]);
            assert!(garde && lu == format!("\"{}\" --demarrage", std::env::current_exe().unwrap().display()), "{lu}");
        }
    }
}
