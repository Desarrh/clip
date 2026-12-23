//! Dessin de l'historique, maquette « Fil » (mêmes mesures que `socle/examples/maquettes.rs`,
//! `memoire_fil`) : grand titre, recherche, filtres en pastilles, jour affiché et jours récents,
//! cartes par genre en colonnes, aperçu en grand (Espace), fenêtre « Réglages ». Sur un fond
//! d'image, l'en-tête et chaque carte sont des plaques de verre séparées.

use super::{App, filters, now, src_label};
use crate::cartes::{self, Genre};
use crate::store::{Entry, Kind};
use crate::transform;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::{self, Icon};
use socle::theme::{self, Palette, anim, hex};
use socle::tr;
use std::rc::Rc;

/// Marge gauche et droite du contenu.
const MARGE: f32 = 40.0;
/// Écart entre deux cartes.
const ECART: f32 = 14.0;
/// Largeur minimale d'une colonne de cartes.
const COLONNE: f32 = 240.0;
/// Haut des cartes (sous le titre de section), depuis le haut de la fenêtre.
const HAUT_CARTES: f32 = 230.0;

/// Placement des cartes : rectangles relatifs, titres de jours (y, jour), hauteur totale.
pub(super) struct Places {
    cle: [f32; 4],
    cartes: Vec<Rect>,
    titres: Vec<(f32, chrono::NaiveDate)>,
    total: f32,
}

/// Éditeur des raccourcis (état de la saisie en cours).
fn id_raccourcis() -> Id {
    Id::unique("memoire-raccourcis")
}

pub(super) fn f(t: f32) -> FontId {
    FontId::proportional(t)
}
pub(super) fn fb(t: f32) -> FontId {
    FontId::new(t, theme::bold())
}
fn mono(t: f32) -> FontId {
    FontId::monospace(t)
}
pub(super) fn cr(r: f32) -> CornerRadius {
    CornerRadius::same(r.round().clamp(0.0, 255.0) as u8)
}

pub(super) fn texte(ui: &Ui, pos: Pos2, al: Align2, s: &str, font: FontId, c: Color32) -> Rect {
    ui.painter().text(pos, al, s, font, c)
}

pub(super) fn icone(ui: &Ui, c: Pos2, taille: f32, ic: Icon, col: Color32) {
    icons::paint(ui.painter(), Rect::from_center_size(c, vec2(taille, taille)), ic, col);
}

/// Ombre portée noire sous une carte (pas de halo coloré).
fn ombre(ui: &Ui, r: Rect, rayon: f32, flou: u8, dy: i8, c: Color32) {
    ui.painter().add(egui::Shadow { offset: [0, dy], blur: flou, spread: 0, color: c }.as_shape(r, cr(rayon)));
}

/// Nuances de la maquette « Fil » tirées de la palette : aplats nets sur fond uni, voiles sur
/// une image (ils suivent alors l'opacité choisie dans Apparence, jusqu'à 0 %).
#[derive(Clone, Copy)]
struct Tons {
    carte: Color32,
    carte_survol: Color32,
    lisere: Color32,
    /// filtre inactif
    puce: Color32,
    /// numéro Alt+n, « texte reconnu », touches
    pastille: Color32,
    /// texte tertiaire (heure, indications)
    discret: Color32,
    /// genre d'une carte
    libelle: Color32,
    code: Color32,
    code_texte: Color32,
    json: Color32,
    pdf: Color32,
}

/// Icône d'un fichier selon son extension.
fn icone_fichier(nom: &str) -> Icon {
    let ext = nom.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Icon::Pdf,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" => Icon::Image,
        "mp4" | "mkv" | "mov" | "avi" | "webm" => Icon::Video,
        "mp3" | "flac" | "wav" | "ogg" | "m4a" => Icon::Audio,
        "zip" | "7z" | "rar" | "tar" | "gz" => Icon::Archive,
        "rs" | "py" | "js" | "ts" | "json" | "toml" | "c" | "cpp" | "h" | "cs" | "go" | "html" | "css" => Icon::Code,
        _ if !nom.contains('.') => Icon::Folder,
        _ => Icon::File,
    }
}

pub(super) fn icone_genre(g: Genre) -> Icon {
    match g {
        Genre::Lien => Icon::Link,
        Genre::Commande => Icon::Terminal,
        Genre::Image => Icon::Image,
        Genre::Secret => Icon::Eye,
        Genre::Json => Icon::Code,
        Genre::Fichier => Icon::File,
        Genre::Texte => Icon::TextFile,
    }
}

/// Nom du genre d'une entrée (une capture s'appelle « Capture »).
fn nom_carte(g: Genre, e: &Entry) -> &'static str {
    if g == Genre::Image && e.src == "Capture" { tr!("Capture") } else { g.nom() }
}

/// Teinte de l'indicateur de zoom, lisible sur le fond de l'image.
fn p_texte_zoom(sombre: bool) -> Color32 {
    if sombre { Color32::WHITE.gamma_multiply(0.7) } else { Color32::BLACK.gamma_multiply(0.6) }
}

/// Bouton de l'aperçu en grand (maquette B) : pilule d'accent avec texte pour l'action
/// principale, rond avec icône et infobulle pour les autres.
fn bouton(ui: &mut Ui, p: &Palette, ic: Icon, label: &str, principal: bool, actif: bool) -> egui::Response {
    let voile = if p.dark { Color32::WHITE.gamma_multiply(0.08) } else { Color32::BLACK.gamma_multiply(0.06) };
    if principal {
        let g = ui.painter().layout_no_wrap(label.into(), fb(13.5), p.on_accent);
        let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 50.0, 38.0), Sense::click());
        ui.painter().rect_filled(r, cr(19.0), p.accent);
        anim::fond(ui, r, &resp, false, voile, voile, cr(19.0));
        icone(ui, pos2(r.left() + 22.0, r.center().y), 15.0, ic, p.on_accent);
        ui.painter().galley(pos2(r.left() + 38.0, r.center().y - g.size().y / 2.0), g, p.on_accent);
        return resp;
    }
    let (r, resp) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
    ui.painter().rect(r, cr(19.0), if actif { p.sel_bg } else { Color32::TRANSPARENT }, Stroke::new(1.0, p.border), StrokeKind::Inside);
    anim::fond(ui, r, &resp, false, voile, voile, cr(19.0));
    icone(ui, r.center(), 15.0, ic, if actif { p.accent } else { p.text });
    resp.on_hover_text(label)
}

/// Une ligne du menu d'une carte : icône, nom, touche.
fn ligne_menu(ui: &mut Ui, p: &Palette, ic: Icon, nom: &str, touche: &str) -> bool {
    let g = ui.painter().layout_no_wrap(nom.into(), f(13.5), p.text);
    let k = ui.painter().layout_no_wrap(socle::i18n::keys(touche), f(11.5), p.muted);
    let (r, resp) = ui.allocate_exact_size(vec2((g.size().x + k.size().x + 72.0).max(230.0), 30.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, cr(6.0), p.hover_bg);
    }
    icone(ui, pos2(r.left() + 18.0, r.center().y), 15.0, ic, p.accent);
    ui.painter().galley(pos2(r.left() + 36.0, r.center().y - g.size().y / 2.0), g, p.text);
    ui.painter().galley(pos2(r.right() - 12.0 - k.size().x, r.center().y - k.size().y / 2.0), k, p.muted);
    if resp.clicked() {
        ui.close();
    }
    resp.clicked()
}

