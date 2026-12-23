//! Fenêtre rapide : l'historique en petite liste, ouverte par-dessus l'appli en cours sans lui
//! prendre le focus. La frappe arrive par `clavier` ; Entrée ou un clic colle et referme.

use super::fil::{cr, f, fb, icone, texte};
use super::App;
use crate::cartes::{self, Genre};
use crate::clavier::Frappe;
use crate::snippets::{self, Snippet};
use crate::store::Kind;
use egui::{Align2, Color32, Id, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::Icon;
use socle::tr;

/// Taille de la fenêtre, en points.
pub const TAILLE: egui::Vec2 = vec2(460.0, 500.0);
const LIGNE: f32 = 46.0;

#[derive(Default)]
pub struct Rapide {
    pub(super) query: String,
    pub(super) sel: usize,
    ids: Vec<u64>,
    /// tous les snippets, et ceux dont le nom répond à la recherche (devant l'historique)
    snippets: Vec<Snippet>,
    trouves: Vec<usize>,
    cle: Option<(String, u64)>,
    /// Alt+1…9 reçu
    pub rang: Option<usize>,
    defile: bool,
    pub(super) miniatures: std::collections::HashMap<u64, Option<egui::TextureHandle>>,
    pub fermer: bool,
}

impl Rapide {
    /// Lignes de la liste : les snippets trouvés, puis les entrées.
    fn nombre(&self) -> usize {
        self.trouves.len() + self.ids.len()
    }

    fn snippet(&self, i: usize) -> Option<&Snippet> {
        self.trouves.get(i).and_then(|k| self.snippets.get(*k))
    }

    fn entree(&self, i: usize) -> Option<u64> {
        self.ids.get(i.checked_sub(self.trouves.len())?).copied()
    }
}

impl App {
    /// Prépare le contexte d'une nouvelle fenêtre rapide (polices, couleurs de Clip).
    pub fn ouvrir_rapide(&mut self, ctx: &egui::Context) {
        use socle::theme;
        // le thème a pu changer pendant que la fenêtre principale était cachée
        let principal = self.ctx.clone();
        self.hab.debut(&principal);
        self.couleurs(&principal);
        theme::install_fonts_with(ctx, theme::FontOptions { bold: true, ..Default::default() });
        theme::apply(ctx, &self.opaque);
        ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        self.revealed.clear(); // chaque ouverture repart avec les secrets masqués
        let mut r = Rapide { snippets: snippets::charger(&self.dir).unwrap_or_default(), ..Default::default() };
        // captures de test : « rapide », « rapide=<recherche> »
        if socle::testmode::enabled() {
            if let Some(q) = std::env::var("MEMOIRE_SCENE").ok().as_deref().and_then(|s| s.strip_prefix("rapide=")) {
                r.query = q.into();
            }
        }
        self.rapide = Some(r);
    }

    /// Touche reçue par la veille : en événement egui pour la fenêtre rapide.
    pub fn frappe(&mut self, f: Frappe, events: &mut Vec<egui::Event>) {
        match f {
            Frappe::Texte(t) => events.push(egui::Event::Text(t)),
            Frappe::Touche(key) => events.extend([true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE })),
            Frappe::Rang(n) => {
                if let Some(r) = self.rapide.as_mut() {
                    r.rang = Some(n);
                }
            }
        }
    }

    fn rapide_resultats(&mut self, r: &mut Rapide) {
        let Some(gen_) = self.store.as_ref().map(|s| s.generation) else { return };
        let cle = Some((r.query.clone(), gen_));
        if r.cle == cle {
            return;
        }
        let Some(st) = self.store.as_mut() else { return };
        self.index.suivre(st);
        let st = &*st;
        if r.cle.as_ref().is_none_or(|c| c.0 != r.query) {
            (r.sel, r.defile) = (0, true);
        }
        r.ids = if r.query.trim().is_empty() {
            st.entries.iter().take(60).map(|e| e.id).collect()
        } else {
            self.index.chercher(&st.entries, &r.query).into_iter().take(60).map(|i| st.entries[i].id).collect()
        };
        // le nom du snippet commence par ce qu'on tape, ou l'un de ses mots
        let q = socle::fuzzy::fold(r.query.trim());
        r.trouves = r.snippets.iter().enumerate().filter(|(_, s)| q.len() >= 2 && socle::fuzzy::fold(&s.nom).split([' ', '-', '_', '.']).any(|m| m.starts_with(&q))).map(|(i, _)| i).take(3).collect();
        r.sel = r.sel.min(r.nombre().saturating_sub(1));
        r.cle = cle;
    }

    /// Une image de la fenêtre rapide.
    pub fn frame_rapide(&mut self, ui: &mut Ui) {
        let Some(mut r) = self.rapide.take() else { return };
        self.rapide_ui(&mut r, ui);
        self.rapide = Some(r);
    }

    fn rapide_ui(&mut self, r: &mut Rapide, root: &mut Ui) {
        let p = self.opaque;
        let ctx = root.ctx().clone();
        let (haut, bas, entree, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
        let (page_haut, page_bas) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::PageUp), i.consume_key(Modifiers::NONE, Key::PageDown)));
        if esc {
            r.fermer = true;
        }
        if haut && r.sel > 0 {
            (r.sel, r.defile) = (r.sel - 1, true);
        }
        if bas && r.sel + 1 < r.nombre() {
            (r.sel, r.defile) = (r.sel + 1, true);
        }
        if page_haut {
            (r.sel, r.defile) = (r.sel.saturating_sub(8), true);
        }
        if page_bas {
            (r.sel, r.defile) = ((r.sel + 8).min(r.nombre().saturating_sub(1)), true);
        }
        let mut choisi = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(p.surface)).show(root, |ui| {
            let s = ui.max_rect();
            ui.painter().rect(s, 0.0, Color32::TRANSPARENT, Stroke::new(1.0, p.border), StrokeKind::Inside);
            // recherche
            let sr = Rect::from_min_size(s.min + vec2(12.0, 12.0), vec2(s.width() - 24.0, 40.0));
            ui.painter().rect(sr, cr(self.hab.arrondi() as f32), p.bg, Stroke::new(1.0, p.border), StrokeKind::Inside);
            icone(ui, pos2(sr.left() + 20.0, sr.center().y), 16.0, Icon::Search, p.accent);
            let zone = Rect::from_min_max(pos2(sr.left() + 38.0, sr.top()), pos2(sr.right() - 10.0, sr.bottom()));
            let mut c = ui.new_child(egui::UiBuilder::new().max_rect(zone).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let id = Id::unique("rapide-recherche");
            c.add(egui::TextEdit::singleline(&mut r.query).id(id).hint_text(egui::RichText::new(tr!("Chercher")).color(p.muted)).frame(egui::Frame::NONE).desired_width(zone.width()).margin(egui::Margin::ZERO).font(f(15.0)).text_color(p.text).align(Align2::LEFT_CENTER)).request_focus();
            self.rapide_resultats(r);
            if entree {
                choisi = Some(r.sel);
            }
            if let Some(n) = r.rang.take() {
                choisi = Some(n).filter(|n| *n < r.nombre()).or(choisi);
            }
            // liste
            let liste = Rect::from_min_max(pos2(s.left() + 6.0, sr.bottom() + 8.0), pos2(s.right() - 6.0, s.bottom() - if self.toasts.current().is_some() { 34.0 } else { 6.0 }));
            let defile = std::mem::take(&mut r.defile);
            ui.scope_builder(egui::UiBuilder::new().max_rect(liste), |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("rapide-liste").show(ui, |ui| {
                    let (tout, _) = ui.allocate_exact_size(vec2(ui.available_width(), LIGNE * r.nombre() as f32), Sense::hover());
                    for i in 0..r.nombre() {
                        let l = Rect::from_min_size(pos2(tout.left(), tout.top() + i as f32 * LIGNE), vec2(tout.width(), LIGNE));
                        if i == r.sel && defile {
                            ui.scroll_to_rect(l, None);
                        }
                        if l.intersects(ui.clip_rect()) && self.rapide_ligne(ui, r, i, l) {
                            choisi = Some(i);
                        }
                    }
                });
            });
            if r.nombre() == 0 {
                texte(ui, liste.center(), Align2::CENTER_CENTER, if r.query.trim().is_empty() { tr!("Vide") } else { tr!("Aucun") }, f(14.0), p.muted);
            }
            // pied : un message, sinon rien
            let pied = Rect::from_min_max(pos2(s.left() + 16.0, s.bottom() - 30.0), pos2(s.right() - 16.0, s.bottom() - 4.0));
            if self.toasts.current().is_some() {
                ui.scope_builder(egui::UiBuilder::new().max_rect(pied).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| self.toasts.ui(ui, &p));
            }
        });
        if let Some(s) = choisi.and_then(|i| r.snippet(i)).cloned() {
            r.fermer = true;
            if snippets::analyser(&s.texte).champs.is_empty() {
                self.coller_snippet(&s);
            } else {
                self.out.snippet = Some(s.id);
            }
        } else if let Some(id) = choisi.and_then(|i| r.entree(i)) {
            let masque = self.masque(&[id]);
            self.coller(&[id]);
            // un secret est seulement copié : la fenêtre reste pour le dire
            r.fermer = !masque;
        }
    }

    /// Une ligne ; vrai si on clique dessus.
    fn rapide_ligne(&mut self, ui: &mut Ui, r: &mut Rapide, i: usize, l: Rect) -> bool {
        let p = self.opaque;
        if let Some(s) = r.snippet(i) {
            return ligne_snippet(ui, &p, s, i, i == r.sel, l);
        }
        let Some(e) = r.entree(i).and_then(|id| self.store.as_ref()?.get(id)) else { return false };
        let g = cartes::genre(e);
        let resp = ui.interact(l, Id::unique(("rapide", e.id)), Sense::click());
        if i == r.sel || resp.hovered() {
            ui.painter().rect_filled(l.shrink2(vec2(2.0, 1.0)), cr(8.0), if i == r.sel { p.sel_bg } else { p.hover_bg });
        }
        let ic = Rect::from_center_size(pos2(l.left() + 26.0, l.center().y), vec2(34.0, 34.0));
        let mini = (e.kind == Kind::Image).then(|| {
            let (dir, id, ctx) = (&self.dir, e.id, ui.ctx());
            r.miniatures
                .entry(id)
                .or_insert_with(|| {
                    let (px, w, h) = crate::store::ImageReader::new(dir).ok()?.thumb(id).ok()?;
                    Some(ctx.load_texture("mini", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px), egui::TextureOptions::LINEAR))
                })
                .clone()
        });
        match mini.flatten() {
            Some(t) => {
                let s = t.size_vec2();
                let c = s.x.min(s.y);
                let d = vec2((s.x - c) / s.x, (s.y - c) / s.y) / 2.0;
                egui::Image::new((t.id(), ic.size())).uv(Rect::from_min_max(pos2(d.x, d.y), pos2(1.0 - d.x, 1.0 - d.y))).corner_radius(cr(6.0)).paint_at(ui, ic);
            }
            None => icone(ui, ic.center(), 17.0, super::fil::icone_genre(g), p.accent),
        }
        let ligne = super::one_line(&e.text);
        let t = match g {
            Genre::Secret => "••••••••••••".to_string(),
            Genre::Image if ligne.is_empty() || e.secret => tr!("Image {w} × {h}", w = e.w, h = e.h),
            Genre::Fichier => e.text.lines().map(|l| l.rsplit('\\').next().unwrap_or(l)).collect::<Vec<_>>().join(", "),
            _ => ligne,
        };
        let large = l.width() - 52.0 - if e.pinned { 64.0 } else { 44.0 };
        let q = r.query.trim();
        let gal = if q.is_empty() || g == Genre::Secret { socle::ui::trunc(ui, &t, f(14.0), p.text, large) } else { socle::ui::highlighted(ui, &t, q, f(14.0), p.text, p.accent, large) };
        ui.painter().galley(pos2(l.left() + 52.0, l.center().y - gal.size().y / 2.0), gal, p.text);
        numero(ui, &p, i, l);
        if e.pinned {
            icone(ui, pos2(l.right() - 46.0, l.center().y), 12.0, Icon::Pin, p.accent);
        }
        resp.clicked()
    }
}

