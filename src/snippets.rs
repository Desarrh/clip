//! Snippets : textes enregistrés sous un nom, avec des variables remplies au moment de coller.
//!
//! Fichier `snippets.bin` (JSON chiffré avec la clé de l'historique), à part de l'historique :
//! la rétention ne le touche jamais.
//!
//! Variables (entre accolades ; `{{` et `}}` donnent une accolade) :
//! - `{date}`, `{heure}`, `{maintenant}`, `{demain}`, `{hier}` (et `time`, `now`, `tomorrow`, `yesterday`),
//!   avec un décalage `{date+7j}`, `{heure-2h}`, `{date+1mois}` et un format `{date+7j:%d/%m/%Y}` ;
//! - `{presse-papiers}` (ou `{clipboard}`) : le texte copié en ce moment ;
//! - `{champ:Nom}` ou `{champ:Nom=valeur par défaut}` : demandé au moment de coller.
//!
//! Une variable inconnue reste telle quelle (l'éditeur la signale). Pas de variable « curseur » :
//! une app tierce ne permet pas de placer le curseur après un collage de façon fiable.

use crate::crypt::Crypt;
use chrono::{Duration, Months, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Snippet {
    pub id: u64,
    pub nom: String,
    pub texte: String,
    pub t: i64,
}

pub struct Contexte<'a> {
    pub maintenant: NaiveDateTime,
    pub presse: Option<&'a str>,
    pub champs: &'a HashMap<String, String>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Analyse {
    /// champs à remplir : (nom, valeur par défaut), dans l'ordre, sans doublon
    pub champs: Vec<(String, String)>,
    /// variables que l'on ne comprend pas (laissées telles quelles)
    pub inconnues: Vec<String>,
}

enum Var {
    Date { mois: i32, secondes: i64, format: String },
    Presse,
    Champ(String, String),
    Inconnue,
}

enum Morceau {
    Texte(String),
    Var(Var, String),
}

fn jours(l: char) -> bool {
    l.is_alphabetic()
}

/// Valeur de base d'un mot de date : (format par défaut, mois, secondes).
fn mot_date(mot: &str) -> Option<(&'static str, i32, i64)> {
    Some(match mot {
        "date" => ("%Y-%m-%d", 0, 0),
        "heure" | "time" => ("%H:%M", 0, 0),
        "maintenant" | "now" => ("%Y-%m-%d %H:%M", 0, 0),
        "demain" | "tomorrow" => ("%Y-%m-%d", 0, 86_400),
        "hier" | "yesterday" => ("%Y-%m-%d", 0, -86_400),
        _ => return None,
    })
}

fn format_valide(f: &str) -> bool {
    use chrono::format::{Item, StrftimeItems};
    !f.is_empty() && StrftimeItems::new(f).all(|i| !matches!(i, Item::Error))
}

fn variable(interieur: &str) -> Var {
    let s = interieur.trim();
    let bas = s.to_lowercase();
    for p in ["champ:", "field:"] {
        if bas.starts_with(p) {
            let reste = s[p.len()..].trim();
            let (nom, defaut) = reste.split_once('=').map_or((reste, ""), |(a, b)| (a.trim(), b));
            return if nom.is_empty() { Var::Inconnue } else { Var::Champ(nom.to_string(), defaut.to_string()) };
        }
    }
    if matches!(bas.as_str(), "presse-papiers" | "presse" | "clipboard") {
        return Var::Presse;
    }
    let (tete, format) = match s.split_once(':') {
        Some((a, b)) => (a.trim(), Some(b)),
        None => (s, None),
    };
    let tete = tete.to_lowercase();
    let mot: String = tete.chars().take_while(|c| jours(*c)).collect();
    let Some((defaut, mut mois, mut secondes)) = mot_date(&mot) else { return Var::Inconnue };
    let decalage = &tete[mot.len()..];
    if !decalage.is_empty() {
        let signe = match decalage.chars().next() {
            Some('+') => 1i64,
            Some('-') => -1,
            _ => return Var::Inconnue,
        };
        let corps = &decalage[1..];
        let chiffres: String = corps.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(n) = chiffres.parse::<i64>() else { return Var::Inconnue };
        let n = signe * n.min(100_000);
        match &corps[chiffres.len()..] {
            "" | "j" | "d" | "jour" | "jours" | "day" | "days" => secondes += n * 86_400,
            "sem" | "w" | "semaine" | "semaines" | "week" | "weeks" => secondes += n * 7 * 86_400,
            "mois" | "mo" | "month" | "months" => mois += n as i32,
            "an" | "ans" | "y" | "year" | "years" => mois += 12 * n as i32,
            "h" | "heure" | "heures" | "hour" | "hours" => secondes += n * 3600,
            "min" | "minute" | "minutes" => secondes += n * 60,
            _ => return Var::Inconnue,
        }
    }
    let format = format.map_or(defaut.to_string(), |f| f.to_string());
    if !format_valide(&format) {
        return Var::Inconnue;
    }
    Var::Date { mois, secondes, format }
}

