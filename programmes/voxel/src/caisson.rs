//! Le caisson : un autre système (Linux) dans une machine virtuelle (droit `DROIT_LIRE`). On lit ce qu'il écrit
//! sur sa console, on lui tape des touches, et on répond à ses demandes de fichiers (boîte d'échange). Il a aussi
//! un écran graphique ([`Caisson::ecran`]) et un clavier PS/2 ([`Caisson::clavier`], [`codes_ps2`]).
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

use appels::caisson::{
    CLAVIER, DEMANDE, DEMARRER, DISQUE_DEMANDE, DISQUE_FINIR, ECHANGE_MAX, ECRAN, ECRAN_OCTETS, ETAT, LIRE, REPONDRE, TAPER,
};
pub use appels::caisson::{ECRAN_HAUTEUR, ECRAN_LARGEUR};
use appels::{CAISSON, ETROP, FERMER};

use crate::appel::{appel, appel1, resultat};
use crate::{Erreur, Resultat};

/// Linux dans sa machine virtuelle ; elle s'arrête quand il est lâché.
#[derive(Debug)]
pub struct Caisson(pub u32);

impl Caisson {
    /// Démarre Linux avec `memoire_mio` Mio ; `ligne` s'ajoute à sa ligne de commande.
    pub fn demarrer(memoire_mio: u64, ligne: &str) -> Resultat<Caisson> {
        Self::demarrer_avec_disque(memoire_mio, ligne, 0)
    }

    /// De même, avec un disque de `disque_mio` Mio dont les demandes arrivent au programme
    /// ([`Caisson::disque_demande`]).
    pub fn demarrer_avec_disque(memoire_mio: u64, ligne: &str, disque_mio: u64) -> Resultat<Caisson> {
        resultat(appel(CAISSON, DEMARRER, memoire_mio, ligne.as_ptr() as u64, ligne.len() as u64, disque_mio, 0)).map(|o| Caisson(o as u32))
    }

    /// La plus ancienne demande du disque : `(op, id, décalage, longueur, octets à écrire)`
    /// (`appels::caisson::DISQUE_LIRE` ou `DISQUE_ECRIRE`).
    pub fn disque_demande(&self) -> Resultat<Option<(u8, u32, u64, u32, Vec<u8>)>> {
        let mut t = vec![0u8; 4096];
        loop {
            match resultat(appel(CAISSON, DISQUE_DEMANDE, u64::from(self.0), t.as_mut_ptr() as u64, t.len() as u64, 0, 0)) {
                Ok(n) if n >= 17 => {
                    t.truncate(n as usize);
                    let id = u32::from_le_bytes(t[1..5].try_into().unwrap());
                    let decalage = u64::from_le_bytes(t[5..13].try_into().unwrap());
                    let longueur = u32::from_le_bytes(t[13..17].try_into().unwrap());
                    let op = t[0];
                    t.drain(..17);
                    return Ok(Some((op, id, decalage, longueur, t)));
                }
                Ok(_) => return Err(Erreur(-appels::EINVALIDE)),
                Err(Erreur(e)) if e == -appels::EVIDE => return Ok(None),
                Err(Erreur(e)) if e == -ETROP && t.len() < ECHANGE_MAX => t.resize(ECHANGE_MAX, 0),
                Err(e) => return Err(e),
            }
        }
    }

    /// La demande `id` du disque est faite (`lu` : les octets lus, tous).
    pub fn disque_finir(&self, id: u32, ok: bool, lu: &[u8]) -> Resultat<()> {
        let mut r = Vec::with_capacity(5 + lu.len());
        r.extend_from_slice(&id.to_le_bytes());
        r.push(u8::from(ok));
        r.extend_from_slice(lu);
        resultat(appel(CAISSON, DISQUE_FINIR, u64::from(self.0), r.as_ptr() as u64, r.len() as u64, 0, 0)).map(|_| ())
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

    /// Copie l'image de son écran ([`ECRAN_LARGEUR`] × [`ECRAN_HAUTEUR`] points `0x00RRVVBB`) : `image` en a
    /// exactement autant.
    pub fn ecran(&self, image: &mut [u32]) -> Resultat<()> {
        if image.len() * 4 != ECRAN_OCTETS {
            return Err(Erreur(-appels::EINVALIDE));
        }
        resultat(appel(CAISSON, ECRAN, u64::from(self.0), image.as_mut_ptr() as u64, ECRAN_OCTETS as u64, 0, 0)).map(|_| ())
    }

    /// Envoie des codes de touches à son clavier PS/2 (voir [`codes_ps2`]).
    pub fn clavier(&self, codes: &[u8]) -> Resultat<()> {
        for morceau in codes.chunks(256) {
            resultat(appel(CAISSON, CLAVIER, u64::from(self.0), morceau.as_ptr() as u64, morceau.len() as u64, 0, 0))?;
        }
        Ok(())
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

/// Les codes PS/2 (jeu 1) d'une touche, d'après son usage HID (`Entree::usage`) : appui, ou relâché (bit 7) ;
/// `0xE0` devant les touches étendues. Rien pour une touche sans code.
pub fn codes_ps2(usage: u32, appuyee: bool) -> Vec<u8> {
    let (etendue, code) = match usage {
        0x04..=0x1D => (false, b"\x1E\x30\x2E\x20\x12\x21\x22\x23\x17\x24\x25\x26\x32\x31\x18\x19\x10\x13\x1F\x14\x16\x2F\x11\x2D\x15\x2C"[(usage - 0x04) as usize]),
        0x1E..=0x27 => (false, (usage - 0x1E + 2) as u8),
        0x28..=0x38 => (false, b"\x1C\x01\x0E\x0F\x39\x0C\x0D\x1A\x1B\x2B\x2B\x27\x28\x29\x33\x34\x35"[(usage - 0x28) as usize]),
        0x39 => (false, 0x3A),
        0x3A..=0x43 => (false, (usage - 0x3A + 0x3B) as u8),
        0x44 => (false, 0x57),
        0x45 => (false, 0x58),
        0x47 => (false, 0x46),
        0x49..=0x52 => (true, b"\x52\x47\x49\x53\x4F\x51\x4D\x4B\x50\x48"[(usage - 0x49) as usize]),
        0x53 => (false, 0x45),
        0x54 => (true, 0x35),
        0x55..=0x57 => (false, b"\x37\x4A\x4E"[(usage - 0x55) as usize]),
        0x58 => (true, 0x1C),
        0x59..=0x63 => (false, b"\x4F\x50\x51\x4B\x4C\x4D\x47\x48\x49\x52\x53"[(usage - 0x59) as usize]),
        0x64 => (false, 0x56),
        0xE0..=0xE7 => {
            let (e, c) = [(false, 0x1D), (false, 0x2A), (false, 0x38), (true, 0x5B), (true, 0x1D), (false, 0x36), (true, 0x38), (true, 0x5C)]
                [(usage - 0xE0) as usize];
            (e, c)
        }
        _ => return Vec::new(),
    };
    let code = if appuyee { code } else { code | 0x80 };
    if etendue { vec![0xE0, code] } else { vec![code] }
}
