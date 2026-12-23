//! Éditeur de capture : outils d'annotation, marques qu'on reprend et déplace, texte saisi sur place.

use super::{App, Job, captures_dir, now};
use crate::annotate::{self, Encre, Mark, Tool};
use crate::capture::Shot;
use crate::clip;
use crate::store::{self, Entry, Kind};
use egui::{Color32, Key, Modifiers, Pos2, Rect, Sense, Stroke, pos2, vec2};
use socle::icons::{self, Icon, Look};
use socle::theme::taille;
use socle::tr;
use std::path::PathBuf;
use std::sync::Arc;

/// Ce qu'on fait d'une capture en quittant l'éditeur.
#[derive(Clone, Copy, PartialEq)]
enum Fin {
    Copier,
    Enregistrer,
    /// ni copiée ni écrite : seulement retrouvée dans l'historique
    Garder,
}

/// Capture terminée : pixels finaux et ce qu'il en reste à faire.
pub(super) struct Rendue {
    px: super::fond::Pixels,
    hash: u64,
    connue: Option<u64>,
    png: Option<PathBuf>,
    copie: Result<(), String>,
}

struct Saisie {
    /// marque modifiée, ou nouvelle (`None`)
    i: Option<usize>,
    texte: String,
    pos: Pos2,
    focus: bool,
    encre: Encre,
}

pub struct Editor {
    /// image de l'historique qu'on annote (sinon : une capture neuve)
    origine: Option<u64>,
    base: Vec<u8>,
    w: u32,
    h: u32,
    pub(super) marks: Vec<Mark>,
    pub(super) tool: Tool,
    /// couleur et épaisseur des prochaines marques
    pub(super) encre: Encre,
    pub(super) sel: Option<usize>,
    drag: Option<Pos2>,
    /// marque en cours de déplacement : où elle était
    deplace: Option<Mark>,
    saisie: Option<Saisie>,
    pub(super) annuler: Vec<Vec<Mark>>,
    refaire: Vec<Vec<Mark>>,
    /// flous et surlignages déjà dans la texture
    poses: Vec<Mark>,
    pub(super) tex: egui::TextureHandle,
}

impl Editor {
    /// À appeler avant chaque changement : c'est ce que Ctrl+Z rend.
    fn retenir(&mut self) {
        self.annuler.push(self.marks.clone());
        self.refaire.clear();
    }

    /// Nouvelle couleur ou épaisseur : pour la marque choisie, le texte en cours, et les suivantes.
    pub(super) fn changer_encre(&mut self, ctx: &egui::Context, e: Encre) {
        self.encre = e;
        if let Some(s) = self.saisie.as_mut() {
            s.encre = e;
        } else if let Some(i) = self.sel.filter(|i| self.marks[*i].encre != e) {
            // un seul retour en arrière pour tout un tour de molette
            let suite = self.annuler.last().is_some_and(|v| v.len() == self.marks.len() && v.iter().zip(&self.marks).enumerate().all(|(j, (a, b))| if i == j { a.encre != b.encre && a.a == b.a } else { a == b }));
            if !suite {
                self.retenir();
            }
            let corps = annotate::corps(self.w, self.h) * e.k;
            let m = &mut self.marks[i];
            m.encre = e;
            if m.tool == Tool::Texte {
                m.b = m.a + annotate::taille_texte(ctx, &m.texte, corps);
            }
        }
    }

    fn valider_texte(&mut self, ctx: &egui::Context) {
        let Some(s) = self.saisie.take() else { return };
        let t = s.texte.trim_end().to_string();
        if s.i.is_none() && t.is_empty() {
            return;
        }
        self.retenir();
        let b = s.pos + annotate::taille_texte(ctx, &t, annotate::corps(self.w, self.h) * s.encre.k);
        let m = Mark { tool: Tool::Texte, a: s.pos, b, texte: t, encre: s.encre };
        match s.i {
            Some(i) if m.texte.is_empty() => {
                self.marks.remove(i);
                self.sel = None;
            }
            Some(i) => self.marks[i] = m,
            None => self.marks.push(m),
        }
    }
}

