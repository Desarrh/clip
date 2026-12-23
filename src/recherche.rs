//! Recherche dans l'historique : chaque mot demandé doit être écrit dans le texte (sans tenir compte
//! des accents ni des majuscules). Les entrées où il commence un mot passent devant celles où il est
//! au milieu (« facture » avant « manufacture »), puis les plus récentes. Seulement si rien ne
//! convient : fautes de frappe, lettres sautées, puis nom de l'appli d'origine.

use crate::cartes::{self, Genre};
use crate::store::{Entry, Kind, Store};
use memchr::memmem;
use socle::fuzzy;
use std::collections::HashMap;

/// Texte lu par entrée (octets) : au-delà, un fichier entier copié coûterait plus qu'il n'apporte.
const LU: usize = 256 * 1024;

/// Ce qu'on retient d'une entrée tant qu'elle ne change pas.
struct Fiche {
    genre: Genre,
    /// minuscules sans accents ; vide tant qu'on n'a rien cherché
    texte: Option<Box<str>>,
}

#[derive(Default)]
pub struct Index {
    fiches: HashMap<u64, Fiche>,
}

/// Texte cherché d'une entrée. Un secret ne répond qu'à « secret ».
fn texte(e: &Entry) -> String {
    let mut n = e.text.len().min(LU);
    while !e.text.is_char_boundary(n) {
        n -= 1;
    }
    let t = &e.text[..n];
    match e.kind {
        _ if e.secret => "secret".into(),
        Kind::Text => fuzzy::fold(t),
        Kind::Image => fuzzy::fold(&format!("image {t}")),
        Kind::Files => fuzzy::fold(&format!("fichier file {t}")),
    }
}

