//! Annotations d'une capture. Le flou et le surligneur modifient les pixels (`fond`) ; les autres
//! marques sont des formes d'egui (`peindre`), les mêmes à l'écran et dans l'image finale.

use crate::rendu;
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// choisir et déplacer une marque
    Choisir,
    Arrow,
    Rect,
    Ellipse,
    Surligneur,
    Texte,
    Numero,
    Blur,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub tool: Tool,
    /// pixels de l'image ; texte : coins de sa boîte ; numéro : `a` est le centre
    pub a: Pos2,
    pub b: Pos2,
    pub texte: String,
    pub encre: Encre,
}

/// Couleur (rang dans `COULEURS`) et épaisseur (1 : celle de l'image) d'une marque.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Encre {
    pub couleur: usize,
    pub k: f32,
}

impl Default for Encre {
    fn default() -> Self {
        Encre { couleur: 0, k: 1.0 }
    }
}

pub const COULEURS: [Color32; 4] = [RED, Color32::from_rgb(250, 204, 21), Color32::from_rgb(22, 163, 74), Color32::from_rgb(37, 99, 235)];

impl Encre {
    pub fn teinte(self) -> Color32 {
        COULEURS[self.couleur.min(COULEURS.len() - 1)]
    }

    /// Écriture posée sur cette couleur.
    fn dessus(self) -> Color32 {
        if self.couleur == 1 { Color32::from_rgb(40, 30, 10) } else { Color32::WHITE }
    }

    /// Surligneur : jaune par défaut, sinon la couleur choisie, éclaircie.
    fn surligneur(self) -> [u32; 3] {
        let c = self.teinte();
        if self.couleur <= 1 { JAUNE } else { [c.r(), c.g(), c.b()].map(|v| (v as u32 + 2 * 255) / 3) }
    }

    pub fn grossir(&mut self, crans: f32) {
        self.k = (self.k * 1.15f32.powf(crans)).clamp(0.4, 4.0);
    }
}

pub const RED: Color32 = Color32::from_rgb(229, 59, 59);
const JAUNE: [u32; 3] = [255, 225, 60];

/// Épaisseur des traits (pixels de l'image), selon sa taille.
pub fn epaisseur(w: u32, h: u32) -> f32 {
    ((w.max(h) as f32) / 400.0).clamp(3.0, 8.0)
}

/// Taille du texte (pixels de l'image).
pub fn corps(w: u32, h: u32) -> f32 {
    epaisseur(w, h) * 7.0
}

/// Taille d'un texte posé, en pixels de l'image.
pub fn taille_texte(ctx: &egui::Context, t: &str, corps: f32) -> Vec2 {
    ctx.layer_painter(egui::LayerId::background()).layout_no_wrap(t.into(), FontId::proportional(corps), RED).size()
}

impl Mark {
    pub fn rect(&self) -> Rect {
        Rect::from_two_pos(self.a, self.b)
    }

    pub fn deplacer(&mut self, d: Vec2) {
        self.a += d;
        self.b += d;
    }

    /// Boîte montrée autour de la marque choisie.
    pub fn boite(&self, ep: f32) -> Rect {
        if self.tool == Tool::Numero { Rect::from_center_size(self.a, Vec2::splat(ep * self.encre.k * 9.0)) } else { self.rect() }
    }

