//! La maison d'un habitant : son dossier personnel, `/maison` pour les programmes Linux (leur `HOME`),
//! `/MAISON/…` pour les autres. C'est un volume en mémoire (`vif.rs`), le même pour tous les programmes lancés
//! par ses machines, que le moteur du monde remplit au premier accès et range ensuite dans le magasin, chiffré,
//! chaque fois qu'il a changé (service `maison`). Seul le moteur dit à qui est un programme : un programme ne
//! peut pas demander la maison d'un autre.
//!
//! Ranger prend une image du volume entre deux opérations (les pages sont partagées, recopiées si on les récrit
//! entre-temps) : ce qui est gardé est toujours un volume entier, même si le courant est coupé. Quand plus
//! personne ne s'en sert et que tout est rangé, le volume quitte la mémoire.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use appels::EDISQUE;
use services::maison as m;

use super::vif::{self, Fige, Memoire};
use super::{Processus, Verrou};
use crate::fat::Volume;
use crate::horloge;
use crate::taches::Signal;

/// Le moteur a tant de temps pour la remplir, ou la ranger (`fsync`).
const DELAI_NS: u64 = 30_000_000_000;

enum Etat {
    /// Personne n'y a encore touché.
    Vide,
    /// Un programme l'attend ; puis le moteur la remplit.
    Demandee,
    Chargement,
    Prete(Arc<Volume>),
    /// Illisible : fermée plutôt que vidée.
    Refusee,
}

pub struct Maison {
    memoire: Arc<Memoire>,
    etat: Verrou<Etat>,
    signal: Signal,
    /// Ce que le moteur est en train de ranger, et le compte des écritures à ce moment.
    figes: Verrou<(Vec<Fige>, u64)>,
    /// Tout est rangé jusqu'à ce compte d'écritures ; le dernier rangement a-t-il échoué ?
    rangee: AtomicU64,
    echec: AtomicBool,
}

static MAISONS: Verrou<BTreeMap<String, Arc<Maison>>> = Verrou::new(BTreeMap::new());

/// La maison de cet habitant (au nom donné par le moteur du monde).
pub fn de(nom: &str) -> Option<Arc<Maison>> {
    if nom.is_empty() {
        return None;
    }
    let mut t = MAISONS.prendre();
    if let Some(x) = t.get(nom) {
        return Some(x.clone());
    }
    let x = Arc::new(Maison {
        memoire: Memoire::new(true),
        etat: Verrou::new(Etat::Vide),
        signal: Signal::new(),
        figes: Verrou::new((Vec::new(), 0)),
        rangee: AtomicU64::new(0),
        echec: AtomicBool::new(false),
    });
    t.insert(String::from(nom), x.clone());
    Some(x)
}

impl Maison {
    /// Son volume, pour ce programme ; attend que le moteur l'ait remplie la première fois.
    pub fn volume(&self, p: &Processus) -> Result<Arc<Volume>, i64> {
        let fin = horloge::ns() + DELAI_NS;
        loop {
            {
                let mut e = self.etat.prendre();
                match &*e {
                    Etat::Prete(v) => return Ok(v.clone()),
                    Etat::Refusee => return Err(-EDISQUE),
                    Etat::Vide => *e = Etat::Demandee,
                    _ => {}
                }
            }
            if p.mourant() || horloge::ns() > fin {
                return Err(-EDISQUE);
            }
            self.signal.attendre_que(100, || matches!(&*self.etat.prendre(), Etat::Prete(_) | Etat::Refusee));
        }
    }

    /// Ce volume est-il le sien ?
    pub fn est(&self, v: &Arc<Volume>) -> bool {
        matches!(&*self.etat.prendre(), Etat::Prete(x) if Arc::ptr_eq(x, v))
    }

    /// Sa taille et sa place libre (octets).
    pub fn place(&self) -> (u64, u64) {
        self.memoire.place()
    }

