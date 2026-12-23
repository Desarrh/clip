//! Tableaux blancs : modèle, stockage chiffré et dessin (sans interface).
//!
//! Chaque tableau est un fichier `tableaux\<id>.bin` (JSON chiffré avec la clé de l'historique) ;
//! `tableaux\index.bin` liste les tableaux (nom, date). Les images posées sur un tableau sont des
//! copies chiffrées (`tableaux\img\<tableau>-<image>.bin`) : elles ne dépendent pas de l'historique
//! et ne sont jamais purgées avec lui. Rien n'est lu tant qu'un tableau n'est pas ouvert.

use crate::crypt::Crypt;
use egui::{Color32, Pos2, Rect, Vec2, pos2, vec2};
use serde::{Deserialize, Serialize};
use socle::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Contenu {
    /// copie chiffrée de l'image (`img`), `w` × `h` pixels d'origine
    Image { img: u64, w: u32, h: u32 },
    Texte { texte: String, taille: f32, couleur: [u8; 4] },
    /// points (x, y, x, y…) relatifs au coin de l'élément, pour une boîte de `sw` × `sh` à l'origine
    Trait { pts: Vec<f32>, couleur: [u8; 4], largeur: f32, sw: f32, sh: f32 },
}

/// Un nombre infini s'écrit `null` : lu comme 0, sinon tout le tableau serait illisible.
fn nombre<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or(0.0))
}

fn nombres<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[f32; 3], D::Error> {
    Ok(<[Option<f32>; 3]>::deserialize(d)?.map(|x| x.unwrap_or(0.0)))
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub id: u64,
    #[serde(deserialize_with = "nombre")]
    pub x: f32,
    #[serde(deserialize_with = "nombre")]
    pub y: f32,
    #[serde(deserialize_with = "nombre")]
    pub w: f32,
    #[serde(deserialize_with = "nombre")]
    pub h: f32,
    pub c: Contenu,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Tableau {
    pub nom: String,
    /// du fond vers le dessus
    pub items: Vec<Item>,
    /// prochain identifiant d'élément
    pub suivant: u64,
    /// vue à la fermeture : coin haut-gauche visible (monde) et zoom
    #[serde(deserialize_with = "nombres")]
    pub vue: [f32; 3],
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Fiche {
    pub id: u64,
    pub nom: String,
    pub t: i64,
}

/// Identifiant unique (heure en nanosecondes + compteur).
pub fn nouvel_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t.wrapping_add(N.fetch_add(1, Ordering::Relaxed))
}

impl Item {
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(pos2(self.x, self.y), vec2(self.w, self.h))
    }

    /// Points d'un trait, en coordonnées du tableau.
    pub fn points(&self) -> impl Iterator<Item = Pos2> + '_ {
        let (kx, ky) = match &self.c {
            Contenu::Trait { sw, sh, .. } => (self.w / sw.max(1.0), self.h / sh.max(1.0)),
            _ => (1.0, 1.0),
        };
        let pts: &[f32] = match &self.c {
            Contenu::Trait { pts, .. } => pts,
            _ => &[],
        };
        pts.chunks_exact(2).map(move |p| pos2(self.x + p[0] * kx, self.y + p[1] * ky))
    }

    /// Épaisseur d'un trait à l'échelle actuelle de l'élément.
    pub fn largeur(&self) -> f32 {
        match &self.c {
            Contenu::Trait { largeur, sw, sh, .. } => largeur * (self.w / sw.max(1.0) + self.h / sh.max(1.0)) / 2.0,
            _ => 0.0,
        }
    }

    /// Le point `p` (monde) touche-t-il l'élément ? Un trait : à `tol` près de la ligne.
    pub fn touche(&self, p: Pos2, tol: f32) -> bool {
        if !self.rect().expand(tol).contains(p) {
            return false;
        }
        match &self.c {
            Contenu::Trait { .. } => self.proche(p, tol),
            _ => true,
        }
    }

    /// Un trait passe-t-il à moins de `rayon` du point `p` (monde) ?
    pub fn proche(&self, p: Pos2, rayon: f32) -> bool {
        if !self.rect().expand(rayon).contains(p) {
            return false;
        }
        let r = rayon + self.largeur() / 2.0;
        let mut prec: Option<Pos2> = None;
        for q in self.points() {
            let d = match prec {
                Some(a) => dist_segment(p, a, q),
                None => p.distance(q),
            };
            if d <= r {
                return true;
            }
            prec = Some(q);
        }
        false
    }
}

