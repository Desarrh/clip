//! Historique : un journal chiffré en ajout seul (`journal.bin`), relu en entier au démarrage.
//! Chaque enregistrement = [u32 longueur][nonce + JSON chiffré]. Une modification ajoute une nouvelle
//! version de l'entrée ; le journal est réécrit (compacté) quand il contient trop de versions mortes.
//! Un passage abîmé est sauté : le journal d'origine est gardé à côté (`journal.abime-….bin`).
//! Images : `img/<id>.bin`, PNG chiffré. Statistiques (comptes seulement, sans contenu) : `stats.json`.

use crate::crypt::Crypt;
use serde::{Deserialize, Serialize};
use socle::tr;
use std::collections::{BTreeMap, HashSet};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Text,
    Image,
    Files,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    /// texte copié, chemins (un par ligne) ou texte reconnu sur l'image
    pub text: String,
    /// dernière utilisation (secondes Unix)
    pub t: i64,
    pub created: i64,
    /// exe d'origine (« code.exe »), ou « Capture »
    pub src: String,
    pub pinned: bool,
    pub secret: bool,
    pub w: u32,
    pub h: u32,
    /// octets sur le disque (image) ou du texte
    pub size: u64,
    pub ocr_done: bool,
    /// fichier PNG enregistré (capture), pour « Afficher dans l'explorateur »
    pub path: String,
    pub hash: u64,
}

impl Entry {
    /// Montrée en points tant qu'on ne la révèle pas. Une image où l'on a lu un secret reste visible :
    /// elle est seulement hors de la recherche, de `--chercher` et de Win+V.
    pub fn masquee(&self) -> bool {
        self.secret && self.kind != Kind::Image
    }
}

#[derive(Serialize, Deserialize)]
enum Op {
    Put(Entry),
    Del(u64),
}

pub struct Store {
    dir: PathBuf,
    crypt: Crypt,
    file: std::fs::File,
    /// taille du journal en règle : ce qui dépasse vient d'une écriture interrompue
    fin: u64,
    /// enregistrements que le disque a refusés, réessayés à l'écriture suivante
    attente: Vec<u8>,
    /// longs textes remontés en tête, pas encore réécrits au journal (voir `remonter`)
    remontees: HashSet<u64>,
    /// le disque refuse d'écrire (déjà dit une fois)
    en_panne: bool,
    /// à montrer une fois à l'utilisateur
    alerte: Option<String>,
    /// triées du plus récent au plus ancien
    pub entries: Vec<Entry>,
    /// entrées supprimées dont l'image n'est peut-être pas encore effacée
    supprimes: HashSet<u64>,
    ops: usize,
    next_id: u64,
    /// incrémenté à chaque changement
    pub generation: u64,
    /// entrées changées ou parties depuis `prendre_changements`
    changees: Vec<u64>,
    /// essais : octets acceptés avant un « disque plein »
    #[cfg(test)]
    pub place: Option<usize>,
}

/// Ce qu'on a pu relire d'un journal.
struct Lecture {
    map: BTreeMap<u64, Entry>,
    supprimes: HashSet<u64>,
    ops: usize,
    /// octet qui suit le dernier enregistrement lisible
    fin: usize,
    /// passages illisibles au milieu, puis (ou) des octets en trop à la fin
    trous: usize,
    reste: bool,
}

/// Longueur de l'enregistrement qui commencerait en `i`, si elle est possible.
fn longueur(d: &[u8], i: usize) -> Option<usize> {
    let n = u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?) as usize;
    (n >= 28 && n <= d.len() - i - 4).then_some(n)
}

/// Trois enregistrements s'enchaînent à partir de `i` (ou jusqu'à la fin du fichier).
fn enchaine(d: &[u8], mut i: usize) -> bool {
    for _ in 0..3 {
        if i == d.len() {
            return true;
        }
        let Some(n) = longueur(d, i) else { return false };
        i += 4 + n;
    }
    true
}

/// Relit le journal ; après un passage illisible, reprend à l'enregistrement lisible suivant.
fn relire(d: &[u8], crypt: &Crypt) -> Lecture {
    let mut l = Lecture { map: BTreeMap::new(), supprimes: HashSet::new(), ops: 0, fin: 0, trous: 0, reste: false };
    let (mut i, mut perdu) = (0usize, false);
    while i < d.len() {
        // en terrain perdu, n'essayer de déchiffrer que ce qui ressemble à un vrai début
        let n = longueur(d, i).filter(|&n| !perdu || n <= 1 << 16 || enchaine(d, i));
        let Some(clair) = n.and_then(|n| crypt.open_box(&d[i + 4..i + 4 + n]).ok()) else {
            perdu = true;
            i += 1;
            continue;
        };
        l.trous += std::mem::take(&mut perdu) as usize;
        match serde_json::from_slice::<Op>(&clair) {
            Ok(Op::Put(e)) => {
                l.map.insert(e.id, e);
            }
            Ok(Op::Del(id)) => {
                l.map.remove(&id);
                l.supprimes.insert(id);
            }
            Err(_) => {} // écrit par une version plus récente
        }
        l.ops += 1;
        i += 4 + n.unwrap_or(0);
        l.fin = i;
    }
    l.reste = perdu;
    l
}

