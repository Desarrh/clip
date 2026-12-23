//! Recherche dans l'historique : chaque mot demandé doit être écrit dans le texte (sans tenir compte
//! des accents ni des majuscules). Les entrées où il commence un mot passent devant celles où il est
//! au milieu (« facture » avant « manufacture »), puis les plus récentes. Seulement si rien ne
//! convient : fautes de frappe, lettres sautées, puis nom de l'appli d'origine.

use crate::cartes::{self, Genre};
use crate::store::{Entry, Kind, Store};
use memchr::memmem;
use socle::fuzzy;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Texte lu par entrée (octets) : au-delà, un fichier entier copié coûterait plus qu'il n'apporte.
const LU: usize = 256 * 1024;

/// Ce qu'on retient d'une entrée tant qu'elle ne change pas.
struct Fiche {
    genre: Genre,
    /// minuscules sans accents ; vide tant qu'on n'a rien cherché
    texte: Option<Box<str>>,
}

/// Les numéros d'entrée sont déjà tous différents : les mélanger suffit, et l'index est relu à chaque lettre.
#[derive(Default)]
struct Melange(u64);

impl Hasher for Melange {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        b.iter().for_each(|&x| self.write_u64(x as u64));
    }
    fn write_u64(&mut self, n: u64) {
        let x = (self.0 ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = x ^ (x >> 32);
    }
}

#[derive(Default)]
pub struct Index {
    fiches: HashMap<u64, Fiche, BuildHasherDefault<Melange>>,
    /// état de l'historique que décrit `avant`
    generation: u64,
    /// dernière recherche et positions où tous ses mots sont écrits : une lettre de plus n'en ajoute aucune
    avant: Option<(String, Vec<usize>)>,
}

/// Minuscules sans accents, en passant vite sur ce qui n'en a pas.
fn plier(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    let mut reste = t;
    while !reste.is_empty() {
        let n = reste.bytes().position(|b| !b.is_ascii()).unwrap_or(reste.len());
        let debut = s.len();
        s.push_str(&reste[..n]);
        s[debut..].make_ascii_lowercase();
        reste = &reste[n..];
        let n = reste.bytes().position(|b| b.is_ascii()).unwrap_or(reste.len());
        if n > 0 {
            s.push_str(&fuzzy::fold(&reste[..n]));
            reste = &reste[n..];
        }
    }
    s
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
        Kind::Text => plier(t),
        Kind::Image => plier(&format!("image {t}")),
        Kind::Files => plier(&format!("fichier file {t}")),
    }
}

