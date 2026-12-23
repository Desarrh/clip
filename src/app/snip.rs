//! Interface des snippets (textes à variables) et du panneau « QR code ».

use super::fil::{cr, f, fb, icone, texte};
use super::{App, Job};
use crate::clip::Data;
use crate::qr::{self, Genre};
use crate::snippets::{self, Contexte, Snippet};
use egui::{Align2, Color32, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use socle::icons::Icon;
use socle::theme::anim;
use socle::tr;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

struct Remplir {
    id: u64,
    champs: Vec<(String, String)>,
    focus: bool,
    /// collé une fois rempli (sinon : copié)
    coller: bool,
}

pub struct Snip {
    liste: Vec<Snippet>,
    pub(super) sel: Option<u64>,
    recherche: String,
    sale: Option<Instant>,
    remplir: Option<Remplir>,
    a_importer: usize,
    focus_nom: bool,
    /// curseur à mettre dans la recherche, liste à faire défiler jusqu'au choix
    focus: bool,
    defile: bool,
    suppr: bool,
}

/// Résultat d'une lecture de QR code, montré dans une fenêtre.
pub struct PanneauQr {
    trouves: Vec<qr::Trouve>,
    revele: HashSet<usize>,
}

pub(super) fn ouvrir_adresse(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    // seulement http et https, vérifié ici une dernière fois
    let Some(url) = qr::adresse_ouvrable(url) else { return };
    let op: Vec<u16> = "open\0".encode_utf16().collect();
    let u: Vec<u16> = url.encode_utf16().chain([0]).collect();
    unsafe { ShellExecuteW(std::ptr::null_mut(), op.as_ptr(), u.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
}

impl Snip {
    /// Le premier snippet de la liste (captures de test).
    pub(super) fn liste_premier(&self) -> Option<u64> {
        self.liste.first().map(|s| s.id)
    }
}

impl App {
    /// Ouvre la liste (lue à ce moment seulement) ; `nouveau` : texte d'un nouveau snippet à créer.
    pub(super) fn ouvrir_snip(&mut self, nouveau: Option<String>) {
        if self.snip.is_none() {
            let liste = match snippets::charger(&self.dir) {
                Ok(l) => l,
                Err(e) => return self.toast(e, true),
            };
            let a_importer = snippets::a_importer(&liste);
            self.snip = Some(Box::new(Snip { liste, sel: None, recherche: String::new(), sale: None, remplir: None, a_importer, focus_nom: false, focus: true, defile: false, suppr: false }));
            self.detail = false;
        }
        if let (Some(t), Some(sn)) = (nouveau, self.snip.as_mut()) {
            let id = crate::tableau::nouvel_id();
            let mut nom = snippets::nom_depuis(&t);
            while snippets::trouver(&sn.liste, &nom).is_some() {
                nom.push('2');
            }
            sn.liste.push(Snippet { id, nom, texte: t, t: crate::store::now() });
            sn.sel = Some(id);
            (sn.focus_nom, sn.focus) = (true, false);
            sn.sale = Some(Instant::now());
        }
    }

    /// Un snippet à champs choisi dans la fenêtre rapide : ses champs, puis il est collé.
    pub fn remplir_snippet(&mut self, id: u64) {
        self.ouvrir_snip(None);
        let Some(mut sn) = self.snip.take() else { return };
        self.utiliser_snippet(&mut sn, id, true);
        self.snip = Some(sn);
    }

    /// Texte prêt d'un snippet sans champ : mis dans le presse-papiers, à coller.
    pub(super) fn coller_snippet(&mut self, s: &Snippet) {
        let t = snippets::remplir(&s.texte, &[]);
        self.ecrire_texte(t, true);
    }

    pub(super) fn fermer_snip(&mut self) {
        self.snip_flush();
        self.snip = None;
        self.focus_search = true;
    }

    pub(super) fn snip_flush(&mut self) {
        let erreur = match self.snip.as_mut() {
            Some(sn) if sn.sale.is_some() => {
                sn.sale = None;
                snippets::enregistrer(&self.dir, &sn.liste).err()
            }
            _ => None,
        };
        if let Some(e) = erreur {
            self.toast(e, true);
        }
    }

    fn ecrire_texte(&mut self, t: String, coller: bool) {
        // un modèle rempli n'est pas une copie de l'utilisateur : ni historique, ni Win+V
        match crate::clip::write(self.hwnd as _, &Data::Text(t), true) {
            Ok(()) if coller && self.s.coller_direct => self.out.coller = true,
            Ok(()) => self.copied(),
            Err(m) => self.toast(m, true),
        }
    }

    fn utiliser_snippet(&mut self, sn: &mut Snip, id: u64, coller: bool) {
        let Some(s) = sn.liste.iter().find(|s| s.id == id).cloned() else { return };
        let a = snippets::analyser(&s.texte);
        if a.champs.is_empty() {
            let t = snippets::remplir(&s.texte, &[]);
            self.ecrire_texte(t, coller);
        } else {
            sn.remplir = Some(Remplir { id, champs: a.champs, focus: true, coller });
        }
    }

    pub(super) fn draw_snip(&mut self, root: &mut Ui) {
        let Some(mut sn) = self.snip.take() else { return };
        let ctx = root.ctx().clone();
        let fermer = self.snip_ui(&mut sn, root, &ctx);
        self.snip = Some(sn);
        if fermer {
            self.fermer_snip();
        }
    }

    fn snip_ui(&mut self, sn: &mut Snip, root: &mut Ui, ctx: &egui::Context) -> bool {
        let p = self.opaque;
        let mut fermer = false;
        if let Some(t0) = sn.sale {
            if t0.elapsed() > Duration::from_millis(700) {
                sn.sale = None;
                if let Err(e) = snippets::enregistrer(&self.dir, &sn.liste) {
                    self.toast(e, true);
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(750));
            }
        }
        let saisie = ctx.egui_wants_keyboard_input();
        if sn.remplir.is_none() && !saisie && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            fermer = true;
        }
        // filtre : nom et texte, par pertinence
        let q = sn.recherche.trim().to_string();
        let mut visibles: Vec<(i32, u64)> = sn.liste.iter().filter_map(|s| if q.is_empty() { Some((0, s.id)) } else { socle::fuzzy::score(&format!("{} {}", s.nom, s.texte), &q).map(|v| (v, s.id)) }).collect();
        if q.is_empty() {
            visibles.sort_by_key(|(_, id)| sn.liste.iter().find(|s| s.id == *id).map(|s| s.nom.to_lowercase()).unwrap_or_default());
        } else {
            visibles.sort_by_key(|v| std::cmp::Reverse(v.0));
        }
        let ids: Vec<u64> = visibles.into_iter().map(|v| v.1).collect();
        if sn.sel.is_none_or(|s| !sn.liste.iter().any(|x| x.id == s)) {
            sn.sel = ids.first().copied();
        }

        // ↑ ↓ et Entrée, sauf quand on écrit dans un champ autre que la recherche
        let mut a_coller = None;
        if sn.remplir.is_none() && (!saisie || ctx.memory(|m| m.has_focus(Id::unique("snip-recherche")))) {
            let k = |k| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
            let (haut, bas, entree) = (k(Key::ArrowUp), k(Key::ArrowDown), k(Key::Enter));
            // le choix suit la recherche
            let i = ids.iter().position(|x| Some(*x) == sn.sel);
            let j = match i {
                Some(i) if haut => Some(i.saturating_sub(1)),
                Some(i) if bas => Some((i + 1).min(ids.len() - 1)),
                Some(i) => Some(i),
                None => (!ids.is_empty()).then_some(0),
            };
            if i != j && let Some(&x) = j.and_then(|j| ids.get(j)) {
                (sn.sel, sn.defile, sn.suppr) = (Some(x), true, false);
            }
            if entree {
                a_coller = sn.sel.filter(|x| ids.contains(x));
            }
        }
        let mut a_copier = None;
        let mut nouveau = false;
        let mut importer = false;
        let mut supprimer = None;
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(p.bg)).show(root, |ui| {
            let s = ui.max_rect();
            let cy = s.top() + 31.0;
            if super::planche::rond(ui, pos2(s.left() + 31.0, cy), "snip-retour", false, tr!("Historique (Échap)"), &p).clicked() {
                fermer = true;
            }
            icone(ui, pos2(s.left() + 31.0, cy), 16.0, Icon::ArrowLeft, p.text);
            let t = texte(ui, pos2(s.left() + 62.0, cy), Align2::LEFT_CENTER, tr!("Snippets"), egui::FontId::new(26.0, socle::theme::display()), p.text);
            // actions à droite
            let mut xr = s.right() - 16.0;
            let g = ui.painter().layout_no_wrap(tr!("Nouveau").to_string(), fb(13.0), p.on_accent);
            let bn = Rect::from_min_size(pos2(xr - g.size().x - 48.0, cy - 19.0), vec2(g.size().x + 48.0, 38.0));
            let rn = ui.interact(bn, Id::unique("snip-nouveau"), Sense::click());
            ui.painter().rect_filled(bn, cr(19.0), p.accent);
            anim::fond(ui, bn, &rn, false, Color32::WHITE.gamma_multiply(0.12), Color32::WHITE.gamma_multiply(0.12), cr(19.0));
            icone(ui, pos2(bn.left() + 22.0, cy), 14.0, Icon::Plus, p.on_accent);
            ui.painter().galley(pos2(bn.left() + 36.0, cy - g.size().y / 2.0), g, p.on_accent);
            nouveau |= rn.clicked();
            xr = bn.left() - 10.0;
            if sn.a_importer > 0 {
                let lab = tr!("Importer ({n})", n = sn.a_importer);
                let g = ui.painter().layout_no_wrap(lab, f(13.0), p.text);
                let bi = Rect::from_min_size(pos2(xr - g.size().x - 28.0, cy - 19.0), vec2(g.size().x + 28.0, 38.0));
                let ri = ui.interact(bi, Id::unique("snip-importer"), Sense::click()).on_hover_text(tr!("Depuis Launcher"));
                ui.painter().rect(bi, cr(19.0), Color32::TRANSPARENT, Stroke::new(1.0, p.border), StrokeKind::Inside);
                anim::fond(ui, bi, &ri, false, p.hover_bg, p.hover_bg, cr(19.0));
                ui.painter().galley(pos2(bi.left() + 14.0, cy - g.size().y / 2.0), g, p.text);
                importer |= ri.clicked();
                xr = bi.left() - 10.0;
            }
            // recherche
            let sr = Rect::from_min_max(pos2(t.right() + 24.0, cy - 21.0), pos2(xr.max(t.right() + 90.0), cy + 21.0));
            ui.painter().rect(sr, cr(14.0), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);
            icone(ui, pos2(sr.left() + 22.0, cy), 16.0, Icon::Search, p.accent);
            let mut enfant = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(sr.left() + 42.0, sr.top()), pos2(sr.right() - 12.0, sr.bottom()))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            let champ = enfant.add(egui::TextEdit::singleline(&mut sn.recherche).id(Id::unique("snip-recherche")).hint_text(tr!("Chercher")).frame(egui::Frame::NONE).desired_width(sr.width() - 60.0).margin(egui::Margin::ZERO).font(f(15.0)).text_color(p.text));

            if std::mem::take(&mut sn.focus) {
                champ.request_focus();
            }

            let haut = s.top() + 76.0;
            let liste_r = Rect::from_min_max(pos2(s.left() + 12.0, haut), pos2(s.left() + (s.width() * 0.38).min(340.0), s.bottom() - 12.0));
            let edit_r = Rect::from_min_max(pos2(liste_r.right() + 10.0, haut), pos2(s.right() - 12.0, s.bottom() - 12.0));
            ui.painter().rect(liste_r, cr(14.0), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);
            ui.painter().rect(edit_r, cr(14.0), p.surface, Stroke::new(1.0, p.border), StrokeKind::Inside);

            // ---- liste
            ui.scope_builder(egui::UiBuilder::new().max_rect(liste_r.shrink(8.0)), |ui| {
                if ids.is_empty() {
                    ui.add_space(14.0);
                    ui.label(egui::RichText::new(if sn.liste.is_empty() { tr!("Aucun") } else { tr!("Aucun") }).color(p.muted));
                }
                let mut zone = egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt("snip-liste");
                if let (true, Some(i)) = (std::mem::take(&mut sn.defile), ids.iter().position(|x| Some(*x) == sn.sel)) {
                    let pas = 56.0 + ui.spacing().item_spacing.y;
                    zone = zone.vertical_scroll_offset((i as f32 * pas - (ui.available_height() - pas) / 2.0).max(0.0));
                }
                zone.show_rows(ui, 56.0, ids.len(), |ui, plage| {
                    for i in plage {
                        let Some(s) = sn.liste.iter().find(|s| s.id == ids[i]) else { continue };
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                        let choisi = sn.sel == Some(s.id);
                        if choisi {
                            ui.painter().rect_filled(r, cr(10.0), p.sel_bg);
                        } else if resp.hovered() {
                            ui.painter().rect_filled(r, cr(10.0), p.hover_bg);
                        }
                        let nom = ui.painter().layout_no_wrap(s.nom.clone(), fb(14.0), p.text);
                        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 8.0), nom, p.text);
                        let apercu = socle::ui::trunc(ui, &super::one_line(&s.texte), f(12.5), p.muted, r.width() - 28.0);
                        ui.painter().galley(pos2(r.left() + 14.0, r.top() + 29.0), apercu, p.muted);
                        if resp.clicked() {
                            sn.sel = Some(s.id);
                            sn.suppr = false;
                        }
                        if resp.double_clicked() {
                            a_copier = Some(s.id);
                        }
                    }
                });
            });

            // ---- éditeur
            let Some(idx) = sn.sel.and_then(|id| sn.liste.iter().position(|x| x.id == id)) else {
                texte(ui, edit_r.center(), Align2::CENTER_CENTER, tr!("Aucun"), f(15.0), p.muted);
                return;
            };
            let doublon = sn.liste.iter().filter(|x| x.nom.trim().to_lowercase() == sn.liste[idx].nom.trim().to_lowercase()).count() > 1;
            let analyse = snippets::analyser(&sn.liste[idx].texte);
            let mut modifie = false;
            ui.scope_builder(egui::UiBuilder::new().max_rect(edit_r.shrink(18.0)).layout(egui::Layout::top_down(egui::Align::Min)), |ui| egui::ScrollArea::vertical().id_salt("snip-editeur").auto_shrink([false, false]).show(ui, |ui| {
                ui.label(egui::RichText::new(tr!("NOM")).size(10.5).color(p.muted)).on_hover_text(tr!("Launcher : ;nom"));
                let r = ui.add(egui::TextEdit::singleline(&mut sn.liste[idx].nom).desired_width(f32::INFINITY).font(f(15.0)));
                if sn.focus_nom {
                    r.request_focus();
                    sn.focus_nom = false;
                }
                modifie |= r.changed();
                if doublon || sn.liste[idx].nom.trim().is_empty() {
                    ui.label(egui::RichText::new(if doublon { tr!("Nom déjà pris") } else { tr!("Nom manquant") }).color(Color32::from_rgb(229, 59, 59)).size(12.5));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(tr!("TEXTE")).size(10.5).color(p.muted));
                    // les variables : en infobulle, pas en bas de page
                    let aide = [
                        tr!("Variables : {a}", a = "{date}  {heure}  {demain}  {hier}  {presse-papiers}"),
                        tr!("Décalage et format : {a}", a = "{date+7j:%d/%m/%Y}"),
                        tr!("Demandé au collage : {a}", a = "{champ:Nom}  {champ:Nom=x}"),
                        tr!("Accolades : {a}", a = "{{  }}"),
                    ];
                    socle::icons::button(ui, Icon::Help, 22.0, socle::icons::Look::tool(&p), &aide.join("\n"));
                });
                egui::ScrollArea::vertical().id_salt("snip-texte").max_height((edit_r.height() * 0.34).max(110.0)).show(ui, |ui| {
                    let r = ui.add(egui::TextEdit::multiline(&mut sn.liste[idx].texte).desired_width(f32::INFINITY).desired_rows(6).font(egui::FontId::monospace(14.0)));
                    modifie |= r.changed();
                });
                for inc in &analyse.inconnues {
                    ui.label(egui::RichText::new(tr!("Inconnu : {v}", v = inc)).color(Color32::from_rgb(217, 119, 6)).size(12.5));
                }
                if !analyse.champs.is_empty() {
                    let noms: Vec<&str> = analyse.champs.iter().map(|c| c.0.as_str()).collect();
                    ui.label(egui::RichText::new(tr!("Champs : {c}", c = noms.join(", "))).color(p.muted).size(12.5));
                }
                ui.add_space(8.0);
                ui.label(egui::RichText::new(tr!("APERÇU")).size(10.5).color(p.muted));
                let champs: HashMap<String, String> = analyse.champs.iter().map(|(n, d)| (n.clone(), if d.is_empty() { format!("⟨{n}⟩") } else { d.clone() })).collect();
                let vu = snippets::deplier(&sn.liste[idx].texte, &Contexte { maintenant: chrono::Local::now().naive_local(), presse: Some(tr!("⟨presse-papiers⟩")), champs: &champs });
                egui::Frame::new().fill(p.code).corner_radius(cr(10.0)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    egui::ScrollArea::vertical().id_salt("snip-apercu").max_height(110.0).show(ui, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(vu.chars().take(4000).collect::<String>()).monospace().size(13.0).color(p.text)).selectable(true).wrap_mode(egui::TextWrapMode::Wrap));
                    });
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(egui::RichText::new(tr!("Copier")).color(p.on_accent).strong()).fill(p.accent).corner_radius(cr(16.0)).min_size(vec2(110.0, 32.0))).clicked() {
                        a_copier = Some(sn.liste[idx].id);
                    }
                    let lab = if sn.suppr { tr!("Confirmer") } else { tr!("Supprimer") };
                    if ui.add(egui::Button::new(lab).corner_radius(cr(16.0)).min_size(vec2(110.0, 32.0))).clicked() {
                        if sn.suppr {
                            supprimer = Some(sn.liste[idx].id);
                        } else {
                            sn.suppr = true;
                        }
                    }
                });
            }));
            if modifie {
                sn.liste[idx].t = crate::store::now();
                sn.sale = Some(Instant::now());
            }
        });

        if nouveau {
            let id = crate::tableau::nouvel_id();
            let mut nom = tr!("snippet").to_string();
            while snippets::trouver(&sn.liste, &nom).is_some() {
                nom.push('2');
            }
            sn.liste.push(Snippet { id, nom, texte: String::new(), t: crate::store::now() });
            sn.sel = Some(id);
            sn.focus_nom = true;
            sn.sale = Some(Instant::now());
        }
        if let (true, Ok(b)) = (importer, std::fs::read(snippets::reglages_lanceur())) {
            let n = snippets::importer_lanceur(&mut sn.liste, &b);
            sn.a_importer = 0;
            sn.sale = Some(Instant::now());
            self.toast(tr!("{n} snippet importé|{n} snippets importés", n = n), false);
        }
        if let Some(id) = supprimer {
            sn.liste.retain(|s| s.id != id);
            sn.sel = None;
            sn.suppr = false;
            sn.sale = Some(Instant::now());
        }
        if let Some(id) = a_copier {
            self.utiliser_snippet(sn, id, false);
        }
        if let Some(id) = a_coller {
            self.utiliser_snippet(sn, id, true);
            fermer |= self.out.coller;
        }
        // champs à remplir
        if let Some(mut r) = sn.remplir.take() {
            let op = self.opaque;
            let mut valider = false;
            let m = socle::ui::modal(ctx, "snip-champs", &op, 520.0, 120.0, |ui| {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(tr!("Champs")).font(egui::FontId::new(20.0, socle::theme::display())).color(op.text));
                ui.add_space(10.0);
                for (i, (nom, val)) in r.champs.iter_mut().enumerate() {
                    ui.label(egui::RichText::new(nom.as_str()).size(12.5).color(op.muted));
                    let e = ui.add(egui::TextEdit::singleline(val).desired_width(f32::INFINITY).font(f(15.0)));
                    if i == 0 && r.focus {
                        e.request_focus();
                        r.focus = false;
                    }
                    if e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        valider = true;
                    }
                    ui.add_space(6.0);
                }
                ui.add_space(6.0);
                let nom = if r.coller && self.s.coller_direct { tr!("Coller") } else { tr!("Copier") };
                if ui.add(egui::Button::new(egui::RichText::new(nom).color(op.on_accent).strong()).fill(op.accent).corner_radius(cr(16.0)).min_size(vec2(110.0, 32.0))).clicked() {
                    valider = true;
                }
            });
            if valider {
                if let Some(s) = sn.liste.iter().find(|s| s.id == r.id) {
                    let t = snippets::remplir(&s.texte, &r.champs);
                    self.ecrire_texte(t, r.coller);
                    fermer |= self.out.coller;
                }
            } else if !m.close {
                sn.remplir = Some(r);
            }
        }
        fermer
    }

    // ---------- QR codes ----------

    /// Lit les QR codes d'une image de l'historique, sur un fil de fond.
    pub(super) fn lire_qr_entree(&mut self, id: u64) {
        let (dir, wake) = (self.dir.clone(), self.wake.clone());
        self.toast(tr!("Lecture…"), false);
        std::thread::spawn(move || {
            crate::low_thread_priority();
            match crate::store::ImageReader::new(&dir).and_then(|r| r.load(id)) {
                Ok((rgba, w, h)) => wake(Job::Qr(qr::lire(&rgba, w, h))),
                Err(e) => wake(Job::Info(e, true)),
            }
        });
    }

    pub(super) fn lire_qr_pixels(&mut self, rgba: Vec<u8>, w: u32, h: u32) {
        let wake = self.wake.clone();
        self.toast(tr!("Lecture…"), false);
        std::thread::spawn(move || {
            crate::low_thread_priority();
            wake(Job::Qr(qr::lire(&rgba, w, h)));
        });
    }

    pub(super) fn qr_trouves(&mut self, t: Vec<qr::Trouve>) {
        if t.is_empty() {
            self.toast(tr!("Aucun QR code"), false);
        } else {
            self.qr = Some(PanneauQr { trouves: t, revele: HashSet::new() });
        }
    }

    fn copier_qr(&mut self, t: &qr::Trouve) {
        match crate::clip::write(self.hwnd as _, &Data::Text(t.texte.clone()), t.secret()) {
            Ok(()) => {
                if t.secret() && self.s.effacer_secrets_30s {
                    crate::watch::post(crate::watch::WM_CLEAR_LATER, crate::clip::seq() as usize);
                }
                self.toast(tr!("Copié"), false);
            }
            Err(m) => self.toast(m, true),
        }
    }

    /// Fenêtre des QR codes lus : le contenu en clair ; Wi-Fi et otpauth masqués ; rien ne s'ouvre seul.
    pub(super) fn draw_qr(&mut self, ctx: &egui::Context) {
        let Some(mut pan) = self.qr.take() else { return };
        let op = self.opaque;
        let (mut copie, mut ouvre) = (None, None);
        let m = socle::ui::modal(ctx, "qr", &op, 640.0, 70.0, |ui| {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(tr!("{n} QR code|{n} QR codes", n = pan.trouves.len())).font(egui::FontId::new(22.0, socle::theme::display())).color(op.text));
            ui.add_space(10.0);
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() - 220.0).auto_shrink([true, true]).show(ui, |ui| {
                for (i, t) in pan.trouves.iter().enumerate() {
                    egui::Frame::new().fill(op.code).corner_radius(cr(12.0)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        let genre = match t.genre {
                            Genre::Lien => tr!("LIEN"),
                            Genre::Wifi => tr!("WI-FI"),
                            Genre::Otp => tr!("CODE 2FA"),
                            Genre::Texte => tr!("TEXTE"),
                        };
                        ui.label(egui::RichText::new(genre).size(10.5).color(op.muted));
                        if t.secret() && !pan.revele.contains(&i) {
                            if let Some(n) = qr::ssid(&t.texte).filter(|_| t.genre == Genre::Wifi) {
                                ui.label(egui::RichText::new(n).size(16.0).color(op.text));
                            }
                            ui.label(egui::RichText::new("••••••••••••").size(16.0).color(op.muted));
                        } else {
                            ui.add(egui::Label::new(egui::RichText::new(&t.texte).monospace().size(15.0).color(op.text)).selectable(true).wrap_mode(egui::TextWrapMode::Wrap));
                            if t.genre == Genre::Lien {
                                let d = crate::cartes::domaine(&t.texte);
                                ui.label(egui::RichText::new(d).size(12.5).color(op.muted));
                                if d.to_ascii_lowercase().contains("xn--") {
                                    ui.label(egui::RichText::new(tr!("Adresse suspecte")).size(12.5).color(Color32::from_rgb(217, 119, 6)));
                                }
                            }
                        }
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if t.secret() {
                                let lab = if pan.revele.contains(&i) { tr!("Masquer") } else { tr!("Révéler") };
                                if ui.button(lab).clicked() && !pan.revele.remove(&i) {
                                    pan.revele.insert(i);
                                }
                            }
                            if ui.button(tr!("Copier")).clicked() {
                                copie = Some(t.clone());
                            }
                            if t.genre == Genre::Lien && ui.add(egui::Button::new(egui::RichText::new(tr!("Ouvrir")).color(op.on_accent).strong()).fill(op.accent)).clicked() {
                                ouvre = Some(t.texte.clone());
                            }
                        });
                    });
                    ui.add_space(8.0);
                }
            });
        });
        if let Some(t) = copie {
            self.copier_qr(&t);
        }
        if let Some(u) = ouvre {
            ouvrir_adresse(&u);
        }
        if !m.close {
            self.qr = Some(pan);
        }
    }
}