/// Garde une copie du journal avant d'en retirer quoi que ce soit (les trois dernières).
fn garder_copie(dir: &Path) -> Result<(), String> {
    let nom = format!("journal.abime-{}.bin", chrono::Local::now().format("%Y%m%d-%H%M%S"));
    std::fs::copy(dir.join("journal.bin"), dir.join(nom)).map_err(|e| tr!("journal : {e}", e = e))?;
    let mut v = copies(dir);
    v.sort();
    while v.len() > 3 {
        let _ = std::fs::remove_file(v.remove(0));
    }
    Ok(())
}

fn copies(dir: &Path) -> Vec<PathBuf> {
    let Ok(d) = std::fs::read_dir(dir) else { return Vec::new() };
    d.flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("journal.abime-"))).collect()
}

/// Met de côté un historique illisible (`ancien-…\`) pour repartir de zéro ; rien n'est effacé.
pub fn mettre_de_cote(dir: &Path) -> Result<PathBuf, String> {
    let vers = dir.join(format!("ancien-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&vers).map_err(|e| tr!("dossier {d} : {e}", d = vers.display(), e = e))?;
    // la clé en dernier : tant qu'elle est là, une interruption laisse un historique lisible
    for n in ["journal.bin", "img", "tableaux", "snippets.bin", "cle.bin"] {
        let de = dir.join(n);
        if de.exists() {
            std::fs::rename(&de, vers.join(n)).map_err(|e| tr!("dossier {d} : {e}", d = de.display(), e = e))?;
        }
    }
    Ok(vers)
}

pub const MAX_TEXT: usize = 1 << 20;

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Empreinte d'une image copiée (ses pixels et ses dimensions).
pub fn hash_image(rgba: &[u8], w: u32, h: u32) -> u64 {
    hash(rgba) ^ ((w as u64) << 32 | h as u64)
}

/// FNV-1a : dédoublonnage des copies identiques
pub fn hash(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3))
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        Self::open_with(dir, true)
    }

    /// Lecture seule (CLI pendant que l'app tourne) : ni création, ni compaction, ni écriture.
    pub fn open_read(dir: &Path) -> Result<Self, String> {
        if !dir.join("cle.bin").exists() || !dir.join("journal.bin").exists() {
            return Err(tr!("historique vide").into());
        }
        Self::open_with(dir, false)
    }

    fn open_with(dir: &Path, write: bool) -> Result<Self, String> {
        if write {
            std::fs::create_dir_all(dir.join("img")).map_err(|e| tr!("dossier {d} : {e}", d = dir.display(), e = e))?;
        }
        let crypt = Crypt::open(&dir.join("cle.bin"))?;
        let path = dir.join("journal.bin");
        // un journal illisible n'est pas un journal vide : on repartirait des mêmes ids et on écraserait les images
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(tr!("journal : {e}", e = e)),
        };
        let l = relire(&data, &crypt);
        // rien de lisible alors qu'un enregistrement entier est là : mauvaise clé, ou fichier détruit.
        // Repartir de zéro reprendrait les mêmes numéros et écraserait les images.
        if l.ops == 0 && longueur(&data, 0).is_some() {
            return Err(tr!("journal illisible avec cette clé").into());
        }
        let abime = l.trous > 0 || l.reste;
        let mut entries: Vec<Entry> = l.map.into_values().collect();
        entries.sort_by(|a, b| b.t.cmp(&a.t).then(b.id.cmp(&a.id)));
        // image annoncée mais jamais enregistrée (arrêt brutal pendant l'écriture)
        if write {
            entries.retain_mut(|e| {
                if e.kind == Kind::Image && e.size == 0 {
                    e.size = img_path(dir, e.id).metadata().map_or(0, |m| m.len());
                    return e.size > 0;
                }
                true
            });
        }
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        let file = if write { std::fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&path) } else { std::fs::File::open(&path) }.map_err(|e| tr!("journal : {e}", e = e))?;
        let mut s = Store {
            dir: dir.to_path_buf(),
            crypt,
            file,
            fin: l.fin as u64,
            attente: Vec::new(),
            remontees: HashSet::new(),
            en_panne: false,
            alerte: None,
            entries,
            supprimes: l.supprimes,
            ops: l.ops,
            next_id,
            generation: 1,
            changees: Vec::new(),
            #[cfg(test)]
            place: None,
        };
        if write && abime {
            garder_copie(dir)?;
            if l.trous > 0 {
                s.alerte = Some(tr!("Historique abîmé : {n} entrées retrouvées", n = s.entries.len()));
                s.compact()?; // sinon tout ce qui suit le trou serait perdu pour une version plus ancienne
            } else {
                // fin tronquée (coupure pendant une écriture) : à retirer, on écrira derrière
                s.file.set_len(s.fin).map_err(|e| tr!("journal : {e}", e = e))?;
            }
        } else if write && (s.ops > 1000 && s.ops > s.entries.len() * 2 || s.gonfle()) {
            let _ = s.compact();
        }
        Ok(s)
    }

    fn write(&mut self, op: &Op) {
        self.write_all(std::slice::from_ref(op));
    }

    /// Une seule écriture sur le disque, quel que soit le nombre d'opérations.
    fn write_all(&mut self, ops: &[Op]) {
        for op in ops {
            let id = match op {
                Op::Put(e) => e.id,
                Op::Del(id) => *id,
            };
            self.changees.push(id);
            self.remontees.remove(&id);
            let Ok(json) = serde_json::to_vec(op) else { continue };
            let sealed = self.crypt.seal(&json);
            self.attente.extend((sealed.len() as u32).to_le_bytes());
            self.attente.extend(sealed);
            self.ops += 1;
        }
        self.generation += 1;
        self.reessayer();
    }

    /// Écrit ce que le disque a refusé jusqu'ici. Une écriture partielle est reprise au même endroit :
    /// elle ne rend jamais illisible ce qui suit.
    pub fn reessayer(&mut self) -> bool {
        if self.attente.is_empty() {
            return true;
        }
        let r = self.file.seek(SeekFrom::Start(self.fin)).and_then(|_| {
            #[cfg(test)]
            if let Some(p) = self.place.filter(|p| *p < self.attente.len()) {
                self.file.write_all(&self.attente[..p])?;
                return Err(std::io::Error::other("disque plein"));
            }
            self.file.write_all(&self.attente)
        });
        match r {
            Ok(()) => {
                self.fin += self.attente.len() as u64;
                self.attente.clear();
                self.en_panne = false;
                true
            }
            Err(e) => {
                let _ = self.file.set_len(self.fin);
                if !std::mem::replace(&mut self.en_panne, true) {
                    self.alerte = Some(tr!("Historique non enregistré : {e}", e = e));
                }
                false
            }
        }
    }

    /// Le disque refuse d'écrire : l'historique affiché n'est pas encore à l'abri.
    pub fn en_panne(&self) -> bool {
        self.en_panne
    }

    pub fn prendre_changements(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.changees)
    }

    /// Change le drapeau « secret » de plusieurs entrées d'un coup.
    pub fn reclasser(&mut self, secret: impl Fn(&Entry) -> bool) -> usize {
        let mut ops = Vec::new();
        for e in self.entries.iter_mut() {
            let s = secret(e);
            if s != e.secret {
                e.secret = s;
                ops.push(Op::Put(e.clone()));
            }
        }
        if !ops.is_empty() {
            self.write_all(&ops);
        }
        ops.len()
    }

    pub fn prendre_alerte(&mut self) -> Option<String> {
        self.alerte.take()
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    /// Ajoute ou remonte une entrée. Une copie identique à une entrée existante la remonte en tête.
    /// Renvoie l'id et `true` si c'est une nouvelle entrée.
    pub fn add(&mut self, mut e: Entry) -> (u64, bool) {
        if let Some(pos) = self.entries.iter().position(|x| x.hash == e.hash && x.kind == e.kind) {
            let mut old = self.entries.remove(pos);
            old.t = e.t;
            if !e.src.is_empty() {
                old.src = e.src;
            }
            let id = old.id;
            self.en_tete(old);
            return (id, false);
        }
        if e.id == 0 {
            e.id = self.new_id();
        }
        let id = e.id;
        self.write(&Op::Put(e.clone()));
        self.entries.insert(0, e);
        (id, true)
    }

    /// Remet une entrée en tête : elle vient de resservir.
    pub fn remonter(&mut self, id: u64) {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else { return };
        let mut e = self.entries.remove(pos);
        e.t = now();
        self.en_tete(e);
    }

    /// Un long texte n'est pas réécrit en entier à chaque fois : sa nouvelle date attend `noter_remontees`.
    /// Un arrêt brutal ne perd que cette date.
    fn en_tete(&mut self, e: Entry) {
        if e.text.len() > 4096 {
            self.remontees.insert(e.id);
            self.changees.push(e.id);
            self.generation += 1;
        } else {
            self.write(&Op::Put(e.clone()));
        }
        self.entries.insert(0, e);
    }

    /// Écrit les dates en attente : de temps en temps, et en quittant.
    pub fn noter_remontees(&mut self) {
        let ids = std::mem::take(&mut self.remontees);
        let ops: Vec<Op> = self.entries.iter().filter(|e| ids.contains(&e.id)).map(|e| Op::Put(e.clone())).collect();
        if !ops.is_empty() {
            self.write_all(&ops);
        }
    }

    /// Le journal pèse bien plus que ce qu'il contient encore.
    pub fn gonfle(&self) -> bool {
        let vivant: u64 = self.entries.iter().map(|e| e.text.len() as u64 + 300).sum();
        self.fin > 3 * vivant + (8 << 20)
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Modifie une entrée (épingle, OCR…) ; `bump` la remonte en tête.
    pub fn update(&mut self, id: u64, bump: bool, f: impl FnOnce(&mut Entry)) {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else { return };
        let mut e = self.entries.remove(pos);
        f(&mut e);
        if bump {
            e.t = now();
        }
        self.write(&Op::Put(e.clone()));
        if bump { self.entries.insert(0, e) } else { self.entries.insert(pos, e) }
    }

    #[cfg(test)]
    pub fn delete(&mut self, id: u64) {
        if let Some(e) = self.retirer(id) {
            self.effacer_image(&e);
        }
    }

    /// Supprime l'entrée du journal, sans toucher à son image (voir `remettre`).
    pub fn retirer(&mut self, id: u64) -> Option<Entry> {
        let pos = self.entries.iter().position(|e| e.id == id)?;
        self.write(&Op::Del(id));
        Some(self.entries.remove(pos))
    }

    /// Annule `retirer` : l'entrée reprend sa place dans l'ordre du temps.
    pub fn remettre(&mut self, e: Entry) {
        self.write(&Op::Put(e.clone()));
        let pos = self.entries.partition_point(|x| (x.t, x.id) > (e.t, e.id));
        self.entries.insert(pos, e);
    }

    pub fn effacer_image(&self, e: &Entry) {
        if e.kind == Kind::Image {
            let _ = std::fs::remove_file(self.img_path(e.id));
            let _ = std::fs::remove_file(self.dir.join("img").join(format!("{}.t.bin", e.id)));
        }
    }

    fn img_path(&self, id: u64) -> PathBuf {
        img_path(&self.dir, id)
    }

    pub fn load_image(&self, id: u64) -> Result<(Vec<u8>, u32, u32), String> {
        load_image(&self.crypt, &self.dir, id)
    }

    /// Le PNG tel qu'il est gardé (déchiffré, pas décodé) : pour l'écrire dans un fichier.
    pub fn png(&self, id: u64) -> Result<Vec<u8>, String> {
        png(&self.crypt, &self.dir, id)
    }

    /// L'image est bien sur le disque.
    pub fn a_image(&self, id: u64) -> bool {
        self.img_path(id).exists()
    }

    /// Réécrit le journal avec les seules entrées vivantes.
    pub fn compact(&mut self) -> Result<(), String> {
        let mut buf = Vec::new();
        for e in self.entries.iter().rev() {
            let Ok(json) = serde_json::to_vec(&Op::Put(e.clone())) else { continue };
            let sealed = self.crypt.seal(&json);
            buf.extend((sealed.len() as u32).to_le_bytes());
            buf.extend(sealed);
        }
        let path = self.dir.join("journal.bin");
        socle::paths::write_atomic(&path, &buf)?;
        self.file = std::fs::OpenOptions::new().read(true).write(true).open(&path).map_err(|e| tr!("journal : {e}", e = e))?;
        self.fin = buf.len() as u64;
        self.attente.clear();
        self.remontees.clear();
        self.en_panne = false;
        self.ops = self.entries.len();
        Ok(())
    }

    /// Rétention : textes et fichiers plus vieux que `text_days`, images plus vieilles que `img_days`,
    /// puis les plus vieilles images tant qu'elles dépassent `max_bytes` à elles toutes. Les épingles
    /// et les textes ne paient jamais la place prise par les images.
    pub fn prune(&mut self, text_days: i64, img_days: i64, max_bytes: u64) -> usize {
        let t = now();
        let mut gone: HashSet<u64> = self
            .entries
            .iter()
            .filter(|e| !e.pinned && t - e.t > 86400 * if e.kind == Kind::Image { img_days } else { text_days })
            .map(|e| e.id)
            .collect();
        let mut total: u64 = self.entries.iter().filter(|e| e.kind == Kind::Image && !gone.contains(&e.id)).map(|e| e.size).sum();
        for e in self.entries.iter().rev().filter(|e| e.kind == Kind::Image && !e.pinned) {
            if total <= max_bytes {
                break;
            }
            if gone.insert(e.id) {
                total = total.saturating_sub(e.size);
            }
        }
        if gone.is_empty() {
            return 0;
        }
        let ops: Vec<Op> = gone.iter().map(|i| Op::Del(*i)).collect();
        self.write_all(&ops);
        let (partis, restent) = std::mem::take(&mut self.entries).into_iter().partition(|e| gone.contains(&e.id));
        self.entries = restent;
        let partis: Vec<Entry> = partis;
        partis.iter().for_each(|e| self.effacer_image(e));
        gone.len()
    }

    /// Ménage du dossier des images, à lancer sur un fil de fond.
    pub fn menage(&self, img_days: i64) -> Menage {
        Menage {
            dir: self.dir.clone(),
            vivantes: self.entries.iter().filter(|e| e.kind == Kind::Image).map(|e| e.id).collect(),
            supprimes: self.supprimes.clone(),
            limite: self.next_id,
            jours: img_days,
        }
    }
}

/// Images qui n'ont plus d'entrée : celles qu'on a supprimées partent tout de suite, les autres (journal
/// abîmé par une ancienne version, arrêt brutal) à l'âge où une image serait partie de toute façon.
pub struct Menage {
    dir: PathBuf,
    vivantes: HashSet<u64>,
    supprimes: HashSet<u64>,
    /// numéros donnés depuis : pas à nous
    limite: u64,
    jours: i64,
}

impl Menage {
    pub fn faire(&self) -> usize {
        let age = |p: &Path| p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_secs() as i64 / 86400);
        let mut n = 0;
        for f in std::fs::read_dir(self.dir.join("img")).into_iter().flatten().flatten() {
            let p = f.path();
            let Some(id) = f.file_name().to_string_lossy().split('.').next().and_then(|x| x.parse::<u64>().ok()) else { continue };
            if !self.vivantes.contains(&id) && id < self.limite && (self.supprimes.contains(&id) || age(&p) > self.jours) {
                n += std::fs::remove_file(&p).is_ok() as usize;
            }
        }
        for p in copies(&self.dir) {
            if age(&p) > 30 {
                let _ = std::fs::remove_file(p);
            }
        }
        n
    }
}