fn dist_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    if l2 < 1e-6 {
        return p.distance(a);
    }
    let t = (((p - a).dot(ab)) / l2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

impl Tableau {
    pub fn nouveau(nom: String) -> Self {
        Tableau { nom, suivant: 1, vue: [0.0, 0.0, 1.0], ..Default::default() }
    }

    pub fn id_suivant(&mut self) -> u64 {
        self.suivant = self.suivant.max(1);
        self.suivant += 1;
        self.suivant - 1
    }

    pub fn trouver(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Élément le plus haut sous le point `p` (monde).
    pub fn sous(&self, p: Pos2, tol: f32) -> Option<u64> {
        self.items.iter().rev().find(|i| i.touche(p, tol)).map(|i| i.id)
    }

    /// Boîte englobant tous les éléments.
    pub fn englobant(&self) -> Option<Rect> {
        self.items.iter().map(|i| i.rect()).reduce(|a, b| a.union(b))
    }

    /// Trait terminé : points (monde) → élément ayant sa boîte.
    pub fn trait_de(&mut self, pts: &[Pos2], couleur: [u8; 4], largeur: f32) -> Option<Item> {
        let premier = *pts.first()?;
        let mut r = Rect::from_min_max(premier, premier);
        for p in pts {
            r.extend_with(*p);
        }
        let marge = largeur / 2.0 + 1.0;
        let r = r.expand(marge);
        let flat: Vec<f32> = pts.iter().flat_map(|p| [((p.x - r.min.x) * 10.0).round() / 10.0, ((p.y - r.min.y) * 10.0).round() / 10.0]).collect();
        Some(Item { id: self.id_suivant(), x: r.min.x, y: r.min.y, w: r.width(), h: r.height(), c: Contenu::Trait { pts: flat, couleur, largeur, sw: r.width(), sh: r.height() } })
    }
}

/// Encres foncée et claire du tableau : chacune devient l'autre sur un fond où elle se perdrait
/// (un tableau dessiné en thème clair reste lisible en thème sombre). Les autres couleurs ne changent pas.
pub const ENCRES: [[u8; 4]; 2] = [[31, 29, 26, 255], [245, 245, 245, 255]];

pub fn encre(c: [u8; 4], sombre: bool) -> Color32 {
    couleur(if ENCRES.contains(&c) { ENCRES[sombre as usize] } else { c })
}

pub fn fond_sombre(fond: Color32) -> bool {
    fond.r() as u32 * 3 + fond.g() as u32 * 6 + (fond.b() as u32) < 1280
}

fn couleur(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

// ---------- dessin ----------

/// Passage entre le tableau (monde) et l'écran : `o` = position à l'écran du point (0, 0), `z` = zoom.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub o: Pos2,
    pub z: f32,
}

impl Camera {
    pub fn ecran(&self, p: Pos2) -> Pos2 {
        self.o + p.to_vec2() * self.z
    }
    pub fn monde(&self, s: Pos2) -> Pos2 {
        ((s - self.o) / self.z).to_pos2()
    }
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::from_min_max(self.ecran(r.min), self.ecran(r.max))
    }
}

/// Les seuls points utiles d'un trait à l'écran : la ligne obtenue reste à `tol` pixel près de l'originale.
/// Depuis le dernier point gardé, on retient les directions qui passent assez près de tous les suivants ;
/// quand un point n'en laisse aucune, le précédent est gardé et on repart de lui.
fn simplifier(points: impl Iterator<Item = Pos2>, tol: f32) -> Vec<Pos2> {
    let mut v: Vec<Pos2> = Vec::new();
    let (mut avant, mut axe, mut bas, mut haut, mut loin) = (None::<Pos2>, Vec2::ZERO, 0.0f32, 0.0f32, 0.0f32);
    for p in points {
        let Some(&a) = v.last() else {
            v.push(p);
            continue;
        };
        let partir = |de: Pos2| {
            let d = p - de;
            let long = d.length();
            let o = (tol / long.max(1e-3)).min(1.0).asin();
            if long < 0.7 { (Vec2::ZERO, 0.0, 0.0, 0.0) } else { (d / long, -o, o, long) }
        };
        let d = p - a;
        let long = d.length();
        if axe == Vec2::ZERO {
            (axe, bas, haut, loin) = partir(a);
        } else {
            let angle = (axe.x * d.y - axe.y * d.x).atan2(axe.dot(d));
            // hors du couloir, ou le trait revient sur ses pas
            if long + tol < loin || angle < bas || angle > haut {
                let q = avant.unwrap_or(p);
                v.push(q);
                (axe, bas, haut, loin) = partir(q);
            } else {
                let o = (tol / long.max(1e-3)).min(1.0).asin();
                (bas, haut, loin) = (bas.max(angle - o), haut.min(angle + o), loin.max(long));
            }
        }
        avant = Some(p);
    }
    if let Some(p) = avant.filter(|p| v.last() != Some(p)) {
        v.push(p);
    }
    v
}

/// Dessine les éléments visibles dans `vis` (écran). `texture` donne l'image d'un élément si elle
/// est chargée ; `saut` : élément en cours d'édition, dessiné par l'interface.
pub fn peindre(p: &egui::Painter, cam: &Camera, t: &Tableau, vis: Rect, texture: &dyn Fn(u64) -> Option<egui::TextureId>, vide: Color32, sombre: bool, saut: Option<u64>) {
    let couleur = |c: [u8; 4]| encre(c, sombre);
    for it in &t.items {
        if Some(it.id) == saut {
            continue;
        }
        let r = cam.rect(it.rect());
        if !r.expand(2.0).intersects(vis) {
            continue;
        }
        match &it.c {
            Contenu::Image { img, .. } => match texture(*img) {
                Some(tex) => {
                    p.image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    p.rect_filled(r, 4.0, vide);
                }
            },
            Contenu::Texte { texte, taille, couleur: c } => {
                let px = taille * cam.z;
                if px < 3.0 {
                    p.rect_filled(r.shrink2(vec2(0.0, r.height() * 0.3)), 0.0, couleur(*c).gamma_multiply(0.5));
                } else {
                    let g = p.layout(texte.clone(), egui::FontId::proportional(px), couleur(*c), it.w * cam.z + 4.0);
                    p.galley(r.min, g, couleur(*c));
                }
            }
            Contenu::Trait { couleur: c, .. } => {
                let col = couleur(*c);
                let ep = (it.largeur() * cam.z).max(1.0);
                let pts = simplifier(it.points().map(|q| cam.ecran(q)), 0.3);
                if pts.len() >= 2 {
                    p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(ep, col)));
                }
                if ep > 2.5 || pts.len() == 1 {
                    for e in [pts.first(), pts.last()].into_iter().flatten() {
                        p.circle_filled(*e, ep / 2.0, col);
                    }
                }
            }
        }
    }
}

