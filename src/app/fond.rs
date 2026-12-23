//! Fils de fond : les images sont écrites sur le disque en priorité normale, leur texte est lu
//! ensuite en priorité basse, les miniatures sont chargées à la demande.

use super::{Job, Wake};
use crate::store::ImageReader;
use socle::tr;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub(super) type Pixels = Arc<(Vec<u8>, u32, u32)>;

/// Images pas encore écrites : quitter attend qu'il n'y en ait plus.
#[derive(Default)]
struct Reste(Mutex<usize>, Condvar);

impl Reste {
    fn ajouter(&self, n: isize) {
        let mut r = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *r = r.saturating_add_signed(n);
        self.1.notify_all();
    }
}

pub(super) struct Fonds {
    images: Sender<(u64, Pixels, bool)>,
    lecture: Sender<(u64, Option<Pixels>)>,
    vignettes: Sender<u64>,
    reste: Arc<Reste>,
}

impl Fonds {
    pub fn lancer(dir: &Path, wake: Wake) -> Self {
        let reste = Arc::new(Reste::default());
        let lecture = lecteur(dir, wake.clone());
        Fonds { images: ecrivain(dir, wake.clone(), lecture.clone(), reste.clone()), lecture, vignettes: vignettes(dir, wake), reste }
    }

    /// Écrit l'image (PNG chiffré) et sa miniature, puis lit son texte si `lire`.
    pub fn enregistrer(&self, id: u64, px: Pixels, lire: bool) {
        self.reste.ajouter(1);
        if self.images.send((id, px, lire)).is_err() {
            self.reste.ajouter(-1);
        }
    }

    /// Texte d'une image déjà sur le disque.
    pub fn lire(&self, id: u64) {
        let _ = self.lecture.send((id, None));
    }

    pub fn vignette(&self, id: u64) {
        let _ = self.vignettes.send(id);
    }

    /// Travail lancé à part, que quitter attend aussi.
    pub fn lancer_travail(&self, travail: impl FnOnce() + Send + 'static) {
        self.reste.ajouter(1);
        let reste = self.reste.clone();
        std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(travail));
            reste.ajouter(-1);
        });
    }

    /// Avant de quitter : les images reçues sont toutes sur le disque (faux après `max`).
    pub fn attendre(&self, max: Duration) -> bool {
        let r = self.reste.0.lock().unwrap_or_else(|e| e.into_inner());
        self.reste.1.wait_timeout_while(r, max, |n| *n > 0).is_ok_and(|(r, _)| *r == 0)
    }
}

fn ecrivain(dir: &Path, wake: Wake, lecture: Sender<(u64, Option<Pixels>)>, reste: Arc<Reste>) -> Sender<(u64, Pixels, bool)> {
    let (tx, rx) = std::sync::mpsc::channel::<(u64, Pixels, bool)>();
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new().name("images".into()).spawn(move || {
        while let Ok((id, px, lire)) = rx.recv() {
            let r = ImageReader::new(&dir).and_then(|rd| {
                let taille = rd.save(id, &px.0, px.1, px.2)?;
                let _ = rd.thumb_from(id, &px.0, px.1, px.2);
                Ok(taille)
            });
            let ok = r.is_ok();
            wake(match r {
                Ok(taille) => Job::Saved(id, taille),
                Err(e) => Job::Info(tr!("Image non gardée : {e}", e = e), true),
            });
            reste.ajouter(-1);
            if lire && ok {
                let _ = lecture.send((id, Some(px)));
            }
        }
    });
    tx
}

fn lecteur(dir: &Path, wake: Wake) -> Sender<(u64, Option<Pixels>)> {
    let (tx, rx) = std::sync::mpsc::channel::<(u64, Option<Pixels>)>();
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new().name("ocr".into()).spawn(move || {
        crate::low_thread_priority();
        while let Ok((id, px)) = rx.recv() {
            let Some(px) = px.or_else(|| ImageReader::new(&dir).and_then(|r| r.load(id)).ok().map(Arc::new)) else { continue };
            let texte = std::panic::catch_unwind(|| crate::ocr::recognize(&px.0, px.1, px.2)).ok().and_then(|r| r.ok()).unwrap_or_default();
            wake(Job::Ocr(id, texte));
        }
    });
    tx
}

/// Miniatures (360 px, chiffrées sur le disque), pour les cartes visibles.
fn vignettes(dir: &Path, wake: Wake) -> Sender<u64> {
    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    let dir = dir.to_path_buf();
    let _ = std::thread::Builder::new().name("miniatures".into()).spawn(move || {
        while let Ok(id) = rx.recv() {
            if let Ok((rgba, w, h)) = ImageReader::new(&dir).and_then(|r| r.thumb(id)) {
                wake(Job::Thumb(id, rgba, w, h));
            }
        }
    });
    tx
}
