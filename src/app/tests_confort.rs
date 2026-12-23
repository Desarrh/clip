//! Améliorations de confort (audit du 22/12/2026, Q1 à Q10).

use super::tests_defauts::*;
use super::*;
use crate::annotate;
use crate::clip::Copied;
use egui::{Event, Key, Modifiers, PointerButton, pos2};

fn choisir(a: &mut App, id: u64) {
    a.refresh();
    a.sel = a.results.iter().position(|i| *i == id).unwrap();
}

/// Q1 : le clic droit choisit la carte et propose six lignes au plus ; un clic sur la dernière supprime.
#[test]
fn q01_menu_du_clic_droit() {
    let (ctx, mut a, _) = app("q01");
    let _un = copie(&mut a, "première note");
    let deux = copie(&mut a, "https://exemple.org/page");
    image(&ctx, &mut a, vec![]);
    let ou = a.rows[0].left_center() + vec2(60.0, 0.0);
    let clic = |b, pressed, pos| Event::PointerButton { pos, button: b, pressed, modifiers: Modifiers::NONE };
    image(&ctx, &mut a, vec![Event::PointerMoved(ou)]);
    image(&ctx, &mut a, vec![clic(PointerButton::Secondary, true, ou)]);
    image(&ctx, &mut a, vec![clic(PointerButton::Secondary, false, ou)]);
    image(&ctx, &mut a, vec![]);
    assert_eq!(a.selected().unwrap().id, deux);
    assert!(egui::Popup::is_any_open(&ctx));
    // six lignes de 30 points sous la souris : la dernière est « Supprimer »
    let bas = ou + vec2(40.0, 6.0 * 31.0 - 8.0);
    image(&ctx, &mut a, vec![Event::PointerMoved(bas)]);
    image(&ctx, &mut a, vec![clic(PointerButton::Primary, true, bas)]);
    image(&ctx, &mut a, vec![clic(PointerButton::Primary, false, bas)]);
    image(&ctx, &mut a, vec![]);
    assert!(a.store.as_ref().unwrap().get(deux).is_none(), "supprimée");
}

/// Q2 : Ctrl+Entrée ouvre un lien ou un fichier ; un programme est seulement montré dans son dossier.
#[test]
fn q02_ouvrir() {
    let (ctx, mut a, _) = app("q02");
    let lien = copie(&mut a, "www.exemple.org/page");
    let texte = copie(&mut a, "javascript:alert(1)");
    let doc = a.dir.join("note de test.txt");
    let prog = a.dir.join("outil.exe");
    std::fs::write(&doc, b"x").unwrap();
    std::fs::write(&prog, b"x").unwrap();
    let chemins = [&doc, &prog, &a.dir.join("parti.txt")].map(|p| p.display().to_string());
    a.on_copied(Copied { data: Data::Files(chemins.to_vec()), src: "bloc.exe".into(), title: String::new(), empreinte: 0 });
    let fichiers = a.store.as_ref().unwrap().entries[0].id;
    for id in [lien, texte, fichiers] {
        choisir(&mut a, id);
        image(&ctx, &mut a, touche(Key::Enter, Modifiers::COMMAND));
    }
    assert_eq!(a.ouverts, ["https://www.exemple.org/page".to_string(), format!("\"{}\"", doc.display()), format!("/select,\"{}\"", prog.display())]);
}