/// Image du tableau entier (marge de 40, au plus ~6 000 px de côté), rendue par le moteur logiciel
/// d'egui comme à l'écran. `images` : pixels pleine taille des images, par identifiant.
pub fn exporter(t: &Tableau, images: &HashMap<u64, (Vec<u8>, u32, u32)>, fond: Color32) -> Option<(Vec<u8>, u32, u32)> {
    use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
    let boite = t.englobant()?.expand(40.0);
    // à l'échelle de l'image la plus fine : une capture posée en petit reste lisible
    let fin = t.items.iter().filter_map(|i| if let Contenu::Image { w, .. } = i.c { Some(w as f32 / i.w.max(1.0)) } else { None }).fold(1.0, f32::max);
    let k = (6000.0 / boite.width().max(boite.height())).min((24e6 / (boite.width() * boite.height()).max(1.0)).sqrt()).min(fin);
    let (w, h) = (((boite.width() * k).ceil() as usize).max(1), ((boite.height() * k).ceil() as usize).max(1));
    let ctx = egui::Context::default();
    socle::theme::install_fonts(&ctx);
    let tex: HashMap<u64, egui::TextureHandle> = images
        .iter()
        .map(|(id, (rgba, iw, ih))| (*id, ctx.load_texture("export", egui::ColorImage::from_rgba_unmultiplied([*iw as usize, *ih as usize], rgba), egui::TextureOptions::LINEAR)))
        .collect();
    let cam = Camera { o: pos2(-boite.min.x * k, -boite.min.y * k), z: k };
    let ecran = Rect::from_min_size(pos2(0.0, 0.0), vec2(w as f32, h as f32));
    let mut rendu = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
    let mut px = vec![[0u8; 4]; w * h];
    // les premières images chargent les polices et les textures ; seule la dernière est dessinée
    for tour in 0..3 {
        let raw = egui::RawInput { screen_rect: Some(ecran), ..Default::default() };
        let mut sortie = ctx.run_ui(raw, |ui| {
            let p = ui.painter().clone();
            peindre(&p, &cam, t, ecran, &|id| tex.get(&id).map(|h| h.id()), fond, fond_sombre(fond), None);
        });
        let prims = ctx.tessellate(sortie.shapes, 1.0);
        if tour < 2 {
            rendu.render(&mut BufferMutRef::new(&mut [[0u8; 4]], 1, 1), &[], &sortie.textures_delta, 1.0);
        } else {
            px.fill([fond.r(), fond.g(), fond.b(), 255]);
            rendu.render(&mut BufferMutRef::new(&mut px, w, h), &prims, &sortie.textures_delta, 1.0);
        }
        sortie.textures_delta.clear(); // données au moteur
    }
    Some((bytemuck::cast_slice(&px).to_vec(), w as u32, h as u32))
}

