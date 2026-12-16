//! Fichiers et dossiers : `/chemin` sur le volume de démarrage, `NOM:/chemin` sur un autre volume.

use alloc::string::String;
use alloc::vec::Vec;

use appels::{AJOUT, CREER_DOSSIER, DOSSIER, ECRIRE, ECRITURE, FERMER, LECTURE, LIRE, OUVRIR, SUPPRIMER, TAILLE};

use crate::Resultat;
use crate::appel::{appel1, appel2, appel3, appel4, resultat};

/// Un fichier ouvert (fermé, et écrit s'il a changé, quand il est lâché).
pub struct Fichier(pub u32);

impl Fichier {
    fn ouvrir_mode(chemin: &str, mode: u64) -> Resultat<Fichier> {
        resultat(appel3(OUVRIR, chemin.as_ptr() as u64, chemin.len() as u64, mode)).map(|o| Fichier(o as u32))
    }
    pub fn ouvrir(chemin: &str) -> Resultat<Fichier> {
        Self::ouvrir_mode(chemin, LECTURE)
    }
    pub fn creer(chemin: &str) -> Resultat<Fichier> {
        Self::ouvrir_mode(chemin, ECRITURE)
    }
    pub fn ajouter(chemin: &str) -> Resultat<Fichier> {
        Self::ouvrir_mode(chemin, AJOUT)
    }
    pub fn lire(&self, tampon: &mut [u8]) -> Resultat<usize> {
        resultat(appel3(LIRE, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64)).map(|n| n as usize)
    }
    pub fn ecrire(&self, donnees: &[u8]) -> Resultat<usize> {
        resultat(appel3(ECRIRE, u64::from(self.0), donnees.as_ptr() as u64, donnees.len() as u64)).map(|n| n as usize)
    }
    pub fn taille(&self) -> Resultat<u64> {
        resultat(appel1(TAILLE, u64::from(self.0)))
    }
}

impl Drop for Fichier {
    fn drop(&mut self) {
        appel1(FERMER, u64::from(self.0));
    }
}

/// Tout le contenu d'un fichier.
pub fn lire(chemin: &str) -> Resultat<Vec<u8>> {
    let f = Fichier::ouvrir(chemin)?;
    let mut v = alloc::vec![0; f.taille()? as usize];
    let n = f.lire(&mut v)?;
    v.truncate(n);
    Ok(v)
}

/// Crée (ou remplace) un fichier.
pub fn ecrire(chemin: &str, donnees: &[u8]) -> Resultat<()> {
    Fichier::creer(chemin)?.ecrire(donnees).map(|_| ())
}

/// Noms du contenu d'un dossier (les dossiers finissent par `/`).
pub fn dossier(chemin: &str) -> Resultat<Vec<String>> {
    let mut t = alloc::vec![0u8; 16384];
    let n = resultat(appel4(DOSSIER, chemin.as_ptr() as u64, chemin.len() as u64, t.as_mut_ptr() as u64, t.len() as u64))? as usize;
    Ok(String::from_utf8_lossy(&t[..n]).lines().map(String::from).collect())
}

pub fn supprimer(chemin: &str) -> Resultat<()> {
    resultat(appel2(SUPPRIMER, chemin.as_ptr() as u64, chemin.len() as u64)).map(|_| ())
}

pub fn creer_dossier(chemin: &str) -> Resultat<()> {
    resultat(appel2(CREER_DOSSIER, chemin.as_ptr() as u64, chemin.len() as u64)).map(|_| ())
}
