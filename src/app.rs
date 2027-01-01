//! Interface : fenêtre d'historique (fil du jour en cartes, recherche floue, aperçu en grand,
//! épingles) et éditeur de capture. Le dessin du fil est dans `app/fil.rs`.

mod editeur;
mod fil;
mod fond;
mod planche;
pub mod rapide;
mod snip;

use crate::capture::Shot;
use crate::cartes::{self, Genre};
use chrono::NaiveDate;
use crate::clip::{self, Data};
use crate::store::{self, Entry, Kind, Store};
use crate::{recherche, secrets, transform};
use egui::{Color32, Rect, Vec2, vec2};
use serde::{Deserialize, Serialize};
use socle::icons::Icon;
use socle::theme::{self, Habillage, ModeTheme, Palette};
use socle::tr;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub raccourci_historique: String,
    pub raccourci_secours: String,
    pub raccourci_capture: String,
    /// fenêtre rapide, ouverte sans prendre le focus
    pub raccourci_rapide: String,
    /// colle l'élément suivant ; réservé seulement pendant qu'une file de collage est ouverte
    pub raccourci_file: String,
    /// exe (« code.exe ») au premier plan desquels le raccourci d'historique est laissé à l'app
    pub laisser_raccourci: Vec<String>,
    /// exe dont les copies ne sont jamais gardées
    pub apps_exclues: Vec<String>,
    pub jours_texte: i64,
    pub jours_images: i64,
    pub limite_mo: u64,
    pub demarrage_windows: bool,
    pub effacer_secrets_30s: bool,
    pub ocr: bool,
    /// ancien choix clair / sombre (avant 0.4.1) : lu une fois, devient `apparence.theme`
    #[serde(skip_serializing)]
    pub sombre: Option<bool>,
    pub dossier_captures: Option<String>,
    /// ancien comportement : la fenêtre se ferme après une copie
    pub fermer_apres_copie: bool,
    /// comme Win+V : la fenêtre se ferme quand on clique ailleurs (faux : elle reste ouverte
    /// jusqu'à Échap ou au raccourci)
    pub fermer_perte_focus: bool,
    /// Entrée et Alt+1…9 collent dans la fenêtre d'avant (faux : copier seulement)
    pub coller_direct: bool,
    /// fenêtres de Clip absentes des partages et enregistrements d'écran
    pub cacher_partages: bool,
    /// « fr », « en », ou vide = langue de Windows
    pub langue: String,
    /// fond (uni par défaut), accent, animations
    pub apparence: socle::theme::Apparence,
    /// place et taille choisies pour la fenêtre, par écran (x, y, largeur, hauteur, agrandie)
    pub places: std::collections::BTreeMap<String, [i32; 5]>,
    /// annotations : couleur et épaisseur choisies en dernier
    pub encre: crate::annotate::Encre,
    /// dernier « raccourci déjà pris » annoncé fenêtre cachée : pas redit à chaque démarrage
    pub avis: String,
    /// mise à jour : vérification automatique, dernière vérification
    pub maj: socle::ui::maj::Reglages,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            raccourci_historique: "Alt+V".into(),
            raccourci_secours: "Ctrl+Maj+V".into(),
            raccourci_capture: "Ctrl+Maj+S".into(),
            raccourci_rapide: "Alt+Maj+V".into(),
            raccourci_file: "Ctrl+Alt+V".into(),
            laisser_raccourci: Vec::new(),
            apps_exclues: Vec::new(),
            jours_texte: 183,
            jours_images: 92,
            limite_mo: 2048,
            demarrage_windows: false,
            effacer_secrets_30s: true,
            ocr: true,
            sombre: None,
            dossier_captures: None,
            fermer_apres_copie: false,
            fermer_perte_focus: false,
            coller_direct: true,
            cacher_partages: true,
            langue: String::new(),
            apparence: Default::default(),
            places: Default::default(),
            encre: Default::default(),
            avis: String::new(),
            maj: Default::default(),
        }
    }
}

/// Écart entre deux entretiens (rétention du jour, fichiers temporaires, écritures refusées).
const ENTRETIEN: Duration = Duration::from_secs(600);

/// Mises à jour : les versions publiées sur GitHub.
pub static UPDATER: socle::update::Updater = socle::update::Updater { repo: "Desarrh/clip", current: env!("CARGO_PKG_VERSION"), asset_suffix: "windows-x64.zip", exe_name: Some("Clip.exe") };

/// Travail de fond terminé (renvoyé par les threads).
pub enum Job {
    Saved(u64, u64),
    Ocr(u64, String),
    Preview(u64, Vec<u8>, u32, u32),
    Thumb(u64, Vec<u8>, u32, u32),
    Shot(Option<Shot>),
    /// l'historique est ouvert (fil de démarrage)
    Base,
    /// une capture terminée est rendue
    Capture,
    /// image de l'historique mise dans le presse-papiers ; vrai : à coller maintenant
    Image(u64, bool, Result<(), String>),
    Info(String, bool),
    /// capture enregistrée en PNG (entrée, fichier), ou la raison de l'échec
    Fichier(u64, Result<PathBuf, String>),
    /// image d'un tableau prête à l'affichage : (tableau, image, pixels, largeur, hauteur)
    TabImage(u64, u64, Vec<u8>, u32, u32),
    /// export d'un tableau : (pixels, copier ?, nom du tableau)
    TabExport(Option<(Vec<u8>, u32, u32)>, bool, String),
    /// QR codes lus dans une image
    Qr(Vec<crate::qr::Trouve>),
}

pub type Wake = Arc<dyn Fn(Job) + Send + Sync>;

/// Ce que la boucle principale doit faire après une image.
#[derive(Default)]
pub struct Out {
    pub hide: bool,
    pub quit: bool,
    pub capture: bool,
    /// délai avant la capture (le temps d'ouvrir un menu)
    pub delai: bool,
    /// le presse-papiers est prêt : coller dans la fenêtre d'avant
    pub coller: bool,
    /// images à épingler à l'écran
    pub epingler: Vec<image::RgbaImage>,
    /// snippet à champs choisi dans la fenêtre rapide : à remplir dans la fenêtre principale
    pub snippet: Option<u64>,
    pub fermer_vignettes: bool,
    /// le réglage « cacher aux partages » a changé : les vignettes le suivent
    pub partages: bool,
    pub resize: Option<Vec2>,
    /// glisser-déposer à lancer : texte et/ou fichiers
    pub drag: Option<(Option<String>, Vec<PathBuf>)>,
    /// fenêtre toujours au premier plan (et plus fermée quand elle perd le focus)
    pub topmost: Option<bool>,
}

/// Nom de l'appli pour cette session (réglages `%APPDATA%\<nom>`, données `%LOCALAPPDATA%\<nom>`,
/// crash, instance unique) : « Clip », ou « Memoire » tant que l'ancienne instance tourne ou que la
/// copie a échoué. Jamais les dossiers de l'utilisateur en mode test (sauf essai de migration
/// `SOCLE_RENOMMAGE=1`, avec `APPDATA`/`LOCALAPPDATA` de bac à sable).
pub static NOM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn nom_reglages() -> &'static str {
    let nom = *NOM.get_or_init(|| resoudre_nom(false));
    // essais : un fichier de réglages par essai, ils tournent en même temps
    #[cfg(test)]
    {
        thread_local!(static ESSAI: &'static str = Box::leak(format!("ClipTest-{:?}", std::thread::current().id()).replace(['(', ')'], "").into_boxed_str()));
        let _ = nom;
        ESSAI.with(|n| *n)
    }
    #[cfg(not(test))]
    nom
}

/// `cli` : commandes sans fenêtre (Bilan, Lanceur) : pas d'attente, l'ancien nom tant qu'une
/// instance « Memoire » tourne (elle tient le journal ouvert).
pub fn resoudre_nom(cli: bool) -> &'static str {
    // `cargo test` : jamais les dossiers de l'utilisateur (les tests enregistrent des réglages)
    #[cfg(test)]
    {
        let bac = std::env::temp_dir().join(format!("clip-essais-{}", std::process::id()));
        // SAFETY : appelé une seule fois, avant que les tests ne lisent ces variables (App::new)
        unsafe {
            std::env::set_var("APPDATA", bac.join("a"));
            std::env::set_var("LOCALAPPDATA", bac.join("l"));
        }
    }
    if cfg!(test) || socle::testmode::enabled() && std::env::var_os("SOCLE_RENOMMAGE").is_none() {
        return "ClipTest";
    }
    if cli && socle::instance::tourne("Memoire") {
        return "Memoire";
    }
    socle::instance::renommage("Memoire", "Clip")
}

fn filters() -> [&'static str; 6] {
    [tr!("Tout"), tr!("Texte"), tr!("Liens"), tr!("Images"), tr!("Fichiers"), tr!("Épinglés")]
}

/// Réglage oui / non dans la liste des commandes : coché s'il est actif.
fn coche(nom: &str, oui: bool) -> String {
    if oui { format!("{nom}  ✓") } else { nom.into() }
}

/// Origine affichée : « Capture » est enregistré tel quel dans l'historique, le reste est un nom d'exe.
fn src_label(src: &str) -> &str {
    match src {
        "" => "?",
        "Capture" => tr!("Capture"),
        s => s,
    }
}

/// Lien web ou adresse : un seul mot qui commence comme une URL.
pub fn is_link(t: &str) -> bool {
    let t = t.trim();
    let l = t.to_ascii_lowercase();
    !t.is_empty() && !t.contains(char::is_whitespace) && (l.starts_with("http://") || l.starts_with("https://") || l.starts_with("www.") || l.starts_with("mailto:") || l.starts_with("ftp://"))
}

pub struct App {
    /// couleurs de l'image en cours (verre translucide sur un fond d'image)
    pub pal: Palette,
    /// mêmes couleurs, opaques : fenêtres flottantes (aperçu, palette, Apparence)
    opaque: Palette,
    pub hab: Habillage,
    hab_vu: Option<(Palette, Color32)>,
    /// jour affiché (`None` = aujourd'hui, suit minuit)
    jour_vu: Option<NaiveDate>,
    /// jours qui ont des entrées (récents d'abord) et leur nombre, avec (génération, aujourd'hui)
    jours: Vec<(NaiveDate, usize)>,
    jours_cle: (u64, NaiveDate),
    /// pour chaque résultat : genre, hauteur de carte, jour, position dans `store.entries`
    infos: Vec<(Genre, f32, NaiveDate, usize)>,
    /// sections (jour, début, fin) dans `results`
    sections: Vec<(NaiveDate, usize, usize)>,
    /// nombre d'entrées par filtre dans la portée affichée (jour ou recherche)
    comptes: [usize; 6],
    /// aperçu en grand de l'entrée choisie
    detail: bool,
    /// tableau blanc ouvert (rien n'est chargé tant qu'on ne l'ouvre pas)
    planche: Option<Box<planche::Planche>>,
    /// liste des snippets ouverte (lue à l'ouverture seulement)
    snip: Option<Box<snip::Snip>>,
    /// QR codes lus, montrés dans une fenêtre
    qr: Option<snip::PanneauQr>,
    /// vue de l'image en grand : (id de l'entrée, zoom (1 = ajusté à la fenêtre), décalage en pixels)
    vue: (u64, f32, egui::Vec2),
    /// mise à jour (bloc des réglages, pastille, bandeau, recherche quotidienne)
    maj: socle::ui::maj::MiseAJour,
    /// Copper : l'appli ne doit pas être fermée (image de capture non enregistrée)
    occupe: Option<socle::copper::Occupe>,
    /// fenêtre « Apparence » ouverte
    apparence: bool,
    /// raccourcis globaux suspendus : un raccourci est en cours de saisie dans les réglages
    suspendu: bool,
    /// scène de test (`MEMOIRE_SCENE`, mode test seulement) déjà appliquée
    scene: bool,
    pub s: Settings,
    saver: socle::settings::Saver,
    pub store: Option<Store>,
    /// pourquoi l'historique n'a pas pu s'ouvrir : rien n'est gardé tant que ça dure
    panne: Option<String>,
    /// « Repartir de zéro » attend sa confirmation
    zero: bool,
    essai_base: Instant,
    /// historique en cours d'ouverture, et copies reçues d'ici là
    base: Option<std::sync::mpsc::Receiver<Result<Store, String>>>,
    arrivees: Vec<clip::Copied>,
    compteurs: store::Compteurs,
    /// ouvrier du dernier tableau fermé, s'il finit encore d'écrire
    ouvrier: Option<std::thread::JoinHandle<()>>,
    /// captures terminées dont l'image finale est en train d'être rendue
    rendus: std::collections::VecDeque<std::sync::mpsc::Receiver<editeur::Rendue>>,
    dir: PathBuf,
    index: recherche::Index,
    query: String,
    results: Vec<u64>,
    /// placement des cartes, tant que ni les résultats ni la fenêtre ne changent
    places: Option<Rc<fil::Places>>,
    results_key: (String, usize, u64, NaiveDate, NaiveDate),
    sel: usize,
    /// multi-sélection (Ctrl+clic, Maj+clic), dans l'ordre du clic
    multi: Vec<u64>,
    pub on_top: bool,
    filter: usize,
    revealed: HashSet<u64>,
    toasts: socle::ui::Toasts,
    /// pour créer les textures, même avant la première image (démarrage caché)
    ctx: egui::Context,
    palette: socle::ui::Palette,
    help: bool,
    preview: Option<(u64, egui::TextureHandle)>,
    preview_wanted: u64,
    thumbs: std::collections::HashMap<u64, Option<egui::TextureHandle>>,
    /// à quelle image de la fenêtre chaque miniature a servi en dernier
    thumbs_vues: std::collections::HashMap<u64, u64>,
    image_n: u64,
    /// lignes dessinées à la dernière image (tests)
    pub rows: Vec<Rect>,
    editor: Option<editeur::Editor>,
    /// fenêtre rapide ouverte
    pub rapide: Option<rapide::Rapide>,
    /// file de collage : éléments à coller, dans l'ordre (`None` : pas de file)
    file: Option<std::collections::VecDeque<u64>>,
    /// dernière suppression, encore annulable : les entrées et quand
    supprimees: Option<(Vec<Entry>, std::time::Instant)>,
    pub hwnd: isize,
    wake: Wake,
    fonds: fond::Fonds,
    /// la fenêtre est à l'écran ; sinon une erreur passe par une bulle de l'icône
    pub visible: bool,
    /// prochain entretien (rétention, fichiers temporaires, écritures refusées)
    entretien: Instant,
    /// jour de la dernière rétention
    retenu: Option<NaiveDate>,
    /// état du presse-papiers quand on y a mis des images exportées : tant qu'il n'a pas changé, elles servent
    exports: Option<u32>,
    #[cfg(test)]
    pub bulles: Vec<String>,
    /// ce qui aurait été ouvert (essais)
    #[cfg(test)]
    pub ouverts: Vec<String>,
    /// une image de l'historique part vers le presse-papiers : Entrée tenue ne la colle pas deux fois
    image_part: bool,
    /// dernière image enregistrée en PNG : Ctrl+S tenu n'en écrit pas dix
    png_vu: Option<(u64, Instant)>,
    /// texte en cours de correction dans l'aperçu (entrée, texte)
    corrige: Option<(u64, String)>,
    pub paused: bool,
    focus_search: bool,
    scroll_to_sel: bool,
    /// Ctrl+C dans l'aperçu : on saura après l'image si un passage était choisi
    copie_apercu: bool,
    pub out: Out,
}

