//! Lecture des QR codes d'une image (locale, sur un fil de fond) et classement du contenu.
//! Rien n'est ouvert tout seul : l'interface montre le contenu, l'utilisateur copie ou ouvre.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Genre {
    /// adresse web (http ou https) : peut s'ouvrir
    Lien,
    /// réseau Wi-Fi : contient le mot de passe
    Wifi,
    /// code d'authentification (otpauth) : contient la clé secrète
    Otp,
    Texte,
}

#[derive(Clone, Debug)]
pub struct Trouve {
    pub texte: String,
    pub genre: Genre,
}

impl Trouve {
    /// Wi-Fi et otpauth contiennent un secret : masqués, copiés hors historique.
    pub fn secret(&self) -> bool {
        matches!(self.genre, Genre::Wifi | Genre::Otp)
    }
}

pub fn classer(t: &str) -> Genre {
    let bas = t.trim().to_ascii_lowercase();
    if bas.starts_with("wifi:") {
        Genre::Wifi
    } else if bas.starts_with("otpauth:") || bas.starts_with("otpauth-migration:") {
        Genre::Otp
    } else if adresse_ouvrable(t).is_some() {
        Genre::Lien
    } else {
        Genre::Texte
    }
}

/// L'adresse, si elle peut s'ouvrir : http ou https seulement, sans espace ni caractère de contrôle.
pub fn adresse_ouvrable(t: &str) -> Option<&str> {
    let t = t.trim();
    let bas = t.to_ascii_lowercase();
    let ok = (bas.starts_with("http://") && t.len() > 7) || (bas.starts_with("https://") && t.len() > 8);
    (ok && !t.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(t)
}

/// Nom du réseau d'un QR Wi-Fi (`WIFI:T:WPA;S:nom;P:mot;;`), le seul morceau non secret.
pub fn ssid(t: &str) -> Option<String> {
    let reste = t.trim().get(5..)?;
    let mut out = String::new();
    let mut ch = reste.chars().peekable();
    // champs séparés par « ; » (échappés par « \ »)
    let mut champ = String::new();
    let mut champs = Vec::new();
    while let Some(c) = ch.next() {
        match c {
            '\\' => {
                if let Some(n) = ch.next() {
                    champ.push(n);
                }
            }
            ';' => champs.push(std::mem::take(&mut champ)),
            c => champ.push(c),
        }
    }
    for c in champs {
        if let Some(s) = c.strip_prefix("S:") {
            out = s.to_string();
        }
    }
    (!out.is_empty()).then_some(out)
}

fn chercher(gris: &[u8], w: usize, h: usize, inverse: bool) -> Vec<String> {
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let v = gris[y * w + x];
        if inverse { 255 - v } else { v }
    });
    img.detect_grids().into_iter().filter_map(|g| g.decode().ok().map(|(_, c)| c)).collect()
}

/// Tous les QR codes lisibles de l'image RGBA : à l'endroit, puis en négatif (clair sur sombre),
/// puis à demi-échelle si l'image est très grande.
pub fn lire(rgba: &[u8], w: u32, h: u32) -> Vec<Trouve> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return Vec::new();
    }
    let gris: Vec<u8> = rgba.chunks_exact(4).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
    let mut textes = chercher(&gris, w, h, false);
    if textes.is_empty() {
        textes = chercher(&gris, w, h, true);
    }
    if textes.is_empty() && w.min(h) >= 1200 {
        let (w2, h2) = (w / 2, h / 2);
        let petit: Vec<u8> = (0..w2 * h2).map(|i| gris[(i / w2 * 2) * w + (i % w2) * 2]).collect();
        textes = chercher(&petit, w2, h2, false);
    }
    let mut vus = Vec::new();
    textes.into_iter().filter(|t| !vus.contains(t) && { vus.push(t.clone()); true }).map(|t| Trouve { genre: classer(&t), texte: t }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QR dessiné par `qrcode` (dépendance de test), 6 px par module, marge de 4 modules.
    fn dessiner(donnees: &str, clair_sur_sombre: bool, ou: (u32, u32), canevas: (u32, u32)) -> Vec<u8> {
        let code = qrcode::QrCode::new(donnees.as_bytes()).unwrap();
        let n = code.width();
        let (fond, encre) = if clair_sur_sombre { (20u8, 240u8) } else { (255, 0) };
        let mut px = vec![fond; (canevas.0 * canevas.1) as usize];
        for (i, c) in code.to_colors().iter().enumerate() {
            if *c == qrcode::Color::Dark {
                let (mx, my) = ((i % n) as u32, (i / n) as u32);
                for dy in 0..6 {
                    for dx in 0..6 {
                        px[((ou.1 + 24 + my * 6 + dy) * canevas.0 + ou.0 + 24 + mx * 6 + dx) as usize] = encre;
                    }
                }
            }
        }
        px.iter().flat_map(|g| [*g, *g, *g, 255]).collect()
    }

    #[test]
    fn lit_les_codes_et_les_classe() {
        let un = dessiner("https://exemple.fr/page?x=1", false, (20, 30), (500, 400));
        let r = lire(&un, 500, 400);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].texte.as_str(), r[0].genre), ("https://exemple.fr/page?x=1", Genre::Lien));
        // clair sur sombre
        let neg = dessiner("bonjour", true, (40, 40), (400, 400));
        assert_eq!(lire(&neg, 400, 400)[0].texte, "bonjour");
        // pas de QR : rien
        assert!(lire(&vec![200u8; 300 * 300 * 4], 300, 300).is_empty());
        assert!(lire(&[], 0, 0).is_empty());
    }

    #[test]
    fn classement_et_adresses() {
        assert_eq!(classer("WIFI:T:WPA;S:Maison;P:secret123;;"), Genre::Wifi);
        assert_eq!(classer("otpauth://totp/Site:moi?secret=ABC"), Genre::Otp);
        assert!(Trouve { texte: "WIFI:S:a;;".into(), genre: Genre::Wifi }.secret());
        assert_eq!(classer("https://exemple.fr"), Genre::Lien);
        // seuls http et https s'ouvrent
        for non in ["javascript:alert(1)", "file:///c:/windows/system32/calc.exe", "ftp://x.fr", "mailto:a@b.fr", "https://", "http://a b.fr", "https://a.fr/\u{0}x", "www.exemple.fr"] {
            assert!(adresse_ouvrable(non).is_none(), "{non}");
            assert_ne!(classer(non), Genre::Lien, "{non}");
        }
        assert_eq!(ssid("WIFI:T:WPA;S:Ma\\;son;P:secret;;").as_deref(), Some("Ma;son"));
    }
}
