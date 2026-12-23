//! Vignettes épinglées à l'écran : une image (ou un texte, dessiné en image) dans une petite fenêtre
//! toujours visible, sans focus. Glisser = déplacer, molette = zoom, double-clic = fermer.
//! Pas d'egui ici : seulement des pixels copiés, rien au repos.

use crate::rendu;
use image::RgbaImage;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Instant;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

/// Plus grand côté d'une vignette (pixels) : au-delà, ni lisible ni rapide.
const MAX: f32 = 4000.0;
const MIN: f32 = 40.0;

pub struct Vignette {
    window: Rc<Window>,
    hwnd: isize,
    _context: softbuffer::Context<Rc<Window>>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    image: RgbaImage,
    zoom: f32,
    bord: [u8; 3],
    /// glisser en cours : souris et coin de la fenêtre au début
    prise: Option<(POINT, (i32, i32))>,
    clic: Option<(Instant, POINT)>,
}

fn souris() -> POINT {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    p
}

/// Fenêtre sans focus, au-dessus des autres, hors de la barre des tâches.
pub fn sans_focus(hwnd: isize) {
    if socle::testmode::enabled() {
        return socle::testmode::hide(hwnd);
    }
    let h = hwnd as HWND;
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize;
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !(WS_EX_APPWINDOW as isize));
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        ShowWindow(h, SW_SHOWNOACTIVATE);
    }
}

/// Nouvelle place quand le zoom passe à `zoom` : le point sous la souris ne bouge pas.
fn zoomer(r: (i32, i32), sous: (i32, i32), k: f32) -> (i32, i32) {
    let f = |o: i32, s: i32| (s as f32 - (s - o) as f32 * k).round() as i32;
    (f(r.0, sous.0), f(r.1, sous.1))
}

/// Pixels `w` × `h` (BGRX) : moyenne en réduction, lissage en agrandissement, liseré d'un pixel.
fn pixels(img: &RgbaImage, w: u32, h: u32, bord: [u8; 3], out: &mut [u32]) {
    let petite = w < img.width() || h < img.height();
    let vue = if petite { image::imageops::thumbnail(img, w, h) } else if (w, h) == img.dimensions() { img.clone() } else { image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle) };
    let c = |p: [u8; 3]| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
    for (i, (o, p)) in out.iter_mut().zip(vue.pixels()).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        *o = if x == 0 || y == 0 || x == w - 1 || y == h - 1 { c(bord) } else { c([p[0], p[1], p[2]]) };
    }
}

/// Un texte devient une image : fond et encre du thème, sur 60 lignes au plus.
pub fn image_de_texte(t: &str, fond: egui::Color32, encre: egui::Color32, echelle: f32) -> RgbaImage {
    let t: String = t.lines().take(60).collect::<Vec<_>>().join("\n").chars().take(4000).collect();
    let (marge, large) = (14.0 * echelle, 420.0 * echelle);
    let galley = |p: &egui::Painter| p.layout(t.clone(), egui::FontId::proportional(15.0 * echelle), encre, large);
    let taille = std::cell::Cell::new(egui::Vec2::ZERO);
    rendu::sur_image(vec![0; 4], 1, 1, |p| taille.set(galley(p).size()));
    let (w, h) = ((taille.get().x + 2.0 * marge).ceil().max(80.0) as u32, (taille.get().y + 2.0 * marge).ceil() as u32);
    let px = [fond.r(), fond.g(), fond.b(), 255].repeat((w * h) as usize);
    let px = rendu::sur_image(px, w, h, |p| {
        p.galley(egui::pos2(marge, marge), galley(p), encre);
    });
    RgbaImage::from_raw(w, h, px).unwrap_or_default()
}

/// Un chiffre au milieu d'un carré (compte à rebours d'une capture).
pub fn image_de_chiffre(n: u64, fond: egui::Color32, encre: egui::Color32, echelle: f32) -> RgbaImage {
    let cote = (72.0 * echelle).round().max(24.0) as u32;
    let px = [fond.r(), fond.g(), fond.b(), 255].repeat((cote * cote) as usize);
    let px = rendu::sur_image(px, cote, cote, |p| {
        p.text(egui::Pos2::new(cote as f32 / 2.0, cote as f32 / 2.0), egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(36.0 * echelle), encre);
    });
    RgbaImage::from_raw(cote, cote, px).unwrap_or_default()
}

