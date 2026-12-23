//! Détection de secrets dans un texte copié (heuristiques, std uniquement).
//!
//! Deux familles : ce qui se reconnaît à sa forme (clés, jetons, `mot de passe : …`, carte bancaire),
//! cherché dans tout le texte ; et le mot de passe seul, un mot sans espace qui n'a pas l'air écrit
//! par quelqu'un (références, versions et bouts de code ont des mots et des nombres entiers).

/// Vrai si le texte ressemble à un secret, ou en contient un.
pub fn is_secret(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && (contient_secret(t) || mot_de_passe(t))
}

/// Un secret reconnu à sa forme se trouve quelque part dans le texte (aussi lu dans une capture).
pub fn contient_secret(t: &str) -> bool {
    cles(t) || jetons(t) || adresse_avec_mot_de_passe(t) || champs(t) || carte(t)
}

/// Fenêtre de navigation privée : seul le nom du navigateur, à la fin du titre, le dit. Le titre de la
/// page, devant, peut parler de navigation privée sans l'être.
pub fn navigation_privee(exe: &str, titre: &str) -> bool {
    const NAVIGATEURS: [&str; 18] = ["chrome", "msedge", "firefox", "opera", "brave", "vivaldi", "chromium", "librewolf", "waterfox", "floorp", "zen", "arc", "thorium", "duckduckgo", "mullvadbrowser", "iexplore", "yandex", "browser"];
    const MOTS: [&str; 9] = ["inprivate", "incognito", "navigation privée", "private browsing", "(private)", "(privé)", "(privée)", "fenêtre privée", "private window"];
    let l = titre.to_lowercase().replace('\u{200b}', "");
    let prive = |s: &str| MOTS.iter().any(|m| s.contains(m));
    let l = l.replace(['—', '–'], "-");
    let morceaux: Vec<&str> = l.split(" - ").map(str::trim).collect();
    match morceaux.as_slice() {
        [] => false,
        // page sans titre : « Navigation privée de Mozilla Firefox »
        [seul] => NAVIGATEURS.contains(&exe.to_lowercase().trim_end_matches(".exe")) && prive(seul) && ["firefox", "edge", "chrome", "opera", "brave", "vivaldi"].iter().any(|n| seul.contains(n)),
        // Edge : « Page - [InPrivate] - Microsoft Edge »
        [.., avant, dernier] => prive(dernier) || (morceaux.len() > 2 && avant.trim_matches(['[', ']']) == "inprivate"),
    }
}

fn cles(t: &str) -> bool {
    (t.contains("-----BEGIN ") && t.contains("PRIVATE KEY")) || t.contains("PuTTY-User-Key-File-") || t.contains("AGE-SECRET-KEY-1") || t.contains("otpauth://") || t.contains("otpauth-migration://") || t.trim_start().to_ascii_uppercase().starts_with("WIFI:") && t.contains(";P:") | t.contains(":P:")
}

