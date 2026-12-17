//! Le bureau dans le monde : les documents sont des objets (carnet, toile, cristal sonore, bobine, boîte
//! scellée), rangés dans des coffres étiquetés et reliés en dossiers ; l'incinérateur garde 30 jours ce qu'on y
//! jette ; l'index retrouve un document par son nom ou son contenu.
//!
//! Dans le magasin :
//! - `docs/N` : la fiche du document `N` (genre, nom, taille, dates, nombre de morceaux) ;
//! - `docs/N/K` : son contenu, en morceaux de [`MORCEAU`] octets (écrits avant la fiche : un document dont la
//!   fiche existe est entier) ;
//! - `monde/etiquettes/X,Y,Z` : le nom d'un coffre et le coffre qui le contient ;
//! - `monde/corbeille` : ce que gardent les incinérateurs.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::inventaire::Pile;
use crate::objets::{self, Objet};

pub type Position = (i32, i32, i32);

/// Taille des morceaux du contenu dans le magasin.
pub const MORCEAU: usize = 512 * 1024;
/// Le plus gros document qu'on fait entrer (le magasin d'une clé de 256 Mio en tient plusieurs).
pub const TAILLE_MAX: u64 = 32 * 1024 * 1024;
/// Ce que garde un incinérateur avant de brûler un document : 30 jours.
pub const GARDE: i64 = 30 * 86400;
/// Un carnet tient au plus ce nombre d'octets de texte.
pub const CARNET_MAX: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Genre {
    Carnet,
    Toile,
    Cristal,
    Bobine,
    Boite,
}

impl Genre {
    pub const TOUS: [Genre; 5] = [Genre::Carnet, Genre::Toile, Genre::Cristal, Genre::Bobine, Genre::Boite];

    pub fn objet(self) -> Objet {
        match self {
            Genre::Carnet => objets::CARNET,
            Genre::Toile => objets::TOILE,
            Genre::Cristal => objets::CRISTAL_SONORE,
            Genre::Bobine => objets::BOBINE,
            Genre::Boite => objets::BOITE,
        }
    }

    pub fn de_objet(o: Objet) -> Option<Genre> {
        Genre::TOUS.into_iter().find(|g| g.objet() == o)
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn de(c: u8) -> Option<Genre> {
        Genre::TOUS.get(usize::from(c)).copied()
    }

    /// Le genre d'un fichier, d'après son extension.
    pub fn de_nom(nom: &str) -> Genre {
        let ext = nom.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "txt" | "md" | "text" | "csv" | "log" | "ini" | "cfg" | "conf" | "json" | "xml" | "html" | "htm" | "rs" | "c" | "h"
            | "py" | "sh" => Genre::Carnet,
            "png" | "jpg" | "jpeg" | "bmp" | "ppm" | "gif" | "tga" | "webp" | "svg" => Genre::Toile,
            "wav" | "flac" | "mp3" | "ogg" | "opus" | "aac" | "m4a" | "mid" => Genre::Cristal,
            "mp4" | "mkv" | "avi" | "webm" | "mov" | "mpg" | "mpeg" => Genre::Bobine,
            _ => Genre::Boite,
        }
    }
}

/// La fiche d'un document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Doc {
    pub id: u32,
    pub genre: Genre,
    pub nom: String,
    pub taille: u64,
    /// Secondes depuis 1970 (0 : inconnue).
    pub cree: i64,
    pub modifie: i64,
}

const VERSION_DOC: u8 = 1;

impl Doc {
    pub fn morceaux(&self) -> u32 {
        morceaux(self.taille)
    }

    pub fn coder(&self) -> Vec<u8> {
        let mut d = alloc::vec![VERSION_DOC, self.genre.code()];
        d.extend_from_slice(&self.taille.to_le_bytes());
        d.extend_from_slice(&self.cree.to_le_bytes());
        d.extend_from_slice(&self.modifie.to_le_bytes());
        d.extend_from_slice(self.nom.as_bytes());
        d
    }

    pub fn decoder(id: u32, d: &[u8]) -> Option<Doc> {
        if d.len() < 26 || d[0] != VERSION_DOC {
            return None;
        }
        let i = |o: usize| i64::from_le_bytes(d[o..o + 8].try_into().unwrap());
        Some(Doc {
            id,
            genre: Genre::de(d[1])?,
            taille: i(2) as u64,
            cree: i(10),
            modifie: i(18),
            nom: String::from(core::str::from_utf8(&d[26..]).ok()?),
        })
    }
}