impl Vignette {
    /// `zone` : zone de travail de l'écran où la poser (x, y, largeur, hauteur).
    pub fn nouvelle(el: &ActiveEventLoop, image: RgbaImage, bord: [u8; 3], zone: (i32, i32, i32, i32), rang: usize, cacher: bool) -> Option<Self> {
        let (iw, ih) = (image.width() as f32, image.height() as f32);
        if iw < 1.0 || ih < 1.0 {
            return None;
        }
        // à sa taille réelle, sauf si elle mange plus du tiers de l'écran
        let zoom = (zone.2 as f32 * 0.36 / iw).min(zone.3 as f32 * 0.5 / ih).min(1.0);
        let (w, h) = ((iw * zoom).max(1.0) as u32, (ih * zoom).max(1.0) as u32);
        let attrs = Window::default_attributes().with_title("Clip").with_decorations(false).with_resizable(false).with_inner_size(PhysicalSize::new(w, h)).with_visible(false).with_active(false);
        let window = Rc::new(el.create_window(attrs).ok()?);
        let hwnd = crate::hwnd_of(&window);
        let context = softbuffer::Context::new(window.clone()).ok()?;
        let surface = softbuffer::Surface::new(&context, window.clone()).ok()?;
        // en haut à droite, décalées pour ne pas se cacher l'une l'autre
        let d = (rang % 8) as i32 * 28;
        let (x, y) = (zone.0 + zone.2 - w as i32 - 24 - d, zone.1 + 24 + d);
        unsafe { SetWindowPos(hwnd as HWND, std::ptr::null_mut(), x, y, w as i32, h as i32, SWP_NOACTIVATE | SWP_NOZORDER) };
        crate::capture::cacher_aux_partages(hwnd, cacher);
        sans_focus(hwnd);
        window.request_redraw();
        Some(Vignette { window, hwnd, _context: context, surface, image, zoom, bord, prise: None, clic: None })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn hwnd(&self) -> isize {
        self.hwnd
    }

    /// Autre image, de la même taille.
    pub fn montrer(&mut self, image: RgbaImage) {
        self.image = image;
        self.window.request_redraw();
    }

    fn coin(&self) -> (i32, i32) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(self.hwnd as HWND, &mut r) };
        (r.left, r.top)
    }

    fn peindre(&mut self) {
        let t = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(t.width), NonZeroU32::new(t.height)) else { return };
        if self.surface.resize(w, h).is_err() {
            return;
        }
        if let Ok(mut b) = self.surface.buffer_mut() {
            pixels(&self.image, t.width, t.height, self.bord, &mut b);
            let _ = b.present();
        }
    }

    /// Vrai : la vignette se ferme.
    pub fn evenement(&mut self, e: &WindowEvent) -> bool {
        match e {
            WindowEvent::RedrawRequested => self.peindre(),
            WindowEvent::CloseRequested => return true,
            WindowEvent::CursorEntered { .. } => self.window.set_cursor(winit::window::CursorIcon::Grab),
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 100.0,
                };
                let (iw, ih) = (self.image.width() as f32, self.image.height() as f32);
                let grand = iw.max(ih);
                let z = (self.zoom * 1.12f32.powf(d)).clamp(MIN / grand, (MAX / grand).max(1.0));
                let (w, h) = ((iw * z).round().max(1.0), (ih * z).round().max(1.0));
                let s = souris();
                let (x, y) = zoomer(self.coin(), (s.x, s.y), z / self.zoom);
                self.zoom = z;
                unsafe { SetWindowPos(self.hwnd as HWND, std::ptr::null_mut(), x, y, w as i32, h as i32, SWP_NOACTIVATE | SWP_NOZORDER) };
                self.window.request_redraw();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let s = souris();
                let double = self.clic.is_some_and(|(t, p)| t.elapsed().as_millis() as u32 <= unsafe { GetDoubleClickTime() } && (p.x - s.x).abs() + (p.y - s.y).abs() < 8);
                if double {
                    return true;
                }
                self.clic = Some((Instant::now(), s));
                self.prise = Some((s, self.coin()));
            }
            WindowEvent::MouseInput { state: ElementState::Released, button: MouseButton::Left, .. } => self.prise = None,
            WindowEvent::CursorMoved { .. } => {
                // déplacée à la main : `drag_window` ne montre rien pendant le geste sur une fenêtre sans focus
                if let Some((s0, c)) = self.prise {
                    let s = souris();
                    unsafe { SetWindowPos(self.hwnd as HWND, std::ptr::null_mut(), c.0 + s.x - s0.x, c.1 + s.y - s0.y, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE) };
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_sous_la_souris() {
        // souris au centre d'une vignette de 100 × 100 en (200, 200) : elle grandit autour d'elle
        assert_eq!(zoomer((200, 200), (250, 250), 2.0), (150, 150));
        assert_eq!(zoomer((200, 200), (200, 200), 2.0), (200, 200), "au coin : il ne bouge pas");
    }

    #[test]
    fn pixels_et_texte() {
        let img = RgbaImage::from_pixel(40, 20, image::Rgba([10, 20, 30, 255]));
        for (w, h) in [(20, 10), (40, 20), (80, 40)] {
            let mut out = vec![0; (w * h) as usize];
            pixels(&img, w, h, [255, 0, 0], &mut out);
            assert_eq!(out[0], 0xff0000, "liseré");
            assert_eq!(out[(h / 2 * w + w / 2) as usize], 0x0a141e);
        }
        let t = image_de_texte("bonjour\nà tous", egui::Color32::WHITE, egui::Color32::BLACK, 1.0);
        assert!(t.width() >= 80 && t.height() > 40, "{:?}", t.dimensions());
        assert!(t.pixels().any(|p| p[0] < 60), "texte dessiné");
    }
}