const OUTILS: [(Tool, Key); 8] = [(Tool::Choisir, Key::V), (Tool::Arrow, Key::A), (Tool::Rect, Key::R), (Tool::Ellipse, Key::E), (Tool::Surligneur, Key::S), (Tool::Texte, Key::T), (Tool::Numero, Key::N), (Tool::Blur, Key::B)];

fn aide(t: Tool) -> &'static str {
    match t {
        Tool::Choisir => tr!("Choisir et déplacer (V)"),
        Tool::Arrow => tr!("Flèche (A)"),
        Tool::Rect => tr!("Cadre (R)"),
        Tool::Ellipse => tr!("Ellipse (E)"),
        Tool::Surligneur => tr!("Surligneur (S)"),
        Tool::Texte => tr!("Texte (T)"),
        Tool::Numero => tr!("Numéro d'étape (N)"),
        Tool::Blur => tr!("Flou (B)"),
    }
}

/// Dessin de l'outil dans son bouton (le socle n'a pas d'icône pour tous).
fn dessin(p: &egui::Painter, t: Tool, c: Pos2, col: Color32) {
    let st = Stroke::new(1.7, col);
    let r = Rect::from_center_size(c, vec2(16.0, 12.0));
    match t {
        Tool::Choisir => super::planche::glyphe(p, c, "choisir", col),
        Tool::Texte => super::planche::glyphe(p, c, "texte", col),
        Tool::Arrow => icons::paint(p, Rect::from_center_size(c, vec2(18.0, 18.0)), Icon::ArrowRight, col),
        Tool::Blur => icons::paint(p, Rect::from_center_size(c, vec2(18.0, 18.0)), Icon::Filter, col),
        Tool::Rect => {
            p.rect_stroke(r, 1.0, st, egui::StrokeKind::Middle);
        }
        Tool::Ellipse => {
            p.add(egui::epaint::EllipseShape::stroke(c, r.size() / 2.0, st));
        }
        Tool::Surligneur => {
            p.rect_filled(Rect::from_center_size(c + vec2(0.0, 1.0), vec2(18.0, 9.0)), 2.0, Color32::from_rgb(240, 200, 40));
            p.line_segment([c + vec2(-6.0, 1.0), c + vec2(6.0, 1.0)], Stroke::new(1.7, Color32::from_rgb(50, 40, 20)));
        }
        Tool::Numero => {
            p.circle_stroke(c, 8.0, st);
            p.text(c, egui::Align2::CENTER_CENTER, "1", super::fil::fb(11.0), col);
        }
    }
}

impl App {
    /// Capture de test (`MEMOIRE_SCENE=editeur`) : une image inventée, toutes les marques, une choisie.
    pub(super) fn scene_editeur(&mut self) {
        let image = self.store.as_ref().and_then(|s| s.entries.iter().find(|e| e.kind == Kind::Image && e.src == "Capture").map(|e| e.id));
        let Some(id) = image else { return };
        self.annoter(id);
        let ctx = self.ctx.clone();
        let Some(ed) = self.editor.as_mut() else { return };
        let k = ed.w as f32 / 960.0;
        let p = |x: f32, y: f32| pos2(x * k, y * k);
        let m = |tool, a, b| Mark { tool, a, b, texte: String::new(), encre: Encre::default() };
        let texte = |t: &str, a: Pos2| Mark { tool: Tool::Texte, a, b: a + annotate::taille_texte(&ctx, t, annotate::corps(ed.w, ed.h)), texte: t.into(), encre: Encre::default() };
        ed.marks = vec![
            m(Tool::Surligneur, p(150.0, 312.0), p(540.0, 374.0)),
            m(Tool::Blur, p(150.0, 404.0), p(430.0, 468.0)),
            m(Tool::Rect, p(96.0, 76.0), p(760.0, 170.0)),
            m(Tool::Ellipse, p(136.0, 210.0), p(400.0, 290.0)),
            m(Tool::Numero, p(60.0, 250.0), p(60.0, 250.0)),
            m(Tool::Numero, p(60.0, 342.0), p(60.0, 342.0)),
            m(Tool::Numero, p(60.0, 436.0), p(60.0, 436.0)),
            m(Tool::Arrow, p(700.0, 480.0), p(556.0, 352.0)),
            texte("Keep this one", p(640.0, 490.0)),
        ];
        ed.tool = Tool::Choisir;
        ed.sel = Some(3);
    }