fn img_path(dir: &Path, id: u64) -> PathBuf {
    dir.join("img").join(format!("{id}.bin"))
}

fn png(c: &Crypt, dir: &Path, id: u64) -> Result<Vec<u8>, String> {
    let data = std::fs::read(img_path(dir, id)).map_err(|e| tr!("image introuvable : {e}", e = e))?;
    c.open_box(&data)
}

fn load_image(c: &Crypt, dir: &Path, id: u64) -> Result<(Vec<u8>, u32, u32), String> {
    let png = png(c, dir, id)?;
    let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|e| tr!("image abîmée : {e}", e = e))?.to_rgba8();
    let (w, h) = img.dimensions();
    Ok((img.into_raw(), w, h))
}

/// Lecture et écriture des images depuis un autre thread (même clé que le journal).
pub struct ImageReader {
    dir: PathBuf,
    crypt: Crypt,
}

impl ImageReader {
    pub fn new(dir: &Path) -> Result<Self, String> {
        Ok(ImageReader { dir: dir.to_path_buf(), crypt: Crypt::open(&dir.join("cle.bin"))? })
    }

    pub fn load(&self, id: u64) -> Result<(Vec<u8>, u32, u32), String> {
        load_image(&self.crypt, &self.dir, id)
    }

    pub fn png(&self, id: u64) -> Result<Vec<u8>, String> {
        png(&self.crypt, &self.dir, id)
    }

