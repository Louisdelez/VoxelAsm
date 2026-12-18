//! Le caisson : un autre système (Linux) dans une machine virtuelle (droit `DROIT_LIRE`). On lit ce qu'il écrit
//! sur sa console, on lui tape des touches, et on répond à ses demandes de fichiers (boîte d'échange).
//!
//! ```ignore
//! use voxel::caisson::Caisson;
//! let c = Caisson::demarrer(256, "")?;
//! let mut t = [0u8; 4096];
//! let n = c.lire(&mut t, 100)?;
//! c.taper(b"aide\r")?;
//! ```

use alloc::vec;
use alloc::vec::Vec;

use appels::caisson::{DEMANDE, DEMARRER, ECHANGE_MAX, ETAT, LIRE, REPONDRE, TAPER};
use appels::{CAISSON, ETROP, FERMER};

use crate::appel::{appel, appel1, resultat};
use crate::{Erreur, Resultat};

/// Linux dans sa machine virtuelle ; elle s'arrête quand il est lâché.
#[derive(Debug)]
pub struct Caisson(pub u32);

impl Caisson {
    /// Démarre Linux avec `memoire_mio` Mio ; `ligne` s'ajoute à sa ligne de commande.
    pub fn demarrer(memoire_mio: u64, ligne: &str) -> Resultat<Caisson> {
        resultat(appel(CAISSON, DEMARRER, memoire_mio, ligne.as_ptr() as u64, ligne.len() as u64, 0, 0)).map(|o| Caisson(o as u32))
    }

    /// Ce que Linux a écrit sur sa console (attend au plus `delai_ms`) ; `Ok(0)` : rien dans le délai ;
    /// `EFERME` : il s'est arrêté.
    pub fn lire(&self, tampon: &mut [u8], delai_ms: u64) -> Resultat<usize> {
        match resultat(appel(CAISSON, LIRE, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64, delai_ms, 0)) {
            Ok(n) => Ok(n as usize),
            Err(Erreur(e)) if e == -appels::EVIDE => Ok(0),
            Err(e) => Err(e),
        }
    }

    /// Tape des octets sur sa console.
    pub fn taper(&self, d: &[u8]) -> Resultat<()> {
        for morceau in d.chunks(4096) {
            resultat(appel(CAISSON, TAPER, u64::from(self.0), morceau.as_ptr() as u64, morceau.len() as u64, 0, 0))?;
        }
        Ok(())
    }

    /// La demande d'échange en attente, s'il y en a une.
    pub fn demande(&self) -> Resultat<Option<Vec<u8>>> {
        let mut t = vec![0u8; 4096];
        loop {
            match resultat(appel(CAISSON, DEMANDE, u64::from(self.0), t.as_mut_ptr() as u64, t.len() as u64, 0, 0)) {
                Ok(n) => {
                    t.truncate(n as usize);
                    return Ok(Some(t));
                }
                Err(Erreur(e)) if e == -appels::EVIDE => return Ok(None),
                Err(Erreur(e)) if e == -ETROP && t.len() < ECHANGE_MAX => t.resize(ECHANGE_MAX, 0),
                Err(e) => return Err(e),
            }
        }
    }

    /// La réponse à la demande prise.
    pub fn repondre(&self, r: &[u8]) -> Resultat<()> {
        resultat(appel(CAISSON, REPONDRE, u64::from(self.0), r.as_ptr() as u64, r.len() as u64, 0, 0)).map(|_| ())
    }

    /// Vrai si Linux s'est arrêté.
    pub fn arrete(&self) -> bool {
        appel(CAISSON, ETAT, u64::from(self.0), 0, 0, 0, 0) != 0
    }
}

impl Drop for Caisson {
    fn drop(&mut self) {
        appel1(FERMER, u64::from(self.0));
    }
}