/// Découpe en texte et variables. `{{` et `}}` : accolades littérales ; un `{` sans `}` reste du texte.
fn decouper(t: &str) -> Vec<Morceau> {
    let mut v = Vec::new();
    let mut lit = String::new();
    let c: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '{' if c.get(i + 1) == Some(&'{') => {
                lit.push('{');
                i += 2;
            }
            '}' if c.get(i + 1) == Some(&'}') => {
                lit.push('}');
                i += 2;
            }
            '{' => match c[i + 1..].iter().position(|x| *x == '}') {
                Some(fin) if !c[i + 1..i + 1 + fin].contains(&'{') => {
                    let interieur: String = c[i + 1..i + 1 + fin].iter().collect();
                    if !lit.is_empty() {
                        v.push(Morceau::Texte(std::mem::take(&mut lit)));
                    }
                    v.push(Morceau::Var(variable(&interieur), format!("{{{interieur}}}")));
                    i += fin + 2;
                }
                _ => {
                    lit.push('{');
                    i += 1;
                }
            },
            x => {
                lit.push(x);
                i += 1;
            }
        }
    }
    if !lit.is_empty() {
        v.push(Morceau::Texte(lit));
    }
    v
}

pub fn analyser(t: &str) -> Analyse {
    let mut a = Analyse::default();
    for m in decouper(t) {
        match m {
            Morceau::Var(Var::Champ(n, d), _) => {
                if !a.champs.iter().any(|(x, _)| x == &n) {
                    a.champs.push((n, d));
                }
            }
            Morceau::Var(Var::Inconnue, brut) => {
                if !a.inconnues.contains(&brut) {
                    a.inconnues.push(brut);
                }
            }
            _ => {}
        }
    }
    a
}

const JOURS_FR: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const JOURS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MOIS_FR: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
const MOIS_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// `%A %a %B %b` dans la langue de l'interface (chrono n'a pas de noms français sans ses locales).
fn noms(format: &str, d: NaiveDateTime) -> String {
    use chrono::Datelike;
    let fr = socle::i18n::current() == "fr";
    let (js, ms) = if fr { (&JOURS_FR, &MOIS_FR) } else { (&JOURS_EN, &MOIS_EN) };
    let j = js[d.weekday().num_days_from_monday() as usize];
    let m = ms[d.month0() as usize];
    let court = |s: &str| s.chars().take(if fr { 3 } else { 3 }).collect::<String>();
    format.replace("%A", j).replace("%a", &court(j)).replace("%B", m).replace("%b", &court(m))
}

pub fn deplier(t: &str, cx: &Contexte) -> String {
    // la valeur par défaut d'un champ est celle de sa première déclaration
    let defauts = analyser(t).champs;
    let mut s = String::new();
    for m in decouper(t) {
        match m {
            Morceau::Texte(x) => s.push_str(&x),
            Morceau::Var(Var::Date { mois, secondes, format }, brut) => {
                let mut d = cx.maintenant;
                if mois > 0 {
                    d = d.checked_add_months(Months::new(mois as u32)).unwrap_or(d);
                } else if mois < 0 {
                    d = d.checked_sub_months(Months::new(mois.unsigned_abs())).unwrap_or(d);
                }
                d = d.checked_add_signed(Duration::seconds(secondes)).unwrap_or(d);
                use std::fmt::Write;
                let mut out = String::new();
                if write!(out, "{}", d.format(&noms(&format, d))).is_ok() {
                    s.push_str(&out);
                } else {
                    s.push_str(&brut);
                }
            }
            Morceau::Var(Var::Presse, brut) => s.push_str(cx.presse.unwrap_or(&brut)),
            Morceau::Var(Var::Champ(n, d), _) => {
                let defaut = if d.is_empty() { defauts.iter().find(|c| c.0 == n).map_or("", |c| c.1.as_str()) } else { d.as_str() };
                s.push_str(cx.champs.get(&n).map(String::as_str).unwrap_or(defaut));
            }
            Morceau::Var(Var::Inconnue, brut) => s.push_str(&brut),
        }
    }
    s
}

/// Texte copié en ce moment (sans rien enregistrer), pour `{presse-papiers}`.
pub fn presse_papiers() -> Option<String> {
    match crate::clip::read(std::ptr::null_mut(), &[])?.data {
        crate::clip::Data::Text(t) => Some(t),
        _ => None,
    }
}

