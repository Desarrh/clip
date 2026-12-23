//! Mesures, lancées à la main : `cargo test --release mesure_ -- --ignored --nocapture --test-threads 1`.
//! Données inventées, mêmes essais que l'audit du 22/12/2026.

use super::*;
use egui::{Event, Key, Modifiers, pos2};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::Receiver;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn med(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Médiane de `n` passages.
fn fois(n: usize, mut f: impl FnMut()) -> f64 {
    med((0..n)
        .map(|_| {
            let t = Instant::now();
            f();
            ms(t)
        })
        .collect())
}

fn app(nom: &str) -> (egui::Context, App, Receiver<Job>) {
    app_dans(store::tests::tmp(nom))
}

fn app_dans(dir: PathBuf) -> (egui::Context, App, Receiver<Job>) {
    let ctx = egui::Context::default();
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    let tx = Mutex::new(tx);
    let a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, dir, Arc::new(move |j| drop(tx.lock().unwrap().send(j))));
    (ctx, a, rx)
}

fn image(ctx: &egui::Context, a: &mut App, events: Vec<Event>) {
    let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1120.0, 720.0))), events, ..Default::default() };
    ctx.run_ui(raw, |ui| a.frame(ui)).textures_delta.clear();
}

fn txt(s: &str, h: u64, t: i64) -> Entry {
    Entry { text: s.into(), hash: h, t, created: t, size: s.len() as u64, ..Default::default() }
}

fn copie(a: &mut App, data: Data) {
    a.on_copied(copied(data))
}

fn copied(data: Data) -> clip::Copied {
    let empreinte = if let Data::Image { rgba, w, h } = &data { store::hash_image(rgba, *w, *h) } else { 0 }; // faite par la veille
    clip::Copied { data, src: "essai.exe".into(), title: String::new(), empreinte }
}

fn pixels(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let k = ((x / 9 * 31) ^ (y / 14 * 17)) as u8;
            v.extend([k, k.wrapping_add((x / 40) as u8), (y / 7) as u8, 255]);
        }
    }
    v
}

fn rien<T>(_: T) {}

/// Mémoire privée du processus, en Mo.
fn prive() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = size_of_val(&c) as u32;
        GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), c.cb);
        c.PrivateUsage as f64 / 1048576.0
    }
}

/// Six mois à 150 copies par jour.
fn gros_journal(d: &std::path::Path, n: usize) {
    let mots = ["reunion", "budget", "rapport", "demain", "projet", "facture", "avec", "pour", "client", "version", "lundi", "photo", "merci", "adresse", "vacances", "erreur"];
    let mut g = 12345u64;
    let mut s = Store::open(d).unwrap();
    for i in 0..n {
        let x: Vec<&str> = (0..5 + (i * 7) % 60)
            .map(|_| {
                g = g.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                mots[(g >> 40) as usize % mots.len()]
            })
            .collect();
        s.add(txt(&x.join(" "), i as u64 + 1, now() - 60 - ((n - i) as i64) * (182 * 86400 / n as i64)));
    }
}

#[test]
#[ignore]
fn mesure_historique_long() {
    let d = store::tests::tmp("m01");
    gros_journal(&d, 27_000);
    eprintln!("\nO10 27 000 entrées ({:.1} Mo) : ouverture {:.0} ms", d.join("journal.bin").metadata().unwrap().len() as f64 / 1048576.0, fois(5, || drop(Store::open(&d).unwrap())));
    EN_VRAI.store(true, Relaxed);
    let t = Instant::now();
    let (ctx, mut a, _rx) = app_dans(d);
    let prete = ms(t);
    a.attendre_base();
    eprintln!("O10 appli prête à répondre {prete:.0} ms, historique lu {:.0} ms", ms(t));
    EN_VRAI.store(false, Relaxed);
    (0..3).for_each(|_| image(&ctx, &mut a, vec![]));
    let (mut premiere, mut suivante, mut rapide_) = (vec![], vec![], vec![]);
    for i in 0..7 {
        copie(&mut a, Data::Text(format!("nouvelle copie {i}")));
        premiere.push(fois(1, || image(&ctx, &mut a, vec![])));
        suivante.push(fois(1, || image(&ctx, &mut a, vec![])));
        let c2 = egui::Context::default();
        copie(&mut a, Data::Text(format!("encore {i}")));
        rapide_.push(fois(1, || {
            a.ouvrir_rapide(&c2);
            for _ in 0..2 {
                let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), rapide::TAILLE)), ..Default::default() };
                c2.run_ui(raw, |ui| a.frame_rapide(ui)).textures_delta.clear();
            }
        }));
        a.rapide = None;
    }
    eprintln!("O1 après une copie : 1re image {:.1} ms, suivante {:.1} ms ; fenêtre rapide {:.0} ms", med(premiere), med(suivante), med(rapide_));
    let mut lettre = |q: &str| {
        a.query = q.into();
        let t = fois(1, || image(&ctx, &mut a, vec![]));
        (t, a.results.len())
    };
    eprintln!("O8 1re lettre {:.0} ms", lettre("r").0);
    for mot in ["reunion", "reunion budget", "zzqx"] {
        let v: Vec<f64> = (0..5).flat_map(|_| (1..=mot.len()).map(|n| lettre(&mot[..n]).0).collect::<Vec<_>>()).collect();
        eprintln!("O8 « {mot} » : {:.1} ms par lettre (médiane), pire {:.1} ms, {} résultats", med(v.clone()), v.iter().copied().fold(0.0, f64::max), lettre(mot).1);
    }
}

