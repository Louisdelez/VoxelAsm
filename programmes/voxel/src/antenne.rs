//! L'antenne : les visites entre mondes (demandes au monde, droit `DROIT_DOCUMENTS`), et des liens chiffrés
//! entre antennes qui partagent un code d'ami (droit `DROIT_RESEAU`), pour s'envoyer lettres et documents.
//!
//! ```ignore
//! use voxel::antenne::{self, Lien};
//! antenne::ouvrir("pain-miel")?;                 // le monde accepte les visites avec ce code
//! let l = Lien::connecter([192, 168, 1, 20], antenne::PORT_BOITE, "pain-miel", 5000)?;
//! l.envoyer(b"bonjour")?;
//! let reponse = l.recevoir(5000)?;
//! ```

use alloc::string::String;
use alloc::vec::Vec;

use appels::monde as m;
use chiffre::canal::{Canal, ErreurCanal};

use crate::documents::demander;
use crate::reseau::{Ip, Tcp};
use crate::{Erreur, Resultat, temps};

/// Port des visites (le monde) et des boîtes aux lettres (les programmes antenne).
pub const PORT_VISITES: u16 = 7700;
pub const PORT_BOITE: u16 = 7702;

fn demande(op: u8, texte: &str) -> Resultat<Vec<u8>> {
    let mut q = alloc::vec![m::ANTENNE, op];
    q.extend_from_slice(texte.as_bytes());
    demander(&q)
}

/// L'état de l'antenne du monde, une ligne par fait (voir `appels::monde::ANTENNE`).
pub fn etat() -> Resultat<String> {
    demande(m::ANTENNE_ETAT, "").map(|d| String::from_utf8_lossy(&d).into_owned())
}

/// Ouvre le monde aux visites de qui connaît `code`.
pub fn ouvrir(code: &str) -> Resultat<()> {
    demande(m::ANTENNE_OUVRIR, code).map(|_| ())
}

pub fn fermer() -> Resultat<()> {
    demande(m::ANTENNE_FERMER, "").map(|_| ())
}

/// Visite le monde de `ip` (port [`PORT_VISITES`]).
pub fn visiter(ip: Ip, port: u16, code: &str) -> Resultat<()> {
    demande(m::ANTENNE_VISITER, &alloc::format!("{}.{}.{}.{}:{} {}", ip[0], ip[1], ip[2], ip[3], port, code)).map(|_| ())
}

pub fn rentrer() -> Resultat<()> {
    demande(m::ANTENNE_RENTRER, "").map(|_| ())
}

/// Dit quelque chose aux joueurs présents (visiteurs, ou hôte).
pub fn dire(texte: &str) -> Resultat<()> {
    demande(m::ANTENNE_DIRE, texte).map(|_| ())
}

/// Une connexion chiffrée vers une autre antenne : messages entiers (au plus 1 Mio chacun).
pub struct Lien {
    tcp: Tcp,
    canal: Canal,
    recus: alloc::collections::VecDeque<Vec<u8>>,
}

fn erreur_canal(e: ErreurCanal) -> Erreur {
    Erreur(-match e {
        ErreurCanal::MauvaisCode => appels::EDROIT,
        ErreurCanal::Etranger | ErreurCanal::Trop => appels::EINVALIDE,
    })
}

impl Lien {
    fn ouvrir(tcp: Tcp, code: &str, hote: bool, delai_ms: u64) -> Resultat<Lien> {
        let mut h = [0u8; 48];
        crate::tls::hasard(&mut h);
        let canal = Canal::new(code.as_bytes(), &h, hote);
        tcp.ecrire_tout(&canal.bonjour())?;
        let mut l = Lien { tcp, canal, recus: Default::default() };
        let fin = temps::ns() + delai_ms * 1_000_000;
        while !l.canal.pret() {
            l.lire_un_peu(fin)?;
        }
        Ok(l)
    }

    /// Se connecte à l'antenne de `ip:port`.
    pub fn connecter(ip: Ip, port: u16, code: &str, delai_ms: u64) -> Resultat<Lien> {
        Lien::ouvrir(Tcp::connecter(ip, port, delai_ms)?, code, false, delai_ms)
    }

    /// Accueille une connexion reçue (sur un [`crate::reseau::Ecouteur`]).
    pub fn accueillir(tcp: Tcp, code: &str, delai_ms: u64) -> Resultat<Lien> {
        Lien::ouvrir(tcp, code, true, delai_ms)
    }

    fn lire_un_peu(&mut self, fin: u64) -> Resultat<()> {
        let reste = fin.saturating_sub(temps::ns()) / 1_000_000;
        if reste == 0 {
            return Err(Erreur(-appels::EDELAI));
        }
        let mut t = alloc::vec![0u8; 65536];
        let n = match self.tcp.recevoir(&mut t, reste) {
            Err(Erreur(e)) if e == -appels::EVIDE => return Err(Erreur(-appels::EDELAI)),
            r => r?,
        };
        if n == 0 {
            return Err(Erreur(-appels::EFERME));
        }
        self.recus.extend(self.canal.recevoir(&t[..n]).map_err(erreur_canal)?);
        Ok(())
    }

    pub fn envoyer(&mut self, d: &[u8]) -> Resultat<()> {
        let s = self.canal.sceller(d);
        self.tcp.ecrire_tout(&s)
    }

    /// Le prochain message, au plus `delai_ms` (erreur `EDELAI` sinon ; `EDROIT` : l'autre n'a pas le code).
    pub fn recevoir(&mut self, delai_ms: u64) -> Resultat<Vec<u8>> {
        let fin = temps::ns() + delai_ms * 1_000_000;
        loop {
            if let Some(m) = self.recus.pop_front() {
                return Ok(m);
            }
            self.lire_un_peu(fin)?;
        }
    }
}