fn lettre(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

/// 2 : au début d'un mot ; 1 : à l'intérieur ; `None` : absent.
fn rang(texte: &str, mot: &memmem::Finder) -> Option<u8> {
    let b = texte.as_bytes();
    let mut r = None;
    for i in mot.find_iter(b) {
        if i == 0 || !lettre(b[i - 1]) || !lettre(b[i]) {
            return Some(2);
        }
        r = Some(1);
    }
    r
}

/// Travail partagé entre les cœurs au-delà de quelques milliers d'entrées.
fn en_parallele<T: Sync, R: Send>(v: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let coeurs = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    if v.len() < 2000 || coeurs == 1 {
        return v.iter().map(f).collect();
    }
    std::thread::scope(|s| {
        let f = &f;
        let fils: Vec<_> = v.chunks(v.len().div_ceil(coeurs)).map(|c| s.spawn(move || c.iter().map(f).collect::<Vec<R>>())).collect();
        fils.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

impl Index {
    /// Oublie ce qui a changé depuis la dernière fois ; le reste est gardé.
    pub fn suivre(&mut self, st: &mut Store) {
        for id in st.prendre_changements() {
            self.fiches.remove(&id);
        }
    }

    pub fn genre(&mut self, e: &Entry) -> Genre {
        self.fiches.entry(e.id).or_insert_with(|| Fiche { genre: cartes::genre(e), texte: None }).genre
    }

    /// Positions dans `entrees` (les plus récentes d'abord) de ce qui répond à `q`, dans l'ordre à montrer.
    pub fn chercher(&mut self, entrees: &[Entry], q: &str) -> Vec<usize> {
        let q = fuzzy::fold(q);
        let mots: Vec<memmem::Finder> = q.split_whitespace().map(memmem::Finder::new).collect();
        if mots.is_empty() {
            return (0..entrees.len()).collect();
        }
        let a_lire: Vec<&Entry> = entrees.iter().filter(|e| self.fiches.get(&e.id).is_none_or(|f| f.texte.is_none())).collect();
        let lus = en_parallele(&a_lire, |e| (e.id, Fiche { genre: cartes::genre(e), texte: Some(texte(e).into()) }));
        self.fiches.extend(lus);
        let textes: Vec<&str> = entrees.iter().map(|e| self.fiches.get(&e.id).and_then(|f| f.texte.as_deref()).unwrap_or("")).collect();
        let suite = (mots.len() > 1).then(|| memmem::Finder::new(q.trim()));
        // (les mots se suivent, rang du moins bien placé)
        let rangs = en_parallele(&textes, |t| {
            let r = mots.iter().map(|m| rang(t, m)).min().flatten()?;
            Some((suite.as_ref().is_some_and(|s| s.find(t.as_bytes()).is_some()), r))
        });
        let mut v: Vec<(usize, (bool, u8))> = rangs.into_iter().enumerate().filter_map(|(i, r)| Some((i, r?))).collect();
        if v.is_empty() {
            v = self.approcher(entrees, &textes, &q);
        }
        v.sort_by_key(|&(i, r)| (std::cmp::Reverse((r, entrees[i].pinned)), i));
        v.into_iter().map(|x| x.0).collect()
    }

    /// Rien d'écrit tel quel : une faute de frappe, puis l'appli d'où vient la copie.
    fn approcher(&self, entrees: &[Entry], textes: &[&str], q: &str) -> Vec<(usize, (bool, u8))> {
        let mots: Vec<&str> = q.split_whitespace().collect();
        let proche = en_parallele(textes, |t| {
            // lettres sautées, initiales : pour un nom ou une adresse, pas dans un paragraphe
            let court = t.len() <= 80 && q.trim().len() >= 3 && fuzzy::score(t, q).is_some();
            court || mots.iter().all(|m| t.split(|c: char| !c.is_alphanumeric()).any(|x| presque(x.as_bytes(), m.as_bytes())))
        });
        let mut v: Vec<(usize, (bool, u8))> = proche.into_iter().enumerate().filter(|(i, p)| *p && !entrees[*i].secret).map(|(i, _)| (i, (false, 0))).collect();
        if v.is_empty() {
            let debut = |e: &Entry| !e.secret && fuzzy::fold(&e.src).trim_end_matches(".exe").starts_with(q.trim());
            v = entrees.iter().enumerate().filter(|(_, e)| q.trim().len() >= 2 && debut(e)).map(|(i, _)| (i, (false, 0))).collect();
        }
        v
    }
}

/// `mot` (de l'historique) commence comme `cherche` à une faute près (deux à partir de neuf lettres) :
/// lettre en trop, oubliée, changée, ou deux lettres inversées.
fn presque(mot: &[u8], cherche: &[u8]) -> bool {
    let m = cherche.len();
    let max = if m < 5 { return false } else if m < 9 { 1 } else { 2 };
    if mot.len() + max < m || mot[0] != cherche[0] {
        return false;
    }
    let mot = &mot[..mot.len().min(m + max)];
    let (mut avant, mut ligne): (Vec<usize>, Vec<usize>) = (Vec::new(), (0..=mot.len()).collect());
    for i in 1..=m {
        let mut n = vec![i; mot.len() + 1];
        for j in 1..=mot.len() {
            let egal = (cherche[i - 1] != mot[j - 1]) as usize;
            n[j] = (ligne[j] + 1).min(n[j - 1] + 1).min(ligne[j - 1] + egal);
            if i > 1 && j > 1 && cherche[i - 1] == mot[j - 2] && cherche[i - 2] == mot[j - 1] {
                n[j] = n[j].min(avant[j - 2] + 1);
            }
        }
        avant = std::mem::replace(&mut ligne, n);
    }
    ligne.iter().any(|d| *d <= max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(id: u64, t: &str) -> Entry {
        Entry { id, text: t.into(), src: "opera.exe".into(), ..Default::default() }
    }

    fn cherche(v: &[&str], q: &str) -> Vec<String> {
        let v: Vec<Entry> = v.iter().enumerate().map(|(i, t)| e(i as u64 + 1, t)).collect();
        Index::default().chercher(&v, q).into_iter().map(|i| v[i].text.clone()).collect()
    }

    /// D1 : le mot doit être écrit, et celui qu'on cherche passe devant, même plus ancien.
    #[test]
    fn mot_ecrit_et_bon_ordre() {
        let v = ["La manufacture ferme à 18 h", "Une FACTURE d'électricité", "rien à voir", "la facture d'eau", "f a c t u r e"];
        assert_eq!(cherche(&v, "facture"), ["Une FACTURE d'électricité", "la facture d'eau", "La manufacture ferme à 18 h"]);
        assert_eq!(cherche(&v, "electricite facture"), ["Une FACTURE d'électricité"], "dans n'importe quel ordre, sans accent");
        assert_eq!(cherche(&["b a", "x a b"], "a b"), ["x a b", "b a"], "les mots qui se suivent d'abord");
        // 1 000 textes de mots courants, sans le mot : aucun résultat (618 avant)
        let mots = ["bonjour", "avec", "compte", "réunion", "projet", "lundi", "envoyer", "document", "équipe", "retour", "client", "version", "demain", "rapport", "fichier", "texte", "merci", "suite", "travail", "important", "question", "réponse", "facile", "exemple"];
        let mut x = 7u32;
        let textes: Vec<String> = (0..1000)
            .map(|_| {
                (0..40)
                    .map(|_| {
                        x = x.wrapping_mul(1103515245).wrapping_add(12345);
                        mots[(x >> 16) as usize % mots.len()]
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let v: Vec<&str> = textes.iter().map(String::as_str).collect();
        for q in ["facture", "recette", "vacances", "wifi", "docker"] {
            assert_eq!(cherche(&v, q).len(), 0, "{q}");
        }
    }

    #[test]
    fn fautes_de_frappe_seulement_sinon() {
        let v = ["Votre facture du mois", "électricité", "explorateur.exe"];
        assert_eq!(cherche(&v, "facutre"), ["Votre facture du mois"]);
        assert_eq!(cherche(&v, "electrcite"), ["électricité"]);
        assert_eq!(cherche(&v, "explr"), ["explorateur.exe"]);
        assert_eq!(cherche(&v, "opera").len(), 3, "à défaut, l'appli d'origine");
        assert!(cherche(&v, "zz").is_empty());
    }

    /// D26 : au-delà des 2 000 premiers caractères.
    #[test]
    fn texte_entier() {
        let long = format!("{} aiguille", "mot ".repeat(20_000));
        assert_eq!(cherche(&[&long], "aiguille").len(), 1);
    }

    #[test]
    fn secret_jamais_trouve() {
        let mut x = e(1, "sk_live_51Habc");
        x.secret = true;
        let v = [x];
        assert!(Index::default().chercher(&v, "live").is_empty());
        assert!(Index::default().chercher(&v, "opera").is_empty());
        assert_eq!(Index::default().chercher(&v, "secret"), [0]);
    }
}