pub fn morceaux(taille: u64) -> u32 {
    taille.div_ceil(MORCEAU as u64) as u32
}

pub fn cle_doc(id: u32) -> String {
    format!("docs/{id}")
}

pub fn cle_morceau(id: u32, k: u32) -> String {
    format!("docs/{id}/{k}")
}

/// Le numéro d'une clé de fiche (`docs/N`) ; rien pour un morceau.
pub fn decoder_cle_doc(cle: &[u8]) -> Option<u32> {
    let n = core::str::from_utf8(cle.strip_prefix(b"docs/")?).ok()?;
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    n.parse().ok().filter(|&n| n != 0)
}

/// Un nom de fichier acceptable pour une clé FAT32 (ni `/`, ni `:`…, au plus 100 caractères).
pub fn nom_fichier(nom: &str) -> String {
    let mut s: String = nom
        .chars()
        .map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .take(100)
        .collect::<String>()
        .trim()
        .trim_end_matches('.')
        .into();
    if s.is_empty() {
        s.push_str("document");
    }
    s
}

/// Un texte sans casse ni accents (pour comparer).
pub fn plier(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    for c in s.chars() {
        let (a, b) = crate::police::ramener(c);
        r.push(a);
        if let Some(b) = b {
            r.push(b);
        }
    }
    r
}

/// Le document répond-il à la recherche (tous les mots, dans le nom ou le texte) ?
pub fn correspond(doc: &Doc, texte: Option<&str>, requete: &str) -> bool {
    let nom = plier(&doc.nom);
    let texte = texte.map(plier).unwrap_or_default();
    let mots: Vec<String> = requete.split_whitespace().map(plier).collect();
    !mots.is_empty() && mots.iter().all(|m| nom.contains(m.as_str()) || texte.contains(m.as_str()))
}

// --- Coffres-dossiers -------------------------------------------------------------------------------------------

/// Le nom d'un coffre, et le coffre qui le contient (son dossier parent).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Etiquette {
    pub nom: String,
    pub parent: Option<Position>,
}

impl Etiquette {
    pub fn coder(&self) -> Vec<u8> {
        let mut d = alloc::vec![u8::from(self.parent.is_some())];
        let (x, y, z) = self.parent.unwrap_or_default();
        for v in [x, y, z] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(self.nom.as_bytes());
        d
    }

    pub fn decoder(d: &[u8]) -> Option<Etiquette> {
        if d.len() < 13 || d[0] > 1 {
            return None;
        }
        let i = |o: usize| i32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        Some(Etiquette { parent: (d[0] == 1).then(|| (i(1), i(5), i(9))), nom: String::from(core::str::from_utf8(&d[13..]).ok()?) })
    }
}

pub const PREFIXE_ETIQUETTES: &[u8] = b"monde/etiquettes/";
pub const CLE_CORBEILLE: &[u8] = b"monde/corbeille";

pub fn cle_etiquette(p: Position) -> String {
    format!("monde/etiquettes/{},{},{}", p.0, p.1, p.2)
}

/// La position d'une clé `PREFIXE` + `X,Y,Z`.
pub fn decoder_position(cle: &[u8], prefixe: &[u8]) -> Option<Position> {
    let reste = core::str::from_utf8(cle.strip_prefix(prefixe)?).ok()?;
    let mut it = reste.split(',');
    let p = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    it.next().is_none().then_some(p)
}

/// Nom affiché d'un coffre.
pub fn nom_coffre(p: Position, etiquettes: &BTreeMap<Position, Etiquette>) -> String {
    match etiquettes.get(&p) {
        Some(e) if !e.nom.is_empty() => e.nom.clone(),
        _ => format!("Coffre {},{},{}", p.0, p.1, p.2),
    }
}

/// Le chemin d'un coffre : les noms de ses dossiers parents, de la racine à lui (`/Projets/Photos`).
pub fn chemin(p: Position, etiquettes: &BTreeMap<Position, Etiquette>) -> String {
    let mut noms = Vec::new();
    let mut c = Some(p);
    while let Some(q) = c {
        if noms.len() >= 32 {
            noms.push(String::from("…"));
            break;
        }
        noms.push(nom_coffre(q, etiquettes));
        c = etiquettes.get(&q).and_then(|e| e.parent);
    }
    let mut s = String::new();
    for n in noms.iter().rev() {
        s.push('/');
        s.push_str(n);
    }
    s
}