    pub(super) fn open_editor(&mut self, shot: Shot, origine: Option<u64>) {
        let img = egui::ColorImage::from_rgba_unmultiplied([shot.w as usize, shot.h as usize], &shot.rgba);
        let tex = self.ctx.load_texture("capture", img, egui::TextureOptions::LINEAR);
        // fenêtre à la taille de l'image (bornée par la boucle principale à l'écran)
        self.out.resize = Some(vec2(shot.w as f32, shot.h as f32));
        self.editor = Some(Editor { origine, base: shot.rgba, w: shot.w, h: shot.h, marks: Vec::new(), tool: Tool::Arrow, encre: self.s.encre, sel: None, drag: None, deplace: None, saisie: None, annuler: Vec::new(), refaire: Vec::new(), poses: Vec::new(), tex });
    }

    pub(super) fn draw_editor(&mut self, root: &mut egui::Ui) {
        let ctx = &root.ctx().clone();
        let pal = self.pal;
        let Some(ed) = self.editor.as_mut() else { return };
        let (mut copy, mut save, mut close, mut jeter, mut undo, mut redo, mut suppr, mut epingle) = Default::default();
        if ed.saisie.is_none() {
            ctx.input_mut(|i| {
                // egui-winit transforme Ctrl+C en Event::Copy : la touche C n'arrive jamais
                copy = i.consume_key(Modifiers::NONE, Key::Enter) || i.events.contains(&egui::Event::Copy);
                save = i.consume_key(Modifiers::COMMAND, Key::S);
                redo = i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || i.consume_key(Modifiers::COMMAND, Key::Y);
                undo = i.consume_key(Modifiers::COMMAND, Key::Z);
                suppr = i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace);
                epingle = i.consume_key(Modifiers::NONE, Key::P);
                jeter = i.consume_key(Modifiers::SHIFT, Key::Escape);
                let esc = i.consume_key(Modifiers::NONE, Key::Escape);
                close = esc && ed.sel.is_none();
                if esc {
                    ed.sel = None;
                }
                for (t, k) in OUTILS {
                    if i.consume_key(Modifiers::NONE, k) {
                        ed.tool = t;
                        ed.sel = None;
                    }
                }
            });
        }
        let mut qr = false;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(pal.bg).inner_margin(8)).show(root, |ui| {
            // passe à la ligne si la fenêtre est étroite
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (t, _) in OUTILS {
                    let look = if ed.tool == t { Look::active(&pal) } else { Look::tool(&pal) };
                    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
                    let resp = resp.on_hover_text(aide(t));
                    ui.painter().rect_filled(r, 7.0, if resp.hovered() { look.hover } else { look.bg });
                    dessin(ui.painter(), t, r.center(), look.fg);
                    if resp.clicked() {
                        ed.valider_texte(ui.ctx());
                        ed.tool = t;
                        ed.sel = None;
                    }
                }
                ui.add_space(6.0);
                // couleur des prochaines marques, ou de celle qu'on a choisie
                for (i, c) in annotate::COULEURS.into_iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(vec2(22.0, 32.0), Sense::click());
                    ui.painter().circle_filled(r.center(), 6.5, c);
                    if ed.encre.couleur == i {
                        ui.painter().circle_stroke(r.center(), 9.0, Stroke::new(1.5, pal.text));
                    }
                    if resp.on_hover_text(tr!("Couleur (molette : épaisseur)")).clicked() {
                        ed.changer_encre(ui.ctx(), Encre { couleur: i, ..ed.encre });
                    }
                }
                ui.add_space(6.0);
                undo |= icons::button(ui, Icon::Undo, 32.0, Look::tool(&pal), tr!("Annuler (Ctrl+Z)")).clicked();
                qr |= icons::button(ui, Icon::Search, 32.0, Look::tool(&pal), tr!("Lire le QR code")).clicked();
                epingle |= icons::button(ui, Icon::Mini, 32.0, Look::tool(&pal), tr!("Épingler à l'écran (P)")).clicked();
                ui.add_space(8.0);
                copy |= icons::button(ui, Icon::Copy, 32.0, Look::tool(&pal), tr!("Copier (Entrée)")).clicked();
                save |= icons::button(ui, Icon::Save, 32.0, Look::tool(&pal), tr!("Enregistrer (Ctrl+S)")).clicked();
                close |= icons::button(ui, Icon::Close, 32.0, Look::tool(&pal), tr!("Fermer (Échap), jeter (Maj+Échap)")).clicked();
                ui.label(egui::RichText::new(format!("{} × {}", ed.w, ed.h)).size(taille::META).color(pal.muted));
            });
            ui.add_space(6.0);
            let avail = ui.available_size();
            let (iw, ih) = (ed.w as f32, ed.h as f32);
            let k = (avail.x / iw).min(avail.y / ih).min(1.0 / ui.ctx().pixels_per_point());
            let (rect, r) = ui.allocate_exact_size(vec2(iw * k, ih * k), Sense::click_and_drag());
            ui.painter().image(ed.tex.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            let to_img = |p: Pos2| ((p - rect.min) / k).to_pos2().clamp(Pos2::ZERO, pos2(iw, ih));
            let (ep, tol) = (annotate::epaisseur(ed.w, ed.h), 6.0 / k);
            let ptr = ui.input(|i| i.pointer.latest_pos()).map(to_img);
            let presse = ui.input(|i| i.pointer.primary_pressed()) && r.contains_pointer();

            if let (true, Some(q)) = (r.double_clicked(), ptr) {
                // double-clic sur un texte : le modifier, quel que soit l'outil choisi
                if let Some(i) = annotate::sous(&ed.marks, q, tol, ep).filter(|&i| ed.marks[i].tool == Tool::Texte) {
                    (ed.drag, ed.deplace) = (None, None);
                    ed.saisie = Some(Saisie { i: Some(i), texte: ed.marks[i].texte.clone(), pos: ed.marks[i].a, focus: true, encre: ed.marks[i].encre });
                }
            } else if let (true, Some(q)) = (presse, ptr) {
                if ed.saisie.is_some() {
                    ed.valider_texte(ui.ctx()); // un clic à côté termine le texte
                } else {
                    match ed.tool {
                        Tool::Choisir => {
                            ed.sel = annotate::sous(&ed.marks, q, tol, ep);
                            ed.deplace = ed.sel.map(|i| ed.marks[i].clone());
                            ed.drag = ed.sel.map(|_| q);
                        }
                        Tool::Texte => {
                            let pos = q - vec2(0.0, annotate::corps(ed.w, ed.h) * ed.encre.k * 0.6);
                            ed.saisie = Some(Saisie { i: None, texte: String::new(), pos, focus: true, encre: ed.encre });
                        }
                        Tool::Numero => {
                            ed.retenir();
                            ed.marks.push(Mark { tool: Tool::Numero, a: q, b: q, texte: String::new(), encre: ed.encre });
                        }
                        _ => ed.drag = Some(q),
                    }
                }
            }
            let relache = ui.input(|i| !i.pointer.primary_down());
            let mut ebauche = None;
            if let (Some(a), Some(b)) = (ed.drag, ptr) {
                if let (Some(av), Some(i)) = (&ed.deplace, ed.sel) {
                    ed.marks[i] = av.clone();
                    ed.marks[i].deplacer(b - a);
                    if relache {
                        if a != b {
                            let apres = std::mem::replace(&mut ed.marks[i], av.clone());
                            ed.retenir();
                            ed.marks[i] = apres;
                        }
                        ed.deplace = None;
                    }
                } else {
                    let m = Mark { tool: ed.tool, a, b, texte: String::new(), encre: ed.encre };
                    if !relache {
                        ebauche = Some(m);
                    } else if (a - b).length() > 3.0 {
                        ed.retenir();
                        ed.marks.push(m);
                    }
                }
                if relache {
                    ed.drag = None;
                }
            }
            // marques : le texte en cours de saisie est dessiné par son champ
            let pt = ui.painter().with_clip_rect(rect);
            let en_saisie = ed.saisie.as_ref().and_then(|s| s.i);
            let vues: Vec<Mark> = ed.marks.iter().enumerate().filter(|(i, _)| Some(*i) != en_saisie).map(|(_, m)| m.clone()).chain(ebauche.clone()).collect();
            annotate::peindre(&pt, &vues, rect.min, k, ep);
            let ecran = |r: Rect| Rect::from_min_max(rect.min + r.min.to_vec2() * k, rect.min + r.max.to_vec2() * k);
            let voile = |t: Tool| if t == Tool::Blur { Color32::from_gray(128).gamma_multiply(0.6) } else { Color32::from_rgba_unmultiplied(255, 225, 60, 110) };
            // flou ou surligneur pas encore dans l'image (tracé ou déplacement en cours)
            for m in ebauche.iter().chain(ed.deplace.is_some().then(|| ed.sel.map(|i| &ed.marks[i])).flatten()).filter(|m| annotate::change_les_pixels(m)) {
                pt.rect_filled(ecran(m.rect()), 0.0, voile(m.tool));
            }
            if let Some(i) = ed.sel {
                pt.rect_stroke(ecran(ed.marks[i].boite(ep)).expand(4.0), 3.0, Stroke::new(1.5, pal.accent), egui::StrokeKind::Middle);
            }
            if r.hovered() {
                let dessus = ptr.is_some_and(|q| annotate::sous(&ed.marks, q, tol, ep).is_some());
                ui.ctx().set_cursor_icon(match ed.tool {
                    Tool::Choisir if dessus => egui::CursorIcon::Move,
                    Tool::Choisir => egui::CursorIcon::Default,
                    Tool::Texte => egui::CursorIcon::Text,
                    _ => egui::CursorIcon::Crosshair,
                });
            }
            let crans = if r.contains_pointer() { ui.input(|i| i.smooth_scroll_delta.y) / 50.0 } else { 0.0 };
            if crans != 0.0 {
                let mut e = ed.encre;
                e.grossir(crans);
                ed.changer_encre(ui.ctx(), e);
            }
            let mut fini = false;
            if let Some(s) = ed.saisie.as_mut() {
                let at = rect.min + s.pos.to_vec2() * k;
                let corps = annotate::corps(ed.w, ed.h) * s.encre.k * k;
                egui::Area::new(egui::Id::unique("editeur-saisie")).order(egui::Order::Foreground).fixed_pos(at - vec2(4.0, 3.0)).show(ui.ctx(), |ui| {
                    egui::Frame::new().stroke(Stroke::new(1.0, pal.accent)).corner_radius(4).inner_margin(egui::Margin::same(3)).show(ui, |ui| {
                        let r = ui.add(egui::TextEdit::multiline(&mut s.texte).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width((rect.right() - at.x).clamp(80.0, 600.0)).desired_rows(1).font(egui::FontId::proportional(corps)).text_color(s.encre.teinte()).lock_focus(true));
                        // une zone neuve est d'abord dessinée à blanc : le focus ne tient qu'à l'image suivante
                        if s.focus {
                            r.request_focus();
                            s.focus = !r.has_focus() || ui.is_sizing_pass();
                        }
                        fini = ui.input(|i| i.key_pressed(Key::Escape)) || ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
                    });
                });
            }
            if fini {
                ed.valider_texte(ui.ctx());
            }
        });
        if let (true, Some(i)) = (suppr, ed.sel.take_if(|_| suppr)) {
            ed.retenir();
            ed.marks.remove(i);
        }
        if undo || redo {
            let (de, vers) = if undo { (&mut ed.annuler, &mut ed.refaire) } else { (&mut ed.refaire, &mut ed.annuler) };
            if let Some(v) = de.pop() {
                vers.push(std::mem::replace(&mut ed.marks, v));
                ed.sel = None;
            }
        }
        // flous et surlignages : refaits dans l'image quand ils changent, pas pendant un geste
        let poses: Vec<Mark> = ed.marks.iter().filter(|m| annotate::change_les_pixels(m)).cloned().collect();
        if ed.deplace.is_none() && poses != ed.poses {
            let img = annotate::fond(&ed.base, ed.w, ed.h, &poses);
            // une texture neuve : modifier l'ancienne sur place laisserait le rendu à l'image d'avant
            ed.tex = ctx.load_texture("capture", egui::ColorImage::from_rgba_unmultiplied([ed.w as usize, ed.h as usize], &img), egui::TextureOptions::LINEAR);
            ed.poses = poses;
        }
        if copy || save || epingle || close {
            ed.valider_texte(ctx);
        }
        if qr {
            let (b, w, h) = (ed.base.clone(), ed.w, ed.h);
            self.lire_qr_pixels(b, w, h);
        } else if epingle {
            // l'image va aussi dans l'historique, comme une copie
            let img = annotate::render(&ed.base, ed.w, ed.h, &ed.marks);
            self.out.epingler.extend(image::RgbaImage::from_raw(ed.w, ed.h, img));
            self.finish_capture(Fin::Copier);
        } else if jeter {
            self.editor = None;
            self.out.hide = true;
        } else if close || copy || save {
            self.finish_capture(if save { Fin::Enregistrer } else if copy { Fin::Copier } else { Fin::Garder });
        }
    }

    /// Garde l'image annotée dans l'historique (son texte est lu en fond), la copie et l'écrit en PNG
    /// si c'est demandé. Une image de l'historique qu'on n'a pas annotée n'y entre pas deux fois.
    fn finish_capture(&mut self, fin: Fin) {
        let Some(ed) = self.editor.take() else { return };
        if self.s.encre != ed.encre {
            self.s.encre = ed.encre;
            self.saver.touch();
        }
        self.out.hide = true;
        let connue = ed.origine.filter(|_| ed.marks.is_empty());
        if connue.is_some() && fin == Fin::Garder {
            return;
        }
        let png = (fin == Fin::Enregistrer).then(|| self.nom_image(now(), true));
        let secret = connue.and_then(|i| self.store.as_ref()?.get(i)).is_some_and(|e| e.secret);
        let (hwnd, wake) = (self.hwnd, self.wake.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.rendus.push_back(rx);
        self.fonds.lancer_travail(move || {
            let px = Arc::new((annotate::render(&ed.base, ed.w, ed.h, &ed.marks), ed.w, ed.h));
            let copie = if fin == Fin::Garder { Ok(()) } else { clip::write_image(hwnd as _, &px.0, px.1, px.2, secret) };
            let hash = store::hash(&px.0) ^ 1;
            let _ = tx.send(Rendue { px, hash, connue, png, copie });
            wake(Job::Capture);
        });
        if !super::en_vrai() {
            self.recevoir_capture();
        }
    }

    /// Une capture est rendue : son entrée, puis son fichier.
    pub(super) fn recevoir_capture(&mut self) {
        let Some(r) = self.rendus.pop_front().and_then(|rx| rx.recv().ok()) else { return };
        if let Err(m) = r.copie {
            self.toast(m, true);
        }
        let (px, mut id) = (r.px, r.connue.unwrap_or(0));
        if let (None, Some(st)) = (r.connue, self.store.as_mut()) {
            let t = now();
            let e = Entry { kind: Kind::Image, t, created: t, src: "Capture".into(), w: px.1, h: px.2, hash: r.hash, ..Default::default() };
            let (i, new) = st.add(e);
            id = i;
            if new {
                self.compteurs.ajouter(true);
            }
            if new || !st.a_image(i) {
                self.fonds.enregistrer(i, px.clone(), self.s.ocr);
            }
        }
        if let Some(p) = r.png {
            let wake = self.wake.clone();
            self.fonds.lancer_travail(move || wake(Job::Fichier(id, super::ecrire_png(&p, &px.0, px.1, px.2).map(|_| p))));
        }
        self.alertes();
    }

    /// Fichier d'une image de l'historique, prise à l'instant `t` ; jamais un fichier déjà là.
    pub(super) fn nom_image(&self, t: i64, capture: bool) -> PathBuf {
        let dir = self.s.dossier_captures.clone().map(PathBuf::from).unwrap_or_else(captures_dir);
        let quand = chrono::DateTime::from_timestamp(t, 0).unwrap_or_default().with_timezone(&chrono::Local).format("%Y-%m-%d %H.%M.%S");
        let nom = format!("{} {quand}", if capture { tr!("Capture") } else { tr!("Image") });
        (1..).map(|n| dir.join(if n == 1 { format!("{nom}.png") } else { format!("{nom} ({n}).png") })).find(|p| !p.exists()).unwrap_or_default()
    }
}