fn b64url(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

/// Jetons aux préfixes connus, JWT, et ce qui suit « Bearer ».
fn jetons(t: &str) -> bool {
    const PREF: [(&str, usize); 32] = [
        ("ghp_", 20), ("gho_", 20), ("ghu_", 20), ("ghs_", 20), ("ghr_", 20), ("github_pat_", 20), ("glpat-", 20), ("gldt-", 20),
        ("sk_live_", 10), ("rk_live_", 10), ("sk_test_", 10), ("whsec_", 20), ("sk-", 20), ("AIza", 35), ("npm_", 30), ("hf_", 25),
        ("gsk_", 30), ("xai-", 40), ("r8_", 30), ("pypi-", 40), ("rubygems_", 30), ("shpat_", 25), ("shpss_", 25), ("dop_v1_", 40),
        ("sq0atp-", 20), ("sq0csp-", 20), ("dckr_pat_", 20), ("lin_api_", 30), ("ntn_", 30), ("secret_", 40), ("sbp_", 30), ("PMAK-", 30),
    ];
    for w in t.split(|c: char| !(b64url(c) || c == '.')) {
        // JWT : eyJ… en trois morceaux
        if w.starts_with("eyJ") && w.len() >= 20 && w.split('.').count() == 3 && w.split('.').all(|x| !x.is_empty()) {
            return true;
        }
        if w.strip_prefix("SG.").is_some_and(|r| r.len() >= 40 && r.contains('.')) || w.strip_prefix("ya29.").is_some_and(|r| r.len() >= 30) {
            return true;
        }
        for w in w.split('.') {
            let aws = (w.starts_with("AKIA") || w.starts_with("ASIA")) && w.len() == 20 && w[4..].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
            let b = w.as_bytes();
            let slack = b.len() > 14 && ((w.starts_with("xox") && b"abprs".contains(&b[3]) && b[4] == b'-') || w.starts_with("xapp-"));
            // un vrai jeton mêle lettres et chiffres (« sk-learn-contrib-hdbscan-plus » non)
            let connu = PREF.iter().any(|(p, min)| w.strip_prefix(p).is_some_and(|r| r.len() >= *min && (r.bytes().any(|c| c.is_ascii_digit()) || r.bytes().any(|c| c.is_ascii_uppercase()))));
            if aws || slack || connu {
                return true;
            }
        }
    }
    let l = t.to_ascii_lowercase();
    ["bearer ", "authorization: basic "].iter().any(|k| {
        l.match_indices(k).any(|(i, _)| {
            let v = t[i + k.len()..].split(|c: char| c.is_whitespace() || "\"'`,;)".contains(c)).next().unwrap_or("");
            v.len() >= 16 && !modele(v) && v.chars().all(|c| b64url(c) || "./+=~".contains(c)) && v.bytes().any(|c| c.is_ascii_digit())
        })
    })
}

/// Valeur d'exemple ou référence : `<clé>`, `${VAR}`, `your_api_key`, `****`, `process.env.X`…
fn modele(v: &str) -> bool {
    let l = v.to_lowercase();
    v.is_empty()
        || v.starts_with(['<', '$', '{', '%', '[', '('])
        || v.contains("...")
        || v.contains('…')
        || v.chars().all(|c| "*•x-_.".contains(c.to_ascii_lowercase()))
        || ["your", "changeme", "change_me", "placeholder", "xxxx", "votre", "process.env", "os.environ", "getenv", "env.", "secrets."].iter().any(|m| l.contains(m))
        || MOTS_VIDES.contains(&l.trim_end_matches(['.', '!', '?', ',', ';', ':']))
}

/// Ce qui suit « mot de passe : » sans en être un.
const MOTS_VIDES: [&str; 62] = [
    "password", "passwd", "pwd", "pass", "mdp", "motdepasse", "passphrase", "token", "secret", "null", "none", "nil", "undefined", "true", "false", "string", "str", "text", "bool", "int", "number", "any", "varchar", "required", "optional", "obligatoire", "facultatif", "requis",
    "oublié", "oublie", "oubliée", "incorrect", "invalide", "invalid", "wrong", "forgot", "forgotten", "expired", "expiré", "changé", "modifié", "changed", "missing", "manquant", "vide", "empty", "hidden", "masqué", "strong", "weak", "faible", "fort", "non", "oui", "no", "yes", "aucun", "ici", "here", "example", "exemple", "test",
];

/// `://utilisateur:motdepasse@hôte`
fn adresse_avec_mot_de_passe(t: &str) -> bool {
    t.match_indices("://").any(|(i, _)| {
        let a = t[i + 3..].split(|c: char| c == '/' || c.is_whitespace() || c == '"' || c == '\'').next().unwrap_or("");
        a.rsplit_once('@').and_then(|(c, _)| c.split_once(':')).is_some_and(|(u, p)| !u.is_empty() && u != p && !modele(p))
    })
}

/// `mot de passe : x`, `password=x`, `"password": "x"`, `STRIPE_API_KEY=x`.
fn champs(t: &str) -> bool {
    /// (nom, il peut finir un nom plus long : `DB_PASSWORD`, `clientSecret`)
    const NOMS: [(&str, bool); 17] = [
        ("mot de passe", false), ("mots de passe", false), ("code secret", false), ("code pin", false), ("passphrase", true), ("password", true), ("passwd", true), ("mdp", false), ("pwd", true),
        ("secret", true), ("token", true), ("api_key", true), ("apikey", true), ("api key", false), ("access_key", true), ("secret_key", true), ("private_key", true),
    ];
    let l = minuscules(t);
    for (nom, suffixe) in NOMS {
        for (i, _) in l.match_indices(nom) {
            let debut = l[..i].chars().next_back();
            if debut.is_some_and(|c| c.is_alphanumeric() || c == '_') && !suffixe {
                continue;
            }
            let ligne = t[i + nom.len()..].split('\n').next().unwrap_or("");
            // `secret_key_id`, `tokens` : autre chose que le nom cherché
            let r = ligne.trim_start_matches(['"', '\'']).trim_start();
            let Some(r) = r.strip_prefix([':', '=']) else { continue };
            if r.starts_with(['=', ':']) {
                continue; // comparaison, chemin de module
            }
            let env = t[..i + nom.len()].chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').all(|c| !c.is_ascii_lowercase());
            if valeur_secrete(r.trim(), env, matches!(nom, "secret" | "token")) {
                return true;
            }
        }
    }
    false
}

/// Minuscules ASCII seulement : les positions restent celles du texte.
fn minuscules(t: &str) -> String {
    t.to_ascii_lowercase()
}

/// La valeur est-elle un mot de passe écrit là, et pas un nom de variable, un appel ou un type ?
/// `env` : nom tout en majuscules (`.env`). `vague` : le nom seul ne suffit pas (`token`).
fn valeur_secrete(v: &str, env: bool, vague: bool) -> bool {
    if let Some(q) = v.chars().next().filter(|c| "\"'`".contains(*c)) {
        let x = v[1..].split(q).next().unwrap_or("");
        return !x.contains(char::is_whitespace) && x.chars().count() >= 3 && !modele(x) && !(vague && x.len() < 8);
    }
    let x = v.split(|c: char| c.is_whitespace() || c == ';' || c == '&' || c == ',').next().unwrap_or("");
    let reste = v[x.len()..].trim_matches([';', ',', ' ', '\r', '\t']);
    let x = x.trim_end_matches(['"', '\'']);
    let chiffre = x.chars().any(|c| c.is_ascii_digit());
    let lettre = x.chars().any(|c| c.is_alphabetic());
    if modele(x) || x.contains(['(', '[', '{', '<']) || x.ends_with(')') || (!lettre && x.len() < 4) || x.chars().count() < 4 {
        return false;
    }
    if env {
        // MAX_TOKENS=4096, USE_TOKEN=1 : un réglage, pas un secret
        return x.chars().count() >= 6 && (lettre || x.len() >= 8);
    }
    // `self.token`, `config.db.password`, `next_token` : du code
    let nom_de_code = x.chars().all(|c| c.is_ascii_alphabetic() || c == '_' || c == '.') && (x.contains(['_', '.']) || x.chars().skip(1).any(|c| c.is_ascii_uppercase()));
    if nom_de_code || (vague && !(chiffre && x.len() >= 12)) {
        return false;
    }
    // un mot ordinaire ne compte que seul sur sa ligne (« mot de passe : tournesol »)
    let ordinaire = x.chars().all(|c| c.is_alphabetic());
    !ordinaire || (reste.is_empty() || !reste.starts_with(char::is_alphabetic)) && !x.ends_with(['.', '?'])
}

/// Numéro de carte bancaire : la longueur et le début des grands réseaux, clé de contrôle juste.
fn carte(t: &str) -> bool {
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let debut = i;
        let mut c: Vec<u8> = Vec::new();
        let mut fin = i;
        while i < b.len() && (b[i].is_ascii_digit() || (matches!(b[i], b' ' | b'-') && b.get(i + 1).is_some_and(u8::is_ascii_digit) && b[i - 1].is_ascii_digit())) {
            if b[i].is_ascii_digit() {
                c.push(b[i] - b'0');
                fin = i + 1;
            }
            i += 1;
        }
        let colle = |x: Option<&u8>| x.is_some_and(|x| x.is_ascii_alphanumeric() || matches!(x, b'_' | b'.' | b'/' | b'=' | b'-'));
        if !colle(debut.checked_sub(1).and_then(|j| b.get(j))) && !colle(b.get(fin).filter(|x| **x != b'.')) && reseau(&c) && luhn(&c) {
            return true;
        }
    }
    false
}