fn now() -> i64 {
    store::now()
}

/// Le travail long part en fond. Pas dans les essais, où tout se fait à la suite (sauf les mesures).
static EN_VRAI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(!cfg!(test));

fn en_vrai() -> bool {
    EN_VRAI.load(std::sync::atomic::Ordering::Relaxed)
}

impl App {
    pub fn new(ctx: &egui::Context, mut s: Settings, dir: PathBuf, wake: Wake) -> Self {
        let _ = nom_reglages(); // en test : met d'abord APPDATA à l'abri
        theme::install_fonts_with(ctx, theme::FontOptions { bold: true, ..Default::default() });
        theme::install_display(ctx);
        let ancien = s.sombre.take();
        if let Some(d) = ancien {
            s.apparence.theme.get_or_insert(if d { ModeTheme::Sombre } else { ModeTheme::Clair });
        }
        // le thème (sombre, clair ou comme Windows, suivi en direct) est décidé par l'habillage
        let mut hab = Habillage::new(ctx, theme::identite::MEMOIRE, s.apparence.clone(), theme::system_dark(ctx));
        hab.set_dossier_cache(nom_reglages());
        if socle::testmode::enabled() {
            // thèmes partagés et niveau du Centre : jamais ceux de l'utilisateur (règle n° 0)
            let t = std::env::temp_dir().join("ClipTest");
            hab.set_dossier_socle(t.join("Socle"));
            hab.set_fichier_centre(std::env::var_os("MEMOIRE_CENTRE").map_or_else(|| t.join("niveau-ecran.txt"), Into::into));
        }
        let pal = *hab.palette();
        let fonds = fond::Fonds::lancer(&dir, wake.clone());
        // fichiers temporaires des glisser-déposer de la session précédente
        let _ = std::fs::remove_dir_all(dir.join("glisser")); // en clair
        let auj = chrono::Local::now().date_naive();
        let mut a = App {
            pal,
            opaque: pal,
            hab,
            hab_vu: None,
            jour_vu: None,
            jours: Vec::new(),
            jours_cle: (u64::MAX, auj),
            infos: Vec::new(),
            sections: Vec::new(),
            comptes: [0; 6],
            detail: false,
            planche: None,
            snip: None,
            qr: None,
            vue: (0, 1.0, egui::Vec2::ZERO),
            maj: socle::ui::maj::MiseAJour::new(UPDATER.clone(), s.maj.clone()),
            occupe: None,
            apparence: false,
            suspendu: false,
            scene: false,
            s,
            saver: socle::settings::Saver::debounced(std::time::Duration::from_millis(300), std::time::Duration::from_secs(2)),
            store: None,
            panne: None,
            zero: false,
            essai_base: Instant::now(),
            base: None,
            arrivees: Vec::new(),
            compteurs: store::Compteurs::ouvrir(&dir),
            rendus: Default::default(),
            ouvrier: None,
            dir,
            index: Default::default(),
            query: String::new(),
            results: Vec::new(),
            places: None,
            results_key: (String::new(), usize::MAX, 0, auj, auj),
            sel: 0,
            multi: Vec::new(),
            on_top: false,
            filter: 0,
            revealed: HashSet::new(),
            toasts: Default::default(),
            ctx: ctx.clone(),
            palette: socle::ui::Palette::default(),
            help: false,
            preview: None,
            preview_wanted: 0,
            thumbs: Default::default(),
            thumbs_vues: Default::default(),
            image_n: 0,
            rows: Vec::new(),
            editor: None,
            rapide: None,
            file: None,
            supprimees: None,
            // essais : un numéro par appli, pour retrouver ce qu'elle a copié
            hwnd: if cfg!(test) { std::process::id() as isize + crate::tableau::nouvel_id() as isize % 1_000_000_007 } else { 0 },
            wake,
            fonds,
            visible: cfg!(test) || socle::testmode::enabled(),
            entretien: Instant::now() + ENTRETIEN,
            retenu: None,
            exports: None,
            #[cfg(test)]
            bulles: Vec::new(),
            #[cfg(test)]
            ouverts: Vec::new(),
            image_part: false,
            png_vu: None,
            corrige: None,
            paused: false,
            focus_search: true,
            scroll_to_sel: false,
            copie_apercu: false,
            out: Out::default(),
        };
        a.couleurs(ctx);
        if ancien.is_some() {
            a.saver.touch(); // le fichier de réglages perd l'ancien champ `sombre`
        }
        a.relire_reglages();
        if !en_vrai() || socle::testmode::enabled() {
            a.ouvrir_base();
        } else {
            a.ouvrir_en_fond();
        }
        a
    }

