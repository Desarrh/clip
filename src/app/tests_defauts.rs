//! Un essai par défaut corrigé (numéros de l'audit du 22/12/2026) : chacun échouait avant.

use super::*;
use crate::annotate::{Mark, Tool};
use crate::clip::Copied;
use egui::{Key, Modifiers, pos2};
use std::sync::Mutex;

pub(super) type Jobs = Arc<Mutex<Vec<Job>>>;

pub(super) fn app(nom: &str) -> (egui::Context, App, Jobs) {
    app_dans(store::tests::tmp(nom))
}

fn app_dans(dir: PathBuf) -> (egui::Context, App, Jobs) {
    let ctx = egui::Context::default();
    let jobs = Jobs::default();
    let j = jobs.clone();
    let a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, dir, Arc::new(move |x| j.lock().unwrap().push(x)));
    (ctx, a, jobs)
}

pub(super) fn image(ctx: &egui::Context, a: &mut App, events: Vec<egui::Event>) -> egui::PlatformOutput {
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(raw, |ui| a.frame(ui));
    out.textures_delta.clear();
    a.apres_image(&out.platform_output);
    out.platform_output
}

pub(super) fn touche(k: Key, m: Modifiers) -> Vec<egui::Event> {
    vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m }]
}

pub(super) fn copie(a: &mut App, t: &str) -> u64 {
    a.on_copied(Copied { data: Data::Text(t.into()), src: "bloc.exe".into(), title: String::new(), empreinte: 0 });
    a.store.as_ref().unwrap().entries[0].id
}

pub(super) fn copie_image(a: &mut App, w: u32, h: u32, v: u8) -> u64 {
    a.on_copied(Copied { data: Data::Image { rgba: [v, 90, 200, 255].repeat((w * h) as usize), w, h }, src: "bloc.exe".into(), title: String::new(), empreinte: 0 });
    a.store.as_ref().unwrap().entries[0].id
}