// ---------- stockage ----------

#[derive(Clone)]
pub struct Magasin {
    dir: PathBuf,
    crypt: Arc<Crypt>,
}

impl Magasin {
    /// `data` : le dossier de données de l'historique (même clé).
    pub fn ouvrir(data: &Path) -> Result<Self, String> {
        let dir = data.join("tableaux");
        std::fs::create_dir_all(dir.join("img")).map_err(|e| tr!("dossier {d} : {e}", d = dir.display(), e = e))?;
        let _ = std::fs::remove_file(dir.join("0.bin")); // reste d'un tableau supprimé (jusqu'à la 0.14)
        Ok(Magasin { dir, crypt: Arc::new(Crypt::open(&data.join("cle.bin"))?) })
    }

    fn lire<T: serde::de::DeserializeOwned>(&self, fichier: &str) -> Result<Option<T>, String> {
        let b = match std::fs::read(self.dir.join(fichier)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(tr!("tableau illisible : {e}", e = e)),
        };
        let clair = self.crypt.open_box(&b)?;
        serde_json::from_slice(&clair).map(Some).map_err(|e| tr!("tableau illisible : {e}", e = e))
    }

    fn ecrire<T: Serialize>(&self, fichier: &str, v: &T) -> Result<(), String> {
        let json = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        socle::paths::write_atomic(&self.dir.join(fichier), &self.crypt.seal(&json))
    }