    /// Au démarrage : l'icône et les raccourcis n'attendent pas la lecture d'un long historique.
    fn ouvrir_en_fond(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (dir, wake) = (self.dir.clone(), self.wake.clone());
        self.base = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(charger_base(&dir));
            wake(Job::Base);
        });
    }

    /// Attend la fin de l'ouverture en cours, puis range les copies reçues entre-temps.
    pub fn attendre_base(&mut self) {
        let Some(rx) = self.base.take() else { return };
        match rx.recv() {
            Ok(r) => self.installer_base(r),
            Err(_) => self.ouvrir_base(), // le fil est mort : on réessaie ici
        }
        for c in std::mem::take(&mut self.arrivees) {
            self.on_copied(c);
        }
    }

    /// Ouvre l'historique : au démarrage, puis de temps en temps tant qu'il est illisible (un antivirus
    /// ou une sauvegarde peut le tenir un moment).
    fn ouvrir_base(&mut self) {
        let r = charger_base(&self.dir);
        self.installer_base(r);
    }

    fn installer_base(&mut self, r: Result<Store, String>) {
        self.essai_base = Instant::now();
        match r {
            Ok(st) => {
                // images dont le texte n'a pas encore été lu (appli fermée pendant la lecture)
                if self.s.ocr {
                    st.entries.iter().filter(|e| e.kind == Kind::Image && !e.ocr_done).take(200).for_each(|e| self.fonds.lire(e.id));
                }
                self.store = Some(st);
                (self.panne, self.zero, self.retenu) = (None, false, None);
                self.retention();
                self.alertes();
            }
            Err(e) => {
                if self.panne.replace(e.clone()).is_none() {
                    self.toast(tr!("Historique illisible : {e}", e = e), true);
                }
            }
        }
    }

    /// L'historique illisible est mis de côté, entier, et un nouveau commence.
    fn repartir_de_zero(&mut self) {
        match store::mettre_de_cote(&self.dir) {
            Ok(_) => self.ouvrir_base(),
            Err(e) => self.toast(e, true),
        }
    }

    /// Durées de garde et limite de place, une fois par jour, puis ménage du dossier des images.
    fn retention(&mut self) {
        let auj = chrono::Local::now().date_naive();
        let Some(st) = self.store.as_mut().filter(|_| self.retenu != Some(auj)) else { return };
        self.retenu = Some(auj);
        st.prune(self.s.jours_texte, self.s.jours_images, self.s.limite_mo << 20);
        let m = st.menage(self.s.jours_images);
        std::thread::spawn(move || {
            crate::low_thread_priority();
            m.faire();
        });
    }

    /// Quand revenir faire l'entretien, fenêtre cachée ou non.
    pub fn echeance(&self) -> Instant {
        self.compteurs.echeance().map_or(self.entretien, |t| t.min(self.entretien))
    }

    /// Heure venue : écrire les compteurs, ou tout l'entretien.
    pub fn reveil(&mut self) {
        let t = Instant::now();
        if self.compteurs.echeance().is_some_and(|e| e <= t) {
            if let Some(f) = self.compteurs.ecriture() {
                std::thread::spawn(f);
            }
        }
        if self.entretien <= t {
            self.entretenir();
        }
    }

    pub fn entretenir(&mut self) {
        self.entretien = Instant::now() + ENTRETIEN;
        self.attendre_base();
        if self.store.is_none() {
            self.ouvrir_base();
        }
        if let Some(st) = self.store.as_mut() {
            st.reessayer();
            st.noter_remontees();
            if !self.visible && st.gonfle() {
                let _ = st.compact();
            }
        }
        self.retention();
        self.vider_exports(Duration::from_secs(600));
        self.alertes();
    }

    /// Images exportées en clair pour un glisser ou une copie : effacées dès qu'elles ne servent plus.
    fn vider_exports(&mut self, age: Duration) {
        if self.exports.is_some_and(|s| s == clip::seq()) {
            return; // encore dans le presse-papiers
        }
        let vieux = |p: &std::path::Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d >= age);
        for d in std::fs::read_dir(self.dir.join("glisser")).into_iter().flatten().flatten() {
            if age.is_zero() || vieux(&d.path()) {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
    }

    /// Ce que l'historique a à dire (disque plein, journal abîmé).
    fn alertes(&mut self) {
        if let Some(m) = self.store.as_mut().and_then(|s| s.prendre_alerte()) {
            self.toast(m, true);
        }
    }

    /// Message : dans la fenêtre, ou près de l'horloge pour une erreur quand elle est cachée.
    pub fn toast(&mut self, msg: impl Into<String>, err: bool) {
        let msg = msg.into();
        if err && !self.visible && self.rapide.is_none() {
            #[cfg(test)]
            self.bulles.push(msg.clone());
            return crate::watch::bulle(msg);
        }
        if err { self.toasts.error(msg) } else { self.toasts.info(msg) }
    }

    /// Raccourci refusé par Windows : dit une fois, pas à chaque démarrage.
    pub fn avertir(&mut self, m: String) {
        if self.visible || self.s.avis != m {
            self.s.avis = m.clone();
            self.saver.touch();
            self.ecrire_reglages();
            self.toast(m, true);
        }
    }

    /// La fenêtre a été déplacée ou redimensionnée : elle reviendra là sur cet écran.
    pub fn retenir_place(&mut self, ecran: String, r: [i32; 5]) {
        self.s.places.insert(ecran, r);
        self.saver.touch();
        self.ecrire_reglages();
    }

    /// Fond, encre et liseré d'une petite fenêtre posée à l'écran.
    pub fn couleurs_vignette(&self) -> (Color32, Color32, [u8; 3]) {
        (self.opaque.surface, self.opaque.accent, self.bord_vignette())
    }

    fn ecrire_reglages(&mut self) {
        self.relire_reglages();
        let _ = self.saver.flush(nom_reglages(), &self.s); // un refus est dit par `take_error`
    }

    /// Le fichier de réglages a pu être changé à la main : ce qui y a changé est pris, les choix faits
    /// dans Clip restent. Presque gratuit quand il n'a pas bougé.
    pub fn relire_reglages(&mut self) {
        let mut s = self.s.clone();
        if socle::settings::relire(nom_reglages(), &mut s) {
            self.appliquer_reglages(s);
        }
    }

    fn appliquer_reglages(&mut self, s: Settings) {
        let avant = std::mem::replace(&mut self.s, s);
        let ctx = self.ctx.clone();
        let differe = |a: &socle::theme::Apparence, b: &socle::theme::Apparence| serde_json::to_value(a).ok() != serde_json::to_value(b).ok();
        if differe(&avant.apparence, &self.s.apparence) {
            self.hab.apparence = self.s.apparence.clone();
            let m = self.hab.mode_theme_jour();
            self.hab.set_mode_theme(&ctx, m);
        }
        if avant.langue != self.s.langue {
            socle::i18n::set(&self.s.langue);
            crate::watch::post(crate::watch::WM_LANG, 0);
        }
        if avant.demarrage_windows != self.s.demarrage_windows && !cfg!(test) && !socle::testmode::enabled() {
            crate::autostart(self.s.demarrage_windows);
        }
        self.cacher_partages();
        self.out.partages = true;
        crate::watch::reconfigurer(self.config_veille());
    }

    pub fn save_settings(&mut self) {
        self.ecrire_reglages();
        self.planche_flush();
        self.snip_flush();
    }

    /// La fenêtre vient d'être (ré)affichée pour l'historique.
    pub fn on_show(&mut self) {
        self.query.clear();
        self.sel = 0;
        self.multi.clear();
        self.filter = 0;
        self.revealed.clear();
        self.focus_search = true;
        self.scroll_to_sel = true;
        self.jour_vu = None;
        self.detail = false;
        self.corrige = None;
        self.apparence = false;
        self.zero = false;
        self.attendre_base();
        if self.store.is_none() {
            self.ouvrir_base();
        }
        self.thumbs.retain(|_, t| t.is_some()); // miniatures qui avaient échoué
    }

    /// La fenêtre se cache en perdant le focus : seulement si l'option est choisie, et jamais au
    /// premier plan ni pendant que les réglages sont ouverts (on va chercher une image dans
    /// l'explorateur pour la glisser).
    pub fn ferme_au_focus(&self) -> bool {
        self.s.fermer_perte_focus && !self.on_top && !self.apparence
    }

    /// Couleurs de Mémoire à partir de celles de l'habillage : sombre chaud (brun nuit) au lieu
    /// du bleu nuit du socle, crème en clair ; verre translucide sur un fond d'image.
    fn couleurs(&mut self, ctx: &egui::Context) {
        let hp = *self.hab.palette();
        let vu = ctx.global_style().visuals.window_fill;
        if self.hab_vu.is_some_and(|(p, w)| p == hp && w == vu) {
            return;
        }
        let sombre = self.hab.sombre();
        let mut o = self.hab.palette_base();
        o.accent = hp.accent;
        o.on_accent = hp.on_accent;
        // un thème reçu d'une autre appli, ou les couleurs choisies à la main, passent avant le brun de Clip
        let recu = self.hab.apparence.aspect.is_some() || self.hab.mode_theme() == ModeTheme::Perso;
        if sombre && !recu {
            o = chaud(o);
        }
        o.sel_bg = theme::blend(o.surface, o.accent, if sombre { 0.30 } else { 0.22 });
        // fenêtres par-dessus (Réglages, palette, aperçu) : opaques, aux tons de Mémoire
        o.popup = o.surface;
        self.opaque = o;
        self.pal = if self.hab.avec_image() && recu {
            hp
        } else if self.hab.avec_image() {
            // surfaces translucides de l'habillage, mais aux tons de Mémoire (brun chaud en sombre)
            let mut h = hp;
            let a = |c: Color32, o: Color32| o.gamma_multiply(c.a() as f32 / 255.0);
            (h.surface, h.side, h.chrome, h.code) = (a(hp.surface, o.surface), a(hp.side, o.side), a(hp.chrome, o.chrome), a(hp.code, o.code));
            (h.text, h.muted, h.popup) = (o.text, o.muted, o.popup);
            h
        } else {
            o
        };
        theme::apply(ctx, &o);
        // curseur fixe : un curseur qui clignote redessine la fenêtre deux fois par seconde
        ctx.all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        if self.hab.avec_image() {
            ctx.all_styles_mut(|s| s.visuals.panel_fill = Color32::TRANSPARENT);
        }
        self.hab_vu = Some((hp, ctx.global_style().visuals.window_fill));
    }

    /// L'éditeur de capture ou un tableau est ouvert : la fenêtre garde son contenu.
    /// Donne la fenêtre au fond « Windows » (calé sur le bureau).
    pub fn donner_fenetre(&mut self, hwnd: isize, interface: impl FnMut(&mut [u32], usize, usize) + 'static) {
        self.hab.set_fenetre(hwnd);
        self.hab.suivre(interface);
    }

    /// Le fond dépend de la place de la fenêtre : à redessiner quand elle bouge.
    pub fn suit_le_bureau(&self) -> bool {
        self.hab.suit_le_bureau()
    }

    pub fn editing(&self) -> bool {
        self.editor.is_some() || self.planche.is_some() || self.snip.is_some()
    }

    /// L'éditeur de capture seul (une nouvelle capture reste possible depuis un tableau).
    pub fn editeur_ouvert(&self) -> bool {
        self.editor.is_some()
    }

    // ---------- arrivées ----------

    pub fn on_copied(&mut self, c: clip::Copied) {
        if self.paused {
            return;
        }
        if secrets::navigation_privee(&c.src, &c.title) || self.s.apps_exclues.iter().any(|x| x.eq_ignore_ascii_case(&c.src)) {
            return;
        }
        if self.base.is_some() {
            return self.arrivees.push(c); // l'historique s'ouvre encore
        }
        if self.store.is_none() && self.essai_base.elapsed() > Duration::from_secs(10) {
            self.ouvrir_base();
        }
        let Some(st) = self.store.as_mut() else { return };
        let t = now();
        let mut e = Entry { t, created: t, src: c.src, ..Default::default() };
        let mut image = None;
        let mut coupe = false;
        match c.data {
            Data::Text(mut s) => {
                if s.len() > store::MAX_TEXT {
                    let mut n = store::MAX_TEXT;
                    while !s.is_char_boundary(n) {
                        n -= 1;
                    }
                    s.truncate(n);
                    coupe = true;
                }
                e.secret = secrets::is_secret(&s);
                e.hash = store::hash(s.as_bytes());
                e.size = s.len() as u64;
                e.text = s;
            }
            Data::Files(v) => {
                e.kind = Kind::Files;
                e.text = v.join("\n");
                e.hash = store::hash(e.text.as_bytes());
                e.size = e.text.len() as u64;
            }
            Data::Image { rgba, w, h } => {
                e.kind = Kind::Image;
                e.w = w;
                e.h = h;
                e.hash = if c.empreinte != 0 { c.empreinte } else { store::hash_image(&rgba, w, h) };
                image = Some(Arc::new((rgba, w, h)));
            }
        }
        let secret = e.secret;
        let (id, new) = st.add(e);
        // une image déjà connue dont le fichier manque (arrêt pendant l'écriture) est réécrite
        let a_ecrire = image.filter(|_| new || !st.a_image(id));
        let lire = self.s.ocr && st.get(id).is_some_and(|e| !e.ocr_done);
        if new && !secret {
            self.compteurs.ajouter(false);
        }
        // une copie secrète n'entre jamais dans la file : elle serait collée sans qu'on l'ait révélée
        if let (false, Some(q)) = (secret, self.file.as_mut()) {
            q.push_back(id);
        }
        if secret && self.s.effacer_secrets_30s {
            crate::watch::post(crate::watch::WM_CLEAR_LATER, clip::seq() as usize);
        }
        if let Some(px) = a_ecrire {
            self.fonds.enregistrer(id, px, lire);
        }
        if coupe {
            self.toast(tr!("Texte trop long : le début seulement est gardé"), true);
        }
        self.alertes();
    }

    pub fn on_job(&mut self, j: Job) {
        match j {
            Job::Saved(id, size) => {
                if let Some(st) = self.store.as_mut() {
                    st.update(id, false, |e| e.size = size);
                }
                // demandées avant que le fichier existe : à redemander
                if self.thumbs.get(&id).is_some_and(|t| t.is_none()) {
                    self.thumbs.remove(&id);
                }
                if self.preview.is_none() && self.preview_wanted == id {
                    self.preview_wanted = 0;
                }
                if let Some(r) = self.rapide.as_mut() {
                    r.miniatures.remove(&id);
                }
            }
            Job::Fichier(id, r) => match r {
                Ok(p) => {
                    if let Some(st) = self.store.as_mut() {
                        st.update(id, false, |e| e.path = p.to_string_lossy().into_owned());
                    }
                    self.toast(tr!("Enregistrée : {p}", p = p.display()), false);
                }
                Err(e) => self.toast(tr!("Non enregistrée : {e}", e = e), true),
            },
            Job::Ocr(id, text) => {
                if let Some(st) = self.store.as_mut() {
                    let secret = secrets::contient_secret(&text);
                    st.update(id, false, |e| {
                        e.secret |= secret;
                        e.text = text;
                        e.ocr_done = true;
                    });
                }
            }
            Job::Thumb(id, rgba, w, h) => {
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                self.thumbs.insert(id, Some(self.ctx.load_texture("miniature", img, egui::TextureOptions::LINEAR)));
            }
            Job::Preview(id, rgba, w, h) => {
                if id == self.preview_wanted {
                    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    self.preview = Some((id, self.ctx.load_texture("apercu", img, egui::TextureOptions::LINEAR)));
                }
            }
            Job::Shot(Some(shot)) => self.open_editor(shot, None),
            Job::Base => self.attendre_base(),
            Job::Capture => self.recevoir_capture(),
            Job::Image(id, coller, r) => {
                self.image_part = false;
                match r {
                    Ok(()) => {
                        if let Some(st) = self.store.as_mut() {
                            st.remonter(id);
                        }
                        self.effacer_plus_tard(id);
                        if coller { self.out.coller = true } else { self.copied() }
                    }
                    Err(m) => self.toast(m, true),
                }
            }
            // annulée : la fenêtre est déjà cachée (un `hide` en attente refermerait la prochaine ouverture)
            Job::Shot(None) => {}
            Job::Info(m, err) => self.toast(m, err),
            Job::TabImage(b, i, px, w, h) => self.planche_image(b, i, px, w, h),
            Job::Qr(t) => self.qr_trouves(t),
            Job::TabExport(r, copier, nom) => self.planche_export(r, copier, nom),
        }
    }

    // ---------- index et résultats ----------

    fn refresh(&mut self) {
        let Some(st) = self.store.as_mut() else { return };
        self.index.suivre(st);
        let st = &*st;
        let auj = chrono::Local::now().date_naive();
        if self.jours_cle != (st.generation, auj) {
            self.jours = cartes::jours(&st.entries);
            self.jours_cle = (st.generation, auj);
        }
        let jour = self.jour_vu.unwrap_or(auj);
        let key = (self.query.clone(), self.filter, st.generation, jour, auj);
        if key == self.results_key {
            return;
        }
        let was = self.results.get(self.sel).copied();
        // portée : la recherche porte sur tout l'historique, sinon le jour affiché ;
        // « Épinglés » montre toutes les épingles, quel que soit leur jour
        let cherche = !self.query.trim().is_empty();
        let portee: Vec<usize> = if cherche {
            self.index.chercher(&st.entries, &self.query)
        } else {
            let (a, b) = (cartes::debut(jour), jour.succ_opt().map_or(i64::MAX, cartes::debut));
            (0..st.entries.len()).filter(|&i| (a..b).contains(&st.entries[i].t)).collect()
        };
        let genres: Vec<Genre> = portee.iter().map(|&i| self.index.genre(&st.entries[i])).collect();
        let garde = |f: usize, e: &Entry, g: Genre| match f {
            1 => e.kind == Kind::Text,
            2 => g == Genre::Lien,
            3 => e.kind == Kind::Image,
            4 => e.kind == Kind::Files,
            5 => e.pinned,
            _ => true,
        };
        let mut comptes = [0usize; 6];
        for (&i, &g) in portee.iter().zip(&genres) {
            for (f, c) in comptes.iter_mut().enumerate() {
                *c += garde(f, &st.entries[i], g) as usize;
            }
        }
        if !cherche {
            comptes[5] = st.entries.iter().filter(|e| e.pinned).count();
        }
        // jour de chaque entrée, tiré du compte par jour : demander la date à Windows coûte cher sur des milliers
        let dates: Vec<NaiveDate> = self.jours.iter().flat_map(|&(d, n)| std::iter::repeat_n(d, n)).collect();
        // dans l'ordre de la recherche (le plus pertinent d'abord), sinon du plus récent au plus ancien
        let v: Vec<(NaiveDate, usize, Genre)> = if !cherche && self.filter == 5 {
            (0..st.entries.len()).filter(|&i| st.entries[i].pinned).map(|i| (dates[i], i, self.index.genre(&st.entries[i]))).collect()
        } else {
            portee.iter().zip(&genres).filter(|&(&i, &g)| garde(self.filter, &st.entries[i], g)).map(|(&i, &g)| (if cherche { dates[i] } else { jour }, i, g)).collect()
        };
        self.results = v.iter().map(|&(_, i, _)| st.entries[i].id).collect();
        self.places = None;
        self.infos = v.iter().map(|&(d, i, g)| (g, cartes::hauteur(g, &st.entries[i]), d, i)).collect();
        self.sections.clear();
        for (k, &(d, ..)) in v.iter().enumerate() {
            match self.sections.last_mut() {
                Some(s) if cherche || s.0 == d => s.2 = k + 1,
                _ => self.sections.push((d, k, k + 1)),
            }
        }
        self.comptes = comptes;
        if self.results_key.0 != self.query || self.results_key.1 != self.filter || self.results_key.3 != jour {
            self.sel = 0;
            self.multi.clear();
            self.scroll_to_sel = true;
        } else if let Some(i) = was.and_then(|id| self.results.iter().position(|x| *x == id)) {
            // sinon Entrée ou Suppr viseraient l'entrée voisine
            self.scroll_to_sel |= i != self.sel;
            self.sel = i;
        }
        self.sel = self.sel.min(self.results.len().saturating_sub(1));
        self.results_key = key;
    }

    /// Jour précédent (`plus_ancien`) ou suivant qui a des entrées ; après le plus récent : aujourd'hui.
    fn changer_jour(&mut self, plus_ancien: bool) {
        let auj = chrono::Local::now().date_naive();
        let cur = self.jour_vu.unwrap_or(auj);
        let cible = if plus_ancien { self.jours.iter().map(|d| d.0).find(|d| *d < cur) } else { self.jours.iter().rev().map(|d| d.0).find(|d| *d > cur) };
        match cible {
            Some(d) => self.jour_vu = (d != auj).then_some(d),
            None if !plus_ancien => self.jour_vu = None,
            None => {}
        }
    }

    fn selected(&self) -> Option<&Entry> {
        let id = *self.results.get(self.sel)?;
        self.store.as_ref()?.get(id)
    }

    // ---------- actions ----------

    fn copy_entry(&mut self, id: u64, tf: Option<transform::Transform>) {
        match self.ecrire_entree(id, tf) {
            Ok(true) => self.copied(),
            Ok(false) => {}
            Err(m) => self.toast(m, true),
        }
    }

    /// Une image de l'historique est lue et mise dans le presse-papiers sans figer la fenêtre. Faux : ce n'est
    /// pas une image seule, à faire ici.
    fn image_en_fond(&mut self, ids: &[u64], coller: bool) -> bool {
        let &[id] = ids else { return false };
        let Some(secret) = self.store.as_ref().and_then(|s| s.get(id)).filter(|e| e.kind == Kind::Image).map(|e| e.secret) else { return false };
        if std::mem::replace(&mut self.image_part, true) {
            return true;
        }
        let (dir, wake, hwnd) = (self.dir.clone(), self.wake.clone(), self.hwnd);
        self.fonds.lancer_travail(move || {
            let r = store::ImageReader::new(&dir).and_then(|r| r.load(id)).and_then(|(px, w, h)| clip::write_image(hwnd as _, &px, w, h, secret));
            wake(Job::Image(id, coller, r));
        });
        true
    }

    /// Un secret copié ne reste que 30 s dans le presse-papiers.
    fn effacer_plus_tard(&self, id: u64) {
        if self.s.effacer_secrets_30s && self.store.as_ref().and_then(|s| s.get(id)).is_some_and(|e| e.masquee()) {
            crate::watch::post(crate::watch::WM_CLEAR_LATER, clip::seq() as usize);
        }
    }

    /// Met une entrée dans le presse-papiers (`false` : entrée disparue).
    fn ecrire_entree(&mut self, id: u64, tf: Option<transform::Transform>) -> Result<bool, String> {
        let Some(st) = self.store.as_ref() else { return Ok(false) };
        let Some(e) = st.get(id).cloned() else { return Ok(false) };
        let data = match e.kind {
            Kind::Text => match tf {
                Some(t) => Data::Text(transform::apply(t, &e.text)?),
                None => Data::Text(e.text.clone()),
            },
            Kind::Files => Data::Files(e.text.lines().map(String::from).collect()),
            Kind::Image => {
                let (rgba, w, h) = st.load_image(id)?;
                Data::Image { rgba, w, h }
            }
        };
        clip::write(self.hwnd as _, &data, e.secret)?;
        if let Some(st) = self.store.as_mut() {
            st.remonter(id);
        }
        self.effacer_plus_tard(id);
        Ok(true)
    }

    /// Un secret encore en points parmi ces entrées.
    fn masque(&self, ids: &[u64]) -> bool {
        self.store.as_ref().is_some_and(|st| ids.iter().any(|i| !self.revealed.contains(i) && st.get(*i).is_some_and(|e| e.masquee())))
    }

    /// Entrée ou Alt+1…9 : copier, puis coller dans la fenêtre d'avant. Un secret encore masqué est
    /// seulement copié : il faut le révéler (Ctrl+R) pour le coller d'ici.
    fn coller(&mut self, ids: &[u64]) {
        let masque = self.masque(ids);
        if !self.s.coller_direct || masque {
            self.copy_many(ids);
            if self.s.coller_direct && !self.out.hide {
                self.toast(tr!("Secret copié, pas collé (révéler : Ctrl+R)"), false);
            }
            return;
        }
        if self.image_en_fond(ids, true) {
            return;
        }
        match self.ecrire(ids) {
            Ok(ok) => self.out.coller = ok,
            Err(m) => self.toast(m, true),
        }
    }

    /// Ouvre une file de collage (avec la sélection s'il y en a une), ou la ferme.
    pub fn basculer_file(&mut self) {
        let q: std::collections::VecDeque<u64> = self.multi.drain(..).collect();
        self.file = match self.file.take() {
            Some(mut v) if !q.is_empty() => {
                v.extend(q);
                Some(v)
            }
            Some(_) => None,
            None => Some(q),
        };
        if let (Some(v), Some(st)) = (self.file.as_mut(), self.store.as_ref()) {
            v.retain(|i| self.revealed.contains(i) || st.get(*i).is_some_and(|e| !e.masquee()));
        }
        crate::watch::file_ouverte(self.file.is_some());
    }

    /// Met l'élément suivant de la file dans le presse-papiers ; la file se ferme avec le dernier.
    pub fn file_suivante(&mut self) -> Result<bool, String> {
        while let Some(id) = self.file.as_mut().and_then(|q| q.pop_front()) {
            let ok = if self.masque(&[id]) { Ok(false) } else { self.ecrire_entree(id, None) };
            if self.file.as_ref().is_some_and(|q| q.is_empty()) {
                self.basculer_file();
            }
            match ok {
                Ok(false) => {} // supprimée de l'historique entre-temps : la suivante
                r => return r,
            }
        }
        Ok(false)
    }

    /// Épingle une entrée à l'écran : l'image, ou le texte dessiné en image. Jamais un secret masqué.
    fn epingler_ecran(&mut self, id: u64) {
        let Some(st) = self.store.as_ref() else { return };
        let Some(e) = st.get(id) else { return };
        if e.masquee() && !self.revealed.contains(&id) {
            return self.toast(tr!("Secret masqué (révéler : Ctrl+R)"), true);
        }
        match e.kind {
            Kind::Image => match st.load_image(id) {
                Ok((px, w, h)) => self.out.epingler.extend(image::RgbaImage::from_raw(w, h, px)),
                Err(m) => self.toast(m, true),
            },
            _ => {
                let img = crate::epingle::image_de_texte(&e.text, self.opaque.surface, self.opaque.text, self.ctx.pixels_per_point());
                self.out.epingler.push(img);
            }
        }
    }

    /// Liseré des vignettes.
    pub fn bord_vignette(&self) -> [u8; 3] {
        let c = self.opaque.border;
        [c.r(), c.g(), c.b()]
    }

    /// Supprime des entrées ; les images restent sur le disque tant qu'on peut annuler.
    fn supprimer(&mut self, ids: &[u64]) {
        self.oublier_supprimees();
        let Some(st) = self.store.as_mut() else { return };
        let v: Vec<Entry> = ids.iter().filter_map(|i| st.retirer(*i)).collect();
        if !v.is_empty() {
            self.supprimees = Some((v, std::time::Instant::now()));
        }
    }

    fn annuler_suppression(&mut self) {
        if let (Some((v, _)), Some(st)) = (self.supprimees.take(), self.store.as_mut()) {
            v.into_iter().for_each(|e| st.remettre(e));
        }
    }

    /// Suppression définitive : délai écoulé, fenêtre cachée, autre suppression ou appli quittée.
    pub fn oublier_supprimees(&mut self) {
        if let (Some((v, _)), Some(st)) = (self.supprimees.take(), self.store.as_ref()) {
            for e in &v {
                st.effacer_image(e);
                let _ = std::fs::remove_dir_all(self.dir.join("glisser").join(e.id.to_string()));
            }
        }
    }

    /// Met l'historique en pause ou le reprend ; l'icône près de l'horloge suit.
    pub fn pause(&mut self) {
        self.paused = !self.paused;
        crate::watch::en_pause(self.paused);
    }

    fn etat_change(&mut self, oui: bool) {
        self.toast(if oui { tr!("Activé") } else { tr!("Désactivé") }, false);
    }

    /// Pose ou retire la protection contre les partages d'écran selon le réglage.
    pub fn cacher_partages(&self) {
        crate::watch::CACHE.store(self.s.cacher_partages, std::sync::atomic::Ordering::Relaxed);
        crate::capture::cacher_aux_partages(self.hwnd, self.s.cacher_partages);
    }

    pub fn basculer_partages(&mut self) {
        self.s.cacher_partages = !self.s.cacher_partages;
        self.cacher_partages();
        self.out.partages = true;
        self.saver.touch();
        // depuis le menu de l'icône, fenêtre cachée : aucune image ne viendrait l'enregistrer
        self.ecrire_reglages();
    }

    fn copied(&mut self) {
        if self.s.fermer_apres_copie && !self.on_top {
            self.out.hide = true;
        } else {
            self.toast(tr!("Copié"), false);
        }
    }

    /// Après une image : ce qu'egui a voulu copier (un passage choisi dans l'aperçu, un champ) va dans le
    /// presse-papiers de Windows. Ctrl+C dans l'aperçu sans rien choisir copie l'entrée entière.
    pub fn apres_image(&mut self, sortie: &egui::PlatformOutput) {
        let attendue = std::mem::take(&mut self.copie_apercu);
        let passage = sortie.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
        match passage {
            Some(t) => {
                let secret = self.detail && self.selected().is_some_and(|e| e.secret);
                match clip::write(self.hwnd as _, &Data::Text(t), secret) {
                    Ok(()) if secret && self.s.effacer_secrets_30s => crate::watch::post(crate::watch::WM_CLEAR_LATER, clip::seq() as usize),
                    Ok(()) => {}
                    Err(m) => self.toast(m, true),
                }
            }
            None if attendue => self.run_command("copier"),
            None => {}
        }
    }

    /// Miniatures : on garde les cent dernières vues, ou (fenêtre cachée) celles qu'on avait sous les yeux.
    fn alleger(&mut self, cachee: bool) {
        let max = if cachee { 0 } else { 100 };
        if self.thumbs.len() <= max + max / 2 {
            return;
        }
        let vue = |id: &u64| self.thumbs_vues.get(id).copied().unwrap_or(0);
        let mut v: Vec<u64> = self.thumbs.keys().copied().filter(|i| vue(i) != self.image_n).collect();
        v.sort_by_key(vue);
        v.truncate(self.thumbs.len().saturating_sub(max));
        for id in v {
            self.thumbs.remove(&id);
            self.thumbs_vues.remove(&id);
        }
    }

    /// La fenêtre vient de se cacher : l'image en grand et les miniatures hors de vue rendent leur mémoire.
    pub fn cachee(&mut self) {
        self.preview = None;
        self.preview_wanted = 0;
        self.alleger(true);
    }

    /// Ouvre un lien dans le navigateur, ou les fichiers copiés avec leur programme. Un programme n'est
    /// jamais lancé d'ici : il est montré dans son dossier.
    fn ouvrir(&mut self, o: Ouvrable) {
        let mut lances = Vec::new();
        match o {
            Ouvrable::Lien(u) => lances.push(u),
            Ouvrable::Fichiers(v) => {
                for p in v.into_iter().take(10) {
                    if !p.exists() {
                        self.toast(tr!("Introuvable : {p}", p = p.display()), true);
                    } else if programme(&p) {
                        lances.push(format!("/select,\"{}\"", p.display()));
                    } else {
                        lances.push(format!("\"{}\"", p.display()));
                    }
                }
            }
        }
        #[cfg(test)]
        self.ouverts.extend(lances);
        #[cfg(not(test))]
        for l in lances.into_iter().filter(|_| !socle::testmode::enabled()) {
            use std::os::windows::process::CommandExt;
            match l.strip_prefix('"').or(l.strip_prefix("/select")) {
                Some(_) => drop(crate::sans_console("explorer.exe").raw_arg(l).spawn()),
                None => snip::ouvrir_adresse(&l),
            }
        }
    }

    /// L'image choisie, en PNG dans le dossier des captures.
    fn enregistrer_png(&mut self, id: u64) {
        let Some(e) = self.store.as_ref().and_then(|s| s.get(id)).filter(|e| e.kind == Kind::Image) else { return };
        if self.png_vu.is_some_and(|(i, t)| i == id && t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let p = self.nom_image(e.created, e.src == "Capture");
        self.png_vu = Some((id, Instant::now()));
        let (dir, wake) = (self.dir.clone(), self.wake.clone());
        self.fonds.lancer_travail(move || {
            let ecrire = || {
                let png = store::ImageReader::new(&dir)?.png(id)?;
                p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&p, png)).map_err(|e| {
                    let _ = std::fs::remove_file(&p);
                    e.to_string()
                })
            };
            let r = ecrire().map(|_| p.clone());
            wake(Job::Fichier(id, r));
        });
    }

    /// Corriger le texte choisi, dans l'aperçu ; l'original n'est pas touché.
    fn corriger(&mut self) {
        let Some(e) = self.selected().filter(|e| e.kind == Kind::Text) else { return };
        let (id, masque, texte) = (e.id, e.masquee() && !self.revealed.contains(&e.id), e.text.clone());
        if masque {
            return self.toast(tr!("Secret masqué (révéler : Ctrl+R)"), true);
        }
        (self.corrige, self.detail) = (Some((id, texte)), true);
        self.multi.clear();
    }

    /// Fin de la correction : le texte corrigé devient une entrée, collée ou copiée.
    fn corrige_fini(&mut self, coller: bool) {
        let Some((id, t)) = self.corrige.take() else { return };
        let Some(st) = self.store.as_mut() else { return };
        let pareil = st.get(id).is_none_or(|e| e.text == t);
        let id = if pareil || t.trim().is_empty() {
            id
        } else {
            let quand = now();
            let src = st.get(id).map(|e| e.src.clone()).unwrap_or_default();
            st.add(Entry { t: quand, created: quand, src, secret: secrets::is_secret(&t), hash: store::hash(t.as_bytes()), text: t, ..Default::default() }).0
        };
        self.revealed.insert(id); // on vient de le lire en entier
        self.detail = false;
        if coller { self.coller(&[id]) } else { self.copy_many(&[id]) }
    }

    /// Entrées visées : la multi-sélection si elle existe, sinon l'entrée choisie.
    fn targets(&self) -> Vec<u64> {
        if self.multi.is_empty() { self.results.get(self.sel).copied().into_iter().collect() } else { self.multi.clone() }
    }

    /// Image en PNG lisible par les autres apps : `<données>\glisser\<id>\Capture … .png` (vidé au démarrage).
    fn export_png(&self, e: &Entry) -> Result<PathBuf, String> {
        let dir = self.dir.join("glisser").join(e.id.to_string());
        let when = chrono::DateTime::from_timestamp(e.created, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H.%M.%S").to_string()).unwrap_or_default();
        let p = dir.join(format!("{} {when}.png", if e.src == "Capture" { tr!("Capture") } else { tr!("Image") }));
        if p.exists() {
            return Ok(p);
        }
        let png = self.store.as_ref().ok_or(tr!("historique fermé"))?.png(e.id)?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(&p, png).map_err(|e| e.to_string())?;
        Ok(p)
    }

    /// Texte fusionné et fichiers (images exportées en PNG) des entrées données.
    fn gather(&self, ids: &[u64]) -> Result<(Option<String>, Vec<PathBuf>), String> {
        let Some(st) = self.store.as_ref() else { return Err(tr!("historique fermé").into()) };
        let (mut texts, mut files) = (Vec::new(), Vec::new());
        for id in ids {
            let Some(e) = st.get(*id) else { continue };
            match e.kind {
                Kind::Text => texts.push(e.text.clone()),
                Kind::Files => files.extend(e.text.lines().map(PathBuf::from)),
                Kind::Image => files.push(self.export_png(e)?),
            }
        }
        Ok(((!texts.is_empty()).then(|| texts.join("\n")), files))
    }

    /// Copie plusieurs entrées : textes fusionnés (une ligne entre chaque), ou fichiers si images/fichiers.
    fn copy_many(&mut self, ids: &[u64]) {
        if self.image_en_fond(ids, false) {
            return;
        }
        match self.ecrire(ids) {
            Ok(true) => self.copied(),
            Ok(false) => {}
            Err(m) => self.toast(m, true),
        }
    }

    fn ecrire(&mut self, ids: &[u64]) -> Result<bool, String> {
        if ids.len() == 1 {
            return self.ecrire_entree(ids[0], None);
        }
        let (text, files) = self.gather(ids)?;
        let data = match (text, files.is_empty()) {
            (Some(t), true) => Data::Text(t),
            (_, false) => Data::Files(files.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
            (None, true) => return Ok(false),
        };
        let secret = self.store.as_ref().is_some_and(|st| ids.iter().any(|i| st.get(*i).is_some_and(|e| e.secret)));
        clip::write(self.hwnd as _, &data, secret)?;
        if matches!(data, Data::Files(_)) {
            self.exports = Some(clip::seq());
        }
        if secret && self.s.effacer_secrets_30s {
            crate::watch::post(crate::watch::WM_CLEAR_LATER, clip::seq() as usize);
        }
        Ok(true)
    }

    fn start_drag(&mut self, ids: &[u64]) {
        if self.masque(ids) {
            return self.toast(tr!("Secret masqué (révéler : Ctrl+R)"), true);
        }
        match self.gather(ids) {
            Ok((text, files)) if text.is_some() || !files.is_empty() => self.out.drag = Some((text, files)),
            Ok(_) => {}
            Err(m) => self.toast(m, true),
        }
    }

    /// Annoter une image de l'historique : elle s'ouvre dans l'éditeur de capture.
    fn annoter(&mut self, id: u64) {
        let Some(st) = self.store.as_ref() else { return };
        match st.load_image(id) {
            Ok((rgba, w, h)) => {
                self.detail = false;
                self.open_editor(Shot { rgba, w, h }, Some(id));
            }
            Err(m) => self.toast(m, true),
        }
    }

    /// Fichier lié à l'entrée : capture enregistrée, premier fichier copié.
    fn file_of(e: &Entry) -> Option<PathBuf> {
        match e.kind {
            Kind::Image if !e.path.is_empty() => Some(PathBuf::from(&e.path)),
            Kind::Files => e.text.lines().next().map(PathBuf::from),
            _ => None,
        }
    }

    fn commands(&self) -> Vec<socle::ui::Command> {
        use socle::ui::Command;
        let e = self.selected();
        let text = e.is_some_and(|e| e.kind == Kind::Text);
        let mut v = vec![
            Command::new("coller", if self.s.coller_direct { tr!("Coller") } else { tr!("Copier") }).group(tr!("Entrée")).keys("Entrée").icon(Icon::Copy).enabled(e.is_some()),
            Command::new("copier", tr!("Copier")).group(tr!("Entrée")).keys("Ctrl+C").icon(Icon::Copy).enabled(e.is_some()),
            Command::new("epingler", tr!("Épingler")).group(tr!("Entrée")).keys("Ctrl+P").icon(Icon::Pin).enabled(e.is_some()),
            Command::new("supprimer", tr!("Supprimer")).group(tr!("Entrée")).keys("Suppr").icon(Icon::Trash).enabled(e.is_some()),
            Command::new("reveler", tr!("Révéler")).group(tr!("Entrée")).keys("Ctrl+R").icon(Icon::Eye).enabled(e.is_some_and(|e| e.masquee())),
            Command::new("ocr", tr!("Copier le texte")).group(tr!("Entrée")).keys("Ctrl+Maj+C").icon(Icon::TextFile).enabled(e.is_some_and(|e| e.kind == Kind::Image && !e.text.trim().is_empty())),
            Command::new("ouvrir", tr!("Ouvrir")).group(tr!("Entrée")).keys("Ctrl+Entrée").icon(Icon::Open).enabled(e.is_some_and(|e| ouvrable(e).is_some())),
            Command::new("corriger", tr!("Corriger le texte")).group(tr!("Entrée")).keys("F2").icon(Icon::Edit).enabled(e.is_some_and(|e| e.kind == Kind::Text)),
            Command::new("enregistrer", tr!("Enregistrer en PNG")).group(tr!("Entrée")).keys("Ctrl+S").icon(Icon::Save).enabled(e.is_some_and(|e| e.kind == Kind::Image)),
            Command::new("explorer", tr!("Ouvrir le dossier")).group(tr!("Entrée")).keys("Ctrl+E").icon(Icon::Folder).enabled(e.is_some_and(|e| Self::file_of(e).is_some())),
            Command::new("file", coche(tr!("File de collage"), self.file.is_some())).group("Clip").keys("Ctrl+Q").icon(Icon::ListView),
            Command::new("epingler_ecran", tr!("Épingler à l'écran")).group(tr!("Entrée")).keys("Ctrl+Maj+P").icon(Icon::Mini).enabled(e.is_some()),
            Command::new("fermer_vignettes", tr!("Fermer les vignettes")).group("Clip").icon(Icon::Mini),
            Command::new("snippets", tr!("Snippets")).group("Clip").keys("Ctrl+J").icon(Icon::Star),
            Command::new("snippet_depuis", tr!("Créer un snippet")).group(tr!("Entrée")).icon(Icon::Star).enabled(e.is_some_and(|e| e.kind == Kind::Text && !e.secret)),
            Command::new("qr", tr!("Lire le QR code")).group(tr!("Entrée")).icon(Icon::Search).enabled(e.is_some_and(|e| e.kind == Kind::Image)),
            Command::new("tableaux", tr!("Tableaux blancs")).group("Clip").keys("Ctrl+B").icon(Icon::Grid),
            Command::new("agrandir", tr!("Aperçu")).group(tr!("Entrée")).keys(tr!("Espace")).icon(Icon::Eye).enabled(e.is_some()),
            Command::new("annoter", tr!("Annoter")).group(tr!("Entrée")).icon(Icon::Edit).enabled(e.is_some_and(|e| e.kind == Kind::Image)),
            Command::new("jour_avant", tr!("Jour précédent")).group(tr!("Jours")).keys("Alt+←").icon(Icon::ChevronLeft),
            Command::new("jour_apres", tr!("Jour suivant")).group(tr!("Jours")).keys("Alt+→").icon(Icon::ChevronRight),
            Command::new("aujourdhui", tr!("Aujourd'hui")).group(tr!("Jours")).icon(Icon::Clock),
            Command::new("premier_plan", coche(tr!("Premier plan"), self.on_top)).group(tr!("Fenêtre")).keys("Ctrl+T").icon(Icon::Pin),
            Command::new("fermer_copie", coche(tr!("Fermer après copie"), self.s.fermer_apres_copie)).group("Clip").icon(Icon::Settings),
            Command::new("fermer_focus", coche(tr!("Fermer au clic ailleurs"), self.s.fermer_perte_focus)).group("Clip").icon(Icon::Settings),
            Command::new("reglages_fenetre", tr!("Réglages")).group("Clip").icon(Icon::Settings),
            Command::new("capture", tr!("Capture")).group(tr!("Capture")).keys(self.s.raccourci_capture.clone()).icon(Icon::Camera),
            Command::new("capture_3s", tr!("Capture dans 3 s")).group(tr!("Capture")).icon(Icon::Clock),
            Command::new("pause", coche(tr!("Pause"), self.paused)).group("Clip").icon(Icon::Pause),
            Command::new("theme", tr!("Clair / sombre")).group("Clip").icon(if self.pal.dark { Icon::Sun } else { Icon::Moon }),
            Command::new("reglages", tr!("Fichier de réglages")).group("Clip").icon(Icon::Settings),
            Command::new("demarrage", coche(tr!("Démarrer avec Windows"), self.s.demarrage_windows)).group("Clip").icon(Icon::Power),
            Command::new("quitter", tr!("Quitter Clip")).group("Clip").icon(Icon::Close),
        ];
        if let Some(a) = e.filter(|e| !e.src.is_empty() && e.src != "Capture").map(|e| src_label(&e.src)) {
            v.push(Command::new("ignorer", tr!("Ne plus garder depuis {a}", a = a)).group(tr!("Entrée")).icon(Icon::Block));
        }
        if !self.s.coller_direct {
            v.retain(|c| c.id != "copier"); // Entrée copie déjà : une seule ligne
        }
        for t in transform::Transform::ALL {
            v.push(Command::new(format!("tf:{t:?}"), tr!("Copier en : {t}", t = t.label())).group(tr!("Copier en")).icon(Icon::Convert).enabled(text));
        }
        v.extend(socle::i18n::commands());
        v.extend(self.hab.commandes());
        v
    }

    fn run_command(&mut self, id: &str) {
        let sel = self.selected().map(|e| e.id);
        let ctx = self.ctx.clone();
        match self.hab.executer(&ctx, id) {
            Some(socle::theme::Retour::OuvrirApparence) => {
                self.apparence = true;
                return;
            }
            Some(socle::theme::Retour::Fait) => return,
            None => {}
        }
        match id {
            "agrandir" => self.detail = sel.is_some() && !self.detail,
            "ouvrir" => {
                if let Some(o) = self.selected().map(ouvrable) {
                    match o {
                        Some(o) => self.ouvrir(o),
                        None => self.toast(tr!("Rien à ouvrir"), false),
                    }
                }
            }
            "corriger" => self.corriger(),
            "enregistrer" => {
                if let Some(i) = sel {
                    self.enregistrer_png(i)
                }
            }
            "ignorer" => {
                let src = self.selected().map(|e| e.src.clone()).filter(|s| !s.is_empty() && s != "Capture");
                if let Some(s) = src {
                    self.toast(tr!("Ignorée : {a}", a = src_label(&s)), false);
                    if !self.s.apps_exclues.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                        self.s.apps_exclues.push(s);
                        self.saver.touch();
                    }
                }
            }
            "tableaux" => self.ouvrir_planche(),
            "file" => self.basculer_file(),
            "epingler_ecran" => {
                if let Some(i) = sel {
                    self.epingler_ecran(i)
                }
            }
            "fermer_vignettes" => self.out.fermer_vignettes = true,
            "snippets" => self.ouvrir_snip(None),
            "snippet_depuis" => {
                if let Some(t) = self.selected().filter(|e| e.kind == Kind::Text && !e.secret).map(|e| e.text.clone()) {
                    self.detail = false;
                    self.ouvrir_snip(Some(t));
                }
            }
            "qr" => {
                if let Some(id) = self.selected().filter(|e| e.kind == Kind::Image).map(|e| e.id) {
                    self.lire_qr_entree(id);
                }
            }
            "annoter" => {
                if let Some(i) = sel {
                    self.annoter(i)
                }
            }
            "jour_avant" => self.changer_jour(true),
            "jour_apres" => self.changer_jour(false),
            "aujourdhui" => self.jour_vu = None,
            "coller" => {
                let ids = self.targets();
                if !ids.is_empty() {
                    self.coller(&ids)
                }
            }
            "copier" => {
                let ids = self.targets();
                if !ids.is_empty() {
                    self.copy_many(&ids)
                }
            }
            "ocr" => {
                if let Some(e) = self.selected().filter(|e| e.kind == Kind::Image && !e.text.trim().is_empty()) {
                    let t = e.text.clone();
                    let secret = e.secret;
                    match clip::write(self.hwnd as _, &Data::Text(t), secret) {
                        Ok(()) => self.copied(),
                        Err(m) => self.toast(m, true),
                    }
                }
            }
            "explorer" => {
                if let Some(p) = self.selected().and_then(Self::file_of) {
                    use std::os::windows::process::CommandExt;
                    let _ = crate::sans_console("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
                }
            }
            "premier_plan" => {
                self.on_top = !self.on_top;
                self.out.topmost = Some(self.on_top);
                self.etat_change(self.on_top);
            }
            "fermer_focus" => {
                self.s.fermer_perte_focus = !self.s.fermer_perte_focus;
                self.saver.touch();
                self.etat_change(self.s.fermer_perte_focus);
            }
            "reglages_fenetre" => self.apparence = true,
            "fermer_copie" => {
                self.s.fermer_apres_copie = !self.s.fermer_apres_copie;
                self.saver.touch();
                self.etat_change(self.s.fermer_apres_copie);
            }
            "epingler" => {
                if let (Some(i), Some(st)) = (sel, self.store.as_mut()) {
                    st.update(i, false, |e| e.pinned = !e.pinned);
                }
            }
            "supprimer" => {
                let ids = self.targets();
                self.supprimer(&ids);
                self.multi.clear();
            }
            "reveler" => {
                if let Some(i) = sel {
                    if !self.revealed.remove(&i) {
                        self.revealed.insert(i);
                    }
                }
            }
            "capture" => self.out.capture = true,
            "capture_3s" => (self.out.capture, self.out.delai) = (true, true),
            "pause" => self.pause(),
            "theme" => {
                // raccourci : l'inverse du thème affiché (enregistré via `hab.modifie()`)
                let m = if self.hab.sombre() { ModeTheme::Clair } else { ModeTheme::Sombre };
                self.hab.set_mode_theme(&ctx, m);
                self.couleurs(&ctx);
            }
            "reglages" => {
                self.saver.touch(); // le fichier existe, complet
                self.ecrire_reglages();
                let p = socle::settings::path(nom_reglages());
                let _ = crate::sans_console("explorer.exe").arg(p).spawn();
            }
            "demarrage" => {
                self.s.demarrage_windows = !self.s.demarrage_windows;
                crate::autostart(self.s.demarrage_windows);
                self.saver.touch();
            }
            "quitter" => self.out.quit = true,
            t if t.starts_with("tf:") => {
                let tf = transform::Transform::ALL.into_iter().find(|x| format!("tf:{x:?}") == t);
                if let (Some(i), Some(tf)) = (sel, tf) {
                    self.copy_entry(i, Some(tf));
                }
            }
            other => {
                if let Some(code) = socle::i18n::run_command(other) {
                    self.s.langue = code.into();
                    self.saver.touch();
                    crate::watch::post(crate::watch::WM_LANG, 0);
                }
            }
        }
    }

    // ---------- dessin ----------

    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        self.alleger(false);
        self.image_n += 1;
        self.hab.debut(ctx);
        self.couleurs(ctx);
        if !self.scene && socle::testmode::enabled() {
            // captures de test : « detail », « apparence », « palette », « q=<recherche> », « d=<recherche> » (aperçu), « jour-1 »
            self.scene = true;
            match std::env::var("MEMOIRE_SCENE").unwrap_or_default().as_str() {
                "detail" => self.detail = true,
                "file" => {
                    self.refresh();
                    self.multi = self.results.iter().copied().take(3).collect();
                    self.basculer_file();
                }
                "editeur" => self.scene_editeur(),
                "supprime" => {
                    self.refresh();
                    self.run_command("supprimer");
                }
                "vignettes" => {
                    self.refresh();
                    let st = self.store.as_ref();
                    let v: Vec<u64> = self.results.iter().copied().filter(|i| st.and_then(|s| s.get(*i)).is_some_and(|e| e.kind == Kind::Image || e.pinned)).take(2).collect();
                    v.into_iter().for_each(|i| self.epingler_ecran(i));
                }
                "tableau" => self.scene_tableau(),
                "snippets" => {
                    for t in ["Hello {champ:Name=friend},\nsee you on {date+7j:%A %d %B} at {heure}.\nBest regards", "{date:%d/%m/%Y}", "Meeting notes {demain}\n- {presse-papiers}\n- {curseur}"] {
                        self.ouvrir_snip(Some(t.replace("\\n", "\n")));
                    }
                    if let Some(sn) = self.snip.as_mut() {
                        sn.sel = sn.liste_premier();
                    }
                }
                "qr" => self.qr_trouves(vec![
                    crate::qr::Trouve { texte: "https://exemple.fr/promo?code=ABC123".into(), genre: crate::qr::Genre::Lien },
                    crate::qr::Trouve { texte: "WIFI:T:WPA;S:Maison;P:secret123;;".into(), genre: crate::qr::Genre::Wifi },
                    crate::qr::Trouve { texte: "Table 12 : merci de patienter".into(), genre: crate::qr::Genre::Texte },
                ]),
                "apparence" => self.apparence = true,
                // mise à jour : « maj » (pastille), « maj-apparence » (bloc des réglages), « maj-cours » (bandeau)
                m if m.starts_with("maj") => {
                    use socle::update::{Etape, Etat, Release};
                    let r = Release { version: "0.12.0".into(), tag: "v0.12.0".into(), url: String::new(), page: String::new(), notes: String::new(), sha256: String::new() };
                    let etat = if m == "maj-cours" { Etat::EnCours { etape: Etape::Telechargement, part: 0.42 } } else { Etat::Repos };
                    self.maj.montrer(Some(r), etat, m == "maj-apparence");
                    self.apparence = m == "maj-apparence";
                }
                "palette" => self.palette.open_with("pin"),
                "jour-1" => {
                    self.refresh();
                    self.changer_jour(true)
                }
                q if q.starts_with("d=") => {
                    self.query = q[2..].to_string();
                    self.detail = true;
                }
                q if q.starts_with("q=") => self.query = q[2..].to_string(),
                // bande-annonce : « secret » choisit l'entrée secrète du jour, chaque « +r » fait un Ctrl+R
                #[cfg(feature = "capture")]
                q if q.starts_with("secret") => {
                    self.refresh();
                    let secret = |id: &u64| self.store.as_ref().and_then(|st| st.get(*id)).is_some_and(|e| e.secret);
                    if let Some(i) = self.results.iter().position(secret) {
                        self.sel = i;
                        self.scroll_to_sel = true;
                        for _ in 0..q.matches("+r").count() {
                            self.run_command("reveler");
                        }
                    }
                }
                _ => {}
            }
        }
        if self.hab.modifie() {
            self.s.apparence = self.hab.apparence.clone();
            self.saver.touch();
        }
        if let Some(d) = self.saver.tick(nom_reglages(), &self.s) {
            ctx.request_repaint_after(d);
        }
        if let Some(e) = self.saver.take_error() {
            self.toast(e, true);
        }
        if self.maj_tick(ctx) {
            self.out.quit = true;
        }
        // Copper ne ferme pas l'appli pendant qu'une capture est en cours de retouche
        if self.editor.is_some() != self.occupe.is_some() {
            self.occupe = self.editor.is_some().then(socle::copper::Occupe::nouveau);
        }
        if self.editor.is_some() {
            self.draw_editor(ui);
        } else if self.planche.is_some() {
            self.draw_planche(ui);
        } else if self.snip.is_some() {
            self.draw_snip(ui);
        } else {
            self.draw_history(ui);
        }
        self.draw_qr(ctx);
        self.maj_bandeau(ctx);
    }

    /// Début d'image de la mise à jour : recherche quotidienne, réponse, réglages. Vrai quand la
    /// nouvelle version tourne déjà : enregistrer et quitter. Aussi appelée fenêtre cachée.
    pub fn maj_tick(&mut self, ctx: &egui::Context) -> bool {
        if self.maj.debut(ctx) {
            self.s.maj = self.maj.reglages.clone();
            self.saver.touch();
            self.ecrire_reglages();
        }
        crate::watch::version_maj(self.maj.disponible().map(|r| r.tag.clone()));
        self.maj.terminee()
    }

    /// Le socle prévient la boucle d'événements à chaque avancée de l'installation.
    pub fn reveiller_maj(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.maj.reveiller_par(f);
    }

    /// L'installation a échoué.
    pub fn maj_echec(&self) -> bool {
        matches!(self.maj.etat(), socle::update::Etat::Echec(_))
    }

    /// Entrée « Mettre à jour » du menu de la zone de notification.
    pub fn installer_maj(&self) {
        self.maj.installer(&self.ctx);
    }

    /// Avancement ou échec d'une mise à jour, en bas de la fenêtre, dans toutes les vues.
    fn maj_bandeau(&mut self, ctx: &egui::Context) {
        let r = ctx.content_rect();
        let p = self.opaque;
        egui::Area::new(egui::Id::unique("maj-bandeau")).order(egui::Order::Foreground).anchor(egui::Align2::LEFT_BOTTOM, vec2(12.0, -12.0)).show(ctx, |ui| {
            ui.set_width((r.width() - 24.0).max(100.0));
            self.maj.bandeau(ui, &p);
        });
    }
}