/// Peut-on ranger le coffre `enfant` dans `parent` sans faire de boucle ?
pub fn relier_possible(enfant: Position, parent: Position, etiquettes: &BTreeMap<Position, Etiquette>) -> bool {
    let mut c = Some(parent);
    for _ in 0..64 {
        match c {
            None => return true,
            Some(q) if q == enfant => return false,
            Some(q) => c = etiquettes.get(&q).and_then(|e| e.parent),
        }
    }
    false
}

/// Les coffres rangés directement dans `p`.
pub fn enfants(p: Position, etiquettes: &BTreeMap<Position, Etiquette>) -> Vec<Position> {
    etiquettes.iter().filter(|(_, e)| e.parent == Some(p)).map(|(&q, _)| q).collect()
}

// --- Corbeille (incinérateurs) ----------------------------------------------------------------------------------

/// Un document jeté : brûlé [`GARDE`] secondes après `date`. `qui` : l'habitant qui l'a jeté (lui seul le
/// voit et le reprend ; vide pour ce qui a été jeté avant les habitants).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jete {
    pub pile: Pile,
    pub date: i64,
    pub qui: [u8; 16],
}

impl Jete {
    pub fn new(pile: Pile, date: i64, qui: &str) -> Jete {
        let mut q = [0u8; 16];
        let n = qui.len().min(16);
        q[..n].copy_from_slice(&qui.as_bytes()[..n]);
        Jete { pile, date, qui: q }
    }

    pub fn qui(&self) -> &str {
        let n = self.qui.iter().position(|&c| c == 0).unwrap_or(16);
        core::str::from_utf8(&self.qui[..n]).unwrap_or("")
    }

    /// `nom` le voit dans l'incinérateur.
    pub fn a(&self, nom: &str) -> bool {
        self.qui[0] == 0 || self.qui() == nom
    }
}

/// Marque du format de la corbeille avec les habitants (l'ancien : 14 octets par document, une longueur paire).
const CORBEILLE_V2: u8 = 0xC2;

pub fn coder_corbeille(c: &[Jete]) -> Vec<u8> {
    let mut d = Vec::with_capacity(1 + c.len() * 30);
    d.push(CORBEILLE_V2);
    for j in c {
        d.extend_from_slice(&j.pile.objet.to_le_bytes());
        d.extend_from_slice(&j.pile.doc.to_le_bytes());
        d.extend_from_slice(&j.date.to_le_bytes());
        d.extend_from_slice(&j.qui);
    }
    d
}

pub fn decoder_corbeille(d: &[u8]) -> Vec<Jete> {
    let (taille, d) = match d.first() {
        Some(&CORBEILLE_V2) if d.len() % 30 == 1 => (30, &d[1..]),
        _ => (14, d),
    };
    d.chunks_exact(taille)
        .filter_map(|c| {
            let objet = u16::from_le_bytes([c[0], c[1]]);
            let doc = u32::from_le_bytes(c[2..6].try_into().unwrap());
            let date = i64::from_le_bytes(c[6..14].try_into().unwrap());
            let qui = if taille == 30 { c[14..30].try_into().unwrap() } else { [0; 16] };
            (objets::document(objet) && doc != 0).then_some(Jete { pile: Pile::document(objet, doc), date, qui })
        })
        .collect()
}

/// Sépare ce qui est encore gardé de ce qui doit brûler maintenant ; rend ce qui brûle.
pub fn bruler(c: &mut Vec<Jete>, maintenant: i64) -> Vec<Jete> {
    let (garde, brule): (Vec<Jete>, Vec<Jete>) = c.iter().partition(|j| maintenant - j.date < GARDE);
    *c = garde;
    brule
}

