//! Le réseau (droit `DROIT_RESEAU`) : état de la carte, noms (DNS), connexions TCP, prises UDP, écho.
//!
//! ```ignore
//! use voxel::reseau::{self, Tcp};
//! let ip = reseau::resoudre("exemple.essai", 5000)?;
//! let c = Tcp::connecter(ip, 80, 5000)?;
//! c.ecrire_tout(b"GET / HTTP/1.0\r\n\r\n")?;
//! let page = c.lire_tout()?;
//! ```

use alloc::string::String;
use alloc::vec::Vec;

use appels::reseau::{EtatReseau, ip_vers_nombre, nombre_vers_ip};
use appels::{ACCEPTER, CONNECTER, ECHO, ECOUTER, ECRIRE, FERMER, LIRE, RECEVOIR, RESEAU_ETAT, RESOUDRE, UDP_ENVOYER, UDP_OUVRIR, UDP_RECEVOIR};

use crate::Resultat;
use crate::appel::{appel, appel1, appel2, appel3, appel4, resultat};

pub use appels::reseau::EtatReseau as Etat;

pub type Ip = [u8; 4];

/// L'état de la carte (adresses, trames).
pub fn etat() -> Resultat<EtatReseau> {
    let mut e = EtatReseau::default();
    resultat(appel1(RESEAU_ETAT, (&raw mut e) as u64))?;
    Ok(e)
}

/// L'adresse d'un nom (ou d'une adresse écrite « a.b.c.d »).
pub fn resoudre(nom: &str, delai_ms: u64) -> Resultat<Ip> {
    resultat(appel3(RESOUDRE, nom.as_ptr() as u64, nom.len() as u64, delai_ms)).map(nombre_vers_ip)
}

/// Le temps d'un aller-retour (écho ICMP), en ms.
pub fn echo(ip: Ip, delai_ms: u64) -> Resultat<u64> {
    resultat(appel2(ECHO, ip_vers_nombre(ip), delai_ms))
}

pub fn texte_ip(ip: Ip) -> String {
    alloc::format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

/// Une connexion TCP ; fermée proprement quand elle est lâchée.
#[derive(Debug)]
pub struct Tcp(pub u32);

impl Tcp {
    pub fn connecter(ip: Ip, port: u16, delai_ms: u64) -> Resultat<Tcp> {
        resultat(appel3(CONNECTER, ip_vers_nombre(ip), u64::from(port), delai_ms)).map(|o| Tcp(o as u32))
    }

    /// Envoie tout (attend la place qu'il faut).
    pub fn ecrire_tout(&self, d: &[u8]) -> Resultat<()> {
        resultat(appel3(ECRIRE, u64::from(self.0), d.as_ptr() as u64, d.len() as u64)).map(|_| ())
    }

    /// Lit ce qui arrive (attend sans limite) ; 0 : l'autre a fermé.
    pub fn lire(&self, tampon: &mut [u8]) -> Resultat<usize> {
        resultat(appel3(LIRE, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64)).map(|n| n as usize)
    }

    /// Comme [`Tcp::lire`], au plus `delai_ms` (erreur `EVIDE` si rien n'est venu).
    pub fn recevoir(&self, tampon: &mut [u8], delai_ms: u64) -> Resultat<usize> {
        resultat(appel4(RECEVOIR, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64, delai_ms)).map(|n| n as usize)
    }

    /// Tout, jusqu'à ce que l'autre ferme.
    pub fn lire_tout(&self) -> Resultat<Vec<u8>> {
        let mut v = Vec::new();
        let mut t = alloc::vec![0u8; 16384];
        loop {
            let n = self.lire(&mut t)?;
            if n == 0 {
                return Ok(v);
            }
            v.extend_from_slice(&t[..n]);
        }
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        appel1(FERMER, u64::from(self.0));
    }
}

/// Un port TCP écouté.
#[derive(Debug)]
pub struct Ecouteur(pub u32);

impl Ecouteur {
    pub fn ouvrir(port: u16) -> Resultat<Ecouteur> {
        resultat(appel1(ECOUTER, u64::from(port))).map(|o| Ecouteur(o as u32))
    }

    pub fn accepter(&self, delai_ms: u64) -> Resultat<Tcp> {
        resultat(appel2(ACCEPTER, u64::from(self.0), delai_ms)).map(|o| Tcp(o as u32))
    }
}

impl Drop for Ecouteur {
    fn drop(&mut self) {
        appel1(FERMER, u64::from(self.0));
    }
}

/// Une prise UDP.
#[derive(Debug)]
pub struct Udp(pub u32);

pub const DIFFUSION: Ip = [255; 4];

impl Udp {
    /// Liée au port `port` (0 : un port libre).
    pub fn ouvrir(port: u16) -> Resultat<Udp> {
        resultat(appel1(UDP_OUVRIR, u64::from(port))).map(|o| Udp(o as u32))
    }

    pub fn envoyer(&self, ip: Ip, port: u16, d: &[u8]) -> Resultat<()> {
        resultat(appel(UDP_ENVOYER, u64::from(self.0), ip_vers_nombre(ip), u64::from(port), d.as_ptr() as u64, d.len() as u64, 0)).map(|_| ())
    }

    /// Un datagramme : sa longueur, l'expéditeur et son port.
    pub fn recevoir(&self, tampon: &mut [u8], delai_ms: u64) -> Resultat<(usize, Ip, u16)> {
        let mut exp = 0u64;
        let n = resultat(appel(UDP_RECEVOIR, u64::from(self.0), tampon.as_mut_ptr() as u64, tampon.len() as u64, delai_ms, (&raw mut exp) as u64, 0))?;
        Ok((n as usize, nombre_vers_ip(exp >> 16), exp as u16))
    }
}

impl Drop for Udp {
    fn drop(&mut self) {
        appel1(FERMER, u64::from(self.0));
    }
}