/// Sombre de Mémoire : brun nuit chaud (maquette « Fil ») au lieu du bleu nuit du socle.
fn chaud(mut p: Palette) -> Palette {
    use theme::hex;
    p.bg = hex(0x14110D);
    p.chrome = hex(0x110E0B);
    p.surface = hex(0x1E1914);
    p.side = hex(0x1A1611);
    p.code = hex(0x120F0C);
    p.border = hex(0x3A3026);
    p.soft = hex(0x2A231B);
    p.text = hex(0xF3E7D3);
    p.muted = hex(0xA89A86);
    p.hover_bg = hex(0x2A231B);
    p.live_bg = hex(0x2A2117);
    p
}

/// Début d'un texte sur une ligne (une ligne de liste n'en montre jamais plus).
pub fn one_line(t: &str) -> String {
    t.split_whitespace().take(60).collect::<Vec<_>>().join(" ").chars().take(300).collect()
}

/// Ce qu'une entrée peut ouvrir.
enum Ouvrable {
    Lien(String),
    Fichiers(Vec<PathBuf>),
}

fn ouvrable(e: &Entry) -> Option<Ouvrable> {
    match e.kind {
        Kind::Text if !e.secret => {
            let t = e.text.trim();
            let t = if t.to_ascii_lowercase().starts_with("www.") { format!("https://{t}") } else { t.to_string() };
            crate::qr::adresse_ouvrable(&t).map(|u| Ouvrable::Lien(u.to_string()))
        }
        Kind::Files => Some(Ouvrable::Fichiers(e.text.lines().map(PathBuf::from).collect())),
        Kind::Image if !e.path.is_empty() => Some(Ouvrable::Fichiers(vec![PathBuf::from(&e.path)])),
        _ => None,
    }
}