fn reseau(c: &[u8]) -> bool {
    let p = |n: usize| c.iter().take(n).fold(0u32, |a, d| a * 10 + *d as u32);
    match c.len() {
        15 => matches!(p(2), 34 | 37),
        16 => c[0] == 4 || (51..=55).contains(&p(2)) || (2221..=2720).contains(&p(4)) || p(4) == 6011 || p(2) == 65,
        _ => false,
    }
}

fn luhn(c: &[u8]) -> bool {
    let s: u32 = c.iter().rev().enumerate().map(|(i, d)| if i % 2 == 1 { let x = *d as u32 * 2; if x > 9 { x - 9 } else { x } } else { *d as u32 }).sum();
    s % 10 == 0 && c.iter().any(|d| *d != c[0])
}

#[derive(Clone, Copy, PartialEq)]
enum Classe {
    Lettres,
    Chiffres,
    Signes,
}

/// Morceaux d'un mot : « Firefox », « / », « 138 »… (une majuscule après une minuscule en ouvre un).
fn morceaux(t: &str) -> Vec<(Classe, String)> {
    let mut v: Vec<(Classe, String)> = Vec::new();
    let mut prev = ' ';
    for c in t.chars() {
        let k = if c.is_alphabetic() { Classe::Lettres } else if c.is_ascii_digit() { Classe::Chiffres } else { Classe::Signes };
        let coupe = k == Classe::Lettres && c.is_uppercase() && prev.is_lowercase();
        // « HTMLParser » : la dernière capitale appartient au mot qui suit
        let sigle = k == Classe::Lettres && c.is_lowercase() && v.last().is_some_and(|(q, s)| *q == Classe::Lettres && s.chars().count() > 1 && s.chars().all(char::is_uppercase));
        match v.last_mut() {
            Some((q, s)) if *q == k && !coupe && !sigle => s.push(c),
            Some((_, s)) if sigle => {
                let m = s.pop().unwrap_or_default();
                v.push((k, format!("{m}{c}")));
            }
            _ => v.push((k, c.to_string())),
        }
        prev = c;
    }
    v
}