/// Pastille du numéro Alt+n.
fn numero(ui: &Ui, p: &socle::theme::Palette, i: usize, l: Rect) {
    if i < 9 {
        let b = Rect::from_center_size(pos2(l.right() - 22.0, l.center().y), vec2(24.0, 18.0));
        ui.painter().rect_filled(b, cr(5.0), socle::theme::blend(p.surface, p.text, 0.08));
        texte(ui, b.center(), Align2::CENTER_CENTER, &(i + 1).to_string(), fb(11.0), p.muted);
    }
}

/// Un snippet : son nom, puis le début de son texte. Vrai si on clique dessus.
fn ligne_snippet(ui: &Ui, p: &socle::theme::Palette, s: &Snippet, i: usize, choisi: bool, l: Rect) -> bool {
    let resp = ui.interact(l, Id::unique(("rapide-snippet", s.id)), Sense::click());
    if choisi || resp.hovered() {
        ui.painter().rect_filled(l.shrink2(vec2(2.0, 1.0)), cr(8.0), if choisi { p.sel_bg } else { p.hover_bg });
    }
    icone(ui, pos2(l.left() + 26.0, l.center().y), 17.0, Icon::Star, p.accent);
    let large = l.width() - 96.0;
    let nom = socle::ui::trunc(ui, &s.nom, fb(14.0), p.text, large * 0.6);
    let x = l.left() + 52.0 + nom.size().x + 10.0;
    ui.painter().galley(pos2(l.left() + 52.0, l.center().y - nom.size().y / 2.0), nom, p.text);
    let suite = socle::ui::trunc(ui, &super::one_line(&s.texte), f(13.0), p.muted, l.right() - 44.0 - x);
    ui.painter().galley(pos2(x, l.center().y - suite.size().y / 2.0), suite, p.muted);
    numero(ui, p, i, l);
    resp.clicked()
}