/// Fichier qui s'exécute quand on l'ouvre.
fn programme(p: &std::path::Path) -> bool {
    const EXECUTES: &[&str] = &[
        "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "msix", "appx", "scr", "pif", "cpl", "lnk", "url", "reg", "jar", "py", "pyw", "scf", "inf", "application",
        "gadget", "msc", "chm", "library-ms", "search-ms", "settingcontent-ms", "appref-ms", "xll", "rdp", "ps1xml", "psc1", "ws", "shb", "shs", "theme", "themepack",
    ];
    p.extension().is_some_and(|e| EXECUTES.contains(&e.to_string_lossy().trim_end_matches([' ', '.']).to_ascii_lowercase().as_str()))
}

fn human(b: u64) -> String {
    match b {
        0 => String::new(),
        b if b < 1024 => tr!("{v} o", v = b),
        b if b < 1 << 20 => tr!("{v} Ko", v = format!("{:.0}", b as f64 / 1024.0)),
        b => tr!("{v} Mo", v = format!("{:.1}", b as f64 / 1048576.0)),
    }
}

/// Ouvre l'historique et revoit une fois ses secrets (la détection a changé en 0.15).
fn charger_base(dir: &std::path::Path) -> Result<Store, String> {
    let mut st = Store::open(dir)?;
    let vu = dir.join("secrets-2");
    if !vu.exists() && std::fs::write(&vu, b"").is_ok() {
        st.reclasser(|e| match e.kind {
            Kind::Text => secrets::is_secret(&e.text),
            Kind::Image => secrets::contient_secret(&e.text),
            Kind::Files => false,
        });
    }
    Ok(st)
}

