//! Les documents du coffre posé contre la machine du programme : les lister, les lire, en écrire (appel
//! `MONDE`, droit `DROIT_DOCUMENTS`, donné aux programmes des machines du monde).
//!
//! ```ignore
//! for f in voxel::documents::liste()? {
//!     println!("{} ({} octets)", f.nom, f.taille);
//! }
//! let id = voxel::documents::ecrire(0, "notes.txt", b"Bonjour")?;
//! ```

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use appels::monde as m;
use appels::{EINVALIDE, MONDE};

use crate::appel::{appel, resultat};
use crate::{Erreur, Resultat};

pub use appels::monde::{BOBINE, BOITE, CARNET, CRISTAL, TOILE};

/// La fiche d'un document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fiche {
    pub id: u32,
    /// [`CARNET`], [`TOILE`], [`CRISTAL`], [`BOBINE`] ou [`BOITE`].
    pub genre: u8,
    pub taille: u64,
    /// Secondes depuis 1970 (0 : inconnue).
    pub modifie: i64,
    pub nom: String,
}

/// Le monde a dix secondes pour répondre.
const DELAI_MS: u64 = 10_000;

/// Une demande au monde ; la réponse entière (le tampon grandit s'il le faut).
pub fn demander(requete: &[u8]) -> Resultat<Vec<u8>> {
    demander_avec(requete, 4096)
}

/// Une demande au monde, avec d'emblée `place` octets pour la réponse.
fn demander_avec(requete: &[u8], place: usize) -> Resultat<Vec<u8>> {
    let mut r = vec![0u8; place.max(16)];
    loop {
        let n = resultat(appel(MONDE, requete.as_ptr() as u64, requete.len() as u64, r.as_mut_ptr() as u64, r.len() as u64, DELAI_MS, 0))? as usize;
        if n <= r.len() {
            r.truncate(n);
            return Ok(r);
        }
        // Coupée : on redemande avec la place qu'il faut (les demandes sont sans effet de bord, sauf écrire,
        // dont la réponse tient toujours).
        r.resize(n, 0);
    }
}

/// Lit le disque du caisson de la machine (au plus `appels::monde::LIRE_MAX` octets ; des zéros là où rien n'a
/// été écrit).
pub fn disque_lire(decalage: u64, longueur: u32) -> Resultat<Vec<u8>> {
    let mut q = Vec::from([appels::monde::DISQUE_LIRE]);
    q.extend_from_slice(&decalage.to_le_bytes());
    q.extend_from_slice(&longueur.to_le_bytes());
    let r = demander_avec(&q, longueur as usize)?;
    if r.len() != longueur as usize {
        return Err(Erreur(-EINVALIDE));
    }
    Ok(r)
}

/// Écrit sur le disque du caisson de la machine (tout ou rien).
pub fn disque_ecrire(decalage: u64, donnees: &[u8]) -> Resultat<()> {
    let mut q = Vec::with_capacity(9 + donnees.len());
    q.push(appels::monde::DISQUE_ECRIRE);
    q.extend_from_slice(&decalage.to_le_bytes());
    q.extend_from_slice(donnees);
    demander(&q).map(|_| ())
}

/// Ce que ce programme a gardé dans sa machine (rien la première fois) : rangé et chiffré dans le monde, effacé
/// quand on casse la machine.
pub fn memoire() -> Resultat<Vec<u8>> {
    demander(&[m::MEMOIRE_LIRE])
}

/// Remplace ce que ce programme garde dans sa machine (au plus `appels::monde::MEMOIRE_MAX` octets).
pub fn retenir(donnees: &[u8]) -> Resultat<()> {
    let mut q = Vec::with_capacity(1 + donnees.len());
    q.push(m::MEMOIRE_ECRIRE);
    q.extend_from_slice(donnees);
    demander(&q).map(|_| ())
}

fn lire_u32(d: &[u8], i: usize) -> Resultat<u32> {
    Ok(u32::from_le_bytes(d.get(i..i + 4).ok_or(Erreur(-EINVALIDE))?.try_into().unwrap()))
}

fn lire_u64(d: &[u8], i: usize) -> Resultat<u64> {
    Ok(u64::from_le_bytes(d.get(i..i + 8).ok_or(Erreur(-EINVALIDE))?.try_into().unwrap()))
}

/// Les documents du coffre, dans l'ordre de ses cases.
pub fn liste() -> Resultat<Vec<Fiche>> {
    let r = demander(&[m::DOC_LISTE])?;
    let n = lire_u32(&r, 0)? as usize;
    let mut v = Vec::with_capacity(n.min(1024));
    let mut i = 4;
    for _ in 0..n {
        let id = lire_u32(&r, i)?;
        let genre = *r.get(i + 4).ok_or(Erreur(-EINVALIDE))?;
        let taille = lire_u64(&r, i + 5)?;
        let modifie = lire_u64(&r, i + 13)? as i64;
        let l = usize::from(u16::from_le_bytes(r.get(i + 21..i + 23).ok_or(Erreur(-EINVALIDE))?.try_into().unwrap()));
        let nom = String::from_utf8_lossy(r.get(i + 23..i + 23 + l).ok_or(Erreur(-EINVALIDE))?).into_owned();
        i += 23 + l;
        v.push(Fiche { id, genre, taille, modifie, nom });
    }
    Ok(v)
}

/// `longueur` octets (au plus 1 Mio) du document `id` depuis `decalage` ; moins à la fin du document.
pub fn lire(id: u32, decalage: u64, longueur: u32) -> Resultat<Vec<u8>> {
    let mut q = vec![m::DOC_LIRE];
    q.extend_from_slice(&id.to_le_bytes());
    q.extend_from_slice(&decalage.to_le_bytes());
    q.extend_from_slice(&longueur.min(m::LIRE_MAX).to_le_bytes());
    demander_avec(&q, longueur.min(m::LIRE_MAX) as usize)
}

/// Tout le document (`taille` : celle de sa fiche).
pub fn lire_tout(id: u32, taille: u64) -> Resultat<Vec<u8>> {
    let mut d = Vec::with_capacity(taille as usize);
    while (d.len() as u64) < taille {
        let m = lire(id, d.len() as u64, (taille - d.len() as u64).min(u64::from(m::LIRE_MAX)) as u32)?;
        if m.is_empty() {
            break;
        }
        d.extend_from_slice(&m);
    }
    Ok(d)
}

/// Écrit un document : `id` 0 en crée un, rangé dans le coffre (le nom dit son genre : `.txt` → carnet,
/// `.png` → toile…) ; sinon le carnet `id` est réécrit (et renommé si `nom` n'est pas vide). Rend son numéro.
pub fn ecrire(id: u32, nom: &str, contenu: &[u8]) -> Resultat<u32> {
    let nom = &nom.as_bytes()[..nom.len().min(255)];
    let mut q = Vec::with_capacity(7 + nom.len() + contenu.len());
    q.push(m::DOC_ECRIRE);
    q.extend_from_slice(&id.to_le_bytes());
    q.extend_from_slice(&(nom.len() as u16).to_le_bytes());
    q.extend_from_slice(nom);
    q.extend_from_slice(contenu);
    let r = demander(&q)?;
    lire_u32(&r, 0)
}

/// Nom d'un genre.
pub fn nom_genre(g: u8) -> &'static str {
    match g {
        CARNET => "carnet",
        TOILE => "toile",
        CRISTAL => "cristal sonore",
        BOBINE => "bobine",
        _ => "boîte scellée",
    }
}