/// Fait passer à l'appli ce que les fils de fond ont fini, jusqu'à ce que `fini` soit vrai.
pub(super) fn attendre(a: &mut App, jobs: &Jobs, mut fini: impl FnMut(&mut App) -> bool) {
    let t = Instant::now();
    loop {
        let v = std::mem::take(&mut *jobs.lock().unwrap());
        v.into_iter().for_each(|j| a.on_job(j));
        if fini(a) {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "rien n'arrive");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub(super) fn ecrits(a: &App) -> clip::Ecrit {
    clip::ECRIT.lock().unwrap().remove(&a.hwnd).unwrap_or_default()
}

pub(super) fn texte_ecrit(e: &(u32, Vec<u8>, bool)) -> String {
    let u: Vec<u16> = e.1.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    String::from_utf16_lossy(&u).trim_end_matches('\0').to_string()
}

#[test]
fn d01_entree_prend_le_bon_texte() {
    let (ctx, mut a, _) = app("d01");
    let bon = copie(&mut a, "Ta facture de novembre");
    let hier = now() - 86_400;
    a.store.as_mut().unwrap().update(bon, false, |e| e.t = hier);
    copie(&mut a, "La manufacture ferme à 18 h");
    copie(&mut a, "Fais avec ce qui est là, tu verras demain");
    a.query = "facture".into();
    image(&ctx, &mut a, vec![]);
    assert_eq!(a.results.len(), 2);
    image(&ctx, &mut a, touche(Key::Enter, Modifiers::NONE));
    assert_eq!(texte_ecrit(&ecrits(&a)[0]), "Ta facture de novembre");
}

#[test]
fn d03_passage_choisi_dans_l_apercu() {
    let (ctx, mut a, _) = app("d03");
    copie(&mut a, "alpha beta gamma delta");
    a.detail = true;
    for _ in 0..4 {
        image(&ctx, &mut a, vec![]);
    }
    // sans rien choisir, Ctrl+C copie l'entrée
    image(&ctx, &mut a, vec![egui::Event::Copy]);
    assert_eq!(texte_ecrit(&ecrits(&a)[0]), "alpha beta gamma delta");
    a.out.hide = false;
    a.detail = true;
    // on tire la souris sur le début du texte, puis Ctrl+C
    let bouton = |x: f32, y: f32, pressed: bool| egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    image(&ctx, &mut a, vec![egui::Event::PointerMoved(pos2(77.0, 145.0))]);
    image(&ctx, &mut a, vec![bouton(77.0, 145.0, true)]);
    image(&ctx, &mut a, vec![egui::Event::PointerMoved(pos2(120.0, 145.0))]);
    image(&ctx, &mut a, vec![bouton(120.0, 145.0, false)]);
    image(&ctx, &mut a, vec![egui::Event::Copy]);
    let v = ecrits(&a);
    let t = texte_ecrit(&v[0]);
    assert!(!t.is_empty() && t.len() < 22 && "alpha beta gamma delta".contains(&t), "passage : {t:?}");
}

#[test]
fn d05_vignette_demandee_trop_tot() {
    let (ctx, mut a, jobs) = app("d05");
    let id = copie_image(&mut a, 1920, 1080, 40);
    image(&ctx, &mut a, vec![]); // la carte la demande avant que le fichier existe
    assert!(a.thumbs.contains_key(&id));
    let t = Instant::now();
    let c = ctx.clone();
    attendre(&mut a, &jobs, |a| {
        image(&c, a, vec![]);
        a.thumbs.get(&id).is_some_and(|t| t.is_some())
    });
    eprintln!("D5 : vignette 1080p après {} ms", t.elapsed().as_millis());
}

#[test]
fn d09_image_ecrite_avant_de_quitter_et_reparee() {
    let (_ctx, mut a, _) = app("d09");
    let id = copie_image(&mut a, 2560, 1440, 7);
    a.fin();
    let dir = a.dir.clone();
    assert!(a.store.as_ref().unwrap().a_image(id), "quitter attend l'écriture");
    drop(a);
    // l'entrée relue sait sa taille même si personne n'a eu le temps de la noter
    let (_ctx, mut a, jobs) = app_dans(dir.clone());
    assert!(a.store.as_ref().unwrap().get(id).unwrap().size > 0);
    // fichier perdu : recopier la même image la répare
    std::fs::remove_file(dir.join("img").join(format!("{id}.bin"))).unwrap();
    assert_eq!(copie_image(&mut a, 2560, 1440, 7), id);
    attendre(&mut a, &jobs, |a| a.store.as_ref().unwrap().a_image(id));
}

#[test]
fn d10_secret_lu_sur_une_image() {
    let (_ctx, mut a, _) = app("d10");
    let id = copie_image(&mut a, 64, 48, 3);
    a.on_job(Job::Ocr(id, "Tableau de bord\nsk_live_51HabcdefghIJKL".into()));
    a.query = "live".into();
    a.refresh();
    assert!(a.results.is_empty());
    a.fin();
    assert!(!crate::cli_search(&a.dir, "sk_live", 20).contains("sk_live"));
    assert!(!crate::cli_search(&a.dir, "", 20).contains("sk_live"));
    // l'image, elle, reste visible et se colle normalement
    assert!(!a.masque(&[id]));
}

#[test]
fn d12_png_en_clair_effaces() {
    let (_ctx, mut a, jobs) = app("d12");
    let ids = [copie_image(&mut a, 64, 48, 1), copie_image(&mut a, 64, 48, 2)];
    attendre(&mut a, &jobs, |a| ids.iter().all(|i| a.store.as_ref().unwrap().a_image(*i)));
    let glisser = a.dir.join("glisser");
    let combien = || std::fs::read_dir(&glisser).map_or(0, |d| d.count());
    a.gather(&ids).unwrap();
    assert_eq!(combien(), 2);
    a.supprimer(&ids[..1]);
    a.oublier_supprimees();
    assert_eq!(combien(), 1, "partie avec son image");
    a.vider_exports(Duration::from_secs(600));
    assert_eq!(combien(), 1, "encore fraîche");
    a.exports = Some(clip::seq());
    a.vider_exports(Duration::ZERO);
    assert_eq!(combien(), 1, "encore dans le presse-papiers");
    a.exports = None;
    a.fin();
    assert_eq!(combien(), 0);
}

#[test]
fn d14_echec_dit_meme_fenetre_cachee() {
    let (ctx, mut a, jobs) = app("d14");
    let bloque = a.dir.join("fichier");
    std::fs::write(&bloque, b"x").unwrap();
    a.s.dossier_captures = Some(bloque.join("sous").to_string_lossy().into_owned());
    a.on_job(Job::Shot(Some(Shot { rgba: vec![200; 64 * 48 * 4], w: 64, h: 48 })));
    image(&ctx, &mut a, vec![]);
    image(&ctx, &mut a, touche(Key::S, Modifiers::COMMAND));
    assert!(a.out.hide);
    a.visible = false;
    attendre(&mut a, &jobs, |a| !a.bulles.is_empty());
    assert!(a.store.as_ref().unwrap().entries[0].path.is_empty(), "pas de chemin vers un fichier qui n'existe pas");
    // réussie : le chemin est noté
    a.visible = true;
    a.s.dossier_captures = Some(a.dir.join("captures").to_string_lossy().into_owned());
    a.on_job(Job::Shot(Some(Shot { rgba: vec![90; 64 * 48 * 4], w: 64, h: 48 })));
    image(&ctx, &mut a, vec![]);
    image(&ctx, &mut a, touche(Key::S, Modifiers::COMMAND));
    attendre(&mut a, &jobs, |a| std::path::Path::new(&a.store.as_ref().unwrap().entries[0].path).is_file());
}

#[test]
fn d15_historique_illisible() {
    let (_ctx, mut a, _) = app("d15");
    copie(&mut a, "à garder");
    a.fin();
    let dir = a.dir.clone();
    drop(a);
    let cle = std::fs::read(dir.join("cle.bin")).unwrap();
    std::fs::remove_file(dir.join("cle.bin")).unwrap();
    let (ctx, mut a, _) = app_dans(dir.clone());
    assert!(a.store.is_none() && a.panne.is_some());
    image(&ctx, &mut a, vec![]); // la page le dit au lieu d'être vide
    // la clé revient : « Réessayer » suffit
    std::fs::write(dir.join("cle.bin"), cle).unwrap();
    a.ouvrir_base();
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1);
    assert!(a.panne.is_none());
    // ou repartir de zéro, l'ancien gardé à côté
    std::fs::remove_file(dir.join("cle.bin")).unwrap();
    a.store = None;
    a.repartir_de_zero();
    copie(&mut a, "nouveau");
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1);
    let ancien = std::fs::read_dir(&dir).unwrap().flatten().find(|d| d.file_name().to_string_lossy().starts_with("ancien-")).unwrap();
    assert!(ancien.path().join("journal.bin").is_file());
}