/// Dossier « Captures » du dossier Images de Windows, même déplacé ; jamais le vrai pendant un essai.
fn captures_dir() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    if cfg!(test) || socle::testmode::enabled() {
        return std::env::temp_dir().join("clip-captures");
    }
    // SAFETY : chaîne allouée par Windows, rendue par CoTaskMemFree
    let images = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None).ok().and_then(|p| {
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.as_ptr() as _));
            s
        })
    };
    images.map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Pictures")).join("Captures")
}

/// Écrit un PNG ; un fichier commencé puis refusé (disque plein) ne reste pas.
fn ecrire_png(p: &std::path::Path, rgba: &[u8], w: u32, h: u32) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    image::save_buffer(p, rgba, w, h, image::ColorType::Rgba8).map_err(|e| {
        let _ = std::fs::remove_file(p);
        e.to_string()
    })
}

#[cfg(test)]
mod mesures;
#[cfg(test)]
mod tests_confort;
#[cfg(test)]
mod tests_defauts;

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    /// Bug de la v0.1.0 : les lignes de l'historique se plaçaient côte à côte (mise en page horizontale
    /// héritée) : on ne voyait qu'une entrée, chaque copie semblait remplacer la précédente.
    #[test]
    fn historique_en_colonne() {
        let dir = store::tests::tmp("ui");
        let ctx = egui::Context::default();
        let wake: Wake = Arc::new(|_| {});
        let mut a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, dir, wake);
        for s in ["un", "deux", "trois"] {
            a.store.as_mut().unwrap().add(Entry { text: s.into(), hash: store::hash(s.as_bytes()), t: now(), ..Default::default() });
        }
        for _ in 0..3 {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(980.0, 620.0))), ..Default::default() };
            ctx.run_ui(raw, |ui| a.frame(ui)).textures_delta.clear(); // pas de rendu ici
        }
        // v0.4.0 : cartes en colonnes ; l'esprit du test reste : toutes visibles, aucune cachée sous une autre
        assert_eq!(a.rows.len(), 3, "trois cartes visibles");
        for (i, r) in a.rows.iter().enumerate() {
            assert!(a.rows[i + 1..].iter().all(|o| !o.shrink(0.5).intersects(*r)), "cartes superposées : {:?}", a.rows);
        }
        assert!(a.rows.iter().all(|r| r.right() <= 980.0 && r.bottom() <= 620.0), "cartes dans la fenêtre");
        assert_eq!(a.sections.len(), 1, "vue du jour : une seule section");
    }
}

#[cfg(test)]
mod tests_v2 {
    use super::*;
    use crate::annotate::Tool;
    use egui::{Key, Modifiers, pos2};