/// Le meilleur de `n` : ce que coûte le travail, quand le PC est occupé ailleurs.
fn mieux(n: usize, mut f: impl FnMut()) -> f64 {
    (0..n).map(|_| fois(1, &mut f)).fold(f64::MAX, f64::min)
}

/// O8 : où passe le temps d'une lettre tapée (chercher, puis préparer la liste, puis dessiner).
#[test]
#[ignore]
fn mesure_recherche() {
    let d = store::tests::tmp("m09");
    gros_journal(&d, 27_000);
    let (ctx, mut a, _rx) = app_dans(d);
    (0..3).for_each(|_| image(&ctx, &mut a, vec![]));
    a.query = "x".into();
    eprintln!("\nO8 toute 1re lettre : {:.1} ms", fois(1, || image(&ctx, &mut a, vec![])));
    for q in ["r", "reunion", "reunion budget", "z", "zzqx", "reuniom", "zorglub"] {
        a.query = q.into();
        a.refresh();
        let chercher = mieux(15, || drop(a.index.chercher(&a.store.as_ref().unwrap().entries, q)));
        let liste = mieux(15, || {
            a.results_key.2 = u64::MAX;
            a.refresh();
        });
        let tout = mieux(15, || {
            a.results_key.2 = u64::MAX;
            image(&ctx, &mut a, vec![]);
        });
        let rien = mieux(15, || image(&ctx, &mut a, vec![]));
        eprintln!("O8 « {q} » : chercher {chercher:.1} ms, avec la liste {liste:.1}, avec l'image {tout:.1} (image seule {rien:.1}), {} résultats", a.results.len());
    }
}

#[test]
#[ignore]
fn mesure_suppressions_anciennes() {
    for morts in [0usize, 8_000] {
        let d = store::tests::tmp(&format!("m02-{morts}"));
        {
            let mut s = Store::open(&d).unwrap();
            (0..9_000 + morts).for_each(|i| rien(s.add(txt(&format!("entrée {i}"), i as u64 + 1, now()))));
            let ids: Vec<u64> = s.entries.iter().take(morts).map(|e| e.id).collect();
            ids.into_iter().for_each(|i| s.delete(i));
        }
        eprintln!("\nO14 9 000 entrées, {morts} supprimées : ouverture {:.0} ms", fois(7, || drop(Store::open(&d).unwrap())));
    }
}

#[test]
#[ignore]
fn mesure_grandes_images() {
    let (ctx, mut a, _rx) = app("m03");
    for (w, h) in [(1920u32, 1080u32), (3840, 2160), (7680, 2160)] {
        let px = pixels(w, h);
        let id = a.store.as_mut().unwrap().new_id();
        store::ImageReader::new(&a.dir).unwrap().save(id, &px, w, h).unwrap();
        a.store.as_mut().unwrap().add(Entry { id, kind: Kind::Image, w, h, hash: w as u64, t: now(), created: now(), ..Default::default() });
        let coller = fois(3, || a.coller(&[id]));
        let glisser = fois(1, || drop(a.gather(&[id]).unwrap()));
        a.on_job(Job::Shot(Some(Shot { rgba: px.clone(), w, h })));
        image(&ctx, &mut a, vec![]);
        a.editor.as_mut().unwrap().marks.push(crate::annotate::Mark { tool: crate::annotate::Tool::Rect, a: pos2(100.0, 100.0), b: pos2(600.0, 400.0), texte: String::new(), encre: Default::default() });
        EN_VRAI.store(true, Relaxed);
        let entree = fois(1, || image(&ctx, &mut a, vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]));
        EN_VRAI.store(false, Relaxed);
        let t = Instant::now();
        a.recevoir_capture();
        let rendue = ms(t);
        let c = copied(Data::Image { rgba: px, w, h });
        let t = Instant::now();
        a.on_copied(c);
        eprintln!("\nO5 {w} × {h}, sur le fil de l'interface : coller {coller:.0} ms, glisser {glisser:.0} ms, Entrée dans l'éditeur {entree:.0} ms (puis {rendue:.0} ms en fond), image copiée {:.0} ms", ms(t));
    }
}