    fn thumb_path(&self, id: u64) -> PathBuf {
        self.dir.join("img").join(format!("{id}.t.bin"))
    }

    /// Miniature (360 px au plus) depuis le cache, sinon calculée depuis l'image et mise en cache.
    pub fn thumb(&self, id: u64) -> Result<(Vec<u8>, u32, u32), String> {
        if let Ok(data) = std::fs::read(self.thumb_path(id)) {
            if let Ok(png) = self.crypt.open_box(&data) {
                if let Ok(img) = image::load_from_memory_with_format(&png, image::ImageFormat::Png) {
                    let img = img.to_rgba8();
                    let (w, h) = img.dimensions();
                    return Ok((img.into_raw(), w, h));
                }
            }
        }
        let (rgba, w, h) = self.load(id)?;
        self.thumb_from(id, &rgba, w, h)
    }

    pub fn thumb_from(&self, id: u64, rgba: &[u8], w: u32, h: u32) -> Result<(Vec<u8>, u32, u32), String> {
        let img = image::RgbaImage::from_raw(w, h, rgba.to_vec()).ok_or(tr!("image incohérente"))?;
        let k = (360.0 / w.max(h) as f32).min(1.0);
        let (tw, th) = (((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1));
        let t = image::imageops::thumbnail(&img, tw, th);
        let mut png = Vec::new();
        t.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| tr!("PNG : {e}", e = e))?;
        let _ = socle::paths::write_atomic(&self.thumb_path(id), &self.crypt.seal(&png));
        Ok((t.into_raw(), tw, th))
    }