/// Morceau qu'on pourrait écrire : un mot qui se prononce, un sigle, un nombre.
fn naturel(v: &[(Classe, String)], i: usize) -> bool {
    let (k, s) = &v[i];
    let bord = |j: Option<usize>| j.and_then(|j| v.get(j)).is_none_or(|x| x.0 == Classe::Signes);
    let (gauche, droite) = (bord(i.checked_sub(1)), bord(Some(i + 1)));
    let n = s.chars().count();
    match k {
        Classe::Signes => false,
        // « 138 », « .0. », « 16h30 », pas le 7 de « kP7x »
        Classe::Chiffres => n >= 2 || (gauche && droite) || (n == 1 && i > 0 && v[i - 1].0 == Classe::Lettres && v[i - 1].1.chars().count() >= 3 && droite),
        Classe::Lettres => {
            let voyelle = |c: char| "aeiouyàâäéèêëîïôöùûüœæ".contains(c.to_lowercase().next().unwrap_or(c));
            let mut suite = 0;
            let mut max = 0;
            for c in s.chars() {
                suite = if voyelle(c) { 0 } else { suite + 1 };
                max = max.max(suite);
            }
            let sigle = s.chars().all(char::is_uppercase) && n <= 5 && gauche;
            // lettres qui ne se suivent dans aucun mot : « wqk », « xj »
            let c: Vec<char> = s.to_lowercase().chars().collect();
            let bizarre = c.windows(2).any(|p| !voyelle(p[0]) && !voyelle(p[1]) && (p[0] == 'q' || (p[1] == 'q' && !"cnrsl".contains(p[0])) || p[0] == 'j' || (p[1] == 'j' && !"bnd".contains(p[0])) || "vwxz".contains(p[0]) && "bdfgkmvwxz".contains(p[1]) && p[0] != p[1] || "kvx".contains(p[1]) && "bdfgpvxz".contains(p[0])));
            let voyelles = c.iter().filter(|x| voyelle(**x)).count();
            (n >= 3 && voyelles * 6 >= n && max <= 4 && !bizarre) || (n <= 4 && gauche && droite) || sigle && (n >= 2 || droite) || (n == 1 && !gauche && !droite && i > 0 && v[i - 1].1.len() == 2 && s == "h")
        }
    }
}