#[test]
fn d16_page_sur_la_navigation_privee() {
    let (_ctx, mut a, _) = app("d16");
    let mut copie = |titre: &str, t: &str| a.on_copied(Copied { data: Data::Text(t.into()), src: "chrome.exe".into(), title: titre.into(), empreinte: 0 });
    copie("Le mode incognito expliqué - Google Chrome", "gardé");
    copie("Accueil - Google Chrome (Incognito)", "ignoré");
    let v: Vec<_> = a.store.as_ref().unwrap().entries.iter().map(|e| e.text.clone()).collect();
    assert_eq!(v, ["gardé"]);
}

#[test]
fn d17_d22_tableaux() {
    let (ctx, mut a, _) = app("d17");
    let mag = crate::tableau::Magasin::ouvrir(&a.dir).unwrap();
    let ids: Vec<u64> = (0..5).map(|i| mag.creer(format!("T{i}")).unwrap().id).collect();
    let index = a.dir.join("tableaux").join("index.bin");
    std::fs::write(&index, b"abime").unwrap();
    let mut noms: Vec<String> = mag.fiches().into_iter().map(|f| f.nom).collect();
    noms.sort();
    assert_eq!(noms, ["T0", "T1", "T2", "T3", "T4"]);
    // un tableau oublié par une liste refaite à neuf revient aussi
    std::fs::remove_file(&index).unwrap();
    assert_eq!(mag.fiches().len(), 5);
    // D22 : supprimé pour de bon, sans copie
    a.ouvrir_planche();
    for _ in 0..3 {
        image(&ctx, &mut a, vec![]);
    }
    a.fermer_planche();
    mag.supprimer(ids[0]).unwrap();
    std::fs::write(a.dir.join("tableaux").join("0.bin"), b"reste").unwrap();
    let mag = crate::tableau::Magasin::ouvrir(&a.dir).unwrap();
    assert!(!a.dir.join("tableaux").join("0.bin").exists());
    assert_eq!(mag.fiches().len(), 4);
}