    /// Enregistre l'image (PNG chiffré) ; renvoie sa taille sur le disque.
    pub fn save(&self, id: u64, rgba: &[u8], w: u32, h: u32) -> Result<u64, String> {
        use image::ImageEncoder;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new_with_quality(&mut png, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive)
            .write_image(rgba, w, h, image::ExtendedColorType::Rgba8)
            .map_err(|e| tr!("PNG : {e}", e = e))?;
        let sealed = self.crypt.seal(&png);
        socle::paths::write_atomic(&img_path(&self.dir, id), &sealed)?;
        Ok(sealed.len() as u64)
    }
}

// ---------- statistiques (pour Bilan) ----------

/// jour local « AAAA-MM-JJ » → [copies, captures]
pub type Stats = BTreeMap<String, [u32; 2]>;

/// Compteurs du jour, gardés en mémoire et écrits quelques secondes après : une copie n'attend pas le disque.
pub struct Compteurs {
    fichier: PathBuf,
    stats: Stats,
    /// quand écrire
    echeance: Option<std::time::Instant>,
}

impl Compteurs {
    pub fn ouvrir(dir: &Path) -> Self {
        let fichier = dir.join("stats.json");
        let stats = std::fs::read(&fichier).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| {
            // illisible : gardé à côté, il va être réécrit
            let _ = std::fs::copy(&fichier, fichier.with_extension("json.bad"));
            Stats::default()
        });
        Compteurs { fichier, stats, echeance: None }
    }

    pub fn ajouter(&mut self, capture: bool) {
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        self.stats.entry(day).or_default()[capture as usize] += 1;
        // garder ~2 ans
        while self.stats.len() > 800 {
            self.stats.pop_first();
        }
        self.echeance.get_or_insert_with(|| std::time::Instant::now() + std::time::Duration::from_secs(5));
    }

    pub fn echeance(&self) -> Option<std::time::Instant> {
        self.echeance
    }

    /// À écrire maintenant, s'il y a du nouveau.
    pub fn ecriture(&mut self) -> Option<impl FnOnce() + Send + 'static + use<>> {
        self.echeance.take()?;
        let (p, b) = (self.fichier.clone(), serde_json::to_vec(&self.stats).ok()?);
        Some(move || {
            let _ = socle::paths::write_atomic(&p, &b);
        })
    }
}

