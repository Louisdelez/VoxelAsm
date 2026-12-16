//! Canaux (messages entre processus ou fils) et mémoire partagée.

use appels::{CANAL, ENVOYER, FERMER, PARTAGE, PROJETER_PARTAGE, RECEVOIR, TAILLE};

use crate::Resultat;
use crate::appel::{appel0, appel1, appel3, appel4, resultat};

/// Un bout de canal (un objet du processus).
#[derive(Clone, Copy, Debug)]
pub struct Canal(pub u32);

/// Deux bouts reliés.
pub fn canal() -> Resultat<(Canal, Canal)> {
    let r = resultat(appel0(CANAL))?;
    Ok((Canal(r as u32), Canal((r >> 32) as u32)))
}

impl Canal {
    pub fn envoyer(&self, message: &[u8]) -> Resultat<()> {
        resultat(appel3(ENVOYER, u64::from(self.0), message.as_ptr() as u64, message.len() as u64)).map(|_| ())
    }

    /// Reçoit un message (au plus `delai_ms`, `u64::MAX` : sans limite) ; rend sa longueur.
    pub fn recevoir(&self, tampon: &mut [u8], delai_ms: u64) -> Resultat<usize> {
        resultat(appel4(RECEVOIR, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64, delai_ms)).map(|n| n as usize)
    }

    pub fn fermer(self) {
        appel1(FERMER, u64::from(self.0));
    }
}

/// Une mémoire partageable (un objet du processus).
#[derive(Clone, Copy, Debug)]
pub struct Partage(pub u32);

pub fn partage(pages: u64) -> Resultat<Partage> {
    resultat(appel1(PARTAGE, pages)).map(|o| Partage(o as u32))
}

impl Partage {
    /// La mémoire partagée, vue dans ce processus.
    pub fn projeter(&self) -> Resultat<&'static mut [u8]> {
        let taille = resultat(appel1(TAILLE, u64::from(self.0)))? as usize;
        let a = resultat(appel1(PROJETER_PARTAGE, u64::from(self.0)))?;
        Ok(unsafe { core::slice::from_raw_parts_mut(a as *mut u8, taille) })
    }
}