/// Jours entiers qui restent avant qu'un document jeté brûle.
pub fn jours_restants(j: &Jete, maintenant: i64) -> i64 {
    ((GARDE - (maintenant - j.date)).max(0) + 86399) / 86400
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fiches_et_recherche() {
        let d = Doc { id: 12, genre: Genre::Carnet, nom: String::from("Liste des courses"), taille: 42, cree: 1_700_000_000, modifie: 1_700_000_100 };
        assert_eq!(Doc::decoder(12, &d.coder()), Some(d.clone()));
        assert_eq!(Doc::decoder(12, &d.coder()[..20]), None);
        assert_eq!(decoder_cle_doc(cle_doc(12).as_bytes()), Some(12));
        assert_eq!(decoder_cle_doc(cle_morceau(12, 3).as_bytes()), None);
        assert_eq!(decoder_cle_doc(b"docs/"), None);
        assert_eq!(morceaux(0), 0);
        assert_eq!(morceaux(MORCEAU as u64 + 1), 2);
        assert_eq!(Genre::de_nom("Vacances.JPG"), Genre::Toile);
        assert_eq!(Genre::de_nom("chanson.ogg"), Genre::Cristal);
        assert_eq!(Genre::de_nom("LISEZMOI.TXT"), Genre::Carnet);
        assert_eq!(Genre::de_nom("archive.zip"), Genre::Boite);
        assert_eq!(Genre::de_nom("sans extension"), Genre::Boite);
        for g in Genre::TOUS {
            assert_eq!(Genre::de_objet(g.objet()), Some(g));
            assert_eq!(Genre::de(g.code()), Some(g));
        }
        assert_eq!(nom_fichier("a/b:c?.txt"), "a_b_c_.txt");
        assert_eq!(nom_fichier("  ...  "), "document");
        // Sans casse ni accents, tous les mots.
        assert!(correspond(&d, Some("du pain, des pommes"), "courses POMMES"));
        assert!(correspond(&d, None, "liste"));
        assert!(!correspond(&d, Some("du pain"), "liste beurre"));
        assert!(!correspond(&d, None, "  "));
        let e = Doc { nom: String::from("Été à la mer"), genre: Genre::Toile, ..d };
        assert!(correspond(&e, None, "ete"));
    }

    #[test]
    fn coffres_dossiers() {
        let mut m = BTreeMap::new();
        let (a, b, c) = ((0, 10, 0), (1, 10, 0), (2, 10, 0));
        m.insert(a, Etiquette { nom: String::from("Projets"), parent: None });
        m.insert(b, Etiquette { nom: String::from("Photos"), parent: Some(a) });
        assert_eq!(Etiquette::decoder(&m[&b].coder()), Some(m[&b].clone()));
        assert_eq!(chemin(b, &m), "/Projets/Photos");
        assert_eq!(chemin(c, &m), "/Coffre 2,10,0");
        assert!(relier_possible(c, b, &m));
        assert!(!relier_possible(a, b, &m));
        assert!(!relier_possible(a, a, &m));
        assert_eq!(enfants(a, &m), [b]);
        assert_eq!(decoder_position(cle_etiquette((-3, 4, 5)).as_bytes(), PREFIXE_ETIQUETTES), Some((-3, 4, 5)));
        // Une boucle (abîmée) ne bloque pas.
        m.insert(a, Etiquette { nom: String::from("Projets"), parent: Some(b) });
        assert!(chemin(b, &m).len() < 1000);
    }

    #[test]
    fn incinerateur() {
        let mut c = alloc::vec![
            Jete::new(Pile::document(objets::CARNET, 3), 1000, "ada"),
            Jete::new(Pile::document(objets::TOILE, 4), 1000 + GARDE, ""),
        ];
        assert_eq!(decoder_corbeille(&coder_corbeille(&c)), c);
        assert!(c[0].a("ada") && !c[0].a("bob") && c[1].a("bob"));
        // L'ancien format (sans habitant) se relit.
        let ancien: alloc::vec::Vec<u8> = [&objets::CARNET.to_le_bytes()[..], &7u32.to_le_bytes(), &55i64.to_le_bytes()].concat();
        assert_eq!(decoder_corbeille(&ancien), alloc::vec![Jete::new(Pile::document(objets::CARNET, 7), 55, "")]);
        assert_eq!(jours_restants(&c[0], 1000), 30);
        assert_eq!(jours_restants(&c[0], 1000 + GARDE - 10), 1);
        assert!(bruler(&mut c, 1000 + GARDE - 1).is_empty());
        let brule = bruler(&mut c, 1000 + GARDE);
        assert_eq!(brule.len(), 1);
        assert_eq!(brule[0].pile.doc, 3);
        assert_eq!(c.len(), 1);
    }
}