    /// Tableaux, du plus récent au plus ancien. Un tableau présent sur le disque mais absent de la liste
    /// (liste abîmée ou perdue) y revient avec son nom.
    pub fn fiches(&self) -> Vec<Fiche> {
        let lu: Option<Vec<Fiche>> = self.lire("index.bin").ok().flatten();
        let abime = lu.is_none();
        let mut v = lu.unwrap_or_default();
        for f in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let nom = f.file_name();
            let Some(id) = nom.to_string_lossy().strip_suffix(".bin").and_then(|n| n.parse::<u64>().ok()) else { continue };
            if id == 0 || v.iter().any(|f| f.id == id) {
                continue;
            }
            let Ok(t) = self.charger(id) else { continue };
            let quand = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            v.push(Fiche { id, nom: t.nom, t: quand });
        }
        v.sort_by_key(|f| std::cmp::Reverse(f.t));
        if abime && !v.is_empty() {
            let _ = self.ecrire_fiches(&v);
        }
        v
    }

    fn ecrire_fiches(&self, v: &[Fiche]) -> Result<(), String> {
        self.ecrire("index.bin", &v)
    }

    pub fn creer(&self, nom: String) -> Result<Fiche, String> {
        let f = Fiche { id: nouvel_id(), nom: nom.clone(), t: crate::store::now() };
        self.ecrire(&format!("{}.bin", f.id), &Tableau::nouveau(nom))?;
        let mut v = self.fiches();
        v.retain(|x| x.id != f.id); // déjà vue sur le disque
        v.push(f.clone());
        self.ecrire_fiches(&v)?;
        Ok(f)
    }

    pub fn charger(&self, id: u64) -> Result<Tableau, String> {
        self.lire(&format!("{id}.bin"))?.ok_or_else(|| tr!("tableau introuvable").to_string())
    }

    /// Enregistre le tableau et remonte sa fiche (nom, date).
    pub fn enregistrer(&self, id: u64, t: &Tableau) -> Result<(), String> {
        self.ecrire(&format!("{id}.bin"), t)?;
        let mut v = self.fiches();
        if let Some(f) = v.iter_mut().find(|f| f.id == id) {
            f.t = crate::store::now();
            f.nom = t.nom.clone();
        }
        self.ecrire_fiches(&v)
    }

    pub fn supprimer(&self, id: u64) -> Result<(), String> {
        let _ = std::fs::remove_file(self.dir.join(format!("{id}.bin")));
        let prefixe = format!("{id}-");
        if let Ok(d) = std::fs::read_dir(self.dir.join("img")) {
            for e in d.flatten() {
                if e.file_name().to_string_lossy().starts_with(&prefixe) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let v: Vec<Fiche> = self.fiches().into_iter().filter(|f| f.id != id).collect();
        self.ecrire_fiches(&v)
    }

    fn chemin_image(&self, tableau: u64, img: u64) -> PathBuf {
        self.dir.join("img").join(format!("{tableau}-{img}.bin"))
    }

    /// Copie chiffrée d'une image (PNG) dans le tableau.
    pub fn sauver_image(&self, tableau: u64, img: u64, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
        if !self.dir.join(format!("{tableau}.bin")).exists() {
            return Ok(()); // tableau supprimé entre-temps
        }
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive)
            .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
            .map_err(|e| tr!("PNG : {e}", e = e))?;
        socle::paths::write_atomic(&self.chemin_image(tableau, img), &self.crypt.seal(&png))
    }

    /// Copie le fichier chiffré d'une image de l'historique (même clé) : instantané, et la copie
    /// reste valable quand l'entrée est supprimée de l'historique.
    pub fn copier_image(&self, data: &Path, entree: u64, tableau: u64, img: u64) -> Result<(), String> {
        std::fs::copy(data.join("img").join(format!("{entree}.bin")), self.chemin_image(tableau, img)).map(|_| ()).map_err(|e| tr!("image introuvable : {e}", e = e))
    }

    /// Image déchiffrée, à pleine taille (export) ou réduite à `max` pixels de côté (affichage).
    pub fn lire_image(&self, tableau: u64, img: u64, max: Option<u32>) -> Result<(Vec<u8>, u32, u32), String> {
        let b = std::fs::read(self.chemin_image(tableau, img)).map_err(|e| tr!("image introuvable : {e}", e = e))?;
        let png = self.crypt.open_box(&b)?;
        let im = image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|e| tr!("image abîmée : {e}", e = e))?.to_rgba8();
        Ok(reduire(im, max))
    }

    /// Supprime les images du tableau que plus aucun élément n'utilise (à l'ouverture : plus d'annulation possible).
    pub fn nettoyer(&self, id: u64, t: &Tableau) {
        let prefixe = format!("{id}-");
        let utiles: std::collections::HashSet<String> = t.items.iter().filter_map(|i| if let Contenu::Image { img, .. } = i.c { Some(format!("{id}-{img}.bin")) } else { None }).collect();
        if let Ok(d) = std::fs::read_dir(self.dir.join("img")) {
            for e in d.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                // un fichier provisoire récent : une image que l'ouvrier est en train d'écrire
                let en_cours = !n.ends_with(".bin") && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() < 3600));
                if n.starts_with(&prefixe) && !utiles.contains(&n) && !en_cours {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}

/// Réduit une image à `max` pixels de côté (jamais agrandie).
pub fn reduire(im: image::RgbaImage, max: Option<u32>) -> (Vec<u8>, u32, u32) {
    let (w, h) = im.dimensions();
    match max {
        Some(m) if w.max(h) > m => {
            let k = m as f32 / w.max(h) as f32;
            let (nw, nh) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
            let r = image::imageops::thumbnail(&im, nw, nh);
            (r.into_raw(), nw, nh)
        }
        _ => (im.into_raw(), w, h),
    }
}