/// Nom proposé pour un texte : ses premiers mots.
pub fn nom_depuis(t: &str) -> String {
    // sans les variables : « {date} » ne fait pas un bon nom
    let mut sans = String::new();
    let mut prof = 0;
    for c in t.chars() {
        match c {
            '{' => prof += 1,
            '}' => prof = (prof - 1).max(0),
            c if prof == 0 => sans.push(c),
            _ => {}
        }
    }
    let n: String = sans.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).take(3).collect::<Vec<_>>().join("-").chars().filter(|c| c.is_alphanumeric() || *c == '-').take(24).collect();
    if n.is_empty() { "snippet".into() } else { n.to_lowercase() }
}

// ---------- stockage ----------

fn fichier(dir: &Path) -> std::path::PathBuf {
    dir.join("snippets.bin")
}

/// Lecture seule : aucune clé n'est créée, un fichier absent donne une liste vide.
pub fn charger(dir: &Path) -> Result<Vec<Snippet>, String> {
    let b = match std::fs::read(fichier(dir)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(socle::tr!("snippets illisibles : {e}", e = e)),
    };
    let clair = Crypt::open(&dir.join("cle.bin"))?.open_box(&b)?;
    serde_json::from_slice(&clair).map_err(|e| socle::tr!("snippets illisibles : {e}", e = e))
}

pub fn enregistrer(dir: &Path, v: &[Snippet]) -> Result<(), String> {
    let crypt = Crypt::open(&dir.join("cle.bin"))?;
    let json = serde_json::to_vec(v).map_err(|e| e.to_string())?;
    socle::paths::write_atomic(&fichier(dir), &crypt.seal(&json))
}

pub fn trouver<'a>(v: &'a [Snippet], nom: &str) -> Option<&'a Snippet> {
    let n = nom.trim().trim_start_matches(';').to_lowercase();
    v.iter().find(|s| s.nom.to_lowercase() == n)
}

/// Snippets du Lanceur (`snippets` de ses réglages) : ajoute ceux dont le nom est libre, sans rien
/// retirer ni modifier chez lui. L'exemple fourni par défaut n'est pas repris. Renvoie le nombre ajouté.
pub fn importer_lanceur(v: &mut Vec<Snippet>, json: &[u8]) -> usize {
    let Ok(r) = serde_json::from_slice::<serde_json::Value>(json) else { return 0 };
    let Some(o) = r.get("snippets").and_then(|s| s.as_object()) else { return 0 };
    let mut n = 0;
    for (nom, t) in o {
        let Some(texte) = t.as_str() else { continue };
        if texte.contains("Paramètres de Launcher") || texte.contains("Launcher settings") || trouver(v, nom).is_some() || nom.trim().is_empty() {
            continue;
        }
        v.push(Snippet { id: crate::tableau::nouvel_id(), nom: nom.trim().to_string(), texte: texte.to_string(), t: crate::store::now() });
        n += 1;
    }
    n
}

pub fn reglages_lanceur() -> std::path::PathBuf {
    socle::paths::config_dir("Lanceur").join("settings.json")
}

/// Combien de snippets du Lanceur sont encore à reprendre.
pub fn a_importer(v: &[Snippet]) -> usize {
    match std::fs::read(reglages_lanceur()) {
        Ok(b) => importer_lanceur(&mut v.to_vec(), &b),
        Err(_) => 0,
    }
}

// ---------- ligne de commande (pour le Lanceur) ----------

/// `--snippets --json` : les noms seulement, jamais le contenu.
pub fn cli_liste(dir: &Path) -> String {
    let v = charger(dir).unwrap_or_default();
    let l: Vec<serde_json::Value> = v.iter().map(|s| serde_json::json!({"nom": s.nom, "champs": analyser(&s.texte).champs.into_iter().map(|c| c.0).collect::<Vec<_>>()})).collect();
    serde_json::json!({"v": 1, "snippets": l}).to_string()
}

/// `--snippet <nom> [--champ Nom=valeur]…` : le texte rempli part dans le presse-papiers (hors
/// historique et Win+V : c'est un modèle, pas une copie de l'utilisateur).
pub fn cli_copier(dir: &Path, nom: &str, champs: &[(String, String)]) -> bool {
    let Some(s) = charger(dir).ok().and_then(|v| trouver(&v, nom).cloned()) else { return false };
    let t = remplir(&s.texte, champs);
    crate::clip::write(std::ptr::null_mut(), &crate::clip::Data::Text(t), true).is_ok()
}