#[test]
fn d18_export_a_la_taille_de_l_image() {
    use crate::tableau::{Contenu, Item, Tableau};
    let mut t = Tableau::nouveau("x".into());
    t.items.push(Item { id: 1, x: 0.0, y: 0.0, w: 480.0, h: 270.0, c: Contenu::Image { img: 9, w: 1920, h: 1080 } });
    let px: Vec<u8> = (0..1920 * 1080).flat_map(|i| if (i % 1920) / 4 % 2 == 0 { [0, 0, 0, 255] } else { [255, 255, 255, 255] }).collect();
    let (r, w, h) = crate::tableau::exporter(&t, &std::collections::HashMap::from([(9, (px, 1920, 1080))]), Color32::WHITE).unwrap();
    assert!(w >= 1920 && h >= 1080, "{w} × {h}");
    // les rayures de 4 pixels sont encore là
    let y = (h / 2 * w) as usize;
    let ligne: Vec<u8> = (w as usize / 2..w as usize / 2 + 64).map(|x| r[(y + x) * 4]).collect();
    assert!(ligne.iter().any(|v| *v < 60) && ligne.iter().any(|v| *v > 200), "{ligne:?}");
}

#[test]
fn d19_reglages_changes_a_la_main() {
    let (_ctx, mut a, _) = app("d19");
    a.saver.touch();
    a.ecrire_reglages();
    let p = socle::settings::path(nom_reglages());
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    v["jours_texte"] = 30.into();
    v["apps_exclues"] = serde_json::json!(["jeu.exe"]);
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    a.run_command("fermer_copie"); // un clic dans Clip, puis l'enregistrement
    a.save_settings();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!((v["jours_texte"].as_i64(), v["fermer_apres_copie"].as_bool()), (Some(30), Some(true)));
    a.on_copied(Copied { data: Data::Text("x".into()), src: "jeu.exe".into(), title: String::new(), empreinte: 0 });
    assert!(a.store.as_ref().unwrap().entries.is_empty(), "appli exclue prise en compte sans relancer");
    // fichier coupé en deux : rien n'est perdu, ni dans Clip ni sur le disque
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&p, b"{\"jours_texte\": 3").unwrap();
    a.relire_reglages();
    assert_eq!(a.s.jours_texte, 30);
    a.saver.touch();
    a.ecrire_reglages();
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    assert_eq!(v["jours_texte"].as_i64(), Some(30));
}

#[test]
fn d20_echap_garde_la_capture() {
    let (ctx, mut a, _) = app("d20");
    let capture = |a: &mut App, v: u8| {
        a.on_job(Job::Shot(Some(Shot { rgba: vec![v; 64 * 48 * 4], w: 64, h: 48 })));
        image(&ctx, a, vec![]);
        a.editor.as_mut().unwrap().marks.push(Mark { tool: Tool::Rect, a: pos2(5.0, 5.0), b: pos2(40.0, 30.0), texte: String::new(), encre: Default::default() });
    };
    capture(&mut a, 10);
    image(&ctx, &mut a, touche(Key::Escape, Modifiers::NONE));
    assert!(a.editor.is_none() && ecrits(&a).is_empty(), "gardée, pas copiée");
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1);
    capture(&mut a, 20);
    image(&ctx, &mut a, touche(Key::Escape, Modifiers::SHIFT));
    assert!(a.editor.is_none());
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1, "jetée");
}

#[test]
fn d21_secret_masque_pas_glisse() {
    let (_ctx, mut a, _) = app("d21");
    let id = copie(&mut a, "kP9#vL2$xQ7!mZ");
    a.start_drag(&[id]);
    assert!(a.out.drag.is_none());
    a.revealed.insert(id);
    a.start_drag(&[id]);
    assert!(a.out.drag.is_some());
}

#[test]
fn d23_retention_sans_relancer() {
    let (_ctx, mut a, _) = app("d23");
    let id = copie(&mut a, "vieux");
    a.store.as_mut().unwrap().update(id, false, |e| e.t = now() - 86_400 * 200);
    copie(&mut a, "récent");
    a.entretenir();
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 2, "déjà faite aujourd'hui");
    a.retenu = a.retenu.and_then(|d| d.pred_opt());
    a.entretenir();
    assert_eq!(a.store.as_ref().unwrap().entries.len(), 1);
}

#[test]
fn d26_texte_coupe_annonce() {
    let (_ctx, mut a, _) = app("d26");
    a.visible = false;
    copie(&mut a, &"é".repeat(800_000));
    assert_eq!(a.store.as_ref().unwrap().entries[0].text.len(), store::MAX_TEXT);
    assert_eq!(a.bulles.len(), 1);
}