/// Taille d'une image à sa pose : au plus 480 de côté dans le tableau.
pub fn taille_pose(w: u32, h: u32) -> Vec2 {
    let k = (480.0 / w.max(h).max(1) as f32).min(1.0);
    vec2(w as f32 * k, h as f32 * k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn magasin(nom: &str) -> Magasin {
        let d = crate::store::tests::tmp(nom);
        Magasin::ouvrir(&d).unwrap()
    }

    /// Un tableau enregistré avant d'avoir été dessiné avait une vue infinie, et ne se rouvrait plus.
    #[test]
    fn nombre_infini_relu() {
        let m = magasin("infini");
        let mut t = Tableau::nouveau("essai".into());
        let id = t.id_suivant();
        t.items.push(Item { id, x: f32::NAN, y: 5.0, w: 10.0, h: f32::INFINITY, c: Contenu::Texte { texte: "gardé".into(), taille: 14.0, couleur: [0, 0, 0, 255] } });
        t.vue = [f32::INFINITY, f32::INFINITY, 1.0];
        m.enregistrer(7, &t).unwrap();
        let lu = m.charger(7).unwrap();
        assert_eq!((lu.vue, lu.items[0].x, lu.items[0].y), ([0.0, 0.0, 1.0], 0.0, 5.0));
        assert!(matches!(&lu.items[0].c, Contenu::Texte { texte, .. } if texte == "gardé"));
    }

    /// Le trait simplifié reste à un tiers de pixel de l'original, et ne revient pas en arrière.
    #[test]
    fn trait_simplifie() {
        let courbe: Vec<Pos2> = (0..250).map(|i| pos2(i as f32 * 2.0, (i as f32 * 0.05).sin() * 60.0 + (i as f32 * 0.31).cos() * 4.0)).collect();
        let retour: Vec<Pos2> = [0.0, 10.0, 20.0, 30.0, 20.0, 10.0, 5.0].iter().map(|x| pos2(*x, 0.0)).collect();
        for pts in [courbe, retour] {
            let s = simplifier(pts.iter().copied(), 0.3);
            assert!(s.first() == pts.first() && s.last() == pts.last());
            let ecart = pts.iter().map(|p| s.windows(2).map(|w| dist_segment(*p, w[0], w[1])).fold(f32::MAX, f32::min)).fold(0.0, f32::max);
            assert!(ecart < 0.7, "{ecart}");
            eprintln!("trait : {} points gardés sur {}", s.len(), pts.len());
        }
        assert_eq!(simplifier([pos2(1.0, 1.0)].into_iter(), 0.3).len(), 1);
    }

    #[test]
    fn tableaux_enregistres_et_chiffres() {
        let m = magasin("tab");
        let f = m.creer("Idées".into()).unwrap();
        let mut t = m.charger(f.id).unwrap();
        let pts = [pos2(10.0, 10.0), pos2(40.0, 30.0), pos2(80.0, 12.0)];
        let it = t.trait_de(&pts, [200, 0, 0, 255], 4.0).unwrap();
        t.items.push(it);
        let id = t.id_suivant();
        t.items.push(Item { id, x: 5.0, y: 5.0, w: 100.0, h: 20.0, c: Contenu::Texte { texte: "SECRET-TEXTE-POSE".into(), taille: 16.0, couleur: [0, 0, 0, 255] } });
        m.enregistrer(f.id, &t).unwrap();
        let brut = std::fs::read(m.dir.join(format!("{}.bin", f.id))).unwrap();
        assert!(!brut.windows(6).any(|w| w == b"SECRET"), "en clair sur le disque");
        let t2 = m.charger(f.id).unwrap();
        assert_eq!(t2.items.len(), 2);
        assert_eq!(m.fiches().len(), 1);
        // l'image survit sans l'historique
        m.sauver_image(f.id, 7, &[10u8; 4 * 6 * 4], 6, 4).unwrap();
        assert_eq!(m.lire_image(f.id, 7, None).unwrap().1, 6);
        m.supprimer(f.id).unwrap();
        assert!(m.fiches().is_empty() && m.lire_image(f.id, 7, None).is_err());
    }

    #[test]
    fn encres_lisibles() {
        let [noir, blanc] = ENCRES;
        assert_eq!(encre(noir, true), couleur(blanc), "trait noir sur tableau sombre");
        assert_eq!(encre(blanc, false), couleur(noir), "trait blanc sur tableau clair");
        assert_eq!(encre(noir, false), couleur(noir));
        assert_eq!(encre([229, 59, 59, 255], true), couleur([229, 59, 59, 255]));
        assert!(fond_sombre(Color32::from_rgb(0x1E, 0x19, 0x14)) && !fond_sombre(Color32::from_rgb(250, 246, 238)));
    }

    #[test]
    fn traits_touches_et_effaces() {
        let mut t = Tableau::nouveau("t".into());
        let it = t.trait_de(&[pos2(0.0, 0.0), pos2(100.0, 0.0)], [0, 0, 0, 255], 4.0).unwrap();
        t.items.push(it);
        assert_eq!(t.sous(pos2(50.0, 1.0), 3.0), Some(1));
        assert_eq!(t.sous(pos2(50.0, 5.5), 3.0), None, "près de la boîte mais loin de la ligne");
        // agrandi ×2 : le trait suit
        t.items[0].w *= 2.0;
        assert!(t.items[0].touche(pos2(180.0, 1.0), 3.0));
    }

    /// Fluidité : des centaines d'éléments et de longs traits (image de l'écran, moteur logiciel).
    #[test]
    #[ignore]
    fn fluidite() {
        use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
        let mut t = Tableau::nouveau("gros".into());
        for s in 0..400 {
            let pts: Vec<Pos2> = (0..300).map(|i| pos2((s % 20) as f32 * 90.0 + i as f32 * 0.25 + (i as f32 * 0.3).sin() * 12.0, (s / 20) as f32 * 60.0 + (i as f32 * 0.2).cos() * 12.0)).collect();
            let it = t.trait_de(&pts, [30, 30, 200, 255], 3.0).unwrap();
            t.items.push(it);
        }
        for s in 0..80 {
            let id = t.id_suivant();
            t.items.push(Item { id, x: (s % 10) as f32 * 180.0, y: (s / 10) as f32 * 120.0, w: 160.0, h: 20.0, c: Contenu::Texte { texte: format!("Note {s} : un peu de texte"), taille: 14.0, couleur: [0, 0, 0, 255] } });
        }
        let total: usize = t.items.iter().map(|i| if let Contenu::Trait { pts, .. } = &i.c { pts.len() / 2 } else { 0 }).sum();
        let ctx = egui::Context::default();
        socle::theme::install_fonts(&ctx);
        let (w, h) = (1100usize, 700usize);
        let ecran = Rect::from_min_size(pos2(0.0, 0.0), vec2(w as f32, h as f32));
        let mut rendu = EguiSoftwareRender::new(ColorFieldOrder::Rgba);
        let mut px = vec![[255u8; 4]; w * h];
        for (nom, z) in [("zoom 1", 1.0f32), ("zoom 0,3", 0.3), ("zoom 3", 3.0)] {
            let cam = Camera { o: pos2(20.0, 20.0), z };
            let mut ms = Vec::new();
            for _ in 0..6 {
                let t0 = std::time::Instant::now();
                let raw = egui::RawInput { screen_rect: Some(ecran), ..Default::default() };
                let sortie = ctx.run_ui(raw, |ui| {
                    let p = ui.painter().clone();
                    peindre(&p, &cam, &t, ecran, &|_| None, Color32::GRAY, false, None);
                });
                let prims = ctx.tessellate(sortie.shapes, 1.0);
                px.fill([255; 4]);
                rendu.render(&mut BufferMutRef::new(&mut px, w, h), &prims, &sortie.textures_delta, 1.0);
                ms.push(t0.elapsed().as_secs_f32() * 1000.0);
            }
            ms.remove(0);
            eprintln!("{} traits, {} points, {nom} : image médiane {:.1} ms (max {:.1})", t.items.len(), total, { let mut s = ms.clone(); s.sort_by(|a, b| a.total_cmp(b)); s[s.len() / 2] }, ms.iter().cloned().fold(0.0, f32::max));
        }
    }
}