    fn images(ctx: &egui::Context, a: &mut App, events: Vec<egui::Event>) {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(980.0, 620.0))), events, ..Default::default() };
        ctx.run_ui(raw, |ui| a.frame(ui)).textures_delta.clear();
    }

    /// Le bouton œil s'ouvre en UN clic, même sur une carte qui n'est ni choisie ni survolée
    /// (avant, il disparaissait dès que la souris arrivait dessus : deux clics).
    #[test]
    fn oeil_un_seul_clic() {
        let (ctx, mut a) = app("oeil");
        for s in ["un", "deux", "trois"] {
            a.store.as_mut().unwrap().add(Entry { text: s.into(), hash: store::hash(s.as_bytes()), t: now(), ..Default::default() });
        }
        for _ in 0..3 {
            images(&ctx, &mut a, vec![]);
        }
        assert_eq!(a.sel, 0);
        let cible = a.rect_oeil(a.rows[2], 2).center();
        images(&ctx, &mut a, vec![egui::Event::PointerMoved(cible)]);
        images(&ctx, &mut a, vec![egui::Event::PointerButton { pos: cible, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
        images(&ctx, &mut a, vec![egui::Event::PointerButton { pos: cible, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
        images(&ctx, &mut a, vec![]);
        assert!(a.detail, "un clic sur l'œil ouvre l'aperçu");
        assert_eq!(a.sel, 2);
        // ← → : entrée précédente / suivante ; Échap ferme
        let touche = |k| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: Default::default() };
        images(&ctx, &mut a, vec![touche(egui::Key::ArrowLeft)]);
        assert_eq!(a.sel, 1);
        images(&ctx, &mut a, vec![touche(egui::Key::ArrowRight)]);
        assert_eq!(a.sel, 2);
        images(&ctx, &mut a, vec![touche(egui::Key::Escape)]);
        assert!(!a.detail);
    }

    /// Entrée et Alt+1…9 collent ; réglage décoché : copie seulement ; un secret masqué n'est
    /// jamais collé, il l'est après Ctrl+R.
    #[test]
    fn coller_direct() {
        let (ctx, mut a) = app("coller");
        let st = a.store.as_mut().unwrap();
        let (secret, _) = st.add(Entry { text: "jeton inventé".into(), secret: true, hash: 1, t: now(), ..Default::default() });
        st.add(Entry { text: "un".into(), hash: 2, t: now(), ..Default::default() });
        let touche = |k, modifiers| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers };
        let essai = |a: &mut App, e: egui::Event| {
            a.out = Out::default();
            images(&ctx, a, vec![e]);
            a.out.coller
        };
        essai(&mut a, egui::Event::PointerGone);
        assert!(essai(&mut a, touche(Key::Enter, Modifiers::NONE)), "Entrée colle");
        assert!(essai(&mut a, touche(Key::Num1, Modifiers::ALT)), "Alt+1 colle");
        assert!(!essai(&mut a, egui::Event::Copy), "Ctrl+C copie seulement");
        a.sel = a.results.iter().position(|i| *i == secret).unwrap();
        assert!(!essai(&mut a, touche(Key::Enter, Modifiers::NONE)), "secret masqué");
        a.sel = a.results.iter().position(|i| *i == secret).unwrap();
        essai(&mut a, touche(Key::R, Modifiers::COMMAND));
        assert!(essai(&mut a, touche(Key::Enter, Modifiers::NONE)), "secret révélé");
        a.s.coller_direct = false;
        assert!(!essai(&mut a, touche(Key::Enter, Modifiers::NONE)), "réglage : copier seulement");
    }

    /// L'aperçu de la capture suit les retouches : chaque changement donne une texture neuve.
    #[test]
    fn texture_de_l_editeur_neuve() {
        let (ctx, mut a) = app("texture-editeur");
        a.on_job(Job::Shot(Some(Shot { rgba: vec![200; 40 * 40 * 4], w: 40, h: 40 })));
        images(&ctx, &mut a, vec![]);
        let ed = a.editor.as_mut().unwrap();
        ed.tool = Tool::Blur;
        let c = pos2(60.0, 80.0);
        souris(&ctx, &mut a, c - vec2(20.0, 20.0), &[c, c + vec2(5.0, 5.0)]);
        let ed = a.editor.as_ref().unwrap();
        assert_eq!(ed.marks.len(), 1, "flou posé");
        let avant = ed.tex.id();
        let ctrl_z = egui::Event::Key { key: egui::Key::Z, physical_key: Some(egui::Key::Z), pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        images(&ctx, &mut a, vec![ctrl_z]);
        let ed = a.editor.as_ref().unwrap();
        assert!(ed.marks.is_empty());
        assert_ne!(ed.tex.id(), avant, "l'aperçu garde l'ancienne texture");
        // occupé tant que la capture n'est pas enregistrée (Copper ne ferme pas l'appli)
        assert!(a.occupe.is_some());
        a.editor = None;
        images(&ctx, &mut a, vec![]);
        assert!(a.occupe.is_none());
    }

    /// Annoter : tracer, reprendre une marque, la déplacer, annuler, rétablir, supprimer ; texte et numéros.
    #[test]
    fn marques_reprises_et_deplacees() {
        let (ctx, mut a) = app("marques");
        a.on_job(Job::Shot(Some(Shot { rgba: vec![240; 400 * 300 * 4], w: 400, h: 300 })));
        images(&ctx, &mut a, vec![]);
        let touche = |k, modifiers| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers };
        let t = |a: &mut App, k, m| images(&ctx, a, vec![touche(k, m)]);
        let n = |a: &App| a.editor.as_ref().unwrap().marks.len();
        // cadre, puis le prendre par son bord et le déplacer de (30, 20)
        t(&mut a, Key::R, Modifiers::NONE);
        souris(&ctx, &mut a, pos2(60.0, 100.0), &[pos2(160.0, 180.0)]);
        assert_eq!(n(&a), 1);
        let avant = a.editor.as_ref().unwrap().marks[0].a;
        t(&mut a, Key::V, Modifiers::NONE);
        souris(&ctx, &mut a, pos2(60.0, 140.0), &[pos2(75.0, 150.0), pos2(90.0, 160.0)]);
        let m = a.editor.as_ref().unwrap().marks[0].clone();
        assert!(((m.a - avant) - vec2(30.0, 20.0)).length() < 1.0, "{:?} → {:?}", avant, m.a);
        t(&mut a, Key::Z, Modifiers::COMMAND);
        assert_eq!(a.editor.as_ref().unwrap().marks[0].a, avant, "annulé");
        t(&mut a, Key::Y, Modifiers::COMMAND);
        assert_eq!(a.editor.as_ref().unwrap().marks[0], m, "rétabli");
        // deux numéros d'un clic, un texte tapé (R et B restent des lettres), validé par un clic à côté
        t(&mut a, Key::N, Modifiers::NONE);
        souris(&ctx, &mut a, pos2(200.0, 100.0), &[]);
        souris(&ctx, &mut a, pos2(240.0, 100.0), &[]);
        t(&mut a, Key::T, Modifiers::NONE);
        souris(&ctx, &mut a, pos2(200.0, 200.0), &[]);
        images(&ctx, &mut a, vec![touche(Key::B, Modifiers::NONE), egui::Event::Text("Bord".into())]);
        souris(&ctx, &mut a, pos2(60.0, 250.0), &[]);
        let ed = a.editor.as_ref().unwrap();
        assert_eq!(ed.marks.iter().map(|m| m.tool).collect::<Vec<_>>(), [Tool::Rect, Tool::Numero, Tool::Numero, Tool::Texte]);
        assert_eq!(ed.marks[3].texte, "Bord");
        // supprimer la marque choisie
        t(&mut a, Key::V, Modifiers::NONE);
        souris(&ctx, &mut a, pos2(200.0, 100.0), &[]);
        t(&mut a, Key::Delete, Modifiers::NONE);
        assert_eq!(n(&a), 3);
    }

    /// File de collage : les copies s'y rangent dans l'ordre, une copie secrète jamais ; elle se ferme
    /// après la dernière.
    #[test]
    fn file_de_collage() {
        let (_ctx, mut a) = app("file");
        let copie = |a: &mut App, t: &str| a.on_copied(clip::Copied { data: Data::Text(t.into()), src: "essai.exe".into(), title: String::new(), empreinte: 0 });
        copie(&mut a, "avant la file");
        a.basculer_file();
        for t in ["un", "deux", "ghp_abcdefghijklmnopqrstuvwxyz0123456789", "trois"] {
            copie(&mut a, t);
        }
        let textes: Vec<String> = a.file.as_ref().unwrap().iter().map(|i| a.store.as_ref().unwrap().get(*i).unwrap().text.clone()).collect();
        assert_eq!(textes, ["un", "deux", "trois"]);
        for reste in [2, 1] {
            assert_eq!(a.file_suivante(), Ok(true));
            assert_eq!(a.file.as_ref().unwrap().len(), reste);
        }
        assert_eq!(a.file_suivante(), Ok(true));
        assert!(a.file.is_none(), "fermée après la dernière");
        assert_eq!(a.file_suivante(), Ok(false), "plus rien à coller");
    }

    /// Fenêtre rapide : la frappe reçue va à la recherche ; Entrée colle et ferme ; un secret n'est
    /// que copié et la fenêtre reste.
    #[test]
    fn fenetre_rapide() {
        use crate::clavier::Frappe;
        let (_, mut a) = app("rapide");
        for (i, s) in ["facture mars", "recette", "jeton inventé"].iter().enumerate() {
            a.store.as_mut().unwrap().add(Entry { text: (*s).into(), hash: i as u64 + 1, secret: i == 2, t: now(), ..Default::default() });
        }
        let ctx = egui::Context::default();
        a.ouvrir_rapide(&ctx);
        let image = |a: &mut App, f: Vec<Frappe>| {
            let mut events = Vec::new();
            f.into_iter().for_each(|f| a.frappe(f, &mut events));
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), rapide::TAILLE)), events, focused: true, ..Default::default() };
            ctx.run_ui(raw, |ui| a.frame_rapide(ui)).textures_delta.clear();
        };
        image(&mut a, vec![]);
        image(&mut a, vec![]);
        for c in ["f", "a", "c", "t"] {
            image(&mut a, vec![Frappe::Texte(c.into())]);
        }
        assert_eq!(a.rapide.as_ref().unwrap().query, "fact");
        image(&mut a, vec![Frappe::Touche(Key::Enter)]);
        assert!(a.out.coller && a.rapide.as_ref().unwrap().fermer);
        // le secret est en tête : Alt+1 le copie sans le coller
        a.out = Out::default();
        a.ouvrir_rapide(&ctx);
        image(&mut a, vec![]);
        let premier_secret = a.store.as_ref().unwrap().entries.iter().position(|e| e.secret).unwrap();
        image(&mut a, vec![Frappe::Rang(premier_secret)]);
        assert!(!a.out.coller && !a.rapide.as_ref().unwrap().fermer);
        image(&mut a, vec![Frappe::Touche(Key::Escape)]);
        assert!(a.rapide.as_ref().unwrap().fermer);
    }

    /// Suppr puis Ctrl+Z : l'entrée revient à sa place, son image aussi ; passé le délai, l'image est
    /// effacée du disque.
    #[test]
    fn suppression_annulee() {
        let (ctx, mut a) = app("annuler-suppr");
        let rd = store::ImageReader::new(&a.dir).unwrap();
        let st = a.store.as_mut().unwrap();
        st.add(Entry { text: "un".into(), hash: 1, t: now() - 20, ..Default::default() });
        let (im, _) = st.add(Entry { kind: Kind::Image, w: 2, h: 2, hash: 2, t: now() - 10, ocr_done: true, ..Default::default() });
        st.add(Entry { text: "trois".into(), hash: 3, t: now(), ..Default::default() });
        rd.save(im, &[9u8; 16], 2, 2).unwrap();
        images(&ctx, &mut a, vec![]);
        let touche = |k, modifiers| vec![egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers }];
        let ids = |a: &App| a.store.as_ref().unwrap().entries.iter().map(|e| e.id).collect::<Vec<_>>();
        let avant = ids(&a);
        a.sel = 1;
        images(&ctx, &mut a, touche(Key::Delete, Modifiers::NONE));
        assert_eq!(ids(&a).len(), 2);
        images(&ctx, &mut a, touche(Key::Z, Modifiers::COMMAND));
        assert_eq!(ids(&a), avant, "revenue à sa place");
        assert!(rd.load(im).is_ok());
        a.sel = 1;
        images(&ctx, &mut a, touche(Key::Delete, Modifiers::NONE));
        a.supprimees.as_mut().unwrap().1 -= std::time::Duration::from_secs(11);
        images(&ctx, &mut a, vec![]);
        assert!(a.supprimees.is_none() && rd.load(im).is_err(), "délai passé : effacée");
        // relu du disque : toujours supprimée
        let dir = a.dir.clone();
        drop(a);
        assert_eq!(Store::open(&dir).unwrap().entries.len(), 2);
    }

    /// Image en grand : ajustée au départ, la molette zoome vers le pointeur, le double-clic revient.
    #[test]
    fn image_en_grand_zoom() {
        let (ctx, mut a) = app("zoom");
        let id = a.store.as_mut().unwrap().add(Entry { kind: Kind::Image, w: 40, h: 20, hash: 9, t: now(), ..Default::default() }).0;
        let tex = ctx.load_texture("t", egui::ColorImage::filled([40, 20], Color32::RED), egui::TextureOptions::LINEAR);
        a.preview = Some((id, tex));
        a.preview_wanted = id;
        a.detail = true;
        for _ in 0..2 {
            images(&ctx, &mut a, vec![]);
        }
        assert_eq!(a.vue.1, 1.0, "ajustée au départ");
        let centre = pos2(490.0, 300.0);
        images(&ctx, &mut a, vec![egui::Event::PointerMoved(centre)]);
        for _ in 0..4 {
            images(&ctx, &mut a, vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 120.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() }]);
        }
        assert!(a.vue.1 > 1.5, "zoom {}", a.vue.1);
        let click = |p: bool| egui::Event::PointerButton { pos: centre, button: egui::PointerButton::Primary, pressed: p, modifiers: Default::default() };
        for _ in 0..2 {
            images(&ctx, &mut a, vec![click(true)]);
            images(&ctx, &mut a, vec![click(false)]);
        }
        assert_eq!(a.vue.1, 1.0, "double-clic : retour à l'ajustement");
    }

    fn souris(ctx: &egui::Context, a: &mut App, de: egui::Pos2, vers: &[egui::Pos2]) {
        let bouton = |p: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        images(ctx, a, vec![egui::Event::PointerMoved(de)]);
        images(ctx, a, vec![bouton(de, true)]);
        for p in vers {
            images(ctx, a, vec![egui::Event::PointerMoved(*p)]);
        }
        images(ctx, a, vec![bouton(*vers.last().unwrap_or(&de), false)]);
        images(ctx, a, vec![]);
    }

    /// Tableau blanc : rien sur le disque avant l'ouverture ; crayon, annuler / rétablir, texte collé,
    /// gomme, enregistrement ; une image posée survit à sa suppression de l'historique.
    #[test]
    fn tableau_blanc() {
        let (ctx, mut a) = app("planche");
        let dir = a.dir.clone();
        assert!(a.planche.is_none() && !dir.join("tableaux").exists(), "rien de chargé ni créé avant l'ouverture");
        a.ouvrir_planche();
        for _ in 0..3 {
            images(&ctx, &mut a, vec![]);
        }
        let c = a.planche.as_ref().unwrap().canvas.center();
        // crayon : un trait
        souris(&ctx, &mut a, c, &[c + vec2(30.0, 10.0), c + vec2(60.0, -10.0), c + vec2(90.0, 20.0)]);
        assert_eq!(a.planche.as_ref().unwrap().t.items.len(), 1, "un trait");
        // annuler / rétablir (Ctrl+Z, Ctrl+Y)
        let ctrl = |k| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
        images(&ctx, &mut a, vec![ctrl(egui::Key::Z)]);
        assert!(a.planche.as_ref().unwrap().t.items.is_empty(), "annulé");
        images(&ctx, &mut a, vec![ctrl(egui::Key::Y)]);
        assert_eq!(a.planche.as_ref().unwrap().t.items.len(), 1, "rétabli");
        // texte collé à l'endroit du pointeur
        images(&ctx, &mut a, vec![egui::Event::PointerMoved(c + vec2(-100.0, 80.0))]);
        images(&ctx, &mut a, vec![egui::Event::Paste("Note collée".into())]);
        assert_eq!(a.planche.as_ref().unwrap().t.items.len(), 2);
        // gomme : repasser sur le trait l'efface
        a.planche.as_mut().unwrap().outil = planche::Outil::Gomme;
        souris(&ctx, &mut a, c + vec2(20.0, 6.0), &[c + vec2(32.0, 10.0), c + vec2(60.0, -10.0)]);
        let n_traits = a.planche.as_ref().unwrap().t.items.iter().filter(|i| matches!(i.c, crate::tableau::Contenu::Trait { .. })).count();
        assert_eq!(n_traits, 0, "trait effacé");
        // une image de l'historique posée sur le tableau survit à sa suppression de l'historique
        let rd = store::ImageReader::new(&dir).unwrap();
        let st = a.store.as_mut().unwrap();
        let (im, _) = st.add(Entry { kind: Kind::Image, w: 4, h: 2, hash: 77, t: now(), ..Default::default() });
        rd.save(im, &[200u8; 4 * 2 * 4], 4, 2).unwrap();
        let mut pl = a.planche.take().unwrap();
        a.poser_entree(&mut pl, im, pos2(0.0, 0.0));
        a.planche = Some(pl);
        a.store.as_mut().unwrap().delete(im);
        let id_tableau = a.planche.as_ref().unwrap().id;
        a.fin(); // attend les copies et l'enregistrement
        let m = crate::tableau::Magasin::ouvrir(&dir).unwrap();
        let t = m.charger(id_tableau).unwrap();
        let img = t.items.iter().find_map(|i| if let crate::tableau::Contenu::Image { img, .. } = i.c { Some(img) } else { None }).expect("image sur le tableau");
        assert_eq!(m.lire_image(id_tableau, img, None).unwrap().1, 4, "l'image reste, l'historique ne l'a plus");
        assert!(t.items.iter().any(|i| matches!(&i.c, crate::tableau::Contenu::Texte { texte, .. } if texte == "Note collée")));
    }

    /// Snippets enregistrés à part de l'historique ; panneau des QR codes.
    #[test]
    fn snippets_et_panneau_qr() {
        let (ctx, mut a) = app("snipu");
        a.ouvrir_snip(Some("Salut {champ:Nom}".into()));
        for _ in 0..3 {
            images(&ctx, &mut a, vec![]);
        }
        assert!(a.snip.is_some());
        a.snip_flush();
        assert_eq!(crate::snippets::charger(&a.dir).unwrap().len(), 1);
        a.fermer_snip();
        assert!(a.snip.is_none());
        a.on_job(Job::Qr(vec![]));
        assert!(a.qr.is_none(), "rien de trouvé : pas de fenêtre");
        a.on_job(Job::Qr(vec![crate::qr::Trouve { texte: "WIFI:S:x;P:y;;".into(), genre: crate::qr::Genre::Wifi }]));
        for _ in 0..3 {
            images(&ctx, &mut a, vec![]);
        }
        assert!(a.qr.is_some());
    }

    fn app(name: &str) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, store::tests::tmp(name), Arc::new(|_| {}));
        (ctx, a)
    }

    /// Un thème importé passe avant le brun et les coins de Clip, et remplace un fond « Image » sans image.
    /// Thème d'essai : `maquettes\socle-072\Socle` (copié, jamais modifié) ; ignoré s'il manque.
    #[test]
    fn theme_importe_prime_sur_clip() {
        let src = &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\maquettes\socle-072\Socle\themes\Essai.json");
        if !src.exists() {
            return;
        }
        let dir = store::tests::tmp("theme-importe");
        let socle = dir.join("Socle");
        std::fs::create_dir_all(socle.join("themes")).unwrap();
        std::fs::copy(src, socle.join("themes").join("Essai.json")).unwrap();
        let ctx = egui::Context::default();
        let mut s = Settings { ocr: false, ..Default::default() };
        // état de départ de l'utilisateur : fond « Image » sans image, thème sombre, autres coins
        s.apparence.theme = Some(ModeTheme::Sombre);
        s.apparence.arrondi = Some(20);
        s.apparence.fond = Some(serde_json::from_str(r#"{"source":{"type":"image","chemin":""}}"#).unwrap());
        let mut a = App::new(&ctx, s, dir.join("d"), Arc::new(|_| {}));
        a.hab.set_dossier_socle(socle.clone());
        a.hab.set_dossier_cache("ClipTestTheme");
        a.hab.importer_theme(&ctx, &socle.join("themes").join("Essai.json")).expect("import");
        assert_eq!(a.hab.arrondi(), 12);
        assert!(a.hab.apparence.aspect.is_some());
        let chemin = format!("{:?}", a.hab.fond_affiche().source);
        assert!(chemin.contains("image") && !chemin.contains("chemin: \"\""), "fond : {chemin}");
        a.hab_vu = None;
        a.couleurs(&ctx);
        assert_ne!(a.opaque.bg, theme::hex(0x14110D), "le brun de Clip ne doit pas passer avant le thème reçu");
        assert!(a.hab.modifie());
        a.s.apparence = a.hab.apparence.clone();
        assert_eq!(a.s.apparence.arrondi, Some(12));
    }

    /// Démarrage caché avec Windows : une capture arrivait avant toute image dessinée, et était perdue.
    #[test]
    fn capture_avant_la_premiere_image() {
        let (_ctx, mut a) = app("shot");
        a.on_job(Job::Shot(None));
        assert!(!a.out.hide, "une capture annulée ne doit pas refermer la prochaine ouverture");
        a.on_job(Job::Shot(Some(Shot { rgba: vec![255; 16], w: 2, h: 2 })));
        assert!(a.editing());
    }

    #[test]
    fn la_selection_suit_son_entree() {
        let (_ctx, mut a) = app("sel");
        let add = |a: &mut App, s: &str| a.store.as_mut().unwrap().add(Entry { text: s.into(), hash: store::hash(s.as_bytes()), t: now(), ..Default::default() }).0;
        let un = add(&mut a, "un");
        add(&mut a, "deux");
        a.refresh();
        a.sel = 1;
        add(&mut a, "trois");
        a.refresh();
        assert_eq!(a.selected().unwrap().id, un);
    }

    /// Vue du jour : seulement les entrées du jour, ← pour la veille, recherche dans tout
    /// l'historique par pertinence (les épingles d'abord), « Épinglés » sur tous les jours.
    #[test]
    fn jours_et_recherche() {
        let (_ctx, mut a) = app("jours");
        let auj = chrono::Local::now().date_naive();
        let hier_t = cartes::debut(auj) - 3600;
        let st = a.store.as_mut().unwrap();
        let (vieux, _) = st.add(Entry { text: "facture hier".into(), hash: 1, t: hier_t, pinned: true, ..Default::default() });
        let (neuf, _) = st.add(Entry { text: "facture aujourd'hui".into(), hash: 2, t: now(), ..Default::default() });
        a.refresh();
        assert_eq!(a.results, vec![neuf], "aujourd'hui seulement");
        assert_eq!(a.comptes[0], 1);
        assert_eq!(a.comptes[5], 1, "épingles comptées sur tout l'historique");
        a.changer_jour(true);
        a.refresh();
        assert_eq!(a.results, vec![vieux], "la veille");
        a.changer_jour(false);
        a.refresh();
        assert_eq!(a.jour_vu, None, "retour à aujourd'hui");
        a.query = "facture".into();
        a.refresh();
        assert_eq!(a.results, vec![vieux, neuf], "à mot égal, l'épingle d'abord");
        assert_eq!(a.sections.len(), 1, "une seule liste, sans titres de jours");
        a.store.as_mut().unwrap().update(vieux, false, |e| e.pinned = false);
        a.refresh();
        assert_eq!(a.results, vec![neuf, vieux], "puis le plus récent");
        a.store.as_mut().unwrap().update(vieux, false, |e| e.pinned = true);
        a.query.clear();
        a.filter = 5;
        a.refresh();
        assert_eq!(a.results, vec![vieux], "épingles de tous les jours");
    }

    #[test]
    fn liens_reconnus() {
        assert!(is_link("https://exemple.fr/a?b=1"));
        assert!(is_link("  www.exemple.fr "));
        assert!(!is_link("voir https://exemple.fr"));
        assert!(!is_link("bonjour"));
    }

    #[test]
    fn dropfiles_format() {
        let b = crate::drag::dropfiles(&[PathBuf::from(r"C:\a.png"), PathBuf::from(r"C:\b c.png")]);
        assert_eq!(&b[..4], &20i32.to_le_bytes());
        assert_eq!(&b[16..20], &1i32.to_le_bytes(), "chemins en UTF-16");
        assert_eq!(b.len(), 20 + (8 + 1 + 10 + 1 + 1) * 2);
        assert!(b.ends_with(&[0, 0, 0, 0]));
    }

    /// Multi-sélection : textes fusionnés dans l'ordre du clic, images exportées en PNG puis effacées au redémarrage.
    #[test]
    fn selection_multiple() {
        let dir = store::tests::tmp("multi");
        let wake: Wake = Arc::new(|_| {});
        let ctx = egui::Context::default();
        let mut a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, dir.clone(), wake.clone());
        let st = a.store.as_mut().unwrap();
        let (x, _) = st.add(Entry { text: "un".into(), hash: 1, t: now(), ..Default::default() });
        let (y, _) = st.add(Entry { text: "deux".into(), hash: 2, t: now(), ..Default::default() });
        let (text, files) = a.gather(&[y, x]).unwrap();
        assert_eq!(text.as_deref(), Some("deux\nun"));
        assert!(files.is_empty());
        // image : PNG lisible écrit sous glisser\
        let rd = store::ImageReader::new(&dir).unwrap();
        let st = a.store.as_mut().unwrap();
        let (im, _) = st.add(Entry { kind: Kind::Image, w: 2, h: 2, hash: 3, t: now(), ..Default::default() });
        rd.save(im, &[255u8; 16], 2, 2).unwrap();
        let (_, files) = a.gather(&[im]).unwrap();
        assert_eq!(files.len(), 1);
        assert!(files[0].starts_with(dir.join("glisser")) && image::open(&files[0]).is_ok());
        drop(a);
        let _a = App::new(&ctx, Settings { ocr: false, ..Default::default() }, dir.clone(), wake);
        assert!(!dir.join("glisser").exists(), "fichiers temporaires nettoyés");
    }
}