/// Un mot seul, sans espace, qui mêle les genres de signes et n'a pas l'air écrit par quelqu'un.
fn mot_de_passe(t: &str) -> bool {
    let n = t.chars().count();
    if !(8..=64).contains(&n) || t.contains(char::is_whitespace) || t.chars().any(char::is_control) {
        return false;
    }
    let signe = |c: char| !c.is_alphanumeric();
    let (min, maj, chif, sig) = (t.chars().any(char::is_lowercase), t.chars().any(char::is_uppercase), t.chars().any(|c| c.is_ascii_digit()), t.chars().any(signe));
    let classes = [min, maj, chif, sig].iter().filter(|x| **x).count();
    if classes < 3 || (classes == 3 && n < 10) || repetitif(t) || forme_connue(t) {
        return false;
    }
    let v = morceaux(t);
    let lisibles: usize = (0..v.len()).filter(|&i| naturel(&v, i)).map(|i| v[i].1.chars().count()).sum();
    let total: usize = v.iter().filter(|m| m.0 != Classe::Signes).map(|m| m.1.chars().count()).sum();
    if lisibles * 2 < total || licence(t) || apple(t) {
        return true;
    }
    // un mot, des chiffres, un signe : la recette habituelle (« Marseille2024! », « Soleil!42Bleu »)
    let code = t.contains(['(', ')', '[', ']', '{', '}', '<', '>', '=', ':', ';', ',', '/', '\\', '"', '\'', '`', '|', '-', '_', '.', '~', '+', '°']);
    let forts = |c: char| "!$*?%&€£@#".contains(c);
    let fin = t.trim_end_matches(forts);
    let mut distincts: Vec<char> = fin.chars().skip(1).filter(|c| "!$*?%&^".contains(*c)).collect();
    distincts.sort_unstable();
    distincts.dedup();
    // ou des morceaux très courts qui se lisent mal (« UE2Sguyy4Gux8xqR »)
    let hache = n >= 12 && v.len() * 12 > n * 5 && lisibles * 4 < total * 3;
    if !code && (distincts.len() >= 2 || hache) {
        return true;
    }
    let recette = !code && min && maj && chif && !t.starts_with(['@', '#']) && {
        let apres_chiffres = fin.len() < t.len() && fin.ends_with(|c: char| c.is_ascii_digit());
        let dedans = fin.chars().any(|c| forts(c) && c != '#' && c != '&' && c != '@');
        apres_chiffres || dedans
    };
    recette
}

/// Peu de signes différents : une ligne de tirets, « Aaaaaaaa1! ».
fn repetitif(t: &str) -> bool {
    let d: std::collections::HashSet<char> = t.chars().collect();
    d.len() * 2 < t.chars().count().min(16)
}

/// Clé de licence : au moins trois groupes de 4 à 8 capitales et chiffres mêlés.
fn licence(t: &str) -> bool {
    let g: Vec<&str> = t.split('-').collect();
    let mele = |x: &&&str| x.bytes().any(|b| b.is_ascii_digit()) && x.bytes().any(|b| b.is_ascii_uppercase());
    g.len() >= 3 && g.iter().all(|x| (4..=8).contains(&x.len()) && x.len() == g[0].len() && x.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())) && g.iter().filter(mele).count() >= 2
}

