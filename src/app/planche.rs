//! Interface des tableaux blancs : on y colle (Ctrl+V) ou dépose des éléments de l'historique, on
//! dessine au crayon, on écrit du texte. Rien n'est chargé tant qu'un tableau n'est pas ouvert ;
//! il est enregistré tout seul (chiffré) un instant après chaque changement.

use super::fil::{cr, f, fb, icone, texte};
use super::{App, Job, Wake};
use crate::clip::Data;
use crate::store::Kind;
use crate::tableau::{self, Camera, Contenu, Fiche, Item, Magasin, Tableau};
use egui::{Align2, Color32, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::Icon;
use socle::theme::{Palette, anim};
use socle::tr;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Outil {
    Choisir,
    Crayon,
    Gomme,
    Texte,
}

pub(super) enum Op {
    Ajout(usize, Item),
    Retrait(usize, Item),
    Modif(Item, Item),
}

pub(super) enum Geste {
    Deplace { id: u64, avant: Item, depart: Pos2 },
    Redim { id: u64, avant: Item, depart: Pos2 },
    Vue,
    Trait,
    Gomme(Vec<Op>),
}

pub(super) struct Edition {
    /// élément édité (déjà posé) ou nouveau
    id: u64,
    nouveau: bool,
    texte: String,
    pos: Pos2,
    taille: f32,
    couleur: [u8; 4],
    /// largeur de retour à la ligne (texte collé ou redimensionné)
    largeur: Option<f32>,
    focus: bool,
}

/// Travail pour le fil de fond (priorité basse) : images et export.
pub enum Tache {
    Lire { board: u64, img: u64 },
    Poser { board: u64, img: u64, rgba: Vec<u8>, w: u32, h: u32 },
    Histoire { board: u64, img: u64, entree: u64 },
    Exporter { board: u64, t: Tableau, copier: bool, fond: Color32 },
}

const COULEURS: [[u8; 4]; 8] = [tableau::ENCRES[0], tableau::ENCRES[1], [229, 59, 59, 255], [245, 158, 11, 255], [22, 163, 74, 255], [37, 99, 235, 255], [124, 58, 237, 255], [107, 114, 128, 255]];

pub struct Planche {
    pub(super) mag: Magasin,
    pub(super) wake: Wake,
    pub(super) taches: Option<Sender<Tache>>,
    pub(super) ouvrier: Option<std::thread::JoinHandle<()>>,
    pub(super) fiches: Vec<Fiche>,
    pub(super) id: u64,
    pub t: Tableau,
    pub(super) cam: Camera,
    pub(super) vue_a_poser: bool,
    pub(super) outil: Outil,
    pub(super) couleur: [u8; 4],
    pub(super) taille: f32,
    pub(super) sel: Option<u64>,
    pub(super) en_cours: Vec<Pos2>,
    pub(super) geste: Option<Geste>,
    pub(super) edition: Option<Edition>,
    pub(super) annuler: Vec<Vec<Op>>,
    pub(super) refaire: Vec<Vec<Op>>,
    pub(super) sale: Option<Instant>,
    pub(super) ecriture: Option<std::thread::JoinHandle<()>>,
    pub(super) tex: HashMap<u64, egui::TextureHandle>,
    pub(super) demandees: HashSet<u64>,
    pub(super) tiroir: bool,
    pub(super) nom_edit: String,
    pub(super) suppr: bool,
    pub(super) canvas: Rect,
}

impl Planche {
    /// `avant` : l'ouvrier du tableau fermé juste avant, dont les images doivent d'abord être écrites.
    fn nouvelle(mag: Magasin, dir: &std::path::Path, wake: Wake, fiches: Vec<Fiche>, id: u64, t: Tableau, sombre: bool, avant: Option<std::thread::JoinHandle<()>>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<Tache>();
        let (m2, dir2, w2) = (mag.clone(), dir.to_path_buf(), wake.clone());
        // tout de suite, jamais en fond : une image posée entre-temps y passerait
        mag.nettoyer(id, &t);
        let ouvrier = std::thread::Builder::new()
            .name("tableau".into())
            .spawn(move || {
                if let Some(h) = avant {
                    let _ = h.join();
                }
                travail(m2, dir2, w2, rx)
            })
            .ok();
        let nom = t.nom.clone();
        Planche {
            mag,
            wake,
            taches: Some(tx),
            ouvrier,
            fiches,
            id,
            t,
            cam: Camera { o: pos2(0.0, 0.0), z: 1.0 },
            vue_a_poser: true,
            outil: Outil::Crayon,
            couleur: if sombre { COULEURS[1] } else { COULEURS[0] },
            taille: 4.0,
            sel: None,
            en_cours: Vec::new(),
            geste: None,
            edition: None,
            annuler: Vec::new(),
            refaire: Vec::new(),
            sale: None,
            ecriture: None,
            tex: HashMap::new(),
            demandees: HashSet::new(),
            tiroir: true,
            nom_edit: nom,
            suppr: false,
            canvas: Rect::NOTHING,
        }
    }

    fn envoyer(&self, t: Tache) {
        if let Some(tx) = &self.taches {
            let _ = tx.send(t);
        }
    }

    /// Une action (groupe d'opérations) à annuler ; efface le « rétablir ».
    fn pousser(&mut self, ops: Vec<Op>) {
        if ops.is_empty() {
            return;
        }
        self.annuler.push(ops);
        if self.annuler.len() > 200 {
            self.annuler.remove(0);
        }
        self.refaire.clear();
        self.sale = Some(Instant::now());
    }

    fn ajouter(&mut self, it: Item) {
        let id = it.id;
        self.t.items.push(it.clone());
        let i = self.t.items.len() - 1;
        self.pousser(vec![Op::Ajout(i, it)]);
        self.sel = Some(id);
    }

    fn retirer(&mut self, id: u64) -> Option<Op> {
        let i = self.t.items.iter().position(|x| x.id == id)?;
        let it = self.t.items.remove(i);
        if self.sel == Some(id) {
            self.sel = None;
        }
        Some(Op::Retrait(i, it))
    }

    fn remplacer(&mut self, it: &Item) {
        if let Some(x) = self.t.items.iter_mut().find(|x| x.id == it.id) {
            *x = it.clone();
        }
    }

    fn defaire(&mut self) {
        let Some(ops) = self.annuler.pop() else { return };
        for op in ops.iter().rev() {
            match op {
                Op::Ajout(_, it) => {
                    self.retirer(it.id);
                }
                Op::Retrait(i, it) => {
                    let i = (*i).min(self.t.items.len());
                    self.t.items.insert(i, it.clone());
                }
                Op::Modif(avant, _) => self.remplacer(avant),
            }
        }
        self.refaire.push(ops);
        self.sale = Some(Instant::now());
    }

    fn rejouer(&mut self) {
        let Some(ops) = self.refaire.pop() else { return };
        for op in ops.iter() {
            match op {
                Op::Ajout(i, it) => {
                    let i = (*i).min(self.t.items.len());
                    self.t.items.insert(i, it.clone());
                }
                Op::Retrait(_, it) => {
                    self.retirer(it.id);
                }
                Op::Modif(_, apres) => self.remplacer(apres),
            }
        }
        self.annuler.push(ops);
        self.sale = Some(Instant::now());
    }

    /// Texte posé en `au` (monde), à la largeur de 360 au plus.
    fn poser_texte(&mut self, ctx: &egui::Context, texte: &str, au: Pos2) {
        let texte: String = texte.chars().take(20_000).collect();
        if texte.trim().is_empty() {
            return;
        }
        let taille = 16.0;
        let g = ctx.layer_painter(egui::LayerId::background()).layout(texte.clone(), egui::FontId::proportional(taille), Color32::BLACK, 360.0);
        let id = self.t.id_suivant();
        self.ajouter(Item { id, x: au.x, y: au.y, w: g.size().x.ceil(), h: g.size().y.ceil(), c: Contenu::Texte { texte, taille, couleur: self.couleur } });
    }

    /// Image posée centrée sur `au` ; l'ouvrier la copie (chiffrée) dans le tableau.
    fn poser_image(&mut self, tache: impl FnOnce(&Magasin, u64, u64) -> Tache, w: u32, h: u32, au: Pos2) {
        let img = tableau::nouvel_id();
        let s = tableau::taille_pose(w, h);
        let id = self.t.id_suivant();
        let tache = tache(&self.mag, self.id, img);
        self.envoyer(tache);
        self.ajouter(Item { id, x: au.x - s.x / 2.0, y: au.y - s.y / 2.0, w: s.x, h: s.y, c: Contenu::Image { img, w, h } });
    }

    fn enregistrer(&mut self, maintenant: bool) {
        self.sale = None;
        if self.id == 0 {
            return; // tableau qu'on vient de supprimer
        }
        // pas encore dessiné : la vue enregistrée reste
        if self.canvas.is_finite() && !self.vue_a_poser {
            let o = self.cam.monde(self.canvas.min);
            self.t.vue = [o.x, o.y, self.cam.z];
        }
        if let Some(h) = self.ecriture.take() {
            let _ = h.join();
        }
        let (mag, id, t, wake) = (self.mag.clone(), self.id, self.t.clone(), self.wake.clone());
        let ecrire = move || {
            if let Err(e) = mag.enregistrer(id, &t) {
                wake(Job::Info(tr!("Non enregistré : {e}", e = e), true));
            }
        };
        if maintenant {
            ecrire();
        } else {
            self.ecriture = std::thread::Builder::new().name("tableau-ecriture".into()).spawn(ecrire).ok();
        }
    }

    /// Enregistre le tableau. Son ouvrier finit seul les images en attente : on le rend, pour l'attendre
    /// avant de quitter ou de relire un tableau.
    fn terminer(&mut self) -> Option<std::thread::JoinHandle<()>> {
        self.taches = None;
        if let Some(h) = self.ecriture.take() {
            let _ = h.join();
        }
        if self.sale.is_some() || self.edition.is_some() {
            self.enregistrer(true);
        }
        self.ouvrier.take()
    }

    fn valider_texte(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.edition.take() else { return };
        let texte = ed.texte.trim_end().to_string();
        let avant = self.t.trouver(ed.id).cloned();
        if texte.is_empty() {
            if let Some(op) = self.retirer(ed.id) {
                self.pousser(vec![op]);
            }
            return;
        }
        let g = ctx.layer_painter(egui::LayerId::background()).layout(texte.clone(), egui::FontId::proportional(ed.taille), Color32::BLACK, ed.largeur.map_or(1.0e6, |w| w + 4.0));
        let it = Item { id: ed.id, x: ed.pos.x, y: ed.pos.y, w: g.size().x.ceil(), h: g.size().y.ceil(), c: Contenu::Texte { texte, taille: ed.taille, couleur: ed.couleur } };
        match avant {
            Some(av) => {
                self.remplacer(&it);
                self.pousser(vec![Op::Modif(av, it)]);
            }
            None => {
                self.t.items.push(it.clone());
                let i = self.t.items.len() - 1;
                self.pousser(vec![Op::Ajout(i, it)]);
                self.sel = Some(ed.id);
            }
        }
    }
}

/// Fil de fond : lit, copie et exporte les images du tableau, jamais sur le fil de l'interface.
fn travail(mag: Magasin, dir: std::path::PathBuf, wake: Wake, rx: std::sync::mpsc::Receiver<Tache>) {
    crate::low_thread_priority();
    let affiche = |board: u64, img: u64, rgba: Vec<u8>, w: u32, h: u32, wake: &Wake| {
        if let Some(im) = image::RgbaImage::from_raw(w, h, rgba) {
            let (px, rw, rh) = tableau::reduire(im, Some(1280));
            wake(Job::TabImage(board, img, px, rw, rh));
        }
    };
    while let Ok(tache) = rx.recv() {
        match tache {
            Tache::Lire { board, img } => {
                if let Ok((px, w, h)) = mag.lire_image(board, img, Some(1280)) {
                    wake(Job::TabImage(board, img, px, w, h));
                }
            }
            Tache::Poser { board, img, rgba, w, h } => {
                if let Err(e) = mag.sauver_image(board, img, &rgba, w, h) {
                    wake(Job::Info(e, true));
                }
                affiche(board, img, rgba, w, h, &wake);
            }
            Tache::Histoire { board, img, entree } => match crate::store::ImageReader::new(&dir).and_then(|r| r.load(entree)) {
                Ok((rgba, w, h)) => {
                    if let Err(e) = mag.sauver_image(board, img, &rgba, w, h) {
                        wake(Job::Info(e, true));
                    }
                    affiche(board, img, rgba, w, h, &wake);
                }
                Err(e) => wake(Job::Info(e, true)),
            },
            Tache::Exporter { board, t, copier, fond } => {
                let images: HashMap<u64, (Vec<u8>, u32, u32)> = t.items.iter().filter_map(|i| if let Contenu::Image { img, .. } = i.c { mag.lire_image(board, img, None).ok().map(|r| (img, r)) } else { None }).collect();
                let r = std::panic::catch_unwind(|| tableau::exporter(&t, &images, fond)).ok().flatten();
                wake(Job::TabExport(r, copier, t.nom.clone()));
            }
        }
    }
}

pub(super) fn rond(ui: &Ui, c: Pos2, id: &str, actif: bool, aide: &str, p: &Palette) -> egui::Response {
    let r = Rect::from_center_size(c, vec2(38.0, 38.0));
    let resp = ui.interact(r, Id::unique(("planche-bouton", id)), Sense::click()).on_hover_text(aide);
    let voile = if p.dark { Color32::WHITE.gamma_multiply(0.08) } else { Color32::BLACK.gamma_multiply(0.06) };
    ui.painter().rect(r, cr(19.0), if actif { p.sel_bg } else { Color32::TRANSPARENT }, Stroke::new(1.0, p.border), StrokeKind::Inside);
    anim::fond(ui, r, &resp, false, voile, voile, cr(19.0));
    resp
}

/// Glyphes des outils (curseur, gomme, T) et du « rétablir », dessinés au pinceau.
pub(super) fn glyphe(p: &egui::Painter, c: Pos2, g: &str, col: Color32) {
    let st = Stroke::new(1.7, col);
    let v = |x: f32, y: f32| c + vec2(x, y);
    match g {
        "choisir" => {
            p.add(egui::Shape::closed_line(vec![v(-4.0, -7.0), v(-4.0, 5.0), v(-1.0, 2.5), v(1.5, 8.0), v(3.5, 7.0), v(1.0, 1.5), v(5.0, 1.0)], st));
        }
        "gomme" => {
            p.add(egui::Shape::closed_line(vec![v(-7.0, 1.0), v(0.0, -7.0), v(7.0, -1.0), v(0.0, 7.0)], st));
            p.line_segment([v(-2.5, -3.5), v(4.0, 3.0)], st);
        }
        "texte" => {
            p.text(c, Align2::CENTER_CENTER, "T", fb(18.0), col);
        }
        "refaire" => {
            let arc: Vec<Pos2> = (0..=14).map(|i| {
                let a = (200.0 - 220.0 * i as f32 / 14.0).to_radians();
                v(a.cos() * 6.5, a.sin() * 6.5 + 1.0)
            }).collect();
            let fin = *arc.last().unwrap_or(&c);
            p.add(egui::Shape::line(arc, st));
            p.line_segment([fin, fin + vec2(-4.5, -0.5)], st);
            p.line_segment([fin, fin + vec2(-0.5, -4.5)], st);
        }
        _ => {}
    }
}

impl App {
    /// Ouvre le tableau le plus récent (en crée un au premier usage) : c'est ici seulement que les fichiers sont lus.
    pub(super) fn ouvrir_planche(&mut self) {
        if self.planche.is_some() {
            return;
        }
        let r = Magasin::ouvrir(&self.dir).and_then(|mag| {
            let mut fiches = mag.fiches();
            if fiches.is_empty() {
                fiches.push(mag.creer(tr!("Tableau {n}", n = 1))?);
            }
            let id = fiches[0].id;
            let t = mag.charger(id)?;
            Ok((mag, fiches, id, t))
        });
        match r {
            Ok((mag, fiches, id, t)) => {
                self.planche = Some(Box::new(Planche::nouvelle(mag, &self.dir, self.wake.clone(), fiches, id, t, self.opaque.dark, self.ouvrier.take())));
                self.detail = false;
            }
            Err(e) => self.toast(e, true),
        }
    }

    /// Capture de test (`MEMOIRE_SCENE=tableau`) : un tableau de démonstration, données fictives.
    pub(super) fn scene_tableau(&mut self) {
        self.ouvrir_planche();
        let Some(mut pl) = self.planche.take() else { return };
        let rouge = [229, 59, 59, 255];
        let bleu = [37, 99, 235, 255];
        let vert = [22, 163, 74, 255];
        let ondes: Vec<Pos2> = (0..120).map(|i| pos2(60.0 + i as f32 * 3.0, 330.0 + (i as f32 * 0.25).sin() * 26.0)).collect();
        let cercle: Vec<Pos2> = (0..=60).map(|i| pos2(560.0 + (i as f32 / 60.0 * std::f32::consts::TAU).cos() * 70.0, 120.0 + (i as f32 / 60.0 * std::f32::consts::TAU).sin() * 48.0)).collect();
        let fleche = [pos2(520.0, 260.0), pos2(600.0, 190.0), pos2(580.0, 200.0), pos2(600.0, 190.0), pos2(596.0, 214.0)];
        for (pts, c, w) in [(ondes, bleu, 5.0), (cercle, rouge, 4.0), (fleche.to_vec(), vert, 5.0), (vec![pos2(60.0, 84.0), pos2(150.0, 87.0), pos2(250.0, 83.0)], tableau::ENCRES[0], 4.0)] {
            if let Some(it) = pl.t.trait_de(&pts, c, w) {
                pl.t.items.push(it);
            }
        }
        for (x, y, texte, c, taille) in [(60.0, 40.0, "Launch plan", tableau::ENCRES[0], 34.0), (60.0, 100.0, "1. Pick the theme\n2. Check the colors\n3. Ship on Friday", [37, 99, 235, 255], 20.0), (640.0, 110.0, "Remember this!", [229, 59, 59, 255], 22.0)] {
            let g = self.ctx.layer_painter(egui::LayerId::background()).layout(texte.replace("\\n", "\n"), egui::FontId::proportional(taille), Color32::BLACK, 1.0e6);
            let id = pl.t.id_suivant();
            pl.t.items.push(Item { id, x, y, w: g.size().x.ceil(), h: g.size().y.ceil(), c: Contenu::Texte { texte: texte.replace("\\n", "\n"), taille, couleur: c } });
        }
        let image = self.store.as_ref().and_then(|s| s.entries.iter().find(|e| e.kind == Kind::Image && !e.secret).map(|e| e.id));
        if let Some(id) = image {
            self.poser_entree(&mut pl, id, pos2(520.0, 360.0));
        }
        pl.vue_a_poser = true;
        self.planche = Some(pl);
    }

    pub(super) fn fermer_planche(&mut self) {
        if let Some(mut pl) = self.planche.take() {
            if pl.edition.is_some() {
                pl.valider_texte(&self.ctx);
            }
            self.ouvrier = pl.terminer();
        }
        self.focus_search = true;
    }

    /// Fenêtre fermée : le texte en cours est validé et le tableau enregistré (il reste ouvert).
    pub(super) fn planche_flush(&mut self) {
        if let Some(pl) = self.planche.as_mut() {
            if pl.edition.is_some() {
                pl.valider_texte(&self.ctx);
            }
            if pl.sale.is_some() {
                pl.enregistrer(true);
            }
        }
    }

    /// Quitter : réglages enregistrés, images copiées et tableau enregistré jusqu'au bout.
    pub fn fin(&mut self) {
        self.save_settings();
        self.attendre_base();
        while !self.rendus.is_empty() {
            self.recevoir_capture();
        }
        // Windows s'éteint : il ne laisse que 4,5 s
        self.fonds.attendre(Duration::from_secs(if socle::arret::en_cours() { 3 } else { 10 }));
        if let Some(st) = self.store.as_mut() {
            st.reessayer();
            st.noter_remontees();
        }
        if let Some(f) = self.compteurs.ecriture() {
            f();
        }
        self.vider_exports(Duration::ZERO);
        if let Some(mut pl) = self.planche.take() {
            if pl.edition.is_some() {
                pl.valider_texte(&self.ctx);
            }
            self.ouvrier = pl.terminer();
        }
        if let Some(h) = self.ouvrier.take() {
            let _ = h.join();
        }
    }

    pub(super) fn planche_image(&mut self, board: u64, img: u64, rgba: Vec<u8>, w: u32, h: u32) {
        let Some(pl) = self.planche.as_mut().filter(|p| p.id == board) else { return };
        let im = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        pl.tex.insert(img, self.ctx.load_texture("tableau", im, egui::TextureOptions::LINEAR));
    }

    /// Export terminé : copie dans le presse-papiers, ou fichier PNG dans le dossier des captures.
    pub(super) fn planche_export(&mut self, r: Option<(Vec<u8>, u32, u32)>, copier: bool, nom: String) {
        let Some((rgba, w, h)) = r else { return self.toast(tr!("Tableau vide"), true) };
        if copier {
            match crate::clip::write(self.hwnd as _, &Data::Image { rgba, w, h }, false) {
                Ok(()) => self.toast(tr!("Tableau copié"), false),
                Err(m) => self.toast(m, true),
            }
            return;
        }
        let dir = self.s.dossier_captures.clone().map(std::path::PathBuf::from).unwrap_or_else(super::captures_dir);
        let sain: String = nom.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
        let p = dir.join(format!("{sain} {}.png", chrono::Local::now().format("%Y-%m-%d %H.%M.%S")));
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            match super::ecrire_png(&p, &rgba, w, h) {
                Ok(()) => wake(Job::Info(tr!("Enregistré : {p}", p = p.display()), false)),
                Err(e) => wake(Job::Info(tr!("Non enregistrée : {e}", e = e), true)),
            }
        });
    }

    /// Dépose une entrée de l'historique sur le tableau (texte, chemins, ou image copiée).
    pub(super) fn poser_entree(&mut self, pl: &mut Planche, id: u64, au: Pos2) {
        let Some(e) = self.store.as_ref().and_then(|s| s.get(id)).cloned() else { return };
        match e.kind {
            Kind::Image => {
                let (entree, dir) = (e.id, self.dir.clone());
                // copie du fichier chiffré tout de suite ; à défaut (image pas encore écrite), l'ouvrier la lira
                pl.poser_image(
                    move |mag, board, img| if mag.copier_image(&dir, entree, board, img).is_ok() { Tache::Lire { board, img } } else { Tache::Histoire { board, img, entree } },
                    e.w.max(1),
                    e.h.max(1),
                    au,
                );
            }
            _ => pl.poser_texte(&self.ctx, &e.text, au),
        }
    }

    fn changer_planche(&mut self, pl: &mut Planche, id: u64) {
        if id == pl.id {
            return;
        }
        if pl.edition.is_some() {
            pl.valider_texte(&self.ctx);
        }
        pl.enregistrer(true);
        match pl.mag.charger(id) {
            Ok(t) => {
                pl.mag.nettoyer(id, &t);
                pl.nom_edit = t.nom.clone();
                pl.id = id;
                pl.t = t;
                pl.tex.clear();
                pl.demandees.clear();
                pl.annuler.clear();
                pl.refaire.clear();
                pl.sel = None;
                pl.suppr = false;
                pl.vue_a_poser = true;
            }
            Err(e) => self.toast(e, true),
        }
    }

    pub(super) fn draw_planche(&mut self, root: &mut Ui) {
        let Some(mut pl) = self.planche.take() else { return };
        let ctx = root.ctx().clone();
        let fermer = self.planche_ui(&mut pl, root, &ctx);
        if fermer {
            self.planche = Some(pl);
            self.fermer_planche();
        } else {
            self.planche = Some(pl);
        }
    }

    /// Dessine et traite un tableau ; renvoie `true` pour revenir à l'historique.
    fn planche_ui(&mut self, pl: &mut Planche, root: &mut Ui, ctx: &egui::Context) -> bool {
        let p = self.opaque;
        let mut fermer = false;
        // ---- enregistrement automatique
        if let Some(t0) = pl.sale {
            if t0.elapsed() > Duration::from_millis(700) {
                pl.enregistrer(false);
            } else {
                ctx.request_repaint_after(Duration::from_millis(750));
            }
        }
        let edite = pl.edition.is_some();
        // une saisie de texte (nom du tableau) a le clavier : pas de raccourcis
        let nom_en_saisie = ctx.egui_wants_keyboard_input() && !edite;

        // ---- clavier (hors saisie de texte)
        if !edite && !nom_en_saisie {
            let (z, y, sup, esc) = ctx.input_mut(|i| {
                let refaire = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || i.consume_key(Modifiers::COMMAND, Key::Y);
                (i.consume_key(Modifiers::COMMAND, Key::Z), refaire, i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace), i.consume_key(Modifiers::NONE, Key::Escape))
            });
            if y {
                pl.rejouer();
            } else if z {
                pl.defaire();
            }
            if sup {
                if let Some(op) = pl.sel.and_then(|id| pl.retirer(id)) {
                    pl.pousser(vec![op]);
                }
            }
            if esc {
                if pl.sel.is_some() {
                    pl.sel = None;
                } else {
                    fermer = true;
                }
            }
            for (k, o) in [(Key::V, Outil::Choisir), (Key::P, Outil::Crayon), (Key::E, Outil::Gomme), (Key::T, Outil::Texte)] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
                    pl.outil = o;
                }
            }
        }

        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(p.bg)).show(root, |ui| {
            let s = ui.max_rect();
            let y1 = s.top() + 12.0;
            let y2 = y1 + 46.0;
            let haut = y2 + 38.0;
            let tiroir_l = if pl.tiroir { (s.width() * 0.36).min(280.0) } else { 0.0 };
            let canvas = Rect::from_min_max(pos2(s.left() + 12.0, haut), pos2(s.right() - 12.0 - if pl.tiroir { tiroir_l + 10.0 } else { 0.0 }, s.bottom() - 12.0));
            let tiroir = Rect::from_min_max(pos2(canvas.right() + 10.0, haut), pos2(s.right() - 12.0, s.bottom() - 12.0));
            pl.canvas = canvas;
            if pl.vue_a_poser {
                let [x, y, z] = pl.t.vue;
                let z = if z > 0.0 { z.clamp(0.05, 8.0) } else { 1.0 };
                pl.cam = Camera { o: canvas.min - vec2(x, y) * z, z };
                pl.vue_a_poser = false;
            }

            // ---- barre du haut : retour, nom, outils, annuler, tiroir, export
            let mut x = s.left() + 31.0;
            let cy = y1 + 19.0;
            if rond(ui, pos2(x, cy), "retour", false, tr!("Historique (Échap)"), &p).clicked() {
                fermer = true;
            }
            icone(ui, pos2(x, cy), 16.0, Icon::ArrowLeft, p.text);
            x += 28.0;
            let nom = pl.t.nom.clone();
            let g = ui.painter().layout_no_wrap(nom, fb(14.0), p.text);
            let rn = Rect::from_min_size(pos2(x, y1), vec2(g.size().x.max(60.0) + 44.0, 38.0));
            let resp_nom = ui.interact(rn, Id::unique("planche-nom"), Sense::click()).on_hover_text(tr!("Tableaux"));
            ui.painter().rect(rn, cr(19.0), Color32::TRANSPARENT, Stroke::new(1.0, p.border), StrokeKind::Inside);
            anim::fond(ui, rn, &resp_nom, false, p.hover_bg, p.hover_bg, cr(19.0));
            ui.painter().galley(pos2(rn.left() + 16.0, rn.center().y - g.size().y / 2.0), g, p.text);
            icone(ui, pos2(rn.right() - 16.0, rn.center().y), 11.0, Icon::ChevronDown, p.muted);
            let mut choisir = None;
            let mut nouveau = false;
            let mut renommer = false;
            let mut supprimer = false;
            egui::Popup::menu(&resp_nom).show(|ui| {
                ui.set_min_width(220.0);
                for fi in &pl.fiches {
                    if ui.selectable_label(fi.id == pl.id, &fi.nom).clicked() {
                        choisir = Some(fi.id);
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(tr!("Nouveau")).clicked() {
                    nouveau = true;
                    ui.close();
                }
                ui.add_space(4.0);
                let r = ui.add(egui::TextEdit::singleline(&mut pl.nom_edit).desired_width(200.0).hint_text(tr!("Nom")));
                if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    renommer = true;
                    ui.close();
                }
                ui.add_space(4.0);
                if ui.button(if pl.suppr { tr!("Confirmer") } else { tr!("Supprimer") }).clicked() {
                    if pl.suppr {
                        supprimer = true;
                        ui.close();
                    } else {
                        pl.suppr = true;
                    }
                }
            });
            x = rn.right() + 22.0;
            for (o, g, aide) in [(Outil::Choisir, "choisir", tr!("Choisir et déplacer (V)")), (Outil::Crayon, "crayon", tr!("Crayon (P)")), (Outil::Gomme, "gomme", tr!("Gomme (E)")), (Outil::Texte, "texte", tr!("Texte (T)"))] {
                let actif = pl.outil == o;
                if rond(ui, pos2(x, cy), g, actif, aide, &p).clicked() {
                    if pl.edition.is_some() {
                        pl.valider_texte(ctx);
                    }
                    pl.outil = o;
                }
                let col = if actif { p.accent } else { p.text };
                if g == "crayon" {
                    icone(ui, pos2(x, cy), 16.0, Icon::Edit, col);
                } else {
                    glyphe(ui.painter(), pos2(x, cy), g, col);
                }
                x += 42.0;
            }
            x += 10.0;
            let mut defaire = false;
            let mut rejouer = false;
            if rond(ui, pos2(x, cy), "annuler", false, tr!("Annuler (Ctrl+Z)"), &p).clicked() {
                defaire = true;
            }
            icone(ui, pos2(x, cy), 16.0, Icon::Undo, if pl.annuler.is_empty() { p.muted.gamma_multiply(0.5) } else { p.text });
            x += 42.0;
            if rond(ui, pos2(x, cy), "refaire", false, tr!("Rétablir (Ctrl+Y)"), &p).clicked() {
                rejouer = true;
            }
            glyphe(ui.painter(), pos2(x, cy), "refaire", if pl.refaire.is_empty() { p.muted.gamma_multiply(0.5) } else { p.text });
            if defaire {
                pl.defaire();
            }
            if rejouer {
                pl.rejouer();
            }
            // à droite : tiroir de l'historique, copier, exporter
            let mut xr = s.right() - 31.0;
            if rond(ui, pos2(xr, cy), "tiroir", pl.tiroir, tr!("Historique"), &p).clicked() {
                pl.tiroir = !pl.tiroir;
            }
            icone(ui, pos2(xr, cy), 16.0, Icon::Grid, if pl.tiroir { p.accent } else { p.text });
            xr -= 42.0;
            let mut export = None;
            if rond(ui, pos2(xr, cy), "exporter", false, tr!("Enregistrer en PNG"), &p).clicked() {
                export = Some(false);
            }
            icone(ui, pos2(xr, cy), 16.0, Icon::Save, p.text);
            xr -= 42.0;
            if rond(ui, pos2(xr, cy), "copier", false, tr!("Copier"), &p).clicked() {
                export = Some(true);
            }
            icone(ui, pos2(xr, cy), 16.0, Icon::Copy, p.text);
            if let Some(copier) = export {
                pl.envoyer(Tache::Exporter { board: pl.id, t: pl.t.clone(), copier, fond: p.surface });
                self.toast(tr!("Export…"), false);
            }

            // ---- deuxième rangée : couleurs, taille, zoom
            let mut cx = s.left() + 31.0;
            let cy2 = y2 + 14.0;
            // une seule encre neutre : l'autre se perdrait sur ce fond (et s'y dessine pareil)
            for c in COULEURS.into_iter().filter(|c| *c != tableau::ENCRES[!p.dark as usize]) {
                let col = tableau::encre(c, p.dark);
                let r = Rect::from_center_size(pos2(cx, cy2), vec2(24.0, 24.0));
                let resp = ui.interact(r, Id::unique(("planche-couleur", c[0], c[1], c[2])), Sense::click());
                ui.painter().circle_filled(r.center(), 9.0, col);
                ui.painter().circle_stroke(r.center(), 9.0, Stroke::new(1.0, p.border));
                // (celle de l'autre thème, encore choisie, compte comme la même)
                if tableau::encre(pl.couleur, p.dark) == col {
                    ui.painter().circle_stroke(r.center(), 12.5, Stroke::new(2.0, p.accent));
                }
                if resp.clicked() {
                    pl.couleur = c;
                    // un texte en cours d'édition prend la couleur choisie
                    if let Some(ed) = pl.edition.as_mut() {
                        ed.couleur = c;
                    }
                }
                cx += 28.0;
            }
            // autre couleur : sélecteur du socle, avec pipette
            let mut rvb = ((pl.couleur[0] as u32) << 16) | ((pl.couleur[1] as u32) << 8) | pl.couleur[2] as u32;
            let rsel = Rect::from_min_size(pos2(cx + 2.0, cy2 - 12.0), vec2(84.0, 24.0));
            let change = ui.scope_builder(egui::UiBuilder::new().max_rect(rsel).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| socle::theme::selecteur::couleur(ui, &p, Id::unique("planche-selecteur"), &mut rvb)).inner;
            if change {
                pl.couleur = [(rvb >> 16) as u8, (rvb >> 8) as u8, rvb as u8, 255];
                if let Some(ed) = pl.edition.as_mut() {
                    ed.couleur = pl.couleur;
                }
            }
            cx += 100.0;
            let rs = Rect::from_min_size(pos2(cx, cy2 - 12.0), vec2(150.0, 24.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rs), |ui| {
                ui.spacing_mut().slider_width = 130.0;
                ui.add(egui::Slider::new(&mut pl.taille, 1.0..=24.0).show_value(false)).on_hover_text(tr!("Taille"));
            });
            let apercu = pos2(rs.right() + 22.0, cy2);
            ui.painter().circle_filled(apercu, (pl.taille * pl.cam.z.clamp(0.3, 3.0)).clamp(1.0, 13.0) / 2.0 + 0.5, tableau::encre(pl.couleur, p.dark));
            // zoom : un clic ajuste à tout le contenu
            let zt = format!("{} %", (pl.cam.z * 100.0).round());
            let rz = texte(ui, pos2(s.right() - 18.0, cy2), Align2::RIGHT_CENTER, &zt, f(12.5), p.muted).expand2(vec2(8.0, 6.0));
            let rzr = ui.interact(rz, Id::unique("planche-zoom"), Sense::click()).on_hover_text(tr!("Tout voir"));
            if rzr.clicked() {
                let cible = pl.t.englobant().map(|b| b.expand(30.0));
                match cible {
                    Some(b) if b.width() > 1.0 && b.height() > 1.0 => {
                        let z = (canvas.width() / b.width()).min(canvas.height() / b.height()).clamp(0.05, 4.0);
                        pl.cam = Camera { o: canvas.center() - b.center().to_vec2() * z, z };
                    }
                    _ => pl.cam = Camera { o: canvas.min, z: 1.0 },
                }
            }

            // ---- canevas
            ui.painter().rect(canvas, cr(14.0), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);
            let resp = ui.interact(canvas, Id::unique("planche-canevas"), Sense::click_and_drag());
            let (ptr, presse, bas, relache, milieu, delta, espace) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.middle_down(), i.pointer.delta(), i.key_down(Key::Space)));
            let dans = ptr.is_some_and(|q| canvas.contains(q)) && resp.hovered();
            // zoom vers le pointeur
            if dans && !edite {
                let (dy, pinch) = ctx.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                let k = (dy * 0.0016).exp() * pinch;
                if (k - 1.0).abs() > 1e-4 {
                    if let Some(q) = ptr {
                        let nz = (pl.cam.z * k).clamp(0.05, 8.0);
                        let m = pl.cam.monde(q);
                        pl.cam = Camera { o: q - m.to_vec2() * nz, z: nz };
                    }
                }
            }
            // déplacement de la vue : bouton du milieu ou Espace + glisser
            let panoramique = (milieu || (espace && bas)) && (dans || matches!(pl.geste, Some(Geste::Vue)));
            if panoramique {
                pl.cam.o += delta;
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let z = pl.cam.z;
            let monde = ptr.map(|q| pl.cam.monde(q));
            // début d'un geste
            if presse && dans && !edite && !panoramique {
                if let Some(m) = monde {
                    match pl.outil {
                        Outil::Choisir => {
                            let poignee = pl.sel.and_then(|id| pl.t.trouver(id)).map(|it| Rect::from_center_size(pl.cam.rect(it.rect()).max, vec2(18.0, 18.0)));
                            if let (Some(h), Some(id), Some(q)) = (poignee, pl.sel, ptr) {
                                if h.contains(q) {
                                    if let Some(av) = pl.t.trouver(id).cloned() {
                                        pl.geste = Some(Geste::Redim { id, avant: av, depart: m });
                                    }
                                }
                            }
                            if pl.geste.is_none() {
                                match pl.t.sous(m, 5.0 / z) {
                                    Some(id) => {
                                        pl.sel = Some(id);
                                        if let Some(av) = pl.t.trouver(id).cloned() {
                                            pl.geste = Some(Geste::Deplace { id, avant: av, depart: m });
                                        }
                                    }
                                    None => {
                                        pl.sel = None;
                                        pl.geste = Some(Geste::Vue);
                                    }
                                }
                            }
                        }
                        Outil::Crayon => {
                            pl.en_cours = vec![m];
                            pl.geste = Some(Geste::Trait);
                        }
                        Outil::Gomme => pl.geste = Some(Geste::Gomme(Vec::new())),
                        Outil::Texte => {
                            let existant = pl.t.sous(m, 4.0 / z).and_then(|id| pl.t.trouver(id)).cloned();
                            let ed = match existant {
                                Some(Item { id, x, y, w, c: Contenu::Texte { texte, taille, couleur }, .. }) => Edition { id, nouveau: false, texte, pos: pos2(x, y), taille, couleur, largeur: Some(w), focus: true },
                                _ => Edition { id: pl.t.id_suivant(), nouveau: true, texte: String::new(), pos: m, taille: 12.0 + pl.taille * 2.5, couleur: pl.couleur, largeur: None, focus: true },
                            };
                            pl.sel = None;
                            pl.edition = Some(ed);
                        }
                    }
                }
            }
            // double-clic sur un texte avec l'outil Choisir : le modifier
            if resp.double_clicked() && pl.outil == Outil::Choisir && !edite {
                if let Some(Item { id, x, y, w, c: Contenu::Texte { texte, taille, couleur }, .. }) = monde.and_then(|m| pl.t.sous(m, 4.0 / z)).and_then(|id| pl.t.trouver(id)).cloned() {
                    pl.geste = None;
                    pl.edition = Some(Edition { id, nouveau: false, texte, pos: pos2(x, y), taille, couleur, largeur: Some(w), focus: true });
                }
            }
            // gestes en cours
            if let (Some(m), true) = (monde, bas && !panoramique) {
                match pl.geste.take() {
                    Some(Geste::Trait) => {
                        let loin = pl.en_cours.last().is_none_or(|l| l.distance(m) * z >= 1.5);
                        if loin && pl.en_cours.len() < 40_000 {
                            pl.en_cours.push(m);
                        }
                        pl.geste = Some(Geste::Trait);
                    }
                    Some(Geste::Vue) => {
                        pl.cam.o += delta;
                        pl.geste = Some(Geste::Vue);
                    }
                    Some(Geste::Deplace { id, avant, depart }) => {
                        let d = m - depart;
                        if let Some(it) = pl.t.items.iter_mut().find(|i| i.id == id) {
                            it.x = avant.x + d.x;
                            it.y = avant.y + d.y;
                        }
                        pl.geste = Some(Geste::Deplace { id, avant, depart });
                    }
                    Some(Geste::Redim { id, avant, depart }) => {
                        let d = m - depart;
                        let libre = matches!(avant.c, Contenu::Trait { .. });
                        let nw = (avant.w + d.x).max(12.0);
                        let k = nw / avant.w.max(1.0);
                        if let Some(it) = pl.t.items.iter_mut().find(|i| i.id == id) {
                            it.w = nw;
                            it.h = if libre { (avant.h + d.y).max(12.0) } else { avant.h * k };
                            if let (Contenu::Texte { taille, .. }, Contenu::Texte { taille: t0, .. }) = (&mut it.c, &avant.c) {
                                *taille = t0 * k;
                            }
                        }
                        pl.geste = Some(Geste::Redim { id, avant, depart });
                    }
                    Some(Geste::Gomme(mut ops)) => {
                        let rayon = (8.0 + pl.taille * 1.2) / z;
                        let touches: Vec<u64> = pl.t.items.iter().filter(|i| matches!(i.c, Contenu::Trait { .. }) && i.proche(m, rayon)).map(|i| i.id).collect();
                        for id in touches {
                            ops.extend(pl.retirer(id));
                        }
                        pl.geste = Some(Geste::Gomme(ops));
                    }
                    None => {}
                }
            } else if (relache || !bas) && pl.geste.is_some() {
                match pl.geste.take() {
                    Some(Geste::Trait) => {
                        let pts = std::mem::take(&mut pl.en_cours);
                        let pts = if pts.len() == 1 { vec![pts[0], pts[0] + vec2(0.1, 0.0)] } else { pts };
                        let (c, w) = (pl.couleur, pl.taille);
                        if let Some(it) = pl.t.trait_de(&pts, c, w) {
                            pl.ajouter(it);
                            pl.sel = None;
                        }
                    }
                    Some(Geste::Deplace { id, avant, .. }) | Some(Geste::Redim { id, avant, .. }) => {
                        if let Some(ap) = pl.t.trouver(id).cloned() {
                            if (ap.x, ap.y, ap.w, ap.h) != (avant.x, avant.y, avant.w, avant.h) {
                                pl.pousser(vec![Op::Modif(avant, ap)]);
                            }
                        }
                    }
                    Some(Geste::Gomme(ops)) => pl.pousser(ops),
                    _ => {}
                }
            }
            if pl.geste.is_some() && !bas {
                pl.geste = None;
            }

            // collage : texte ou image, à l'endroit du pointeur
            if !edite {
                let au = monde.filter(|_| dans).unwrap_or_else(|| pl.cam.monde(canvas.center()));
                let evenements: Vec<egui::Event> = ctx.input(|i| i.events.iter().filter(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_))).cloned().collect());
                for e in evenements {
                    match e {
                        egui::Event::Paste(t) => pl.poser_texte(ctx, &t, au),
                        egui::Event::PasteImage(im) => {
                            let (w, h) = (im.width() as u32, im.height() as u32);
                            let rgba: Vec<u8> = im.pixels.iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                            pl.poser_image(move |_, board, img| Tache::Poser { board, img, rgba, w, h }, w, h, au);
                        }
                        _ => {}
                    }
                }
            }

            // images visibles à charger ; on n'en garde pas plus d'une soixantaine en mémoire
            let visibles: Vec<u64> = pl.t.items.iter().filter_map(|i| if let Contenu::Image { img, .. } = i.c { pl.cam.rect(i.rect()).intersects(canvas).then_some(img) } else { None }).collect();
            if pl.tex.len() > 60 {
                pl.tex.retain(|k, _| visibles.contains(k));
                pl.demandees.retain(|k| visibles.contains(k) || pl.tex.contains_key(k));
            }
            for img in visibles {
                if !pl.tex.contains_key(&img) && pl.demandees.insert(img) {
                    pl.envoyer(Tache::Lire { board: pl.id, img });
                }
            }

            // ---- dessin du contenu
            let pt = ui.painter().with_clip_rect(canvas.shrink(0.5));
            let saut = pl.edition.as_ref().filter(|e| !e.nouveau).map(|e| e.id);
            let manque = if p.dark { Color32::WHITE.gamma_multiply(0.08) } else { Color32::BLACK.gamma_multiply(0.07) };
            tableau::peindre(&pt, &pl.cam, &pl.t, canvas, &|id| pl.tex.get(&id).map(|h| h.id()), manque, p.dark, saut);
            if pl.t.items.is_empty() && pl.en_cours.is_empty() && pl.edition.is_none() {
                texte(ui, canvas.center(), Align2::CENTER_CENTER, tr!("Vide"), f(15.0), p.muted);
            }
            if !pl.en_cours.is_empty() {
                let col = tableau::encre(pl.couleur, p.dark);
                let ep = (pl.taille * z).max(1.0);
                let pts: Vec<Pos2> = pl.en_cours.iter().map(|q| pl.cam.ecran(*q)).collect();
                if pts.len() >= 2 {
                    pt.add(egui::Shape::line(pts.clone(), Stroke::new(ep, col)));
                }
                for e in [pts.first(), pts.last()].into_iter().flatten() {
                    pt.circle_filled(*e, ep / 2.0, col);
                }
            }
            // sélection : cadre et poignée de redimensionnement
            if let Some(it) = pl.sel.and_then(|id| pl.t.trouver(id)) {
                let r = pl.cam.rect(it.rect());
                pt.rect_stroke(r.expand(3.0), 2.0, Stroke::new(1.5, p.accent), StrokeKind::Middle);
                let h = Rect::from_center_size(r.max + vec2(3.0, 3.0), vec2(11.0, 11.0));
                pt.rect(h, 3.0, p.accent, Stroke::new(1.5, p.surface), StrokeKind::Middle);
            }
            // curseurs
            if dans && pl.edition.is_none() {
                match pl.outil {
                    Outil::Crayon | Outil::Texte => ctx.set_cursor_icon(if pl.outil == Outil::Crayon { egui::CursorIcon::Crosshair } else { egui::CursorIcon::Text }),
                    Outil::Gomme => {
                        ctx.set_cursor_icon(egui::CursorIcon::None);
                        if let Some(q) = ptr {
                            pt.circle_stroke(q, 8.0 + pl.taille * 1.2, Stroke::new(1.5, p.text));
                        }
                    }
                    Outil::Choisir => {
                        let sur_poignee = pl.sel.and_then(|id| pl.t.trouver(id)).zip(ptr).is_some_and(|(it, q)| Rect::from_center_size(pl.cam.rect(it.rect()).max, vec2(18.0, 18.0)).contains(q));
                        if sur_poignee {
                            ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                        }
                    }
                }
            }

            // ---- saisie d'un texte, à sa place sur le tableau
            let mut valider = false;
            if let Some(ed) = pl.edition.as_mut() {
                let at = pl.cam.ecran(ed.pos);
                let px = ed.taille * z;
                let largeur = ed.largeur.map_or(300.0, |w| w * z + 12.0);
                let col = tableau::encre(ed.couleur, p.dark);
                egui::Area::new(Id::unique("planche-saisie")).order(egui::Order::Foreground).fixed_pos(at - vec2(4.0, 2.0)).show(ctx, |ui| {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.accent)).corner_radius(4).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
                        let r = ui.add(egui::TextEdit::multiline(&mut ed.texte).frame(egui::Frame::NONE).desired_width(largeur).desired_rows(1).font(egui::FontId::proportional(px)).text_color(col).lock_focus(true));
                        if ed.focus {
                            r.request_focus();
                            ed.focus = !r.has_focus() || ui.is_sizing_pass(); // zone neuve : d'abord dessinée à blanc
                        } else if r.lost_focus() || ui.input(|i| i.key_pressed(Key::Escape)) {
                            valider = true;
                        }
                    });
                });
            }
            if valider {
                pl.valider_texte(ctx);
            }

            // ---- tiroir : l'historique à portée de main
            if pl.tiroir {
                ui.painter().rect(tiroir, cr(14.0), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);
                texte(ui, pos2(tiroir.left() + 16.0, tiroir.top() + 20.0), Align2::LEFT_CENTER, tr!("HISTORIQUE"), fb(10.5), p.muted);
                let lignes: Vec<(u64, Kind, bool, String, u32, u32)> = self
                    .store
                    .as_ref()
                    .map(|st| {
                        st.entries
                            .iter()
                            .take(80)
                            .map(|e| {
                                let t = if e.kind == Kind::Image { if e.text.trim().is_empty() || e.secret { tr!("Image {w} × {h}", w = e.w, h = e.h) } else { super::one_line(&e.text) } } else { super::one_line(&e.text) };
                                (e.id, e.kind, e.masquee(), t.chars().take(70).collect(), e.w, e.h)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let zone = Rect::from_min_max(tiroir.min + vec2(8.0, 38.0), tiroir.max - vec2(8.0, 8.0));
                let mut pose: Option<(u64, Pos2)> = None;
                ui.scope_builder(egui::UiBuilder::new().max_rect(zone), |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("planche-tiroir").show_rows(ui, 46.0, lignes.len(), |ui, plage| {
                        for i in plage {
                            let (id, kind, secret, etiquette, _, _) = &lignes[i];
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click_and_drag());
                            if resp.hovered() {
                                ui.painter().rect_filled(r, cr(10.0), p.hover_bg);
                            }
                            let vignette = if *kind == Kind::Image && !*secret {
                                self.thumbs_vues.insert(*id, self.image_n);
                                if !self.thumbs.contains_key(id) {
                                    self.thumbs.insert(*id, None);
                                    self.fonds.vignette(*id);
                                }
                                self.thumbs.get(id).cloned().flatten()
                            } else {
                                None
                            };
                            let slot = Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(34.0, 34.0));
                            match vignette {
                                Some(t) => {
                                    let sz = t.size_vec2();
                                    let k = (slot.width() / sz.x).min(slot.height() / sz.y);
                                    ui.painter().image(t.id(), Rect::from_center_size(slot.center(), sz * k), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                                }
                                None => icone(ui, slot.center(), 16.0, if *secret { Icon::Eye } else if *kind == Kind::Image { Icon::Image } else { Icon::TextFile }, p.accent),
                            }
                            let t = if *secret { "••••••••".to_string() } else { etiquette.clone() };
                            let gal = socle::ui::trunc(ui, &t, f(13.0), p.text, r.width() - 54.0);
                            ui.painter().galley(pos2(r.left() + 48.0, r.center().y - gal.size().y / 2.0), gal, p.text);
                            if *secret {
                                resp.clone().on_hover_text(tr!("Secret : sera visible sur le tableau"));
                            }
                            if resp.clicked() {
                                pose = Some((*id, pl.cam.monde(canvas.center())));
                            }
                            if resp.drag_stopped() {
                                if let Some(q) = ctx.input(|i| i.pointer.latest_pos()).filter(|q| canvas.contains(*q)) {
                                    pose = Some((*id, pl.cam.monde(q)));
                                }
                            }
                            if resp.dragged() {
                                if let Some(q) = ctx.input(|i| i.pointer.latest_pos()) {
                                    ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("planche-fantome"))).text(q + vec2(14.0, 10.0), Align2::LEFT_TOP, &t, f(13.0), p.accent);
                                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                                }
                            }
                        }
                    });
                });
                if let Some((id, au)) = pose {
                    self.poser_entree(pl, id, au);
                }
            }

            // ---- actions du menu des tableaux
            if let Some(id) = choisir {
                self.changer_planche(pl, id);
            }
            if nouveau {
                if pl.edition.is_some() {
                    pl.valider_texte(ctx);
                }
                pl.enregistrer(true);
                let n = pl.fiches.len() + 1;
                match pl.mag.creer(tr!("Tableau {n}", n = n)) {
                    Ok(fi) => {
                        pl.fiches = pl.mag.fiches();
                        self.changer_planche(pl, fi.id);
                    }
                    Err(e) => self.toast(e, true),
                }
            }
            if renommer {
                let nom = pl.nom_edit.trim().to_string();
                if !nom.is_empty() {
                    pl.t.nom = nom;
                    pl.sale = Some(Instant::now());
                    if let Some(fi) = pl.fiches.iter_mut().find(|fi| fi.id == pl.id) {
                        fi.nom = pl.t.nom.clone();
                    }
                }
            }
            if supprimer {
                let id = pl.id;
                if let Some(h) = pl.ecriture.take() {
                    let _ = h.join(); // une écriture en cours le ferait revenir
                }
                pl.edition = None;
                let _ = pl.mag.supprimer(id);
                pl.sale = None;
                pl.fiches = pl.mag.fiches();
                let suivant = match pl.fiches.first() {
                    Some(fi) => fi.id,
                    None => match pl.mag.creer(tr!("Tableau {n}", n = 1)) {
                        Ok(fi) => {
                            pl.fiches = pl.mag.fiches();
                            fi.id
                        }
                        Err(e) => {
                            self.toast(e, true);
                            id
                        }
                    },
                };
                pl.id = 0;
                self.changer_planche(pl, suivant);
            }
            if pl.fiches.iter().any(|fi| fi.id == pl.id) && pl.fiches.iter().find(|fi| fi.id == pl.id).is_some_and(|fi| fi.nom != pl.t.nom) {
                pl.fiches = pl.mag.fiches();
            }
        });
        fermer
    }
}