/// Journal de démonstration pour les captures et les mesures (jamais celui de l'utilisateur) :
/// `MEMOIRE_DEMO_DIR=<dossier> cargo test --release journal_de_demo -- --ignored`.
/// Images dessinées par le test ; textes fictifs (en anglais).
#[cfg(test)]
mod demo {
    use super::*;

    #[test]
    #[ignore]
    fn journal_de_demo() {
        let Some(dir) = std::env::var_os("MEMOIRE_DEMO_DIR").map(PathBuf::from) else { return };
        assert!(!dir.starts_with(socle::paths::cache_dir("Memoire")) && !dir.starts_with(socle::paths::cache_dir("Clip")), "jamais le vrai journal");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut st = Store::open(&dir).unwrap();
        let rd = store::ImageReader::new(&dir).unwrap();
        // images inventées : dégradé et formes, écrites dans le dossier de démonstration
        let mur = |_: &str, f: &str| {
            let (c1, c2) = match f { "a" => ([40u8, 90, 160], [230u8, 180, 90]), "b" => ([30, 120, 90], [200, 230, 200]), _ => ([120, 60, 140], [240, 150, 130]) };
            let im = image::RgbImage::from_fn(960, 600, |x, y| {
                let k = (x + y) as f32 / 1560.0;
                let m = |i: usize| (c1[i] as f32 * (1.0 - k) + c2[i] as f32 * k) as u8;
                let (dx, dy) = (x as i32 - 480, y as i32 - 300);
                if dx * dx + dy * dy < 130 * 130 || (x > 60 && x < 300 && y > 400 && y < 540) { image::Rgb([245, 245, 240]) } else { image::Rgb([m(0), m(1), m(2)]) }
            });
            let p = dir.join(format!("demo-{f}.png"));
            im.save(&p).unwrap();
            p
        };
        // fausse capture « document » : le texte que l'OCR est censé avoir lu y est vraiment dessiné
        let diapo = |f: &str, titre: &str, lignes: &[&str]| {
            use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
            let (w, h) = (960usize, 600usize);
            let ctx = egui::Context::default();
            theme::install_fonts_with(&ctx, theme::FontOptions { bold: true, ..Default::default() });
            let mut rendu = EguiSoftwareRender::new(ColorFieldOrder::Bgra);
            let mut px = vec![[0u8; 4]; w * h];
            // deux images : les polices installées ne servent qu'à partir de la suivante
            for _ in 0..2 {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32))), ..Default::default() };
            let out = ctx.run_ui(raw, |ui| {
                let p = ui.ctx().layer_painter(egui::LayerId::background());
                let encre = egui::Color32::from_rgb(34, 38, 52);
                p.rect_filled(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32)), 0.0, egui::Color32::from_rgb(246, 244, 238));
                p.rect_filled(egui::Rect::from_min_size(egui::pos2(70.0, 84.0), egui::vec2(12.0, 76.0)), 4.0, egui::Color32::from_rgb(92, 110, 200));
                p.text(egui::pos2(106.0, 122.0), egui::Align2::LEFT_CENTER, titre, egui::FontId::proportional(72.0), encre);
                for (i, l) in lignes.iter().enumerate() {
                    p.text(egui::pos2(110.0, 250.0 + i as f32 * 92.0), egui::Align2::LEFT_CENTER, l, egui::FontId::proportional(54.0), encre);
                }
            });
            let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
            rendu.render(&mut BufferMutRef::new(&mut px, w, h), &prims, &out.textures_delta, out.pixels_per_point);
            }
            let im = image::RgbImage::from_fn(w as u32, h as u32, |x, y| {
                let c = px[y as usize * w + x as usize];
                image::Rgb([c[2], c[1], c[0]])
            });
            let p = dir.join(format!("demo-{f}.png"));
            im.save(&p).unwrap();
            p
        };
        let t0 = now();
        let auj = cartes::debut(chrono::Local::now().date_naive());
        // (minutes avant maintenant, texte, épinglé, secret, image, source)
        let mut n = 0u64;
        let mut ajoute = |st: &mut Store, min: i64, texte: &str, epingle: bool, secret: bool, image: Option<(PathBuf, &str)>, src: &str| {
            n += 1;
            // aujourd'hui : jamais avant minuit (sinon l'entrée glisserait à hier)
            let t = if min < 24 * 60 { (t0 - min * 60).max(auj + 60 + n as i64) } else { t0 - min * 60 };
            let mut e = Entry { t, created: t, src: src.into(), pinned: epingle, secret, hash: 1000 + n, ..Default::default() };
            match image {
                Some((p, ocr)) => {
                    let img = socle::images::thumbnail(&p, 1600, &socle::Cancel::new()).unwrap();
                    let (w, h) = img.dimensions();
                    e.kind = Kind::Image;
                    e.w = w;
                    e.h = h;
                    e.text = ocr.into();
                    e.ocr_done = true;
                    let (id, _) = st.add(e);
                    let raw = img.into_raw();
                    let size = rd.save(id, &raw, w, h).unwrap();
                    rd.thumb_from(id, &raw, w, h).unwrap();
                    st.update(id, false, |e| e.size = size);
                }
                None if texte.starts_with("C:\\") => {
                    e.kind = Kind::Files;
                    e.text = texte.into();
                    e.size = texte.len() as u64;
                    st.add(e);
                }
                None => {
                    e.text = texte.into();
                    e.size = texte.len() as u64;
                    st.add(e);
                }
            }
        };
        // du plus ancien au plus récent (l'historique met le dernier ajout en tête)
        for (j, l) in [(6, "Groceries: bread, coffee, tomatoes"), (5, "https://www.rust-lang.org/learn"), (4, "cargo build --release")] {
            ajoute(&mut st, j * 1440 + 300, l, false, false, None, "notes.exe");
        }
        for (k, l) in ["https://github.com/emilk/egui/releases", "npm run build", "Dentist appointment Tuesday 4:30 PM", "{\"city\": \"Austin\", \"zip\": 73301}", "C:\\Projects\\demo\\budget-2027.xlsx"].iter().enumerate() {
            ajoute(&mut st, 2 * 1440 + 200 - k as i64 * 30, l, false, false, None, "browser.exe");
        }
        ajoute(&mut st, 1440 + 400, "", false, false, Some((mur("", "b"), "")), "Capture");
        for (k, l) in ["Thanks for the feedback, I'll look at it tomorrow morning.", "https://doc.rust-lang.org/std/collections/struct.HashMap.html", "git checkout -b theme-colors", "C:\\Projects\\demo\\meeting-notes.docx", "Case number: 2027-0412-B"].iter().enumerate() {
            ajoute(&mut st, 1440 + 300 - k as i64 * 40, l, false, false, None, "editor.exe");
        }
        ajoute(&mut st, 200, "12 Elm Street, Springfield (fictional address)", false, false, None, "mail.exe");
        ajoute(&mut st, 130, "cargo test --release --features full", false, false, None, "terminal.exe");
        ajoute(&mut st, 120, "https://files.community", false, false, None, "browser.exe");
        ajoute(&mut st, 70, "", false, false, Some((mur("", "c"), "")), "browser.exe");
        ajoute(&mut st, 60, "C:\\Projects\\demo\\Q3 report.docx\nC:\\Projects\\demo\\appendix.pdf", false, false, None, "files.exe");
        ajoute(&mut st, 31, "{\"id\": 42, \"status\": \"ok\", \"retries\": 3}", false, false, None, "editor.exe");
        ajoute(&mut st, 20, "ghp_Example0Fake1Token2ForDemo3Only", false, true, None, "terminal.exe");
        ajoute(&mut st, 15, "Lunch with Tom on the 14th, 12:30: bring the blue folder.", true, false, None, "chat.exe");
        ajoute(&mut st, 12, "", false, false, Some((diapo("a", "Team meeting agenda", &["•  Mockups", "•  Background choice", "•  Startup times"]), "Team meeting agenda\n• Mockups\n• Background choice\n• Startup times")), "Capture");
        ajoute(&mut st, 5, "git push origin theme-colors", false, false, None, "terminal.exe");
        ajoute(&mut st, 2, "https://doc.rust-lang.org/book/ch16-00-concurrency.html", false, false, None, "browser.exe");
        assert!(st.entries.len() > 20);
    }
}