#[test]
#[ignore]
fn mesure_vignettes() {
    let (ctx, mut a, _rx) = app("m04");
    let mut rendu = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
    let mut buf = vec![[0u8; 4]; 1120 * 720];
    let mut une = |a: &mut App| {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1120.0, 720.0))), ..Default::default() };
        let mut o = ctx.run_ui(raw, |ui| a.frame(ui));
        let p = ctx.tessellate(o.shapes, 1.0);
        rendu.render(&mut BufferMutRef::new(&mut buf, 1120, 720), &p, &o.textures_delta, 1.0);
        o.textures_delta.clear();
    };
    (0..3).for_each(|_| une(&mut a));
    let m0 = prive();
    let px = pixels(360, 203);
    for i in 0..600u64 {
        a.on_job(Job::Thumb(10_000 + i, px.clone(), 360, 203));
        if i % 20 == 0 {
            une(&mut a);
        }
    }
    (0..3).for_each(|_| une(&mut a));
    let vues = prive() - m0;
    fermer(&mut a);
    (0..3).for_each(|_| une(&mut a));
    eprintln!("\nO6 600 vignettes vues : +{vues:.0} Mo ; fenêtre fermée : +{:.0} Mo", prive() - m0);
}

fn fermer(a: &mut App) {
    a.oublier_supprimees();
    a.cachee();
}

#[test]
#[ignore]
fn mesure_texte_recopie() {
    let d = store::tests::tmp("m05");
    let long = "ligne de journal numero 12345\n".repeat(33_000);
    let mut s = Store::open(&d).unwrap();
    let t = Instant::now();
    (0..200).for_each(|i| rien(s.add(txt(&long, 7, now() + i))));
    let une = ms(t) / 200.0;
    drop(s);
    let mo = d.join("journal.bin").metadata().unwrap().len() as f64 / 1048576.0;
    eprintln!("\nO7 texte de 0,94 Mo recopié 200 fois : {une:.1} ms par copie, journal {mo:.1} Mo, ouverture {:.0} ms", fois(1, || drop(Store::open(&d).unwrap())));
}

#[test]
#[ignore]
fn mesure_cartes() {
    let json = format!("{{\"valeurs\":[{}]}}", (0..1800).map(|i| i.to_string()).collect::<Vec<_>>().join(","));
    let (ctx, mut a, _rx) = app("m06");
    (0..12u64).for_each(|i| rien(a.store.as_mut().unwrap().add(txt(&json, i + 1, now()))));
    (0..3).for_each(|_| image(&ctx, &mut a, vec![]));
    eprintln!("\nO11 12 cartes JSON de 8 Ko : {:.2} ms par image", fois(30, || image(&ctx, &mut a, vec![])));
    let (ctx, mut a, _rx) = app("m06b");
    (20..3020u64).for_each(|i| rien(a.store.as_mut().unwrap().add(txt(&format!("ligne {i}"), i, now()))));
    (0..3).for_each(|_| image(&ctx, &mut a, vec![]));
    eprintln!("O13 jour de 3 000 entrées : {:.2} ms par image", fois(60, || image(&ctx, &mut a, vec![])));
}

#[test]
#[ignore]
fn mesure_fermer_un_tableau() {
    let mut v = vec![];
    for i in 0..4 {
        let (ctx, mut a, _rx) = app(&format!("m07-{i}"));
        a.ouvrir_planche();
        image(&ctx, &mut a, vec![]);
        let im = egui::ColorImage::from_rgba_unmultiplied([3840, 2160], &pixels(3840, 2160));
        image(&ctx, &mut a, vec![Event::PasteImage(Arc::new(im))]);
        v.push(fois(1, || a.fermer_planche()));
        a.fin();
    }
    eprintln!("\nO2 image 4K collée, puis retour à l'historique : {:.0} ms (de {:.0} à {:.0})", med(v.clone()), v.iter().copied().fold(f64::MAX, f64::min), v.iter().copied().fold(0.0, f64::max));
}

#[test]
#[ignore]
fn mesure_lecture_du_texte() {
    for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
        let base = crate::rendu::sur_image(vec![255; (w * h * 4) as usize], w, h, |p| {
            for i in 0..h / 40 {
                p.text(pos2(40.0, i as f32 * 40.0), egui::Align2::LEFT_TOP, format!("Bonjour, voici le compte rendu de la réunion de ce matin. {i}"), egui::FontId::proportional(20.0), Color32::BLACK);
            }
        });
        let _ = crate::ocr::recognize(&base, w, h);
        eprintln!("\nO9 lecture {w} × {h} : {:.0} ms", fois(3, || drop(crate::ocr::recognize(&base, w, h))));
    }
}

#[test]
#[ignore]
fn mesure_une_copie() {
    let (_c, mut a, rx) = app("m11");
    let mut i = 0;
    let texte = fois(60, || {
        i += 1;
        copie(&mut a, Data::Text(format!("copie {i}")))
    });
    let mut v = vec![];
    for i in 0..7u32 {
        let px = pixels(1920, 1080 + i);
        let t = Instant::now();
        copie(&mut a, Data::Image { rgba: px, w: 1920, h: 1080 + i });
        while !matches!(rx.recv_timeout(Duration::from_secs(30)), Ok(Job::Saved(..)) | Err(_)) {}
        v.push(ms(t));
    }
    eprintln!("\nO4 copie d'un texte : {texte:.2} ms ; O3 image 1080p copiée → sur le disque : {:.0} ms (pire {:.0})", med(v.clone()), v.iter().copied().fold(0.0, f64::max));
}