/// `--stats-semaine --json [--semaine AAAA-MM-JJ]` : semaine du lundi au dimanche qui contient la date.
pub fn week_json(dir: &Path, date: Option<&str>) -> Result<String, String> {
    use chrono::{Datelike, Duration, NaiveDate};
    let day = match date {
        Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d").map_err(|_| tr!("date invalide : {d} (attendu AAAA-MM-JJ)", d = d))?,
        None => chrono::Local::now().date_naive(),
    };
    let monday = day - Duration::days(day.weekday().num_days_from_monday() as i64);
    let s: Stats = std::fs::read(dir.join("stats.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let (mut copies, mut captures, mut par_jour) = (0u32, 0u32, [0u32; 7]);
    for (i, pj) in par_jour.iter_mut().enumerate() {
        let k = (monday + Duration::days(i as i64)).format("%Y-%m-%d").to_string();
        let [c, k2] = s.get(&k).copied().unwrap_or_default();
        copies += c;
        captures += k2;
        *pj = c + k2;
    }
    Ok(serde_json::json!({"v": 1, "debut": monday.format("%Y-%m-%d").to_string(), "copies": copies, "captures": captures, "par_jour": par_jour}).to_string())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("memoire-test-{name}-{}-{}", std::process::id(), now()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn txt(s: &str) -> Entry {
        Entry { text: s.into(), hash: hash(s.as_bytes()), t: now(), created: now(), size: s.len() as u64, ..Default::default() }
    }

    #[test]
    fn journal_relu_dedoublonne_compacte() {
        let d = tmp("store");
        {
            let mut s = Store::open(&d).unwrap();
            let (a, new) = s.add(txt("un"));
            assert!(new);
            s.add(txt("deux"));
            let (a2, new2) = s.add(txt("un"));
            assert_eq!((a, new2), (a2, false));
            assert_eq!(s.entries[0].text, "un");
            s.update(a, false, |e| e.pinned = true);
            let id = s.new_id();
            let mut img = txt("");
            img.id = id;
            img.kind = Kind::Image;
            img.hash = 7;
            let px = vec![200u8; 4 * 3 * 2];
            img.size = ImageReader::new(&d).unwrap().save(id, &px, 3, 2).unwrap();
            s.add(img);
            assert_eq!(s.load_image(id).unwrap(), (px, 3, 2));
            s.delete(s.entries.iter().find(|e| e.text == "deux").unwrap().id);
        }
        let mut s = Store::open(&d).unwrap();
        assert_eq!(s.entries.len(), 2);
        assert!(s.get(1).unwrap().pinned);
        assert!(!std::fs::read(d.join("journal.bin")).unwrap().windows(4).any(|w| w == b"deux"), "en clair sur le disque");
        s.compact().unwrap();
        let s = Store::open(&d).unwrap();
        assert_eq!(s.entries.len(), 2);
    }

    /// Renommage Mémoire → Clip : profil factice aux anciens noms, migré comme au premier
    /// démarrage ; le journal chiffré (clé DPAPI) se relit tel quel dans le nouveau dossier.
    #[test]
    fn migration_vers_clip() {
        let racine = tmp("renommage");
        let (roaming, local) = (racine.join("Roaming"), racine.join("Local"));
        let ancien = local.join("Memoire");
        {
            let mut s = Store::open(&ancien).unwrap();
            s.add(txt("un"));
            s.add(txt("deux"));
            let id = s.new_id();
            let mut img = txt("");
            img.id = id;
            img.kind = Kind::Image;
            img.hash = 9;
            let px = vec![120u8; 4 * 2 * 2];
            img.size = ImageReader::new(&ancien).unwrap().save(id, &px, 2, 2).unwrap();
            s.add(img);
        }
        std::fs::create_dir_all(roaming.join("Memoire")).unwrap();
        std::fs::write(roaming.join("Memoire").join("settings.json"), "{\"langue\":\"fr\"}").unwrap();
        let avant = std::fs::read(ancien.join("journal.bin")).unwrap();
        assert_eq!(socle::paths::migrer_dans(&[roaming.clone(), local.clone()], "Memoire", "Clip"), socle::paths::Migration::Faite);
        let s = Store::open(&local.join("Clip")).unwrap();
        assert_eq!(s.entries.len(), 3);
        assert_eq!(std::fs::read(local.join("Clip").join("journal.bin")).unwrap(), avant);
        let img = s.entries.iter().find(|e| matches!(e.kind, Kind::Image)).unwrap().id;
        assert_eq!(s.load_image(img).unwrap(), (vec![120u8; 16], 2, 2));
        assert!(roaming.join("Clip").join("settings.json").is_file());
        assert!(local.join("Memoire.migre").join("journal.bin").is_file() && !ancien.exists());
        assert!(roaming.join("Memoire.migre").is_dir());
        let _ = std::fs::remove_dir_all(&racine);
    }

    /// Coupure pendant une écriture : les entrées ajoutées ensuite doivent survivre.
    #[test]
    fn journal_tronque() {
        let d = tmp("cut");
        Store::open(&d).unwrap().add(txt("avant"));
        let p = d.join("journal.bin");
        let mut b = std::fs::read(&p).unwrap();
        b.extend([200, 0, 0, 0, 1, 2, 3]);
        std::fs::write(&p, b).unwrap();
        Store::open(&d).unwrap().add(txt("après"));
        let s = Store::open(&d).unwrap();
        assert_eq!(s.entries.len(), 2);
    }

    /// D6 : un bit changé ne coûte que l'entrée touchée, et l'original est gardé à côté.
    #[test]
    fn journal_abime_au_milieu() {
        for (nom, decalage) in [("longueur", 1usize), ("contenu", 40)] {
            let d = tmp(&format!("bit-{nom}"));
            let mut debuts = Vec::new();
            {
                let mut s = Store::open(&d).unwrap();
                for i in 0..500 {
                    debuts.push(s.fin as usize);
                    s.add(txt(&format!("note {i}")));
                }
            }
            let p = d.join("journal.bin");
            let mut b = std::fs::read(&p).unwrap();
            b[debuts[20] + decalage] ^= 0x10;
            std::fs::write(&p, &b).unwrap();
            let mut s = Store::open(&d).unwrap();
            assert_eq!(s.entries.len(), 499, "{nom}");
            assert!(s.prendre_alerte().is_some());
            assert_eq!(copies(&d).iter().map(|c| std::fs::read(c).unwrap()).collect::<Vec<_>>(), vec![b], "original gardé");
            s.add(txt("après"));
            // le journal est réparé : une version plus ancienne le lit d'un bout à l'autre
            let b = std::fs::read(&p).unwrap();
            let (mut i, mut n) = (0, 0);
            while i < b.len() {
                i += 4 + longueur(&b, i).unwrap();
                n += 1;
            }
            assert_eq!((i, n), (b.len(), 500));
            assert_eq!(Store::open(&d).unwrap().entries.len(), 500);
        }
    }

    /// D7 : sans la clé, rien n'est touché ; la clé remise, tout revient.
    #[test]
    fn cle_absente_ou_autre() {
        let d = tmp("cle");
        {
            let mut s = Store::open(&d).unwrap();
            for i in 0..1500 {
                s.add(txt(&format!("note {i}")));
            }
        }
        let (j, c) = (d.join("journal.bin"), d.join("cle.bin"));
        let avant = std::fs::read(&j).unwrap();
        let cle = std::fs::read(&c).unwrap();
        std::fs::remove_file(&c).unwrap();
        assert!(Store::open(&d).is_err());
        assert!(!c.exists(), "pas de nouvelle clé");
        // une autre clé : rien n'est lisible, rien n'est réécrit
        let autre = tmp("cle2").join("cle.bin");
        Crypt::open(&autre).unwrap();
        std::fs::copy(&autre, &c).unwrap();
        assert!(Store::open(&d).is_err());
        assert_eq!(std::fs::read(&j).unwrap(), avant);
        std::fs::write(&c, cle).unwrap();
        assert_eq!(Store::open(&d).unwrap().entries.len(), 1500);
        // ou repartir de zéro : l'ancien est mis de côté, entier
        std::fs::remove_file(&c).unwrap();
        let v = mettre_de_cote(&d).unwrap();
        assert_eq!(std::fs::read(v.join("journal.bin")).unwrap(), avant);
        assert!(Store::open(&d).unwrap().entries.is_empty());
    }

    /// D8 : disque plein au milieu d'une écriture, puis de la place : rien ne manque.
    #[test]
    fn disque_plein() {
        let d = tmp("plein");
        let mut s = Store::open(&d).unwrap();
        for i in 0..50 {
            s.add(txt(&format!("avant {i}")));
        }
        s.place = Some(10);
        for i in 0..150 {
            s.add(txt(&format!("pendant {i}")));
        }
        assert!(s.en_panne() && s.prendre_alerte().is_some() && s.prendre_alerte().is_none(), "dit une seule fois");
        assert_eq!(Store::open_read(&d).unwrap().entries.len(), 50, "rien d'illisible entre-temps");
        s.place = None;
        s.add(txt("après"));
        assert!(!s.en_panne());
        drop(s);
        assert_eq!(Store::open(&d).unwrap().entries.len(), 201);
    }

    /// D4 : la limite de place ne retire que des images, les plus vieilles d'abord.
    #[test]
    fn quota_images_seulement() {
        let d = tmp("quota");
        let mut s = Store::open(&d).unwrap();
        for i in 0..200 {
            let mut e = txt(&format!("note {i}"));
            e.t = now() - 86400 * 120;
            e.size = 1 << 20;
            s.add(e);
        }
        for i in 0..100i64 {
            s.add(Entry { kind: Kind::Image, hash: 1000 + i as u64, t: now() - 86400 * 50 + i, size: 25 << 20, ..Default::default() });
        }
        assert_eq!(s.prune(183, 92, 2048 << 20), 19);
        assert_eq!(s.entries.iter().filter(|e| e.kind == Kind::Text).count(), 200);
        assert_eq!(s.entries.iter().filter(|e| e.kind == Kind::Image).map(|e| e.hash).min(), Some(1019), "les plus vieilles sont parties");
    }

    /// D31 : images sans entrée retirées, sans toucher à celles qu'un journal abîmé aurait pu oublier.
    #[test]
    fn images_orphelines() {
        let d = tmp("orphelines");
        let mut s = Store::open(&d).unwrap();
        let rd = ImageReader::new(&d).unwrap();
        let px = vec![9u8; 16];
        let ids: Vec<u64> = (0..2)
            .map(|i| {
                let id = s.new_id();
                let size = rd.save(id, &px, 2, 2).unwrap();
                s.add(Entry { id, kind: Kind::Image, hash: i + 5, size, t: now(), ..Default::default() });
                id
            })
            .collect();
        s.retirer(ids[0]);
        drop(s);
        let mut s = Store::open(&d).unwrap();
        for id in [900u64, 901] {
            rd.save(id, &px, 2, 2).unwrap();
        }
        s.next_id = 1000;
        let vieux = std::time::SystemTime::now() - std::time::Duration::from_secs(86400 * 200);
        std::fs::File::options().write(true).open(img_path(&d, 900)).unwrap().set_modified(vieux).unwrap();
        rd.save(1000, &px, 2, 2).unwrap();
        s.menage(92).faire();
        let reste = |i: u64| img_path(&d, i).exists();
        assert_eq!([ids[0], ids[1], 900, 901, 1000].map(reste), [false, true, false, true, true]);
    }

    #[test]
    fn retention_et_stats() {
        let d = tmp("prune");
        let mut s = Store::open(&d).unwrap();
        let mut old = txt("vieux");
        old.t = now() - 86400 * 200;
        s.add(old.clone());
        let mut pin = txt("vieux épinglé");
        pin.t = old.t;
        pin.pinned = true;
        s.add(pin);
        s.add(txt("récent"));
        assert_eq!(s.prune(180, 90, u64::MAX), 1);
        assert_eq!(s.entries.len(), 2);
        let mut c = Compteurs::ouvrir(&d);
        c.ajouter(false);
        c.ajouter(false);
        c.ecriture().unwrap()();
        assert!(c.ecriture().is_none(), "rien de neuf, rien d'écrit");
        let mut c = Compteurs::ouvrir(&d);
        c.ajouter(true);
        c.ecriture().unwrap()();
        let v: serde_json::Value = serde_json::from_str(&week_json(&d, None).unwrap()).unwrap();
        assert_eq!((v["v"].as_u64(), v["copies"].as_u64(), v["captures"].as_u64()), (Some(1), Some(2), Some(1)));
        let v: serde_json::Value = serde_json::from_str(&week_json(&d, Some("2026-11-26")).unwrap()).unwrap();
        assert_eq!(v["debut"], "2026-11-23");
        assert!(week_json(&d, Some("hier")).is_err());
    }
}