    /// Cadre et ellipse : seulement près du trait, pour atteindre ce qu'ils entourent.
    fn touche(&self, p: Pos2, tol: f32, ep: f32) -> bool {
        let r = self.boite(ep);
        match self.tool {
            Tool::Arrow => {
                let ab = self.b - self.a;
                let t = ((p - self.a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
                p.distance(self.a + ab * t) <= tol + ep * self.encre.k
            }
            Tool::Rect => r.expand(tol).contains(p) && !r.shrink(tol).contains(p),
            Tool::Ellipse => {
                let d = |m: f32| ((p - r.center()) / (r.size() / 2.0 + Vec2::splat(m)).max(Vec2::splat(1.0))).length();
                d(tol) <= 1.0 && d(-tol) >= 1.0
            }
            _ => r.expand(tol / 2.0).contains(p),
        }
    }
}

/// Marque la plus haute sous `p`.
pub fn sous(marks: &[Mark], p: Pos2, tol: f32, ep: f32) -> Option<usize> {
    marks.iter().rposition(|m| m.touche(p, tol, ep))
}

/// Flou et surligneur changent les pixels de l'image.
pub fn change_les_pixels(m: &Mark) -> bool {
    matches!(m.tool, Tool::Blur | Tool::Surligneur)
}

/// Image de base avec les flous et les surlignages.
pub fn fond(base: &[u8], w: u32, h: u32, marks: &[Mark]) -> Vec<u8> {
    let mut img = base.to_vec();
    for m in marks {
        match m.tool {
            Tool::Blur => pixelate(&mut img, w, h, m.rect()),
            Tool::Surligneur => surligner(&mut img, w, h, m.rect(), m.encre.surligneur()),
            _ => {}
        }
    }
    img
}

/// Dessine les autres marques : `o` = place du coin de l'image, `k` = points par pixel de l'image.
pub fn peindre(p: &Painter, marks: &[Mark], o: Pos2, k: f32, ep: f32) {
    let base = ep;
    let e = |q: Pos2| o + q.to_vec2() * k;
    let mut n = 0;
    for m in marks {
        let (a, b) = (e(m.a), e(m.b));
        let (ep, col) = (base * m.encre.k, m.encre.teinte());
        let st = Stroke::new((ep * k).max(1.0), col);
        match m.tool {
            Tool::Rect => {
                p.rect_stroke(Rect::from_two_pos(a, b), ep * k * 0.5, st, egui::StrokeKind::Middle);
            }
            Tool::Ellipse => {
                let r = Rect::from_two_pos(a, b);
                p.add(egui::epaint::EllipseShape::stroke(r.center(), r.size() / 2.0, st));
            }
            Tool::Arrow => {
                let v = b - a;
                let long = v.length();
                if long < 1.0 {
                    continue;
                }
                let u = v / long;
                // pointe pleine, et le trait s'arrête avant son bout (sinon il dépasserait)
                let tete = (st.width * 4.5).min(long * 0.6);
                let cote = vec2(-u.y, u.x) * tete * 0.5;
                p.line_segment([a, b - u * tete * 0.7], st);
                p.circle_filled(a, st.width / 2.0, col);
                p.add(Shape::convex_polygon(vec![b, b - u * tete + cote, b - u * tete - cote], col, Stroke::NONE));
            }
            Tool::Texte => {
                p.text(Rect::from_two_pos(a, b).min, Align2::LEFT_TOP, &m.texte, FontId::proportional(ep * 7.0 * k), col);
            }
            Tool::Numero => {
                n += 1;
                p.circle_filled(a, ep * 4.5 * k, col);
                p.text(a, Align2::CENTER_CENTER, n, FontId::new(ep * 5.5 * k, socle::theme::bold()), m.encre.dessus());
            }
            Tool::Blur | Tool::Surligneur | Tool::Choisir => {}
        }
    }
}

/// Image finale.
pub fn render(base: &[u8], w: u32, h: u32, marks: &[Mark]) -> Vec<u8> {
    let img = fond(base, w, h, marks);
    if marks.iter().all(change_les_pixels) {
        return img;
    }
    rendu::sur_image(img, w, h, |p| peindre(p, marks, pos2(0.0, 0.0), 1.0, epaisseur(w, h)))
}

fn bornes(r: Rect, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let cl = |v: f32, m: u32| (v.max(0.0) as u32).min(m);
    (cl(r.left(), w), cl(r.top(), h), cl(r.right(), w), cl(r.bottom(), h))
}

/// Multiplie par une couleur claire : le texte foncé reste lisible, le blanc prend la couleur.
fn surligner(img: &mut [u8], w: u32, h: u32, r: Rect, teinte: [u32; 3]) {
    let (l, t, r, b) = bornes(r, w, h);
    for y in t..b {
        for x in l..r {
            let o = ((y * w + x) * 4) as usize;
            (0..3).for_each(|c| img[o + c] = (img[o + c] as u32 * teinte[c] / 255) as u8);
        }
    }
}

/// Cache une zone sous une mosaïque. Ses carrés ne disent rien de ce qu'ils couvrent : ils partent de
/// la couleur moyenne de toute la zone et varient au hasard. Une vraie moyenne par carré se lisait encore
/// sur un grand texte, et se retrouvait par essais sur un petit.
fn pixelate(img: &mut [u8], w: u32, h: u32, r: Rect) {
    let (l, t, r, bt) = bornes(r, w, h);
    if r <= l || bt <= t {
        return;
    }
    let n = (r - l) as u64 * (bt - t) as u64;
    let (mut somme, mut carres) = ([0u64; 3], 0u64);
    for y in t..bt {
        for p in img[((y * w + l) * 4) as usize..((y * w + r) * 4) as usize].chunks_exact(4) {
            (0..3).for_each(|c| somme[c] += p[c] as u64);
            let gris = (p[0] as u64 + p[1] as u64 + p[2] as u64) / 3;
            carres += gris * gris;
        }
    }
    let moy = somme.map(|s| (s / n) as i32);
    let gris = (somme.iter().sum::<u64>() / 3 / n) as f64;
    // contraste de la zone, en trois crans : assez pour que la mosaïque s'accorde à l'image
    let ecart = match ((carres as f64 / n as f64) - gris * gris).max(0.0).sqrt() {
        e if e < 12.0 => 8,
        e if e < 45.0 => 20,
        _ => 36,
    };
    let cote = ((r - l).min(bt - t) / 4).clamp(6, 32);
    for y in t..bt {
        for x in l..r {
            let (i, j) = ((x - l) / cote, (y - t) / cote);
            let mut g = (i.wrapping_mul(0x9E37_79B9) ^ j.wrapping_mul(0x85EB_CA6B)).wrapping_add(0x1234_5678);
            g = (g ^ (g >> 15)).wrapping_mul(0x2C1B_3C6D);
            g ^= g >> 12;
            let d = (g % (2 * ecart as u32 + 1)) as i32 - ecart;
            let o = ((y * w + x) * 4) as usize;
            (0..3).for_each(|c| img[o + c] = (moy[c] + d).clamp(0, 255) as u8);
            img[o + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn m(tool: Tool, a: (f32, f32), b: (f32, f32)) -> Mark {
        Mark { tool, a: pos2(a.0, a.1), b: pos2(b.0, b.1), texte: String::new(), encre: Encre::default() }
    }

    #[test]
    fn marques() {
        let (w, h) = (200u32, 120u32);
        let mut base = vec![255u8; (w * h * 4) as usize];
        // damier pour vérifier le flou
        for (i, p) in base.chunks_exact_mut(4).enumerate() {
            if (i % 2) == 0 {
                p[..3].copy_from_slice(&[0, 0, 0]);
            }
        }
        let t = Mark { texte: "Ici".into(), ..m(Tool::Texte, (10.0, 60.0), (60.0, 90.0)) };
        let marks = [m(Tool::Rect, (10.0, 10.0), (50.0, 40.0)), m(Tool::Blur, (160.0, 0.0), (300.0, 100.0)), m(Tool::Surligneur, (60.0, 0.0), (80.0, 20.0)), m(Tool::Ellipse, (90.0, 10.0), (150.0, 50.0)), t, m(Tool::Numero, (120.0, 90.0), (120.0, 90.0))];
        let out = render(&base, w, h, &marks);
        let px = |x: u32, y: u32| &out[((y * w + x) * 4) as usize..][..4];
        let avant = |x: u32, y: u32| &base[((y * w + x) * 4) as usize..][..4];
        let rouge = RED.to_array();
        assert_eq!(px(10, 25), rouge);
        assert_eq!(px(30, 25), avant(30, 25), "intérieur du cadre intact");
        assert_eq!(px(161, 1), px(162, 1), "flouté : bloc uniforme");
        assert_eq!(px(61, 5), [255, 225, 60, 255], "blanc surligné");
        assert_eq!(px(60, 5), [0, 0, 0, 255], "noir surligné : reste noir");
        assert!((87..=93).any(|x| px(x, 30) == rouge), "bord de l'ellipse : {:?}", (87..=93).map(|x| px(x, 30)[0]).collect::<Vec<_>>());
        assert_eq!(px(120, 30), avant(120, 30), "intérieur de l'ellipse intact");
        assert_eq!(px(109, 90), rouge, "pastille du numéro");
        let rouges = |x0: u32, y0: u32, x1: u32, y1: u32| (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| px(x, y) == rouge).count();
        assert!(rouges(10, 60, 60, 90) > 20, "texte dessiné");
        assert_eq!(out.len(), base.len());
    }

    /// D13 : deux textes différents mais de même encre donnent la même mosaïque, au pixel près.
    #[test]
    fn flou_sans_retour() {
        let (w, h) = (240u32, 80u32);
        let zone = m(Tool::Blur, (10.0, 10.0), (230.0, 70.0));
        let dessine = |barres: &[u32]| {
            let mut v = vec![255u8; (w * h * 4) as usize];
            for &x0 in barres {
                for y in 20..60 {
                    for x in x0..x0 + 6 {
                        v[((y * w + x) * 4) as usize..][..3].copy_from_slice(&[0, 0, 0]);
                    }
                }
            }
            fond(&v, w, h, std::slice::from_ref(&zone))
        };
        let dedans = |v: Vec<u8>| -> Vec<u8> { (10..70).flat_map(|y| v[((y * w + 10) * 4) as usize..((y * w + 230) * 4) as usize].to_vec()).collect() };
        let (a, b) = (dedans(dessine(&[20, 60, 100, 180])), dedans(dessine(&[30, 90, 140, 210])));
        assert_eq!(a, b);
        assert!(a.chunks_exact(4).any(|p| p != &a[..4]), "une mosaïque, pas un aplat");
    }

    #[test]
    fn choisir_une_marque() {
        let v = [m(Tool::Numero, (50.0, 50.0), (50.0, 50.0)), m(Tool::Rect, (0.0, 0.0), (100.0, 100.0)), m(Tool::Arrow, (200.0, 0.0), (200.0, 100.0))];
        let s = |x, y| sous(&v, pos2(x, y), 5.0, 3.0);
        assert_eq!(s(50.0, 50.0), Some(0), "à travers le cadre");
        assert_eq!(s(1.0, 40.0), Some(1), "sur le trait du cadre");
        assert_eq!(s(203.0, 50.0), Some(2));
        assert_eq!(s(30.0, 30.0), None);
    }
}