/// Mot de passe proposé par un iPhone ou un Mac : `xuvwy8-gymroK-fujhef`.
fn apple(t: &str) -> bool {
    let g: Vec<&str> = t.split('-').collect();
    g.len() == 3 && g.iter().all(|x| x.len() == 6 && x.bytes().all(|b| b.is_ascii_alphanumeric())) && t.bytes().filter(u8::is_ascii_digit).count() == 1 && t.bytes().filter(u8::is_ascii_uppercase).count() == 1
}

/// Adresse, chemin, courriel, date, empreinte, fichier, identifiant : longs et mêlés, mais pas secrets.
fn forme_connue(t: &str) -> bool {
    let b = t.as_bytes();
    let lt = t.to_lowercase();
    let domaine = |d: &str| d.contains('.') && !d.starts_with('.') && d.rsplit('.').next().is_some_and(|x| x.len() >= 2 && x.bytes().all(|c| c.is_ascii_lowercase())) && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let url = t.contains("://") || lt.starts_with("www.") || lt.starts_with("mailto:") || t.split_once('/').is_some_and(|(d, _)| domaine(d));
    let chemin = t.starts_with('/') || t.starts_with("./") || t.starts_with("../") || t.starts_with("~/") || t.contains('\\') || (b[1] == b':' && b[0].is_ascii_alphabetic() && matches!(b.get(2), Some(b'/' | b'\\')));
    let email = t.matches('@').count() == 1 && t.split_once('@').is_some_and(|(l, d)| !l.is_empty() && domaine(d));
    let nombre_date = t.chars().all(|c| c.is_ascii_digit() || "-:/.,TZ+ ".contains(c));
    let hex = t.trim_start_matches("0x").trim_start_matches('#').bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'-');
    let fichier = t.rsplit_once('.').is_some_and(|(p, e)| {
        !p.is_empty() && (2..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_lowercase()) && p.chars().filter(|c| "!$%&*?#^=+|<>".contains(*c)).count() == 0
    });
    url || chemin || email || nombre_date || hex || fichier || identifiant(t)
}