/// O2 : le tableau s'ouvre pendant que l'ouvrier du précédent finit ; une image posée tout de suite reste.
#[test]
fn o2_image_posee_pendant_l_ouverture() {
    let (_ctx, mut a, _) = app("o2");
    let im = a.store.as_mut().unwrap().new_id();
    store::ImageReader::new(&a.dir).unwrap().save(im, &[200u8; 32], 4, 2).unwrap();
    a.store.as_mut().unwrap().add(Entry { id: im, kind: Kind::Image, w: 4, h: 2, hash: 7, t: now(), ..Default::default() });
    let precedent = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(300)));
    a.ouvrier = Some(precedent);
    a.ouvrir_planche();
    let mut pl = a.planche.take().unwrap();
    let id = pl.id;
    a.poser_entree(&mut pl, im, pos2(0.0, 0.0));
    // ce que l'ouvrier précédent écrit encore
    let provisoire = a.dir.join("tableaux").join("img").join(format!("{id}-123.bin.tmp"));
    std::fs::write(&provisoire, b"en cours").unwrap();
    crate::tableau::Magasin::ouvrir(&a.dir).unwrap().nettoyer(id, &pl.t);
    assert!(provisoire.exists(), "écriture en cours respectée");
    a.planche = Some(pl);
    a.fin();
    let m = crate::tableau::Magasin::ouvrir(&a.dir).unwrap();
    let t = m.charger(id).unwrap();
    let img = t.items.iter().find_map(|i| if let crate::tableau::Contenu::Image { img, .. } = i.c { Some(img) } else { None }).expect("image sur le tableau");
    assert_eq!(m.lire_image(id, img, None).unwrap().1, 4, "l'image posée est restée");
}

/// Q3 : flèches et Entrée dans les snippets, collés dans la fenêtre d'avant ; proposés aussi dans la fenêtre rapide.
#[test]
fn q03_snippets_au_clavier() {
    let (ctx, mut a, _) = app("q03");
    let sn = |id, nom: &str, texte: &str| crate::snippets::Snippet { id, nom: nom.into(), texte: texte.into(), t: 100 - id as i64 };
    crate::snippets::enregistrer(&a.dir, &[sn(1, "bonjour", "Bonjour à tous"), sn(2, "cordialement", "Bien à vous"), sn(3, "adresse", "Rue {champ:Rue}")]).unwrap();
    copie(&mut a, "corde à sauter");
    a.ouvrir_snip(None);
    (0..3).for_each(|_| drop(image(&ctx, &mut a, vec![]))); // le curseur se pose dans la recherche
    let premier = a.snip.as_ref().unwrap().sel;
    ecrits(&a);
    image(&ctx, &mut a, touche(Key::ArrowDown, Modifiers::NONE));
    let choisi = a.snip.as_ref().unwrap().sel;
    assert_ne!(premier, choisi);
    a.snip.as_mut().unwrap().sel = Some(2);
    image(&ctx, &mut a, touche(Key::Enter, Modifiers::NONE));
    assert!(std::mem::take(&mut a.out.coller), "collé, pas seulement copié");
    assert!(ecrits(&a).iter().any(|e| texte_ecrit(e) == "Bien à vous"));
    assert!(a.snip.is_none());
    // fenêtre rapide : le snippet passe devant l'historique
    let c2 = egui::Context::default();
    a.ouvrir_rapide(&c2);
    let une = |a: &mut App, ev: Vec<Event>| {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), rapide::TAILLE)), events: ev, focused: true, ..Default::default() };
        c2.run_ui(raw, |ui| a.frame_rapide(ui)).textures_delta.clear();
    };
    une(&mut a, vec![]);
    a.rapide.as_mut().unwrap().query = "cord".into();
    une(&mut a, vec![]);
    une(&mut a, touche(Key::Enter, Modifiers::NONE));
    assert!(ecrits(&a).iter().any(|e| texte_ecrit(e) == "Bien à vous"));
    // celui qui a des champs passe par la fenêtre principale
    a.rapide = None;
    a.ouvrir_rapide(&c2);
    a.rapide.as_mut().unwrap().query = "adre".into();
    une(&mut a, vec![]);
    une(&mut a, touche(Key::Enter, Modifiers::NONE));
    assert_eq!(a.out.snippet.take(), Some(3));
}

/// Q4 : la place choisie revient, par écran, même après un redémarrage.
#[test]
fn q04_place_retenue() {
    let (_, mut a, _) = app("q04");
    a.retenir_place("0,0 1920x1040".into(), [100, 80, 900, 600, 0]);
    let s: Settings = socle::settings::load(nom_reglages());
    assert_eq!(s.places.get("0,0 1920x1040"), Some(&[100, 80, 900, 600, 0]));
    assert!(!s.places.contains_key("0,0 2560x1400"));
}