#[test]
fn d27_fenetre_rapide_au_theme_du_moment() {
    let (ctx, mut a, _) = app("d27");
    a.hab.set_mode_theme(&ctx, ModeTheme::Sombre);
    image(&ctx, &mut a, vec![]);
    let sombre = a.opaque.surface;
    a.hab.set_mode_theme(&ctx, ModeTheme::Clair); // fenêtre principale cachée : aucune image
    a.ouvrir_rapide(&egui::Context::default());
    assert_ne!(a.opaque.surface, sombre);
}

#[test]
fn d32_pages_dans_la_fenetre_rapide() {
    let (_ctx, mut a, _) = app("d32");
    for i in 0..30 {
        copie(&mut a, &format!("note {i}"));
    }
    let ctx = egui::Context::default();
    a.ouvrir_rapide(&ctx);
    let mut image = |events: Vec<egui::Event>| {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), rapide::TAILLE)), events, ..Default::default() };
        ctx.run_ui(raw, |ui| a.frame_rapide(ui)).textures_delta.clear();
        a.rapide.as_ref().unwrap().sel
    };
    image(vec![]);
    assert_eq!(image(touche(Key::PageDown, Modifiers::NONE)), 8);
    assert_eq!(image(touche(Key::PageUp, Modifiers::NONE)), 0);
}

/// D2 : ce qu'une version précédente avait masqué à tort redevient visible, une seule fois.
#[test]
fn d02_historique_existant_revu() {
    let dir = store::tests::tmp("d02");
    {
        let mut s = Store::open(&dir).unwrap();
        for (i, (t, secret)) in [("Firefox/138.0.1", true), ("mot de passe : kiwi-42", false), ("bonjour", false)].into_iter().enumerate() {
            s.add(Entry { text: t.into(), secret, hash: i as u64 + 1, t: now(), ..Default::default() });
        }
    }
    let (_ctx, a, _) = app_dans(dir.clone());
    let secrets = |a: &App| a.store.as_ref().unwrap().entries.iter().filter(|e| e.secret).map(|e| e.text.clone()).collect::<Vec<_>>();
    assert_eq!(secrets(&a), ["mot de passe : kiwi-42"]);
    drop(a);
    assert_eq!(secrets(&app_dans(dir).1), ["mot de passe : kiwi-42"]);
}

/// L'historique écrit par cette version se lit avec la précédente (`CLIP_ANCIEN` : son exe).
/// `--chercher` lit et quitte : ni fenêtre, ni presse-papiers.
#[test]
#[ignore]
fn compat_version_precedente() {
    let Some(ancien) = std::env::var_os("CLIP_ANCIEN") else { return };
    let (_c, mut a, jobs) = app("compat");
    let ids: Vec<u64> = (0..30).map(|i| copie(&mut a, &format!("noisette numéro {i}"))).collect();
    let img = copie_image(&mut a, 60, 40, 7);
    attendre(&mut a, &jobs, |a| a.store.as_ref().unwrap().a_image(img));
    copie(&mut a, "ghp_abcdefghijklmnopqrstuvwxyz0123456789 noisette");
    let st = a.store.as_mut().unwrap();
    st.update(ids[3], false, |e| e.pinned = true);
    st.update(img, false, |e| (e.text, e.ocr_done) = ("noisette lue dans l'image".into(), true));
    st.delete(ids[4]);
    // un long texte recopié : remontée écrite sans lui (O7)
    let long = "noisette et grand texte recopié ".repeat(400);
    for i in 0..3 {
        st.add(Entry { text: long.clone(), hash: 77, t: now() + i, created: now(), size: long.len() as u64, ..Default::default() });
    }
    st.noter_remontees();
    st.reclasser(|e| e.text.ends_with(" 5") || secrets::is_secret(&e.text));
    let lire = |dir: &std::path::Path| {
        let bac = dir.join("bac");
        let o = crate::sans_console(&ancien).args(["--chercher", "noisette", "--max", "100"]).env("MEMOIRE_DIR", dir).env("APPDATA", &bac).env("LOCALAPPDATA", &bac).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        v["resultats"].as_array().unwrap().len()
    };
    // 30 textes, moins un supprimé et un masqué, plus l'image et le long texte ; la clé reste cachée
    assert_eq!(lire(&a.dir), 30);
    a.store.as_mut().unwrap().compact().unwrap();
    assert_eq!(lire(&a.dir), 30, "après compactage");
}