/// Identifiant fait de mots (snake/camel/kebab) : segments alphabétiques ≥ 3 ou numériques.
fn identifiant(t: &str) -> bool {
    t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && {
        let v = morceaux(t);
        !licence(t) && !apple(t) && v.iter().enumerate().all(|(i, m)| match m.0 {
            Classe::Signes => true,
            Classe::Chiffres => m.1.len() >= 2 || naturel(&v, i) || v.len() <= 4,
            Classe::Lettres => m.1.len() >= 3,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{is_secret as s, navigation_privee};

    /// Tout est inventé.
    const SECRETS: &[&str] = &[
        "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----\nMIIE",
        "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\nlQOYBGNOTREAL\n-----END PGP PRIVATE KEY BLOCK-----",
        "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none",
        "AGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQQQQQ",
        "otpauth://totp/Demo:tom@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Demo",
        "WIFI:T:WPA;S:Maison;P:tournesol42;;",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTYifQ.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
        "AKIAIOSFODNN7EXAMPLE",
        "token: ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "xoxb-123456789012-abcdefghij",
        "sk_live_51HabcdefghIJKL",
        "sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
        "AIzaSyA1234567890abcdefghijklmnopqrstuv",
        "SG.ngeVfQFYQlKU0ufo8x5d1A.TwL2iGABf9DHoTf09kqeF8tAmbihYzrnopKc1s5cr",
        "hf_AbCdEfGhIjKlMnOpQrStUvWxYz012345",
        "Authorization: Bearer 7f3c9a1e5b2d4f6a8c0e",
        "curl -H 'Authorization: Bearer abc123def456ghi789jkl' https://api.example.com",
        "Server=db;User=sa;Password=Hunter2!;",
        "Server=db;User=sa;Password=tournesol;",
        "postgres://admin:s3cr3t@db.local:5432/app",
        "export STRIPE_API_KEY=\"abc123\"\nDEBUG=1",
        "DB_PASSWORD=tournesol",
        "client_secret: 9f8e7d6c5b4a39281706",
        "{\"user\": \"tom\", \"password\": \"tournesol\"}",
        "password: hunter22",
        "Password: Tournesol",
        "mot de passe : tournesol42",
        "Mot de passe : Tournesol",
        "Identifiant : tom\nMot de passe : kiwi-vert-9\n",
        "mdp: Soleil99",
        "Voici le mot de passe : Azerty!7 à changer",
        "code secret : 48213",
        "4539 1488 0343 6467",
        "5500005555555559",
        "Carte 3782-822463-10005 fin 09/29",
        "kP9#vL2$xQ7!mZ",
        "aB3$kL9m",
        "Zq8vN3tRw7Kp",
        "Xk7-9mQ-2pLw",
        "j7Hd9Kx2Lp",
        "TqWnrGjkPa8s",
        "P@ssw0rd2024!",
        "Marseille2024!",
        "Soleil!42Bleu",
        "xuvwy8-gymroK-fujhef",
        "VK7JG-NPHTM-C97JM-9MPGT-3V66T",
        "u^T4&nW!q8Rz",
        "9}Lw{2pX)kT7(m",
        "Gx4_tR9-bN2.wQ7",
        "dK3:fP8;mW5,zR1",
        "R7v/Q2x+M9k=Lp4",
        "~Hq5]Zt8[Vn3",
        "W4rT9yU2iO7pL5",
        "bT6mZq2XvN8sKd4RfJ7w",
    ];

    const ORDINAIRES: &[&str] = &[
        "",
        "Bonjour,\nvoici le compte rendu de la réunion d'hier.\nCordialement, Paul",
        "https://example.com/Path/To?Id=42&x=Y",
        "youtu.be/dQw4w9WgXcQ",
        "example.com/AbC12-xY",
        "C:\\Projets\\Paul\\Documents\\Rapport2024.docx",
        "/home/paul/projets/Memoire-v2",
        "paul.martin@example.com",
        "Tom.Durand42@example.com",
        "getUserNameFromCache2",
        "max_retry_count_10",
        "1234567890123",
        "2024-11-24T10:30:00Z",
        "9d6bdaa3f1c2e4b5a6978c0d1e2f3a4b5c6d7e8f",
        "123e4567-e89b-12d3-a456-426614174000",
        "Rapport_Final.v2.pdf",
        "un texte avec password sans égal et token",
        "sk-learn",
        "sk-learn-contrib-hdbscan-plus-extras",
        "connect(user=u, password=password)",
        "login(user, password=user_password)",
        "Commande-N°2027/0412B",
        "Commande#20271B",
        "FAC-2027/0412-b",
        "Firefox/138.0.1",
        "Mozilla/5.0",
        "AB-123-CD/2027a",
        "getUser2(id)",
        "margin:0.5rem;Top",
        "@Tom_Durand42!",
        "Python3.12-dev",
        "rgba(12,34,56,A)",
        "Mardi-16h30!",
        "HEAD~3..Main2",
        "#Noel2026Paris",
        "#Menu2>.item",
        "v2.0.1-RC3b",
        "1.21.4-Fabric0.16",
        "x86_64-PC-win32",
        "Windows-11-24H2",
        "RTX-4070-Ti/Super",
        "Core-i7-13700K",
        "ISO-8859-15/Latin9",
        "SKU-10452/Bleu-XL",
        "ISBN:978-2-07-061275-8",
        "Vol.AF1234/Paris-CDG",
        "Salle-B204/Etage2",
        "Chapitre3/Page142",
        "Ref:2026/Dec-0031",
        "Array<String>[10]",
        "items[0].Name",
        "x=Math.max(A1,b2)",
        "useState<User|null>(null)",
        "git@github.com:Exemple/Projet2.git",
        "feature/JIRA-1234-Login",
        "refs/heads/Main2",
        "3x+2y=Total5",
        "$19.99/Mois-TTC",
        "+33-6-12-34-56-78",
        "Tel:+33612345678",
        "UTF-8/Windows-1252",
        "0x7FFE0000ABCD",
        "AA:BB:CC:DD:EE:FF",
        "192.168.1.10:8080/Admin",
        "const token = lexer.next();",
        "token = lexer.next()",
        "let password = read_password();",
        "password: string;",
        "password: String,",
        "Mot de passe : oublié ?",
        "Mot de passe : incorrect.",
        "Password: required",
        "password: self.password,",
        "MAX_TOKENS=4096",
        "USE_TOKEN=true",
        "API_KEY=your_api_key_here",
        "API_KEY=<votre clé>",
        "API_KEY=${STRIPE_KEY}",
        "SECRET_KEY=os.environ['K']",
        "Authorization: Bearer <token>",
        "Authorization: Bearer $TOKEN",
        "postgres://user:password@localhost/app",
        "postgres://postgres:postgres@localhost/app",
        "if token == expected { return; }",
        "Le jeton (token) : une suite de lettres.",
        "Secret : le chocolat noir",
        "1234 5678 9012 3456",
        "4539 1488 0343 6468",
        "356938035643809",
        "Commande 4539148803436467-A",
        "----------------",
        "Aaaaaaaaaaaa1!",
        "Bonjour!Bonjour",
    ];

    #[test]
    fn vrais_secrets() {
        let rates: Vec<_> = SECRETS.iter().filter(|x| !s(x)).collect();
        assert!(rates.is_empty(), "passent en clair : {rates:#?}");
    }

    #[test]
    fn textes_ordinaires() {
        let faux: Vec<_> = ORDINAIRES.iter().filter(|x| s(x)).collect();
        assert!(faux.is_empty(), "pris pour des secrets : {faux:#?}");
    }

    /// Une clé perdue loin dans un fichier copié.
    #[test]
    fn cle_apres_4_ko() {
        assert!(s(&format!("{}\nSTRIPE_KEY=sk_live_51HabcdefghIJKL\n", "# réglage\n".repeat(2000))));
    }

    /// Mots de passe tirés au hasard, comme les proposent les gestionnaires : presque tous reconnus.
    #[test]
    fn generateurs() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut tirage = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 11) as usize % n
        };
        let lettres = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
        for (nom, alphabet, long, mini) in [("16, tous signes", format!("{lettres}!@#$%^&*"), 16, 97), ("14, sans signe", lettres.to_string(), 14, 85), ("20, sans signe", lettres.to_string(), 20, 90)] {
            let a: Vec<char> = alphabet.chars().collect();
            let mdp: Vec<String> = (0..2000).map(|_| (0..long).map(|_| a[tirage(a.len())]).collect()).collect();
            let vus = mdp.iter().filter(|m| s(m)).count();
            eprintln!("{nom} : {} %", vus as f32 / 20.0);
            assert!(vus / 20 >= mini, "{nom} : {} %", vus / 20);
        }
    }

    #[test]
    fn navigation_privee_seulement() {
        let p = navigation_privee;
        for (e, t) in [
            ("msedge.exe", "Accueil - [InPrivate] - Microsoft\u{200b} Edge"),
            ("chrome.exe", "Accueil - Google Chrome (Incognito)"),
            ("firefox.exe", "Accueil — Navigation privée de Mozilla Firefox"),
            ("firefox.exe", "Navigation privée de Mozilla Firefox"),
            ("firefox.exe", "Home — Mozilla Firefox Private Browsing"),
            ("opera.exe", "Accueil - Opera (Private)"),
            ("brave.exe", "Accueil - Brave (Private)"),
        ] {
            assert!(p(e, t), "{t}");
        }
        for (e, t) in [
            ("chrome.exe", "Le mode incognito expliqué - Google Chrome"),
            ("firefox.exe", "Navigation privée : le guide — Mozilla Firefox"),
            ("msedge.exe", "Guide - ouvrir une fenêtre InPrivate - Microsoft Edge"),
            ("notepad.exe", "incognito.txt - Bloc-notes"),
            ("code.exe", "incognito"),
            ("explorer.exe", ""),
        ] {
            assert!(!p(e, t), "{t}");
        }
    }

    #[test]
    fn vite() {
        let long = "mot ".repeat(250_000);
        let t = std::time::Instant::now();
        assert!(!s(&long));
        eprintln!("1 Mo : {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        assert!(t.elapsed().as_millis() < 2000); // marge large (build debug)
    }
}