/// Texte rempli maintenant, avec les valeurs de champs données.
pub fn remplir(texte: &str, champs: &[(String, String)]) -> String {
    let map: HashMap<String, String> = champs.iter().cloned().collect();
    let presse = if texte.contains('{') { presse_papiers() } else { None };
    deplier(texte, &Contexte { maintenant: chrono::Local::now().naive_local(), presse: presse.as_deref(), champs: &map })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn cx<'a>(p: Option<&'a str>, c: &'a HashMap<String, String>) -> Contexte<'a> {
        // mercredi 15 décembre 2027, 14:30
        Contexte { maintenant: NaiveDate::from_ymd_opt(2027, 12, 15).unwrap().and_hms_opt(14, 30, 0).unwrap(), presse: p, champs: c }
    }

    #[test]
    fn variables() {
        let vide = HashMap::new();
        let d = |t: &str| deplier(t, &cx(Some("COLLÉ"), &vide));
        assert_eq!(d("{date}"), "2027-12-15");
        assert_eq!(d("{heure}"), "14:30");
        assert_eq!(d("{demain}"), "2027-12-16");
        assert_eq!(d("{hier:%d/%m/%Y}"), "14/12/2027");
        assert_eq!(d("{date+7j:%d/%m/%Y}"), "22/12/2027");
        assert_eq!(d("{date+1mois}"), "2028-01-15");
        assert_eq!(d("{date-1sem}"), "2027-12-08");
        assert_eq!(d("{heure+2h}"), "16:30");
        assert_eq!(d("{date:%A %-d %B}"), format!("{} 15 {}", if socle::i18n::current() == "fr" { "mercredi" } else { "Wednesday" }, if socle::i18n::current() == "fr" { "décembre" } else { "December" }));
        assert_eq!(d("Colle : {presse-papiers} !"), "Colle : COLLÉ !");
        assert_eq!(d("{{littéral}} {date}"), "{littéral} 2027-12-15");
        // inconnues : laissées telles quelles
        assert_eq!(d("{curseur} {date+3x} {date:%Q} {truc}"), "{curseur} {date+3x} {date:%Q} {truc}");
        assert_eq!(d("accolade { seule"), "accolade { seule");
    }

    #[test]
    fn noms_proposes() {
        assert_eq!(nom_depuis("Hello {champ:Nom=ami}, comment vas-tu"), "hello-comment-vas-tu");
        assert_eq!(nom_depuis("{date:%d/%m/%Y}"), "snippet");
    }

    #[test]
    fn champs_et_analyse() {
        let t = "Bonjour {champ:Nom=ami}, {champ:Nom}, rdv {champ:Lieu} {inconnu} {champ:Nom}";
        let a = analyser(t);
        assert_eq!(a.champs, vec![("Nom".to_string(), "ami".to_string()), ("Lieu".to_string(), String::new())]);
        assert_eq!(a.inconnues, vec!["{inconnu}".to_string()]);
        let mut c = HashMap::new();
        c.insert("Lieu".to_string(), "Paris".to_string());
        assert_eq!(deplier(t, &cx(None, &c)), "Bonjour ami, ami, rdv Paris {inconnu} ami");
        assert_eq!(deplier("{presse-papiers}", &cx(None, &c)), "{presse-papiers}", "presse-papiers illisible : la variable reste");
    }

    #[test]
    fn stockage_chiffre_import_et_cli() {
        let d = crate::store::tests::tmp("snip");
        assert!(charger(&d).unwrap().is_empty());
        let mut v = vec![Snippet { id: 1, nom: "Signature".into(), texte: "MOT-DE-PASSE-PRIVE {date}".into(), t: 0 }];
        // import : on ajoute ce qui manque, on n'écrase rien, l'exemple fourni est ignoré
        let json = r#"{"snippets": {"signature": "autre", "adresse": "12 rue X", "exemple": "Texte copié par ;exemple — modifie la liste dans « Paramètres de Launcher »."}}"#.as_bytes();
        assert_eq!(importer_lanceur(&mut v, json), 1);
        assert_eq!(v.len(), 2);
        assert_eq!(trouver(&v, ";Signature").unwrap().texte, "MOT-DE-PASSE-PRIVE {date}", "l'existant reste");
        std::fs::create_dir_all(&d).unwrap();
        enregistrer(&d, &v).unwrap();
        assert!(!std::fs::read(fichier(&d)).unwrap().windows(6).any(|w| w == b"PRIVE "), "en clair sur le disque");
        assert_eq!(charger(&d).unwrap().len(), 2);
        // CLI : des noms, jamais le contenu
        let liste = cli_liste(&d);
        assert!(liste.contains("Signature") && liste.contains("adresse") && !liste.contains("MOT-DE-PASSE") && !liste.contains("12 rue"), "{liste}");
        // la rétention de l'historique ne les touche pas
        let mut s = crate::store::Store::open(&d).unwrap();
        s.prune(0, 0, 0);
        assert_eq!(charger(&d).unwrap().len(), 2);
    }
}