fn lettre(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

/// Un mot commence à l'octet `i` de `t` (« «facture » compris : le guillemet n'est pas une lettre).
fn debut_de_mot(t: &str, i: usize) -> bool {
    let b = t.as_bytes();
    if i == 0 || !lettre(b[i]) || !lettre(b[i - 1]) {
        return true;
    }
    b[i - 1] >= 0x80 && !t[..i].chars().next_back().is_some_and(char::is_alphanumeric)
}

/// 2 : au début d'un mot ; 1 : à l'intérieur ; `None` : absent.
fn rang(texte: &str, mot: &memmem::Finder) -> Option<u8> {
    let mut r = None;
    for i in mot.find_iter(texte.as_bytes()) {
        if debut_de_mot(texte, i) {
            return Some(2);
        }
        r = Some(1);
    }
    r
}

/// (les mots se suivent, rang du moins bien placé)
type Place = (bool, u8);

impl Index {
    /// Oublie ce qui a changé depuis la dernière fois ; le reste est gardé.
    pub fn suivre(&mut self, st: &mut Store) {
        for id in st.prendre_changements() {
            self.fiches.remove(&id);
        }
        if self.generation != st.generation {
            (self.generation, self.avant) = (st.generation, None);
        }
    }

    pub fn genre(&mut self, e: &Entry) -> Genre {
        self.fiches.entry(e.id).or_insert_with(|| Fiche { genre: cartes::genre(e), texte: None }).genre
    }

    fn texte(&mut self, e: &Entry) -> &str {
        let f = self.fiches.entry(e.id).or_insert_with(|| Fiche { genre: cartes::genre(e), texte: None });
        f.texte.get_or_insert_with(|| texte(e).into())
    }

    /// Positions dans `entrees` (les plus récentes d'abord) de ce qui répond à `q`, dans l'ordre à montrer.
    /// Sur un seul fil : réparti sur plusieurs, chaque lettre attendait leur tour quand le PC est occupé.
    pub fn chercher(&mut self, entrees: &[Entry], q: &str) -> Vec<usize> {
        let q = fuzzy::fold(q);
        let mots: Vec<memmem::Finder> = q.split_whitespace().map(memmem::Finder::new).collect();
        if mots.is_empty() {
            self.avant = None;
            return (0..entrees.len()).collect();
        }
        let suite = (mots.len() > 1).then(|| memmem::Finder::new(q.trim()));
        let lus = match self.avant.take() {
            Some((d, v)) if q.starts_with(&d) => v,
            _ => (0..entrees.len()).collect(),
        };
        let mut v: Vec<(usize, Place)> = Vec::new();
        for i in lus {
            let t = self.texte(&entrees[i]);
            if let Some(r) = mots.iter().map(|m| rang(t, m)).min().flatten() {
                v.push((i, (suite.as_ref().is_some_and(|s| s.find(t.as_bytes()).is_some()), r)));
            }
        }
        self.avant = Some((q.clone(), v.iter().map(|x| x.0).collect()));
        if v.is_empty() {
            v = self.approcher(entrees, q.trim());
        }
        v.sort_by_key(|&(i, r)| (std::cmp::Reverse((r, entrees[i].pinned)), i));
        v.into_iter().map(|x| x.0).collect()
    }

    /// Rien d'écrit tel quel : une faute de frappe, puis l'appli d'où vient la copie.
    fn approcher(&mut self, entrees: &[Entry], q: &str) -> Vec<(usize, Place)> {
        let mots: Vec<&[u8]> = q.split_whitespace().map(str::as_bytes).collect();
        let fautes = mots.iter().all(|m| m.len() >= FAUTE);
        let mut v = Vec::new();
        for (i, e) in entrees.iter().enumerate().filter(|(_, e)| q.len() >= 3 && !e.secret) {
            let t = self.texte(e);
            // lettres sautées, initiales : pour un nom ou une adresse, pas dans un paragraphe
            if (t.len() <= 80 && fuzzy::score(t, q).is_some()) || (fautes && mots.iter().all(|m| un_mot_presque(t, m))) {
                v.push((i, (false, 0)));
            }
        }
        if v.is_empty() {
            let debut = |e: &Entry| !e.secret && fuzzy::fold(&e.src).trim_end_matches(".exe").starts_with(q);
            v = entrees.iter().enumerate().filter(|(_, e)| q.len() >= 2 && debut(e)).map(|(i, _)| (i, (false, 0))).collect();
        }
        v
    }
}

/// Une faute de frappe est tolérée à partir de tant de lettres.
const FAUTE: usize = 5;

/// Un des mots de `t` est `cherche` à une faute près.
fn un_mot_presque(t: &str, cherche: &[u8]) -> bool {
    let b = t.as_bytes();
    memchr::memchr_iter(cherche[0], b).any(|i| {
        debut_de_mot(t, i) && {
            let mot = &b[i..b.len().min(i + cherche.len() + 2)];
            presque(&mot[..mot.iter().position(|c| !lettre(*c)).unwrap_or(mot.len())], cherche)
        }
    })
}

/// `mot` (de l'historique) commence comme `cherche` à une faute près (deux à partir de neuf lettres) :
/// lettre en trop, oubliée, changée, ou deux lettres inversées.
fn presque(mot: &[u8], cherche: &[u8]) -> bool {
    let m = cherche.len();
    let max = if m < FAUTE { return false } else if m < 9 { 1 } else { 2 };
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

    /// Lettre après lettre (parmi les résultats précédents) : la même chose qu'en cherchant d'un coup.
    #[test]
    fn lettre_apres_lettre() {
        let v: Vec<Entry> = ["La manufacture ferme", "Une «Facture» d'électricité", "la fac de droit", "factorielle", "rien", "Œuvre et facteur"].iter().enumerate().map(|(i, t)| e(i as u64 + 1, t)).collect();
        for q in ["facture elec", "facturf", "oeuvre fac", "zorglub"] {
            let mut suivi = Index::default();
            for n in 1..=q.len() {
                assert_eq!(suivi.chercher(&v, &q[..n]), Index::default().chercher(&v, &q[..n]), "{}", &q[..n]);
            }
            // et en effaçant
            assert_eq!(suivi.chercher(&v, &q[..2]), Index::default().chercher(&v, &q[..2]));
        }
        assert_eq!(cherche(&["x manufacture", "«facture»"], "facture"), ["«facture»", "x manufacture"], "un guillemet n'est pas une lettre");
        assert_eq!(plier("Élève à NOËL, Œuvre №5"), fuzzy::fold("Élève à NOËL, Œuvre №5"));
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