/// Q5 : plus rien n'est gardé d'une appli écartée.
#[test]
fn q05_ne_plus_garder() {
    let (_, mut a, _) = app("q05");
    let id = copie(&mut a, "venu d'ici");
    choisir(&mut a, id);
    assert!(a.commands().iter().any(|c| c.id == "ignorer"));
    a.run_command("ignorer");
    assert_eq!(a.s.apps_exclues, ["bloc.exe"]);
    a.on_copied(Copied { data: Data::Text("encore".into()), src: "BLOC.exe".into(), title: String::new(), empreinte: 0 });
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1);
}

/// Q6 : Ctrl+S enregistre l'image choisie ; jamais par-dessus un fichier.
#[test]
fn q06_image_en_png() {
    let (ctx, mut a, jobs) = app("q06");
    a.s.dossier_captures = Some(a.dir.join("captures").display().to_string());
    let id = copie_image(&mut a, 50, 30, 9);
    attendre(&mut a, &jobs, |a| a.store.as_ref().unwrap().a_image(id));
    choisir(&mut a, id);
    let dossier = a.dir.join("captures");
    for n in 1..=2 {
        a.png_vu = None;
        image(&ctx, &mut a, touche(Key::S, Modifiers::COMMAND));
        attendre(&mut a, &jobs, |_| std::fs::read_dir(&dossier).is_ok_and(|d| d.count() == n));
    }
    for f in std::fs::read_dir(&dossier).unwrap().flatten() {
        let im = image::open(f.path()).unwrap().to_rgba8();
        assert_eq!((im.dimensions(), im.get_pixel(3, 3).0), ((50, 30), [9, 90, 200, 255]));
    }
}

/// Q9 : la couleur et l'épaisseur vont à la marque choisie, et s'annulent d'un coup.
#[test]
fn q09_couleur_et_epaisseur() {
    let (ctx, mut a, _) = app("q09");
    a.on_job(Job::Shot(Some(Shot { rgba: vec![255; 200 * 100 * 4], w: 200, h: 100 })));
    image(&ctx, &mut a, vec![]);
    let ed = a.editor.as_mut().unwrap();
    let m = |x: f32| annotate::Mark { tool: annotate::Tool::Rect, a: pos2(x, 10.0), b: pos2(x + 40.0, 60.0), texte: String::new(), encre: Default::default() };
    ed.marks = vec![m(10.0), m(100.0)];
    ed.sel = Some(1);
    let mut e = annotate::Encre { couleur: 3, k: 1.0 };
    ed.changer_encre(&ctx, e);
    for _ in 0..4 {
        e.grossir(1.0);
        ed.changer_encre(&ctx, e);
    }
    assert_eq!((ed.marks[0].encre.couleur, ed.marks[1].encre.couleur), (0, 3));
    assert!(ed.marks[1].encre.k > 1.5);
    assert_eq!(ed.annuler.len(), 1, "un seul retour en arrière");
    e.grossir(100.0);
    assert!(e.k <= 4.0);
}

/// Q10 : le texte corrigé est une nouvelle entrée, l'original reste.
#[test]
fn q10_corriger_avant_de_coller() {
    let (ctx, mut a, _) = app("q10");
    let id = copie(&mut a, "Rendez-vous lundi à 10 h");
    choisir(&mut a, id);
    image(&ctx, &mut a, touche(Key::F2, Modifiers::NONE));
    assert!(a.detail && a.corrige.is_some());
    image(&ctx, &mut a, vec![]);
    a.corrige.as_mut().unwrap().1 = "Rendez-vous mardi à 10 h".into();
    ecrits(&a);
    image(&ctx, &mut a, touche(Key::Enter, Modifiers::COMMAND));
    assert!(a.corrige.is_none() && a.out.coller);
    assert_eq!(texte_ecrit(&ecrits(&a)[0]), "Rendez-vous mardi à 10 h");
    let st = a.store.as_ref().unwrap();
    assert_eq!((st.entries.len(), st.get(id).unwrap().text.as_str()), (2, "Rendez-vous lundi à 10 h"));
    // Échap : rien de changé
    a.out.coller = false;
    a.run_command("corriger");
    image(&ctx, &mut a, vec![]);
    image(&ctx, &mut a, touche(Key::Escape, Modifiers::NONE));
    assert!(a.corrige.is_none() && !a.out.coller);
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 2);
}