impl App {
    /// Clic droit sur une carte : six lignes au plus.
    fn menu_carte(&self, ui: &mut Ui, id: u64) -> Option<&'static str> {
        let e = self.store.as_ref()?.get(id)?;
        let p = self.opaque;
        ui.spacing_mut().item_spacing.y = 1.0;
        let mut v = vec![("copier", Icon::Copy, tr!("Copier").to_string(), "Ctrl+C")];
        if self.s.coller_direct {
            v.insert(0, ("coller", Icon::Check, tr!("Coller").into(), "Entrée"));
        }
        if self.multi.len() < 2 {
            if e.masquee() {
                v.push(("reveler", Icon::Eye, if self.revealed.contains(&id) { tr!("Masquer").into() } else { tr!("Révéler").into() }, "Ctrl+R"));
            } else if e.kind == Kind::Image {
                v.push(("enregistrer", Icon::Save, tr!("Enregistrer en PNG").into(), "Ctrl+S"));
            } else if super::ouvrable(e).is_some() {
                v.push(("ouvrir", Icon::Open, tr!("Ouvrir").into(), "Ctrl+Entrée"));
            } else {
                v.push(("corriger", Icon::Edit, tr!("Corriger le texte").into(), "F2"));
            }
            v.push(("epingler", Icon::Pin, if e.pinned { tr!("Désépingler").into() } else { tr!("Épingler").into() }, "Ctrl+P"));
            if !e.src.is_empty() && e.src != "Capture" {
                v.push(("ignorer", Icon::Block, tr!("Ne plus garder depuis {a}", a = src_label(&e.src)), ""));
            }
        }
        v.push(("supprimer", Icon::Trash, tr!("Supprimer").into(), "Suppr"));
        let mut choisi = None;
        for (cmd, ic, nom, touche) in v {
            if ligne_menu(ui, &p, ic, &nom, touche) {
                choisi = Some(cmd);
            }
        }
        choisi
    }

    fn tons(&self) -> Tons {
        let p = &self.pal;
        let o = &self.opaque;
        let image = self.hab.avec_image();
        let carte = if p.dark || image { p.surface } else { theme::blend(p.surface, Color32::WHITE, 0.45) };
        // verre invisible : texte discret = `muted` (assez clair pour un contour sombre ; mélangé à
        // la surface, il recevait un contour clair et paraissait en gras blanc)
        let discret = if image && self.hab.verre_invisible() { o.muted } else { theme::blend(o.muted, o.surface, 0.25) };
        let libelle = theme::blend(o.text, o.muted, 0.15);
        let (code_texte, json, pdf) = if p.dark { (hex(0xE9C46A), hex(0x9ECE6A), hex(0xFF7B72)) } else { (p.accent, p.add, p.del) };
        if image {
            Tons { carte, carte_survol: theme::blend(carte, p.soft, 0.5), lisere: p.border, puce: p.soft, pastille: p.soft, discret, libelle, code: p.soft, code_texte, json, pdf }
        } else {
            let base = if p.dark { p.surface } else { p.bg };
            Tons {
                carte,
                carte_survol: if p.dark { p.soft } else { Color32::WHITE },
                lisere: theme::blend(p.surface, p.border, 0.6),
                puce: theme::blend(base, p.text, if p.dark { 0.03 } else { 0.05 }),
                pastille: theme::blend(p.surface, p.text, 0.08),
                discret,
                libelle,
                code: if p.dark { p.chrome } else { p.code },
                code_texte,
                json,
                pdf,
            }
        }
    }

    pub(super) fn draw_history(&mut self, root: &mut Ui) {
        let ctx = &root.ctx().clone();
        self.refresh();
        let op = self.opaque;
        if self.palette.handle_shortcut(ctx) {
            self.focus_search = false;
        }
        // la liste des commandes n'est faite que si on la regarde
        let cmds = if self.palette.is_open() || self.help { self.commands() } else { Vec::new() };
        if let Some(id) = self.palette.show(ctx, &op, &cmds) {
            self.run_command(&id);
            self.focus_search = true;
        }
        socle::ui::help_window(ctx, &op, &mut self.help, &cmds);
        let modal = self.palette.is_open() || self.help || self.apparence;
        if !modal {
            self.keys(ctx);
            // la touche a pu changer de jour ou de filtre : résultats à jour avant le dessin
            self.refresh();
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
            let s = ui.max_rect();
            let image = self.hab.avec_image();
            // plaque de l'en-tête, dessinée sous son contenu (taille connue après)
            let plaque = ui.painter().add(egui::Shape::Noop);
            self.entete(ui, s, modal);
            let groupe = !self.query.trim().is_empty() || self.filter == 5;
            if !groupe {
                self.barre_jour(ui, s);
            }
            // en recherche, le titre de chaque jour est dans la zone des cartes (à la place de la barre du jour)
            let haut = s.top() + if groupe { HAUT_CARTES - 26.0 } else { HAUT_CARTES };
            if image {
                // sur une image : en-tête et cartes flottent séparément, l'image se voit entre eux
                let r = Rect::from_min_max(s.min + vec2(12.0, 12.0), pos2(s.right() - 12.0, s.top() + if groupe { 192.0 } else { 222.0 }));
                let reflet = if self.pal.dark { Color32::WHITE.gamma_multiply(0.14) } else { Color32::WHITE.gamma_multiply(0.6) };
                self.hab.marquer(ui.ctx(), r, 18.0);
                ui.painter().set(plaque, egui::epaint::RectShape::new(r, cr(18.0), self.pal.surface, Stroke::new(1.0, reflet), StrokeKind::Inside));
            }
            let zone = Rect::from_min_max(pos2(s.left() + self.marge(), haut), pos2(s.right() - self.marge(), s.bottom() - 36.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(zone), |ui| self.cartes(ui));
            self.pied(ui, s);
        });
        if self.detail {
            self.draw_detail(ctx);
        }
        if self.apparence {
            self.draw_apparence(ctx);
        }
    }

    /// Titre, compteur, Capture, recherche, filtres.
    fn entete(&mut self, ui: &mut Ui, s: Rect, modal: bool) {
        let p = self.pal;
        let t = self.tons();
        let (lx, rx) = (s.left() + self.marge(), s.right() - self.marge());
        let titre = texte(ui, pos2(lx, s.top() + 48.0), Align2::LEFT_CENTER, "Clip", FontId::new(34.0, theme::display()), p.text);
        let n = self.store.as_ref().map_or(0, |s| s.entries.len());
        let c = texte(ui, pos2(titre.right() + 28.0, s.top() + 54.0), Align2::LEFT_CENTER, &n.to_string(), f(13.0), p.muted);
        // nombre et bouclier : le détail en infobulle
        let cadenas = Rect::from_center_size(pos2(c.right() + 14.0, c.center().y), vec2(18.0, 18.0));
        ui.interact(c.union(cadenas), Id::unique("chiffre"), Sense::hover()).on_hover_text(tr!("{n} entrée, chiffrée sur ce PC|{n} entrées, chiffrées sur ce PC", n = n));
        icone(ui, cadenas.center(), 13.0, Icon::Shield, t.discret);

        // Capture (seul aplat d'accent de l'en-tête), puis Réglages
        let g = ui.painter().layout_no_wrap(tr!("Capture").into(), fb(13.0), p.on_accent);
        let cap = Rect::from_min_size(pos2(rx - g.size().x - 62.0, s.top() + 30.0), vec2(g.size().x + 62.0, 38.0));
        let rc = ui.interact(cap, Id::unique("capture"), Sense::click()).on_hover_text(format!("{}  ·  {}", socle::i18n::keys(&self.s.raccourci_capture), tr!("puis D : même zone")));
        ui.painter().rect_filled(cap, cr(19.0), p.accent);
        anim::fond(ui, cap, &rc, false, Color32::WHITE.gamma_multiply(0.12), Color32::WHITE.gamma_multiply(0.12), cr(19.0));
        icone(ui, pos2(cap.left() + 22.0, cap.center().y), 16.0, Icon::Camera, p.on_accent);
        ui.painter().galley(pos2(cap.left() + 40.0, cap.center().y - g.size().y / 2.0), g, p.on_accent);
        if rc.clicked() {
            self.run_command("capture");
        }
        let c3 = Rect::from_center_size(pos2(cap.left() - 27.0, cap.center().y), vec2(38.0, 38.0));
        let r3 = ui.interact(c3, Id::unique("capture-3s"), Sense::click()).on_hover_text(tr!("Capture dans 3 s"));
        anim::fond(ui, c3, &r3, false, p.hover_bg, p.sel_bg, cr(19.0));
        icone(ui, c3.center(), 18.0, Icon::Clock, if r3.hovered() { p.accent } else { p.muted });
        if r3.clicked() {
            self.run_command("capture_3s");
        }
        let ap = Rect::from_center_size(pos2(c3.center().x - 46.0, cap.center().y), vec2(38.0, 38.0));
        let ra = ui.interact(ap, Id::unique("reglages"), Sense::click()).on_hover_text(tr!("Réglages"));
        anim::fond(ui, ap, &ra, self.apparence, p.hover_bg, p.sel_bg, cr(19.0));
        icone(ui, ap.center(), 18.0, Icon::Settings, if ra.hovered() || self.apparence { p.accent } else { p.muted });
        if ra.clicked() {
            self.apparence = !self.apparence;
        }
        // tableaux blancs
        let tb = Rect::from_center_size(pos2(ap.center().x - 46.0, ap.center().y), vec2(38.0, 38.0));
        let rt = ui.interact(tb, Id::unique("tableaux"), Sense::click()).on_hover_text(tr!("Tableaux blancs (Ctrl+B)"));
        anim::fond(ui, tb, &rt, false, p.hover_bg, p.sel_bg, cr(19.0));
        icone(ui, tb.center(), 18.0, Icon::Grid, if rt.hovered() { p.accent } else { p.muted });
        if rt.clicked() {
            self.ouvrir_planche();
        }
        let sb = Rect::from_center_size(pos2(tb.center().x - 46.0, tb.center().y), vec2(38.0, 38.0));
        let rs = ui.interact(sb, Id::unique("snippets"), Sense::click()).on_hover_text(tr!("Snippets (Ctrl+J)"));
        anim::fond(ui, sb, &rs, false, p.hover_bg, p.sel_bg, cr(19.0));
        icone(ui, sb.center(), 18.0, Icon::Star, if rs.hovered() { p.accent } else { p.muted });
        if rs.clicked() {
            self.ouvrir_snip(None);
        }

        let fb_ = Rect::from_center_size(pos2(sb.center().x - 46.0, sb.center().y), vec2(38.0, 38.0));
        let ouverte = self.file.is_some();
        let rq = ui.interact(fb_, Id::unique("file"), Sense::click()).on_hover_text(tr!("File de collage (Ctrl+Q)"));
        anim::fond(ui, fb_, &rq, ouverte, p.hover_bg, p.sel_bg, cr(19.0));
        icone(ui, fb_.center(), 18.0, Icon::ListView, if rq.hovered() || ouverte { p.accent } else { p.muted });
        if rq.clicked() {
            self.basculer_file();
        }

        // une nouvelle version existe : pastille à gauche des boutons, un clic l'installe
        let zone = Rect::from_min_max(pos2((fb_.left() - 220.0).max(cadenas.right() + 8.0), sb.center().y - 11.0), pos2(fb_.left() - 12.0, sb.center().y + 11.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(zone).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| self.maj.pastille(ui, &p));

        // recherche (dans tout l'historique)
        let sr = Rect::from_min_size(pos2(lx, s.top() + 88.0), vec2(rx - lx, 48.0));
        let sid = Id::unique("recherche");
        ui.painter().rect(sr, cr(self.hab.arrondi() as f32), t.carte, Stroke::new(1.0, p.border), StrokeKind::Inside);
        icone(ui, pos2(sr.left() + 24.0, sr.center().y), 18.0, Icon::Search, p.accent);
        let droite = if self.query.is_empty() {
            // touches : raccourci d'ouverture et palette de commandes
            let debut = sr.right() - 62.0;
            let mut kx = debut;
            for k in ["Ctrl K".to_string()] {
                let g = ui.painter().layout_no_wrap(k, f(11.0), p.muted);
                let r = Rect::from_min_size(pos2(kx, sr.center().y - 9.0), vec2(g.size().x + 10.0, 18.0));
                ui.painter().rect(r, cr(5.0), t.pastille, Stroke::new(1.0, p.border), StrokeKind::Inside);
                ui.painter().galley(pos2(r.left() + 5.0, r.center().y - g.size().y / 2.0), g, p.muted);
                kx = r.right() + 6.0;
            }
            debut
        } else {
            let cl = Rect::from_center_size(pos2(sr.right() - 24.0, sr.center().y), vec2(26.0, 26.0));
            let rcl = ui.interact(cl, sid.with("vider"), Sense::click()).on_hover_text(tr!("Effacer"));
            anim::fond(ui, cl, &rcl, false, p.hover_bg, p.hover_bg, cr(13.0));
            icone(ui, cl.center(), 12.0, Icon::Close, p.muted);
            if rcl.clicked() {
                self.query.clear();
                self.focus_search = true;
            }
            texte(ui, pos2(cl.left() - 8.0, sr.center().y), Align2::RIGHT_CENTER, &self.results.len().to_string(), f(12.0), p.muted).left()
        };
        let er = Rect::from_min_max(pos2(sr.left() + 46.0, sr.top()), pos2(droite - 10.0, sr.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(er).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let r = child.add(
            egui::TextEdit::singleline(&mut self.query)
                .id(sid)
                .hint_text(egui::RichText::new(tr!("Chercher")).color(t.discret))
                .frame(egui::Frame::NONE)
                .desired_width(er.width())
                .margin(egui::Margin::ZERO)
                .font(f(15.0))
                .text_color(p.text)
                .align(egui::Align2::LEFT_CENTER),
        );
        if self.focus_search && !modal {
            r.request_focus();
            self.focus_search = false;
        }

        // filtres en pastilles, avec leur nombre dans la portée affichée
        let mut x = lx;
        for (i, nom) in filters().iter().enumerate() {
            let c = self.comptes[i].to_string();
            let on = self.filter == i;
            let g = ui.painter().layout_no_wrap(format!("{nom}  {c}"), f(13.0), p.text);
            let r = Rect::from_min_size(pos2(x, s.top() + 150.0), vec2(g.size().x + 26.0, 30.0));
            let resp = ui.interact(r, Id::unique(("filtre", i)), Sense::click());
            let hov = anim::t(ui.ctx(), resp.id.with("s"), resp.hovered() && !on);
            let fond = if on { p.accent } else { theme::blend(t.puce, t.pastille, hov) };
            ui.painter().rect_filled(r, cr(15.0), fond);
            let (fg, fc) = if on { (p.on_accent, p.on_accent.gamma_multiply(0.7)) } else { (t.libelle, t.discret) };
            texte(ui, pos2(r.left() + 13.0, r.center().y), Align2::LEFT_CENTER, nom, if on { fb(13.0) } else { f(13.0) }, fg);
            texte(ui, pos2(r.right() - 13.0, r.center().y), Align2::RIGHT_CENTER, &c, f(12.0), fc);
            if resp.clicked() {
                self.filter = i;
                self.focus_search = true;
            }
            x = r.right() + 8.0;
        }
    }

    /// Jour affiché (‹ ›, ← →) en titre de section, et jours récents à droite.
    fn barre_jour(&mut self, ui: &mut Ui, s: Rect) {
        let p = self.pal;
        let t = self.tons();
        let (lx, rx) = (s.left() + self.marge(), s.right() - self.marge());
        let cy = s.top() + HAUT_CARTES - 20.0;
        let auj = chrono::Local::now().date_naive();
        let jour = self.jour_vu.unwrap_or(auj);
        let fleche = |ui: &mut Ui, c: Pos2, ic: Icon, actif: bool, id: &str, aide: &str| -> bool {
            let r = Rect::from_center_size(c, vec2(22.0, 22.0));
            let resp = ui.interact(r, Id::unique(id), if actif { Sense::click() } else { Sense::hover() }).on_hover_text(aide);
            if actif {
                anim::fond(ui, r, &resp, false, p.hover_bg, p.hover_bg, cr(11.0));
            }
            icone(ui, c, 12.0, ic, if actif { p.text } else { t.discret.gamma_multiply(0.4) });
            actif && resp.clicked()
        };
        let tj = texte(ui, pos2(lx, cy), Align2::LEFT_CENTER, &cartes::titre_jour(jour, auj).to_uppercase(), fb(11.0), t.discret);
        let plus_ancien = self.jours.iter().any(|d| d.0 < jour);
        if fleche(ui, pos2(tj.right() + 16.0, cy), Icon::ChevronLeft, plus_ancien, "jour<", tr!("Jour précédent (←)")) {
            self.changer_jour(true);
        }
        if fleche(ui, pos2(tj.right() + 38.0, cy), Icon::ChevronRight, jour < auj, "jour>", tr!("Jour suivant (→)")) {
            self.changer_jour(false);
        }
        // jours récents cliquables, avec leur nombre d'entrées (de droite à gauche)
        let mut x = rx;
        let min_x = tj.right() + 70.0;
        let mut recents: Vec<(chrono::NaiveDate, usize)> = self.jours.iter().take(8).copied().collect();
        if recents.first().is_none_or(|d| d.0 != auj) {
            recents.insert(0, (auj, 0));
        }
        let mut places = Vec::new();
        for (d, n) in &recents {
            let lab = cartes::jour_pastille(*d, auj);
            let w = ui.painter().layout_no_wrap(lab.clone(), fb(12.0), p.text).size().x + ui.painter().layout_no_wrap(n.to_string(), f(11.0), p.muted).size().x + 26.0;
            if x - w < min_x {
                break;
            }
            x -= w;
            places.push((Rect::from_min_size(pos2(x, cy - 12.0), vec2(w, 24.0)), *d, *n, lab));
            x -= 4.0;
        }
        for (r, d, n, lab) in places {
            let on = d == jour;
            let resp = ui.interact(r, Id::unique(("jour", d)), Sense::click());
            if on {
                ui.painter().rect_filled(r, cr(12.0), t.pastille);
            } else {
                anim::fond(ui, r, &resp, false, t.puce, t.puce, cr(12.0));
            }
            let fg = if on || resp.hovered() { p.text } else { t.discret };
            texte(ui, pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, &lab, if on { fb(12.0) } else { f(12.0) }, fg);
            texte(ui, pos2(r.right() - 10.0, r.center().y), Align2::RIGHT_CENTER, &n.to_string(), f(11.0), t.discret);
            if resp.clicked() {
                self.jour_vu = (d != auj).then_some(d);
            }
        }
    }

    /// Cartes en colonnes (une section par jour), dans une zone qui défile. Seules les cartes
    /// visibles sont dessinées : le placement ne dépend que des hauteurs, connues d'avance.
    fn cartes(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let t = self.tons();
        self.rows.clear();
        if self.store.is_none() {
            return self.illisible(ui);
        }
        if self.results.is_empty() {
            let msg = if !self.query.trim().is_empty() {
                tr!("Aucun")
            } else if self.store.as_ref().is_some_and(|s| s.entries.is_empty()) {
                tr!("Vide")
            } else {
                tr!("Rien")
            };
            let r = texte(ui, ui.max_rect().center_top() + vec2(0.0, 60.0), Align2::CENTER_CENTER, msg, f(14.0), p.muted);
            if self.hab.avec_image() {
                self.hab.marquer(ui.ctx(), r.expand2(vec2(14.0, 8.0)), 8.0);
            }
            return;
        }
        let w = ui.available_width();
        let ecart = (ECART * self.hab.densite()).round();
        let n = (((w + ecart) / (COLONNE + ecart)).floor() as usize).clamp(1, 6);
        let cw = (w - ecart * (n as f32 - 1.0)) / n as f32;
        // une recherche est rangée par pertinence, les épinglés par jour
        let groupe = self.query.trim().is_empty() && self.filter == 5;
        let auj = chrono::Local::now().date_naive();
        let cle = [w, n as f32, ecart, self.hab.apparence.taille_texte];
        let deja = self.places.clone().filter(|p| p.cle == cle);
        let pl = deja.unwrap_or_else(|| Rc::new(self.placer(cle, cw, groupe)));
        self.places = Some(pl.clone());
        let Places { cartes: places, titres, total, .. } = &*pl;
        let total = *total;
        let mut clic = None;
        let mut double = None;
        let mut glisse = None;
        let mut agrandir = None;
        let mut menu = None;
        let mods = ui.input(|i| i.modifiers);
        let defile = std::mem::take(&mut self.scroll_to_sel);
        egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(("fil", self.results_key.3, self.filter)).show(ui, |ui| {
            let (zone, _) = ui.allocate_exact_size(vec2(w, total), Sense::hover());
            let o = zone.min.to_vec2();
            // seulement si la carte choisie sort de la zone visible (sinon défilement animé pour rien)
            if let Some(r) = places.get(self.sel).map(|r| r.translate(o)).filter(|r| defile && !ui.clip_rect().contains_rect(*r)) {
                ui.scroll_to_rect(r, None);
            }
            for (ty, d) in titres {
                let r = texte(ui, pos2(zone.left(), zone.top() + ty + 6.0), Align2::LEFT_CENTER, &cartes::titre_jour(*d, auj).to_uppercase(), fb(11.0), t.discret);
                if self.hab.avec_image() {
                    self.hab.marquer(ui.ctx(), r.expand2(vec2(8.0, 4.0)).intersect(ui.clip_rect()), 4.0);
                }
            }
            let vis = ui.clip_rect();
            for (i, base) in places.iter().enumerate() {
                let base = base.translate(o);
                if !base.expand(16.0).intersects(vis) {
                    continue;
                }
                let id = self.results[i];
                let resp = ui.interact(base, Id::unique(("carte", id)), Sense::click_and_drag());
                let lift = anim::soulever(ui, &resp, 3.0);
                let r = base.translate(vec2(0.0, lift));
                let hov = anim::t(ui.ctx(), resp.id.with("b"), resp.hovered());
                let sel = i == self.sel || self.multi.contains(&id);
                self.rows.push(r);
                if self.hab.avec_image() {
                    self.hab.marquer(ui.ctx(), r.intersect(vis), self.hab.arrondi() as f32);
                }
                self.carte(ui, i, r, sel, hov);
                // aperçu : l'œil est toujours là (un bouton qui n'apparaît qu'au survol disparaissait
                // dès que la souris arrivait dessus, et il fallait cliquer deux fois)
                let b = self.rect_oeil(r, i);
                let rb = ui.interact(b, Id::unique(("agrandir", id)), Sense::click()).on_hover_text(tr!("Aperçu (Espace)"));
                let (fond, trait_) = if rb.hovered() { (p.accent, p.on_accent) } else { (t.pastille, p.accent) };
                ui.painter().rect_filled(b, cr(13.0), fond);
                icone(ui, b.center(), 19.0, Icon::Eye, trait_);
                if rb.clicked() {
                    agrandir = Some(i);
                    continue;
                }
                if resp.secondary_clicked() {
                    self.sel = i;
                    if !self.multi.contains(&id) {
                        self.multi.clear();
                    }
                }
                resp.context_menu(|ui| menu = self.menu_carte(ui, id).or(menu));
                if self.infos[i].0 == Genre::Secret && !self.revealed.contains(&id) {
                    resp.clone().on_hover_text(tr!("Révéler : Ctrl+R"));
                }
                if resp.drag_started() {
                    glisse = Some(id);
                }
                if resp.clicked() {
                    clic = Some(i);
                }
                if resp.double_clicked() {
                    double = Some(i);
                }
            }
        });
        if let Some(c) = menu {
            self.run_command(c);
        }
        if let Some(i) = agrandir {
            self.sel = i;
            self.multi.clear();
            self.detail = true;
        }
        if let Some(i) = clic {
            let id = self.results[i];
            if mods.command {
                if self.multi.is_empty() {
                    if let Some(&cur) = self.results.get(self.sel) {
                        self.multi.push(cur);
                    }
                }
                if let Some(k) = self.multi.iter().position(|x| *x == id) {
                    self.multi.remove(k);
                } else {
                    self.multi.push(id);
                }
            } else if mods.shift {
                let (a, b) = (self.sel.min(i), self.sel.max(i));
                self.multi = self.results[a..=b].to_vec();
            } else {
                self.multi.clear();
            }
            self.sel = i;
        }
        if let Some(id) = glisse {
            let ids = if self.multi.contains(&id) { self.multi.clone() } else { vec![id] };
            self.start_drag(&ids);
        }
        if let Some(i) = double {
            self.sel = i;
            self.run_command("copier");
        }
    }

    fn placer(&self, cle: [f32; 4], cw: f32, groupe: bool) -> Places {
        let [_, n, ecart, _] = cle;
        let mut p = Places { cle, cartes: vec![Rect::NOTHING; self.results.len()], titres: Vec::new(), total: 0.0 };
        let mut y = 0.0;
        for &(d, a, b) in &self.sections {
            if groupe {
                p.titres.push((y, d));
                y += 26.0;
            }
            let hauts: Vec<f32> = self.infos[a..b].iter().map(|i| self.haut_carte(i.0, i.1)).collect();
            let (pos, total) = cartes::colonnes(&hauts, n as usize, ecart);
            for (k, (c, cy)) in pos.into_iter().enumerate() {
                p.cartes[a + k] = Rect::from_min_size(pos2(c as f32 * (cw + ecart), y + cy), vec2(cw, hauts[k]));
            }
            y += total + 24.0;
        }
        p.total = (y - 24.0).max(0.0) + 12.0;
        p
    }

    /// L'historique n'a pas pu s'ouvrir : pourquoi, et de quoi en sortir. Rien n'est effacé.
    fn illisible(&mut self, ui: &mut Ui) {
        let p = self.pal;
        let c = ui.max_rect().center_top() + vec2(0.0, 60.0);
        let titre = texte(ui, c, Align2::CENTER_CENTER, tr!("Historique illisible"), fb(16.0), p.text);
        let mut job = egui::text::LayoutJob::simple(self.panne.clone().unwrap_or_default(), f(13.0), p.muted, (ui.max_rect().width() - 20.0).min(520.0));
        job.halign = egui::Align::Center;
        let g = ui.painter().layout_job(job);
        let haut = c.y + 20.0;
        ui.painter().galley(pos2(c.x, haut), g.clone(), p.muted);
        let mut zone = titre.union(Rect::from_center_size(pos2(c.x, haut + g.size().y / 2.0), g.size()));
        let y = haut + g.size().y + 30.0;
        let labels = [tr!("Réessayer"), if self.zero { tr!("Confirmer") } else { tr!("Repartir de zéro") }];
        let gs = labels.map(|l| ui.painter().layout_no_wrap(l.into(), fb(13.0), p.text));
        let mut x = c.x - (gs[0].size().x + gs[1].size().x + 72.0) / 2.0;
        for (i, g) in gs.into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, y - 17.0), vec2(g.size().x + 32.0, 34.0));
            let mut resp = ui.interact(r, Id::unique(("illisible", i)), Sense::click());
            if i == 1 {
                resp = resp.on_hover_text(tr!("L'ancien est gardé à côté"));
            }
            let (fond, trait_) = if i == 0 { (p.accent, p.on_accent) } else { (Color32::TRANSPARENT, p.text) };
            ui.painter().rect(r, cr(17.0), fond, Stroke::new(1.0, if i == 0 { p.accent } else { p.border }), StrokeKind::Inside);
            let voile = if p.dark { Color32::WHITE.gamma_multiply(0.08) } else { Color32::BLACK.gamma_multiply(0.06) };
            anim::fond(ui, r, &resp, false, voile, voile, cr(17.0));
            ui.painter().galley(pos2(r.left() + 16.0, y - g.size().y / 2.0), g, trait_);
            zone = zone.union(r);
            x = r.right() + 8.0;
            if resp.clicked() {
                match i {
                    0 => self.ouvrir_base(),
                    _ if self.zero => self.repartir_de_zero(),
                    _ => self.zero = true,
                }
            }
        }
        if self.hab.avec_image() {
            self.hab.marquer(ui.ctx(), zone.expand2(vec2(18.0, 12.0)), 12.0);
        }
    }

    /// Bouton œil d'une carte (aperçu en grand), dans l'en-tête, à gauche du numéro Alt+n.
    pub(super) fn rect_oeil(&self, r: Rect, i: usize) -> Rect {
        let (k, dd) = (self.hab.apparence.taille_texte, self.hab.densite() - 1.0);
        let hy = r.top() + (20.0 * k + 8.0 * dd).round();
        Rect::from_center_size(pos2(r.right() - if i < 9 { 58.0 } else { 26.0 }, hy), vec2(32.0, 26.0))
    }

    /// Marge gauche et droite, à la densité choisie.
    fn marge(&self) -> f32 {
        (MARGE * self.hab.densite()).round()
    }

    /// Hauteur d'une carte à la taille du texte et à la densité choisies (`h` : à 100 %).
    fn haut_carte(&self, g: Genre, h: f32) -> f32 {
        let (k, dd) = (self.hab.apparence.taille_texte, self.hab.densite() - 1.0);
        let h = if g == Genre::Image { h + 40.0 * (k - 1.0) } else { h * k };
        (h + 20.0 * dd).round()
    }

    /// Une carte : en-tête (genre, heure, numéro Alt+n), puis le contenu selon le genre.
    fn carte(&mut self, ui: &Ui, i: usize, r: Rect, sel: bool, hov: f32) {
        let p = self.pal;
        let t = self.tons();
        let image = self.hab.avec_image();
        let (g, _, d, pos) = self.infos[i];
        let Some(st) = self.store.as_ref() else { return };
        let Some(e) = st.entries.get(pos) else { return };
        // taille du texte et densité : en-tête et corps décalés comme la hauteur de la carte
        let (k, dd) = (self.hab.apparence.taille_texte, self.hab.densite() - 1.0);
        let rayon = self.hab.arrondi() as f32;
        if !image {
            ombre(ui, r, rayon, 16, 6, Color32::BLACK.gamma_multiply(if p.dark { 0.3 + 0.2 * hov } else { 0.06 + 0.06 * hov }));
        }
        let bord = if sel { Stroke::new(1.5, p.accent) } else { Stroke::new(1.0, theme::blend(t.lisere, p.accent.gamma_multiply(0.6), hov)) };
        ui.painter().rect(r, cr(rayon), theme::blend(t.carte, t.carte_survol, hov), bord, StrokeKind::Inside);
        // en-tête
        let hy = r.top() + (20.0 * k + 8.0 * dd).round();
        icone(ui, pos2(r.left() + 22.0, hy), 15.0, icone_genre(g), p.accent);
        let nom = texte(ui, pos2(r.left() + 38.0, hy), Align2::LEFT_CENTER, nom_carte(g, e), fb(12.0), t.libelle);
        // sa place dans la file de collage (l'heure lui laisse la place)
        let rang = self.file.as_ref().and_then(|q| q.iter().position(|i| *i == e.id));
        if let Some(n) = rang {
            let c = pos2(nom.right() + 15.0, hy);
            ui.painter().circle_filled(c, 9.0, p.accent);
            texte(ui, c, Align2::CENTER_CENTER, &(n + 1).to_string(), fb(11.0), p.on_accent);
        }
        if i < 9 {
            let b = Rect::from_center_size(pos2(r.right() - 22.0, hy), vec2(24.0, 18.0 * k));
            ui.painter().rect_filled(b, cr(5.0), t.pastille);
            texte(ui, b.center(), Align2::CENTER_CENTER, &(i + 1).to_string(), fb(11.0), p.muted);
        }
        let qx = self.rect_oeil(r, i).left() - 8.0;
        let auj = chrono::Local::now().date_naive();
        let quand = if rang.is_some() {
            String::new()
        } else if d == auj {
            socle::ui::ago((now() - e.t) as f32)
        } else if !self.query.trim().is_empty() {
            cartes::date_carte(d, auj)
        } else {
            chrono::DateTime::from_timestamp(e.t, 0).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()
        };
        let q = texte(ui, pos2(qx, hy), Align2::RIGHT_CENTER, &quand, f(11.5), if e.pinned { p.accent } else { t.discret });
        if e.pinned {
            icone(ui, pos2(q.left() - 12.0, hy), 13.0, Icon::Pin, p.accent);
        }
        let body = Rect::from_min_max(pos2(r.left() + 16.0, r.top() + (38.0 * k + 12.0 * dd).round()), pos2(r.right() - 16.0, r.bottom() - 12.0));
        let revele = self.revealed.contains(&e.id);
        let q = self.query.trim();
        let clair = p.text;
        // texte sur `lignes` lignes au plus, surligné pendant une recherche (sur une ligne)
        let paragraphe = |ui: &Ui, pos: Pos2, s: &str, taille: f32, lignes: usize| {
            if !q.is_empty() {
                let gal = socle::ui::highlighted(ui, &super::one_line(s), q, f(taille), clair, p.accent, body.width());
                ui.painter().galley(pos, gal, clair);
                return;
            }
            let court: String = super::one_line(s).chars().take(400).collect();
            let mut job = egui::text::LayoutJob::simple(court, f(taille), clair, body.width());
            job.wrap.max_rows = lignes;
            job.wrap.break_anywhere = false;
            let gal = ui.painter().layout_job(job);
            ui.painter().galley(pos, gal, clair);
        };
        match g {
            Genre::Lien => {
                let dom = cartes::domaine(&e.text);
                let c = pos2(body.left() + 9.0, body.top() + 12.0 * k);
                ui.painter().circle_filled(c, 9.0, t.pastille);
                let initiale = dom.trim_start_matches("www.").chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                texte(ui, c, Align2::CENTER_CENTER, &initiale, fb(11.0), p.accent);
                let gd = socle::ui::trunc(ui, dom, f(12.5), p.muted, body.width() - 26.0);
                ui.painter().galley(pos2(body.left() + 26.0, c.y - gd.size().y / 2.0), gd, p.muted);
                paragraphe(ui, pos2(body.left(), body.top() + 28.0 * k), &e.text, 14.0, 2);
            }
            Genre::Commande => {
                let cb = Rect::from_min_size(body.min, vec2(body.width(), 34.0 * k));
                ui.painter().rect_filled(cb, cr(8.0), t.code);
                let s = e.text.trim();
                let s = s.strip_prefix("$ ").unwrap_or(s);
                let gal = socle::ui::trunc(ui, &format!("$ {s}"), mono(12.5), t.code_texte, cb.width() - 20.0);
                ui.painter().galley(pos2(cb.left() + 10.0, cb.center().y - gal.size().y / 2.0), gal, t.code_texte);
            }
            Genre::Image => {
                let ir = Rect::from_min_size(body.min, vec2(body.width(), 124.0));
                self.thumbs_vues.insert(e.id, self.image_n);
                let thumb = if let Some(t) = self.thumbs.get(&e.id) {
                    t.clone()
                } else {
                    self.thumbs.insert(e.id, None);
                    self.fonds.vignette(e.id);
                    None
                };
                match thumb {
                    Some(tex) => {
                        // rognée au format de la carte
                        let s = tex.size_vec2();
                        let (ra, ta) = (ir.width() / ir.height(), s.x / s.y);
                        let uv = if ta > ra {
                            let w = ra / ta;
                            Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
                        } else {
                            let h = ta / ra;
                            Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
                        };
                        egui::Image::new((tex.id(), ir.size())).uv(uv).corner_radius(cr(10.0)).paint_at(ui, ir);
                    }
                    None => {
                        ui.painter().rect_filled(ir, cr(10.0), t.pastille);
                        icone(ui, ir.center(), 26.0, Icon::Image, p.muted);
                    }
                }
                texte(ui, pos2(body.left(), ir.bottom() + 14.0 * k), Align2::LEFT_CENTER, &format!("{} × {}", e.w, e.h), f(12.5), p.muted);
                if !e.text.trim().is_empty() {
                    let pr = Rect::from_center_size(pos2(body.right() - 22.0 * k, ir.bottom() + 14.0 * k), vec2(44.0 * k, 20.0 * k));
                    ui.painter().rect_filled(pr, cr(10.0), t.pastille);
                    texte(ui, pr.center(), Align2::CENTER_CENTER, tr!("OCR"), f(11.0), p.accent);
                }
            }
            Genre::Secret if !revele => {
                texte(ui, pos2(body.left(), body.top() + 12.0 * k), Align2::LEFT_CENTER, "••••••••••••••••", fb(16.0), t.discret);
            }
            Genre::Secret | Genre::Texte => paragraphe(ui, body.min, &e.text, 14.0, if body.height() > 60.0 * k { 3 } else { 2 }),
            Genre::Fichier => {
                let mut l = e.text.lines();
                let premier = l.next().unwrap_or("");
                let autres = l.count();
                let chemin = std::path::Path::new(premier);
                let nom = chemin.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| premier.to_string());
                let dossier = chemin.parent().map(|d| d.display().to_string()).unwrap_or_default();
                let ic = icone_fichier(&nom);
                icone(ui, pos2(body.left() + 12.0, body.top() + 16.0 * k), 22.0, ic, if ic == Icon::Pdf { t.pdf } else { p.accent });
                let gn = if q.is_empty() { socle::ui::trunc(ui, &nom, fb(13.5), clair, body.width() - 32.0) } else { socle::ui::highlighted(ui, &nom, q, fb(13.5), clair, p.accent, body.width() - 32.0) };
                ui.painter().galley(pos2(body.left() + 32.0, body.top() + 8.0 * k - gn.size().y / 2.0), gn, clair);
                let sous = if autres > 0 { format!("{dossier}  ·  {}", tr!("+{n} autre|+{n} autres", n = autres)) } else { dossier };
                let gd = socle::ui::trunc(ui, &sous, f(12.0), t.discret, body.width() - 32.0);
                ui.painter().galley(pos2(body.left() + 32.0, body.top() + 27.0 * k - gd.size().y / 2.0), gd, t.discret);
            }
            Genre::Json => {
                for (j, l) in cartes::json_lignes(&e.text, 4).iter().enumerate() {
                    let accolade = matches!(l.trim(), "{" | "}" | "[" | "]" | "}," | "],");
                    let c = if accolade { p.muted } else { t.json };
                    let gal = socle::ui::trunc(ui, l, mono(12.5), c, body.width());
                    ui.painter().galley(pos2(body.left(), body.top() + (8.0 + j as f32 * 18.0) * k - gal.size().y / 2.0), gal, c);
                }
            }
        }
    }

    /// Pied : message (toast) ou sélection multiple à gauche, état de l'enregistrement à droite.
    fn pied(&mut self, ui: &mut Ui, s: Rect) {
        let p = self.pal;
        let y = s.bottom() - 18.0;
        let (lx, rx) = (s.left() + self.marge(), s.right() - self.marge());
        let image = self.hab.avec_image();
        // actif : un point vert (détail en infobulle) ; en pause : écrit, en rouge
        let en_panne = self.store.as_ref().is_none_or(|s| s.en_panne());
        let er = if self.paused || en_panne {
            texte(ui, pos2(rx, y), Align2::RIGHT_CENTER, if en_panne { tr!("● non enregistré") } else { tr!("● pause") }, f(12.0), p.del)
        } else {
            let r = Rect::from_center_size(pos2(rx - 6.0, y), vec2(12.0, 12.0));
            ui.interact(r, Id::unique("etat"), Sense::hover()).on_hover_text(tr!("Actif"));
            ui.painter().circle_filled(r.center(), 3.5, p.add);
            r
        };
        if image {
            self.hab.marquer(ui.ctx(), er.expand2(vec2(10.0, 5.0)), 8.0);
        }
        let mut x = er.left() - 20.0;
        if self.multi.len() > 1 {
            let m = texte(ui, pos2(x, y), Align2::RIGHT_CENTER, &tr!("{n} sélectionnée|{n} sélectionnées", n = self.multi.len()), fb(12.0), p.accent);
            if image {
                self.hab.marquer(ui.ctx(), m.expand2(vec2(10.0, 5.0)), 8.0);
            }
            x = m.left() - 20.0;
        }
        if self.file.is_some() {
            x = self.pied_file(ui, y, x) - 20.0;
        }
        self.pied_annuler(ui.ctx(), pos2(lx, y));
        if self.supprimees.is_none() && self.toasts.current().is_some() {
            let zone = Rect::from_min_max(pos2(lx, y - 12.0), pos2(x, y + 12.0));
            if image {
                self.hab.marquer(ui.ctx(), zone.expand2(vec2(10.0, 2.0)), 8.0);
            }
            ui.scope_builder(egui::UiBuilder::new().max_rect(zone).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| self.toasts.ui(ui, &p));
        }
    }


    /// Après une suppression : « Annuler », pendant 10 s (au-dessus de tout, aperçu compris).
    fn pied_annuler(&mut self, ctx: &egui::Context, au: Pos2) {
        const DELAI: std::time::Duration = std::time::Duration::from_secs(10);
        let Some((v, quand)) = self.supprimees.as_ref() else { return };
        let (n, passe) = (v.len(), quand.elapsed());
        if passe >= DELAI {
            return self.oublier_supprimees();
        }
        ctx.request_repaint_after(DELAI - passe);
        let p = self.opaque;
        let t = if n == 1 { tr!("Supprimé").to_string() } else { tr!("{n} supprimée|{n} supprimées", n = n) };
        let clic = egui::Area::new(Id::unique("annuler-suppr")).order(egui::Order::Foreground).fixed_pos(au - vec2(0.0, 13.0)).show(ctx, |ui| {
            let g = ui.painter().layout_no_wrap(t, f(12.0), p.text);
            let a = ui.painter().layout_no_wrap(tr!("Annuler").into(), fb(12.0), p.accent);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + a.size().x + 42.0, 26.0), Sense::click());
            ui.painter().rect(r, cr(13.0), if resp.hovered() { p.hover_bg } else { p.surface }, Stroke::new(1.0, p.border), StrokeKind::Inside);
            ui.painter().galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g.clone(), p.text);
            ui.painter().galley(pos2(r.left() + 28.0 + g.size().x, r.center().y - a.size().y / 2.0), a, p.accent);
            resp.on_hover_text("Ctrl+Z").clicked()
        });
        if clic.inner {
            self.annuler_suppression();
        }
    }

    /// File de collage : combien, quelle touche colle la suivante, et de quoi l'arrêter. Rend son bord gauche.
    fn pied_file(&mut self, ui: &mut Ui, y: f32, droite: f32) -> f32 {
        let p = self.pal;
        let Some(n) = self.file.as_ref().map(|q| q.len()) else { return droite };
        let t = tr!("File : {n} · {k}", n = n, k = socle::i18n::keys(&self.s.raccourci_file));
        let g = ui.painter().layout_no_wrap(t, fb(12.0), p.text);
        let r = Rect::from_min_max(pos2(droite - g.size().x - 52.0, y - 13.0), pos2(droite, y + 13.0));
        if self.hab.avec_image() {
            self.hab.marquer(ui.ctx(), r, 13.0);
        }
        ui.painter().rect(r, cr(13.0), p.sel_bg, Stroke::new(1.0, p.accent), StrokeKind::Inside);
        ui.painter().galley(pos2(r.left() + 14.0, y - g.size().y / 2.0), g, p.text);
        let c = Rect::from_center_size(pos2(r.right() - 16.0, y), vec2(20.0, 20.0));
        let rc = ui.interact(c, Id::unique("file-arreter"), Sense::click()).on_hover_text(tr!("Arrêter"));
        icone(ui, c.center(), 10.0, Icon::Close, if rc.hovered() { p.accent } else { p.muted });
        if rc.clicked() {
            self.basculer_file();
        }
        r.left()
    }

    pub(super) fn keys(&mut self, ctx: &egui::Context) {
        if self.corrige.is_some() {
            // le texte garde ses touches ; Ctrl+Entrée colle, Échap abandonne
            let (fini, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::COMMAND, Key::Enter), i.consume_key(Modifiers::NONE, Key::Escape)));
            if fini {
                self.corrige_fini(true);
            } else if esc {
                self.corrige = None;
            }
            return;
        }
        for (m, k, c) in [(Modifiers::COMMAND, Key::Enter, "ouvrir"), (Modifiers::COMMAND, Key::S, "enregistrer"), (Modifiers::NONE, Key::F2, "corriger")] {
            if ctx.input_mut(|i| i.consume_key(m, k)) {
                self.run_command(c);
            }
        }
        let n = self.results.len();
        let vide = self.query.is_empty();
        // Suppr appartient au champ de recherche tant qu'il contient du texte
        let can_del = vide;
        let (down, up, enter, esc, del, pgd, pgu) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
                can_del && i.consume_key(Modifiers::NONE, Key::Delete),
                i.consume_key(Modifiers::NONE, Key::PageDown),
                i.consume_key(Modifiers::NONE, Key::PageUp),
            )
        });
        // jours : ← → quand la recherche est vide (le curseur n'a rien à parcourir), Alt+← → toujours
        let jour_ok = !self.detail && self.query.trim().is_empty() && self.filter != 5;
        let (avant, apres, espace, grand) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::ALT, Key::ArrowLeft) || (jour_ok && vide && i.consume_key(Modifiers::NONE, Key::ArrowLeft)),
                i.consume_key(Modifiers::ALT, Key::ArrowRight) || (jour_ok && vide && i.consume_key(Modifiers::NONE, Key::ArrowRight)),
                (vide || self.detail) && i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::SHIFT, Key::Enter),
            )
        });
        if jour_ok && avant {
            self.changer_jour(true);
        }
        if jour_ok && apres {
            self.changer_jour(false);
        }
        if espace || grand {
            self.run_command("agrandir");
        }
        // aperçu ouvert : ← → passent à l'entrée précédente / suivante (la recherche est cachée derrière)
        if self.detail {
            let (g, d) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowLeft), i.consume_key(Modifiers::NONE, Key::ArrowRight)));
            if g && self.sel > 0 {
                self.sel -= 1;
            }
            if d && self.sel + 1 < n {
                self.sel += 1;
            }
        }
        if down && self.sel + 1 < n {
            self.sel += 1;
            self.scroll_to_sel = true;
        }
        if up && self.sel > 0 {
            self.sel -= 1;
            self.scroll_to_sel = true;
        }
        if pgd {
            self.sel = (self.sel + 10).min(n.saturating_sub(1));
            self.scroll_to_sel = true;
        }
        if pgu {
            self.sel = self.sel.saturating_sub(10);
            self.scroll_to_sel = true;
        }
        if enter {
            self.run_command("coller");
        }
        // Ctrl+C : copier sans coller (sauf si du texte est choisi dans la recherche ou l'aperçu)
        if vide && !self.detail && ctx.input(|i| i.events.contains(&egui::Event::Copy)) {
            self.run_command("copier");
        }
        self.copie_apercu = self.detail && ctx.input(|i| i.events.contains(&egui::Event::Copy));
        if esc {
            if self.detail {
                self.detail = false;
            } else if self.multi.is_empty() {
                self.out.hide = true
            } else {
                self.multi.clear()
            }
        }
        // Alt+1…9 : coller (ou copier) la n-ième carte affichée
        let nums = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        if let Some(k) = nums.iter().position(|k| ctx.input_mut(|i| i.consume_key(Modifiers::ALT, *k))) {
            if let Some(&id) = self.results.get(k) {
                self.sel = k;
                self.multi.clear();
                self.coller(&[id]);
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::C)) {
            self.run_command("ocr");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E)) {
            self.run_command("explorer");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::T)) {
            self.run_command("premier_plan");
        }
        if self.supprimees.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            self.annuler_suppression();
        }
        if del {
            self.run_command("supprimer");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q)) {
            self.run_command("file");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::P)) {
            self.run_command("epingler_ecran");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::P)) {
            self.run_command("epingler");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::R)) {
            self.run_command("reveler");
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1)) {
            self.help = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::B)) {
            self.ouvrir_planche();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::J)) {
            self.ouvrir_snip(None);
        }
    }

    /// Aperçu en grand de l'entrée choisie : texte complet, ou image + texte reconnu, et actions.
    fn draw_detail(&mut self, ctx: &egui::Context) {
        let Some(e) = self.selected().cloned() else {
            self.detail = false;
            return;
        };
        if self.corrige.as_ref().is_some_and(|c| c.0 != e.id) {
            self.corrige = None;
        }
        let op = self.opaque;
        let ecran = ctx.content_rect();
        let fond = egui::Area::new(Id::unique("detail-fond")).order(egui::Order::Middle).fixed_pos(ecran.min).fade_in(false).show(ctx, |ui| {
            let (r, resp) = ui.allocate_exact_size(ecran.size(), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(if op.dark { 140 } else { 90 }));
            resp.clicked()
        });
        if fond.inner && self.corrige.is_none() {
            self.detail = false;
            return;
        }
        let pr = ecran.shrink2(vec2(36.0, 26.0));
        let g = cartes::genre(&e);
        egui::Area::new(Id::unique("detail")).order(egui::Order::Foreground).fixed_pos(pr.min).fade_in(false).show(ctx, |ui| {
            egui::Frame::new()
                .fill(op.surface)
                .stroke(Stroke::new(1.0, op.border))
                .corner_radius(cr(18.0))
                .inner_margin(egui::Margin::same(24))
                .show(ui, |ui| {
                    let inner = pr.shrink(24.0);
                    ui.set_min_size(inner.size());
                    ui.set_max_size(inner.size());
                    self.contenu_detail(ui, &e, g, inner);
                });
        });
    }

    fn contenu_detail(&mut self, ui: &mut Ui, e: &Entry, g: Genre, r: Rect) {
        let p = self.opaque;
        // titre et méta
        let titre = texte(ui, pos2(r.left(), r.top() + 8.0), Align2::LEFT_CENTER, nom_carte(g, e), FontId::new(26.0, theme::display()), p.text);
        icone(ui, pos2(titre.right() + 18.0, r.top() + 8.0), 20.0, icone_genre(g), p.accent);
        let fermer = Rect::from_center_size(pos2(r.right() - 14.0, r.top() + 8.0), vec2(28.0, 28.0));
        let rf = ui.interact(fermer, Id::unique("detail-fermer"), Sense::click()).on_hover_text(tr!("Fermer (Échap)"));
        anim::fond(ui, fermer, &rf, false, p.hover_bg, p.hover_bg, cr(14.0));
        icons::paint(ui.painter(), fermer.shrink(7.0), Icon::Close, p.muted);
        if rf.clicked() {
            self.detail = false;
        }
        for (dx, ic, tip, delta) in [(-1.0, Icon::ArrowRight, tr!("Suivant (→)"), 1isize), (-2.0, Icon::ArrowLeft, tr!("Précédent (←)"), -1isize)] {
            let b = Rect::from_center_size(pos2(r.right() - 14.0 + dx * 34.0, r.top() + 8.0), vec2(28.0, 28.0));
            let rb = ui.interact(b, Id::unique(("detail-nav", delta)), Sense::click()).on_hover_text(tip);
            anim::fond(ui, b, &rb, false, p.hover_bg, p.hover_bg, cr(14.0));
            let ok = if delta < 0 { self.sel > 0 } else { self.sel + 1 < self.results.len() };
            icons::paint(ui.painter(), b.shrink(6.0), ic, if ok { p.text } else { p.muted.gamma_multiply(0.4) });
            if rb.clicked() && ok {
                self.sel = (self.sel as isize + delta) as usize;
            }
        }
        let when = chrono::DateTime::from_timestamp(e.created, 0).map(|d| d.with_timezone(&chrono::Local).format(tr!("%d/%m/%Y %H:%M")).to_string()).unwrap_or_default();
        let mut meta = format!("{when}  ·  {}", src_label(&e.src));
        if e.kind == Kind::Image {
            meta += &format!("  ·  {} × {}", e.w, e.h);
        }
        let taille = super::human(e.size);
        if !taille.is_empty() {
            meta += &format!("  ·  {taille}");
        }
        texte(ui, pos2(r.left(), r.top() + 36.0), Align2::LEFT_CENTER, &meta, f(12.5), p.muted);

        let corps = Rect::from_min_max(pos2(r.left(), r.top() + 58.0), pos2(r.right(), r.bottom() - 54.0));
        let revele = self.revealed.contains(&e.id);
        ui.scope_builder(egui::UiBuilder::new().max_rect(corps).layout(egui::Layout::top_down(egui::Align::Min)), |ui| match e.kind {
            Kind::Image => self.corps_image(ui, e, corps),
            _ if e.masquee() && !revele => {
                ui.add_space(20.0);
                ui.label(egui::RichText::new("••••••••••••••••").size(16.0).color(p.muted));
            }
            _ if self.corrige.is_some() => {
                let t = 18.0 * self.hab.apparence.taille_texte;
                let police = if matches!(g, Genre::Commande | Genre::Json) { mono(t - 2.0) } else { f(t) };
                egui::Frame::new().fill(p.code).stroke(Stroke::new(1.0, p.accent)).corner_radius(cr(14.0)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    egui::ScrollArea::vertical().id_salt("detail-corrige").auto_shrink([false, false]).show(ui, |ui| {
                        if let Some((_, texte)) = self.corrige.as_mut() {
                            let r = ui.add(egui::TextEdit::multiline(texte).id(Id::unique("corrige")).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(f32::INFINITY).font(police).text_color(p.text).lock_focus(true));
                            if ui.memory(|m| m.focused().is_none()) {
                                r.request_focus();
                            }
                        }
                    });
                });
            }
            _ => {
                egui::Frame::new().fill(p.code).corner_radius(cr(14.0)).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    egui::ScrollArea::vertical().id_salt("detail-texte").auto_shrink([false, false]).show(ui, |ui| {
                        let shown: String = e.text.chars().take(100_000).collect();
                        // à la taille du texte choisie dans les réglages ; à chasse fixe pour le code
                        let t = 18.0 * self.hab.apparence.taille_texte;
                        let rt = if matches!(g, Genre::Commande | Genre::Json | Genre::Fichier) { egui::RichText::new(shown).monospace().size(t - 2.0) } else { egui::RichText::new(shown).size(t) };
                        ui.add(egui::Label::new(rt.color(p.text)).selectable(true).wrap_mode(egui::TextWrapMode::Wrap));
                    });
                });
            }
        });

        // actions
        let ar = Rect::from_min_max(pos2(r.left(), r.bottom() - 38.0), r.max);
        let mut cmd = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(ar).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if self.corrige.is_some() {
                let (coller, copier) = (bouton(ui, &p, Icon::Check, tr!("Coller"), true, false).on_hover_text(socle::i18n::keys("Ctrl+Entrée")).clicked(), bouton(ui, &p, Icon::Copy, tr!("Copier"), false, false).clicked());
                if bouton(ui, &p, Icon::Close, tr!("Annuler (Échap)"), false, false).clicked() {
                    self.corrige = None;
                }
                if coller || copier {
                    self.corrige_fini(coller);
                }
                return;
            }
            let multi = self.multi.len() > 1;
            if bouton(ui, &p, Icon::Copy, if multi { tr!("Copier la sélection") } else { tr!("Copier") }, true, false).clicked() {
                cmd = Some("copier");
            }
            if e.kind == Kind::Text && !e.secret {
                let rc = bouton(ui, &p, Icon::Convert, tr!("Copier en…"), false, false);
                egui::Popup::menu(&rc).show(|ui| {
                    for t in transform::Transform::ALL {
                        if ui.button(t.label()).clicked() {
                            self.copy_entry(e.id, Some(t));
                            ui.close();
                        }
                    }
                });
            }
            if e.kind == Kind::Text && (!e.masquee() || revele) && bouton(ui, &p, Icon::Edit, tr!("Corriger le texte (F2)"), false, false).clicked() {
                cmd = Some("corriger");
            }
            if super::ouvrable(e).is_some() && bouton(ui, &p, Icon::Open, tr!("Ouvrir (Ctrl+Entrée)"), false, false).clicked() {
                cmd = Some("ouvrir");
            }
            if e.kind == Kind::Image && bouton(ui, &p, Icon::Save, tr!("Enregistrer (Ctrl+S)"), false, false).clicked() {
                cmd = Some("enregistrer");
            }
            if e.kind == Kind::Image && bouton(ui, &p, Icon::Edit, tr!("Annoter"), false, false).clicked() {
                cmd = Some("annoter");
            }
            if e.kind == Kind::Image && bouton(ui, &p, Icon::Search, tr!("Lire le QR code"), false, false).clicked() {
                cmd = Some("qr");
            }
            if e.kind == Kind::Text && !e.secret && bouton(ui, &p, Icon::Star, tr!("Créer un snippet"), false, false).clicked() {
                cmd = Some("snippet_depuis");
            }
            if bouton(ui, &p, Icon::Pin, if e.pinned { tr!("Désépingler") } else { tr!("Épingler") }, false, e.pinned).clicked() {
                cmd = Some("epingler");
            }
            if bouton(ui, &p, Icon::Mini, tr!("Épingler à l'écran (Ctrl+Maj+P)"), false, false).clicked() {
                cmd = Some("epingler_ecran");
            }
            if e.masquee() && bouton(ui, &p, Icon::Eye, if self.revealed.contains(&e.id) { tr!("Masquer") } else { tr!("Révéler") }, false, false).clicked() {
                cmd = Some("reveler");
            }
            if e.kind == Kind::Image && !e.text.trim().is_empty() && bouton(ui, &p, Icon::TextFile, tr!("Copier le texte (Ctrl+Maj+C)"), false, false).clicked() {
                cmd = Some("ocr");
            }
            if App::file_of(e).is_some() && bouton(ui, &p, Icon::Folder, tr!("Ouvrir le dossier (Ctrl+E)"), false, false).clicked() {
                cmd = Some("explorer");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if bouton(ui, &p, Icon::Trash, tr!("Supprimer (Suppr)"), false, false).clicked() {
                    cmd = Some("supprimer");
                }
                if bouton(ui, &p, Icon::Pin, tr!("Premier plan (Ctrl+T)"), false, self.on_top).clicked() {
                    cmd = Some("premier_plan");
                }
            });
        });
        if let Some(c) = cmd {
            self.run_command(c);
        }
    }

    /// Image dans `zone` : ajustée à la fenêtre (agrandie jusqu'à 3 ×), molette = zoom vers le
    /// pointeur, glisser = déplacer, double-clic = revenir à l'ajustement.
    fn image_zoomable(&mut self, ui: &mut Ui, id: u64, tex: &egui::TextureHandle, zone: Rect) {
        if self.vue.0 != id {
            self.vue = (id, 1.0, egui::Vec2::ZERO);
        }
        let resp = ui.interact(zone, Id::unique("detail-image"), Sense::click_and_drag());
        let s = tex.size_vec2();
        let ajuste = (zone.width() / s.x).min(zone.height() / s.y).min(3.0);
        let (mut zoom, mut pan) = (self.vue.1, self.vue.2);
        if let Some(ptr) = resp.hover_pos() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                let nouveau = (zoom * (dy * 0.0018).exp()).clamp(1.0, 40.0);
                // le point sous le pointeur reste fixe
                let c = zone.center() + pan;
                let v = (ptr - c) / (ajuste * zoom);
                zoom = nouveau;
                pan = ptr - v * (ajuste * zoom) - zone.center();
            }
        }
        pan += resp.drag_delta();
        if resp.double_clicked() {
            (zoom, pan) = (1.0, egui::Vec2::ZERO);
        }
        // l'image ne sort jamais entièrement de la zone
        let taille = s * ajuste * zoom;
        let lim = ((taille - zone.size()) / 2.0).max(egui::Vec2::ZERO);
        pan = pan.clamp(-lim, lim);
        self.vue = (id, zoom, pan);
        let ir = Rect::from_center_size(zone.center() + pan, taille);
        let pt = ui.painter().with_clip_rect(zone);
        pt.image(tex.id(), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if zoom > 1.0 {
            texte(ui, pos2(zone.right() - 12.0, zone.bottom() - 14.0), Align2::RIGHT_CENTER, &format!("{} %", (ajuste * zoom * 100.0).round()), fb(11.5), p_texte_zoom(self.opaque.dark));
            ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
        }
    }

    fn corps_image(&mut self, ui: &mut Ui, e: &Entry, corps: Rect) {
        let p = self.opaque;
        if self.preview.as_ref().is_none_or(|p| p.0 != e.id) && self.preview_wanted != e.id {
            self.preview_wanted = e.id;
            self.preview = None;
            let (dir, wake, id) = (self.dir.clone(), self.wake.clone(), e.id);
            std::thread::spawn(move || {
                if let Ok(st) = crate::store::ImageReader::new(&dir) {
                    if let Ok((rgba, w, h)) = st.load(id) {
                        wake(super::Job::Preview(id, rgba, w, h));
                    }
                }
            });
        }
        let texte_ocr = !e.text.trim().is_empty();
        let ocr_h = if texte_ocr || (!e.ocr_done && self.s.ocr) { 132.0 } else { 0.0 };
        let zone = Rect::from_min_max(corps.min, pos2(corps.right(), corps.bottom() - ocr_h - if ocr_h > 0.0 { 12.0 } else { 0.0 }));
        match self.preview.as_ref().filter(|p| p.0 == e.id) {
            Some((_, tex)) => {
                let tex = tex.clone();
                ui.painter().rect_filled(zone, cr(14.0), p.soft);
                self.image_zoomable(ui, e.id, &tex, zone);
            }
            None => {
                ui.painter().rect_filled(zone, cr(14.0), p.soft);
            }
        }
        if ocr_h > 0.0 {
            let or = Rect::from_min_max(pos2(corps.left(), corps.bottom() - ocr_h), corps.max);
            ui.painter().rect_filled(or, cr(12.0), p.code);
            texte(ui, pos2(or.left() + 16.0, or.top() + 18.0), Align2::LEFT_CENTER, tr!("OCR"), fb(10.5), p.muted);
            if texte_ocr {
                let cb = Rect::from_center_size(pos2(or.right() - 22.0, or.top() + 18.0), vec2(24.0, 22.0));
                let rcb = ui.interact(cb, Id::unique("ocr-copier"), Sense::click()).on_hover_text(tr!("Copier le texte (Ctrl+Maj+C)"));
                anim::fond(ui, cb, &rcb, false, p.hover_bg, p.hover_bg, cr(6.0));
                icone(ui, cb.center(), 14.0, Icon::Copy, p.accent);
                if rcb.clicked() {
                    self.run_command("ocr");
                }
                let tr_ = Rect::from_min_max(pos2(or.left() + 16.0, or.top() + 34.0), pos2(or.right() - 16.0, or.bottom() - 10.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(tr_), |ui| {
                    egui::ScrollArea::vertical().id_salt("ocr").auto_shrink([false, false]).show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(&e.text).monospace().size(12.0).color(p.text)).selectable(true).wrap_mode(egui::TextWrapMode::Wrap));
                    });
                });
            } else {
                texte(ui, pos2(or.left() + 16.0, or.top() + 46.0), Align2::LEFT_CENTER, tr!("Lecture…"), f(12.5), p.muted);
            }
        }
    }

    /// Fenêtre « Réglages » : l'onglet Apparence commun du socle (thème, fond, opacité, accent,
    /// animations), puis la fenêtre. Déposer une image sur la fenêtre n'est pris qu'ici (ailleurs,
    /// un dépôt pourrait venir d'une carte glissée depuis Mémoire elle-même, dont l'image est privée).
    fn draw_apparence(&mut self, ctx: &egui::Context) {
        let op = self.opaque;
        // tout défile ensemble ; deux colonnes (fond | texte, nuit, thèmes, fenêtre, raccourcis) si elles tiennent
        let ecran = ctx.content_rect();
        let haut = (ecran.height() - 120.0).max(120.0);
        let large = (ecran.width() - 60.0).min(1000.0);
        let deux = large >= 960.0;
        let m = socle::ui::modal(ctx, "apparence", &op, if deux { large } else { large.min(620.0) }, 24.0, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(egui::RichText::new(tr!("Réglages")).font(FontId::new(22.0, theme::display())).color(op.text));
            });
            ui.add_space(10.0);
            egui::Frame::new().inner_margin(egui::Margin::symmetric(10, 0)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("reg").max_height(haut).min_scrolled_height(haut).show(ui, |ui| {
                    self.maj.bloc(ui, &op);
                    ui.add_space(12.0);
                    if deux {
                        ui.columns(2, |c| {
                            self.hab.reglages_fond(&mut c[0]); // thème (sombre, clair, comme Windows) en premier
                            self.reglages_droite(&mut c[1], &op);
                        });
                    } else {
                        self.hab.reglages_fond(ui);
                        ui.add_space(14.0);
                        self.reglages_droite(ui, &op);
                    }
                });
            });
        });
        if m.close {
            self.apparence = false;
            self.focus_search = true;
            ctx.data_mut(|d| d.remove::<usize>(id_raccourcis()));
        }
        // pendant la saisie d'un raccourci, les raccourcis globaux sont rendus à Windows
        let capture = self.apparence && ctx.data(|d| d.get_temp::<usize>(id_raccourcis())).is_some();
        if capture != self.suspendu {
            self.suspendu = capture;
            crate::watch::suspendre(capture);
        }
    }

    /// Colonne droite des réglages : texte et disposition, nuit, thèmes, fenêtre, raccourcis.
    fn reglages_droite(&mut self, ui: &mut Ui, op: &Palette) {
        self.hab.reglages_perso(ui);
        ui.add_space(14.0);
        ui.label(egui::RichText::new(tr!("Fenêtre")).size(theme::taille::TITRE).strong());
        ui.add_space(4.0);
        let mut focus = self.s.fermer_perte_focus;
        if ui.checkbox(&mut focus, tr!("Fermer au clic ailleurs")).changed() {
            self.run_command("fermer_focus");
        }
        let mut copie = self.s.fermer_apres_copie;
        if ui.checkbox(&mut copie, tr!("Fermer après copie")).changed() {
            self.run_command("fermer_copie");
        }
        if ui.checkbox(&mut self.s.coller_direct, tr!("Entrée colle directement")).on_hover_text(tr!("Sinon, copie seulement")).changed() {
            self.saver.touch();
        }
        let mut cache = self.s.cacher_partages;
        if ui.checkbox(&mut cache, tr!("Cacher aux partages d'écran")).on_hover_text(tr!("Aussi à distance. Se décoche depuis l'icône.")).changed() {
            self.basculer_partages();
        }
        ui.add_space(14.0);
        self.reglages_garde(ui, op);
        ui.add_space(14.0);
        self.raccourcis(ui, op);
        // captures : bas de la colonne
        if socle::testmode::enabled() && std::env::var_os("MEMOIRE_DEFILER").is_some() {
            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
        }
    }

    /// Combien de temps garder, et les applis dont on ne garde rien. Pris en compte au prochain ménage
    /// (une fois par jour) : un choix fait par erreur ne supprime rien sur-le-champ.
    fn reglages_garde(&mut self, ui: &mut Ui, p: &Palette) {
        ui.label(egui::RichText::new(tr!("Durée de garde")).size(theme::taille::TITRE).strong());
        ui.add_space(4.0);
        let duree = |j: i64| match j {
            7 => tr!("1 semaine").to_string(),
            31 => tr!("1 mois").into(),
            92 => tr!("3 mois").into(),
            183 => tr!("6 mois").into(),
            366 => tr!("1 an").into(),
            j if j >= 36_500 => tr!("Toujours").into(),
            j => tr!("{n} jour|{n} jours", n = j),
        };
        let place = |m: u64| if m % 1024 == 0 { tr!("{n} Go", n = m / 1024) } else { tr!("{n} Mo", n = m) };
        let s = &mut self.s;
        let mut change = false;
        egui::Grid::new("garde").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
            for (nom, v) in [(tr!("Textes"), &mut s.jours_texte), (tr!("Images"), &mut s.jours_images)] {
                ui.label(nom);
                egui::ComboBox::from_id_salt(nom).selected_text(duree(*v)).show_ui(ui, |ui| {
                    for j in [7, 31, 92, 183, 366, 36_500] {
                        change |= ui.selectable_value(v, j, duree(j)).changed();
                    }
                });
                ui.end_row();
            }
            ui.label(tr!("Place des images"));
            egui::ComboBox::from_id_salt("place").selected_text(place(s.limite_mo)).show_ui(ui, |ui| {
                for m in [512, 1024, 2048, 5120, 10_240] {
                    change |= ui.selectable_value(&mut s.limite_mo, m, place(m)).changed();
                }
            });
            ui.end_row();
        });
        if !s.apps_exclues.is_empty() {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(tr!("Applis ignorées")).color(p.muted));
            let mut retirer = None;
            ui.horizontal_wrapped(|ui| {
                for (i, a) in s.apps_exclues.iter().enumerate() {
                    if ui.button(format!("{}  ✕", src_label(a))).on_hover_text(tr!("Garder à nouveau")).clicked() {
                        retirer = Some(i);
                    }
                }
            });
            if let Some(i) = retirer {
                s.apps_exclues.remove(i);
                change = true;
            }
        }
        if change {
            self.saver.touch();
        }
    }

    pub fn config_veille(&self) -> crate::watch::Config {
        let s = &self.s;
        crate::watch::Config { history: s.raccourci_historique.clone(), fallback: s.raccourci_secours.clone(), capture: s.raccourci_capture.clone(), rapide: s.raccourci_rapide.clone(), file: s.raccourci_file.clone(), passthrough: s.laisser_raccourci.clone() }
    }

    /// Raccourcis globaux : historique, secours (si l'historique est pris), capture.
    fn raccourcis(&mut self, ui: &mut Ui, p: &Palette) {
        use socle::ui::raccourcis::{Entree, Raccourci, editeur};
        ui.label(egui::RichText::new(tr!("Raccourcis")).size(theme::taille::TITRE).strong());
        ui.add_space(4.0);
        let d = super::Settings::default();
        let entree = |id: &str, nom: &str, defaut: &str, v: &str| Entree { raccourci: Raccourci::lire(v), ..Entree::new(id, nom, Raccourci::lire(defaut)) };
        let mut liste = vec![
            entree("historique", tr!("Historique"), &d.raccourci_historique, &self.s.raccourci_historique),
            entree("secours", tr!("Historique (secours)"), &d.raccourci_secours, &self.s.raccourci_secours),
            entree("capture", tr!("Capture"), &d.raccourci_capture, &self.s.raccourci_capture),
            entree("rapide", tr!("Fenêtre rapide"), &d.raccourci_rapide, &self.s.raccourci_rapide),
            entree("file", tr!("Coller la suite"), &d.raccourci_file, &self.s.raccourci_file),
        ];
        if let Some(i) = editeur(ui, p, id_raccourcis(), "Clip", &mut liste) {
            let v = liste[i].raccourci.map(|r| r.texte()).unwrap_or_default();
            match i {
                0 => self.s.raccourci_historique = v,
                1 => self.s.raccourci_secours = v,
                2 => self.s.raccourci_capture = v,
                3 => self.s.raccourci_rapide = v,
                _ => self.s.raccourci_file = v,
            }
            self.saver.touch();
            crate::watch::reconfigurer(self.config_veille());
        }
    }
}
