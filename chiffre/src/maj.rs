//! Les mises à jour signées : un manifeste (texte) qui donne, pour chaque fichier, son empreinte SHA-256, sa
//! taille et son chemin sous `\VOXELASM\`, signé par Ed25519. La clé publique est fixée dans le programme qui
//! l'applique ; la clé privée ne quitte pas la machine qui prépare la mise à jour (`tools/maj.py`).
//!
//! ```text
//! VOXELASM MISE A JOUR
//! version 2026.12
//! fichier 9f86d081884c7d65…  1234  PROGRAMMES/CONSOLE.ELF
//! ```

use alloc::string::String;
use alloc::vec::Vec;

use crate::c25519::ed25519_verifier;
use crate::sha2::{Hachage, Sha256};

pub const ENTETE: &str = "VOXELASM MISE A JOUR";
pub const FICHIERS_MAX: usize = 256;
pub const TAILLE_MAX: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entree {
    pub empreinte: [u8; 32],
    pub taille: u64,
    /// Sous `\VOXELASM\`, séparé par `/` : lettres, chiffres, `_ - .` ; jamais `..`.
    pub chemin: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifeste {
    pub version: String,
    pub fichiers: Vec<Entree>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErreurMaj {
    /// La signature ne va pas avec la clé : la mise à jour ne vient pas de qui on croit, ou elle a été changée.
    Signature,
    /// Le manifeste est mal écrit.
    Manifeste,
    /// Un chemin sort de `\VOXELASM\` ou a des caractères refusés.
    Chemin,
    /// Un fichier reçu n'a pas la taille ou l'empreinte annoncée.
    Empreinte,
}

fn hex32(t: &str) -> Option<[u8; 32]> {
    if t.len() != 64 {
        return None;
    }
    let mut r = [0u8; 32];
    for (i, o) in r.iter_mut().enumerate() {
        *o = u8::from_str_radix(t.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(r)
}

/// Un chemin permis : relatif, des morceaux non vides de `[A-Za-z0-9_.-]`, aucun `.` ni `..` seul.
pub fn chemin_permis(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 200
        && c.split('/').all(|m| !m.is_empty() && m != "." && m != ".." && m.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)))
}

/// Vérifie la signature du manifeste, puis le lit.
pub fn lire(texte: &[u8], signature: &[u8], publique: &[u8; 32]) -> Result<Manifeste, ErreurMaj> {
    let sig: &[u8; 64] = signature.try_into().map_err(|_| ErreurMaj::Signature)?;
    if !ed25519_verifier(publique, texte, sig) {
        return Err(ErreurMaj::Signature);
    }
    let t = core::str::from_utf8(texte).map_err(|_| ErreurMaj::Manifeste)?;
    let mut lignes = t.lines().map(str::trim).filter(|l| !l.is_empty());
    if lignes.next() != Some(ENTETE) {
        return Err(ErreurMaj::Manifeste);
    }
    let mut m = Manifeste { version: String::new(), fichiers: Vec::new() };
    for l in lignes {
        let mut mots = l.split_ascii_whitespace();
        match mots.next() {
            Some("version") => m.version = mots.collect::<Vec<_>>().join(" "),
            Some("fichier") => {
                let (Some(e), Some(n), Some(c), None) = (mots.next(), mots.next(), mots.next(), mots.next()) else {
                    return Err(ErreurMaj::Manifeste);
                };
                let empreinte = hex32(e).ok_or(ErreurMaj::Manifeste)?;
                let taille: u64 = n.parse().map_err(|_| ErreurMaj::Manifeste)?;
                if taille > TAILLE_MAX || m.fichiers.len() == FICHIERS_MAX {
                    return Err(ErreurMaj::Manifeste);
                }
                if !chemin_permis(c) || m.fichiers.iter().any(|f| f.chemin.eq_ignore_ascii_case(c)) {
                    return Err(ErreurMaj::Chemin);
                }
                m.fichiers.push(Entree { empreinte, taille, chemin: String::from(c) });
            }
            // Les lignes inconnues sont pour des versions futures.
            _ => {}
        }
    }
    if m.fichiers.is_empty() {
        return Err(ErreurMaj::Manifeste);
    }
    Ok(m)
}

impl Entree {
    /// Le fichier reçu est-il bien celui du manifeste ?
    pub fn verifier(&self, d: &[u8]) -> Result<(), ErreurMaj> {
        let h = Sha256::empreinte(d);
        if d.len() as u64 != self.taille || !crate::sha2::egaux(&h[..32], &self.empreinte) {
            return Err(ErreurMaj::Empreinte);
        }
        Ok(())
    }
}