    /// Attend que tout ce qui est écrit maintenant soit rangé dans le monde (`fsync`, `sync`).
    pub fn attendre_rangee(&self, p: &Processus) -> Result<(), i64> {
        if !matches!(&*self.etat.prendre(), Etat::Prete(_)) {
            return Ok(());
        }
        let voulu = self.memoire.ecritures();
        let fin = horloge::ns() + DELAI_NS;
        self.echec.store(false, Ordering::Release);
        while self.rangee.load(Ordering::Acquire) < voulu {
            if p.mourant() || horloge::ns() > fin || self.echec.load(Ordering::Acquire) {
                return Err(-EDISQUE);
            }
            self.signal.attendre_que(100, || self.rangee.load(Ordering::Acquire) >= voulu);
        }
        Ok(())
    }

    fn finir(&self, e: Etat) {
        *self.etat.prendre() = e;
        self.signal.signaler();
    }

    /// Ce qu'elle attend du moteur ; `None` : plus personne ne s'en sert, et tout est rangé.
    fn attend(x: &Arc<Maison>) -> Option<u64> {
        let seule = Arc::strong_count(x) == 1;
        let mut e = x.etat.prendre();
        match &*e {
            Etat::Demandee => {
                *e = Etat::Chargement;
                Some(m::REMPLIR)
            }
            Etat::Prete(_) if !x.figes.prendre().0.is_empty() => Some(0),
            Etat::Prete(_) if x.memoire.changee() => Some(m::RANGER),
            Etat::Prete(v) if seule && Arc::strong_count(v) == 1 => None,
            Etat::Vide | Etat::Refusee if seule => None,
            _ => Some(0),
        }
    }
}

/// Une maison qui attend quelque chose du moteur : ce qu'elle attend, et le nom de son habitant.
fn suivante() -> Option<(u64, String)> {
    let mut t = MAISONS.prendre();
    let mut r = None;
    t.retain(|nom, x| match Maison::attend(x) {
        None => false,
        Some(0) => true,
        Some(quoi) => {
            // Une seule à la fois ; une autre demandée en même temps le restera.
            if r.is_none() {
                r = Some((quoi, nom.clone()));
            } else if quoi == m::REMPLIR {
                *x.etat.prendre() = Etat::Demandee;
            }
            true
        }
    });
    r
}

/// Le service `maison` (voir `services::maison`).
pub fn service(op: u32, nom: &str, k: u64, tampon: &mut [u8]) -> i64 {
    if op == m::SUIVANTE {
        let Some((quoi, nom)) = suivante() else { return 0 };
        if nom.len() > tampon.len() {
            return services::ERREUR;
        }
        tampon[..nom.len()].copy_from_slice(nom.as_bytes());
        return (quoi << 32 | nom.len() as u64) as i64;
    }
    let Some(x) = MAISONS.prendre().get(nom).cloned() else { return services::ABSENT };
    match op {
        m::MORCEAU_POSER => {
            if matches!(&*x.etat.prendre(), Etat::Chargement) && x.memoire.charger(k as u32, tampon) { 0 } else { services::PLEIN }
        }
        m::PRETE => match vif::monter(&x.memoire, k == 1, "MAISON", "/maison") {
            Some(v) => {
                x.rangee.store(if k == 1 { 0 } else { x.memoire.ecritures() }, Ordering::Release);
                x.finir(Etat::Prete(v));
                0
            }
            None => {
                x.finir(Etat::Refusee);
                services::ERREUR
            }
        },
        m::REFUSER => {
            x.finir(Etat::Refusee);
            0
        }
        m::FIGER => {
            let v = match &*x.etat.prendre() {
                Etat::Prete(v) => v.clone(),
                _ => return services::ERREUR,
            };
            let f = v.arrete(|| x.memoire.figer());
            let n = f.0.len();
            *x.figes.prendre() = f;
            n as i64
        }
        m::MORCEAU_PRENDRE => {
            let f = x.figes.prendre();
            match f.0.get(k as usize) {
                Some(f) if tampon.len() >= m::MORCEAU => (u64::from(f.numero) << 32 | f.copier(tampon) as u64) as i64,
                _ => services::ERREUR,
            }
        }
        m::RANGEE => {
            let (f, ecritures) = core::mem::take(&mut *x.figes.prendre());
            if k == 1 {
                x.rangee.store(ecritures, Ordering::Release);
            } else {
                x.memoire.refaire(&f);
                x.echec.store(true, Ordering::Release);
            }
            x.signal.signaler();
            0
        }
        _ => services::ERREUR,
    }
}
