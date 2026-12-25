//! `epoll` et `eventfd` des programmes Linux : attendre beaucoup d'objets à la fois (les gros serveurs, les
//! bibliothèques asynchrones), et un compteur pour réveiller un autre fil.
//!
//! Un ensemble ne tient pas ses objets : celui que le programme ferme en sort tout seul. Mode « par front »
//! (`EPOLLET`) : un objet prêt est dit une fois, puis de nouveau dès que le programme y a lu ou a manqué de place
//! pour écrire (voir [`Butees`]) et qu'il est prêt encore : parfois une fois de trop, jamais une de moins (ce qui
//! arrive juste après une lecture ne doit pas être manqué).

use alloc::collections::BTreeMap;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::prises::{O_NONBLOCK, PriseLx};
use super::{
    BoutTube, EAGAIN, EEXIST, EFAULT, EINVAL, ENOENT, EPERM, ELOOP, Espace, O_CLOEXEC, Objet, Processus, Verrou, ajouter_depuis, attendre_sur, ecrire,
    ici, lire_u64, objet, pret,
};
use crate::processus::terminal::BoutTerminal;
use crate::processus::Bout;
use crate::reseau::CHANGE;
use crate::horloge;

const EPOLLET: u32 = 1 << 31;
const EPOLLONESHOT: u32 = 1 << 30;
/// Les bits qui sont ceux de `poll`.
const EVENEMENTS: u32 = 0x3FFF;
const LIRE: i16 = 0x2053;
const ECRIRE: i16 = 0x0304;

/// Combien de fois un programme a lu un objet (ou n'y a rien trouvé), et y a manqué de place pour écrire.
#[derive(Default)]
pub struct Butees([AtomicU64; 2]);

impl Butees {
    pub fn lecture(&self) {
        self.0[0].fetch_add(1, Ordering::AcqRel);
    }

    pub fn ecriture(&self) {
        self.0[1].fetch_add(1, Ordering::AcqRel);
    }

    fn lire(&self) -> [u64; 2] {
        [self.0[0].load(Ordering::Acquire), self.0[1].load(Ordering::Acquire)]
    }
}

/// Un compteur (`eventfd`).
pub struct Evenement {
    compte: AtomicU64,
    /// `EFD_SEMAPHORE` : une lecture prend 1, pas tout.
    un_par_un: bool,
    pub non_bloquant: AtomicBool,
    butees: Butees,
}

impl Evenement {
    pub fn pret(&self) -> (bool, bool) {
        let n = self.compte.load(Ordering::Acquire);
        (n > 0, n < u64::MAX - 1)
    }

    pub fn lire(&self, p: &Processus) -> Result<u64, i64> {
        loop {
            let pris = self.compte.try_update(Ordering::AcqRel, Ordering::Acquire, |n| match n {
                0 => None,
                _ => Some(if self.un_par_un { n - 1 } else { 0 }),
            });
            if let Ok(n) = pris {
                self.butees.lecture();
                CHANGE.signaler();
                return Ok(if self.un_par_un { 1 } else { n });
            }
            if self.non_bloquant.load(Ordering::Relaxed) {
                self.butees.lecture();
                return Err(-EAGAIN);
            }
            ici(attendre_sur(p, &CHANGE, u64::MAX, || self.pret().0))?;
        }
    }

    pub fn ecrire(&self, p: &Processus, v: u64) -> Result<(), i64> {
        if v == u64::MAX {
            return Err(-EINVAL);
        }
        let ajouter = || self.compte.try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(v).filter(|&x| x < u64::MAX)).is_ok();
        if !ajouter() {
            if self.non_bloquant.load(Ordering::Relaxed) {
                self.butees.ecriture();
                return Err(-EAGAIN);
            }
            ici(attendre_sur(p, &CHANGE, u64::MAX, ajouter))?;
        }
        // Une écriture se voit toujours, même si le compteur n'était pas nul.
        self.butees.lecture();
        CHANGE.signaler();
        Ok(())
    }
}

/// Un objet surveillé, sans le tenir.
enum Faible {
    Prise(Weak<PriseLx>),
    Tube(Weak<BoutTube>),
    Terminal(Weak<BoutTerminal>),
    Canal(Weak<Bout>),
    Evenement(Weak<Evenement>),
}

impl Faible {
    /// `EPERM` pour ce qui est toujours prêt (fichiers), comme sous Linux.
    fn de(o: &Objet) -> Result<Faible, i64> {
        Ok(match o {
            Objet::PriseLx(x) => Faible::Prise(Arc::downgrade(x)),
            Objet::Tube(x) => Faible::Tube(Arc::downgrade(x)),
            Objet::Terminal(x) => Faible::Terminal(Arc::downgrade(x)),
            Objet::Canal(x) => Faible::Canal(Arc::downgrade(x)),
            Objet::Evenement(x) => Faible::Evenement(Arc::downgrade(x)),
            Objet::Epoll(_) => return Err(-ELOOP),
            _ => return Err(-EPERM),
        })
    }

    fn tenir(&self) -> Option<Objet> {
        Some(match self {
            Faible::Prise(x) => Objet::PriseLx(x.upgrade()?),
            Faible::Tube(x) => Objet::Tube(x.upgrade()?),
            Faible::Terminal(x) => Objet::Terminal(x.upgrade()?),
            Faible::Canal(x) => Objet::Canal(x.upgrade()?),
            Faible::Evenement(x) => Objet::Evenement(x.upgrade()?),
        })
    }

    fn est(&self, o: &Objet) -> bool {
        match (self, o) {
            (Faible::Prise(x), Objet::PriseLx(y)) => x.as_ptr() == Arc::as_ptr(y),
            (Faible::Tube(x), Objet::Tube(y)) => x.as_ptr() == Arc::as_ptr(y),
            (Faible::Terminal(x), Objet::Terminal(y)) => x.as_ptr() == Arc::as_ptr(y),
            (Faible::Canal(x), Objet::Canal(y)) => x.as_ptr() == Arc::as_ptr(y),
            (Faible::Evenement(x), Objet::Evenement(y)) => x.as_ptr() == Arc::as_ptr(y),
            _ => false,
        }
    }
}

struct Surveille {
    objet: Faible,
    evenements: u32,
    donnee: u64,
    /// Par front : ce qui a déjà été dit, et les butées à ce moment.
    dit: i16,
    butees: [u64; 2],
    /// `EPOLLONESHOT` déjà servi : muet jusqu'au prochain `EPOLL_CTL_MOD`.
    muet: bool,
}

impl Surveille {
    /// Ce qu'il y a à dire de cet objet (0 : rien) ; `dire` : c'est dit.
    fn voir(&mut self, o: &Objet, dire: bool) -> i16 {
        if self.muet {
            return 0;
        }
        // Les butées d'abord : une butée d'après sera vue la prochaine fois.
        let vues = match o {
            Objet::PriseLx(x) => x.butees.lire(),
            Objet::Tube(x) => x.butees.lire(),
            Objet::Evenement(x) => x.butees.lire(),
            _ => [0; 2],
        };
        let etat = pret(o, (self.evenements & EVENEMENTS) as i16);
        let mut nouveau = etat;
        if self.evenements & EPOLLET != 0 {
            // Un terminal ou un canal n'a pas de butées : dit tant qu'il est prêt.
            let compte = matches!(o, Objet::PriseLx(_) | Objet::Tube(_) | Objet::Evenement(_));
            let mut deja = if compte { self.dit & etat } else { 0 };
            if vues[0] != self.butees[0] {
                deja &= !LIRE;
            }
            if vues[1] != self.butees[1] {
                deja &= !ECRIRE;
            }
            nouveau = etat & !deja;
            if nouveau != 0 {
                // Linux dit alors tout ce qui est prêt.
                nouveau = etat;
            }
            if dire || nouveau == 0 {
                (self.dit, self.butees) = (etat, vues);
            }
        }
        if nouveau != 0 && dire && self.evenements & EPOLLONESHOT != 0 {
            self.muet = true;
        }
        nouveau
    }
}

/// Un ensemble (`epoll_create`) : par numéro d'objet.
pub struct Epoll {
    surveilles: Verrou<BTreeMap<u64, Surveille>>,
    /// Le dernier servi : les suivants d'abord la prochaine fois, que personne n'attende toujours.
    dernier: AtomicU64,
}

impl Epoll {
    /// Quelque chose à dire ?
    pub fn pret(&self) -> bool {
        !self.recolter(1, false).is_empty()
    }

    fn recolter(&self, max: usize, dire: bool) -> Vec<(u32, u64)> {
        // Les objets tenus sont lâchés une fois le verrou rendu : le dernier à tenir une prise la ferme.
        let mut tenus = Vec::new();
        let mut rendus = Vec::new();
        {
            let mut t = self.surveilles.prendre();
            t.retain(|_, s| match s.objet.tenir() {
                Some(o) => {
                    tenus.push(o);
                    true
                }
                None => false,
            });
            let depart = self.dernier.load(Ordering::Relaxed);
            let n = t.len();
            let premier = t.keys().position(|fd| *fd > depart).unwrap_or(0);
            let mut a_voir: Vec<(&u64, &mut Surveille, &Objet)> = t.iter_mut().zip(&tenus).map(|((fd, s), o)| (fd, s, o)).collect();
            a_voir.rotate_left(if n == 0 { 0 } else { premier });
            for (fd, s, o) in a_voir {
                if rendus.len() == max {
                    break;
                }
                let e = s.voir(o, dire);
                if e != 0 {
                    rendus.push((e as u16 as u32, s.donnee));
                    if dire {
                        self.dernier.store(*fd, Ordering::Relaxed);
                    }
                }
            }
        }
        drop(tenus);
        rendus
    }
}

/// Les appels de Linux : `epoll_create` 213 et 291, `epoll_wait` 232, `epoll_ctl` 233, `epoll_pwait` 281, `eventfd` 284
/// et 290.
pub fn appel(n: u64, a: [u64; 6], p: &Processus, e: &Espace) -> Result<i64, i64> {
    let l = p.linux.as_ref().unwrap();
    match n {
        213 | 291 => {
            if n == 213 && a[0] as i32 <= 0 {
                return Err(-EINVAL);
            }
            let x = Epoll { surveilles: Verrou::new(BTreeMap::new()), dernier: AtomicU64::new(0) };
            let fd = ajouter_depuis(p, Objet::Epoll(Arc::new(x)), 0)?;
            l.marquer(fd, n == 291 && a[0] & O_CLOEXEC != 0);
            Ok(fd)
        }
        284 | 290 => {
            let drapeaux = if n == 290 { a[1] } else { 0 };
            let x = Evenement {
                compte: AtomicU64::new(a[0] & 0xFFFF_FFFF),
                un_par_un: drapeaux & 1 != 0,
                non_bloquant: AtomicBool::new(drapeaux & O_NONBLOCK != 0),
                butees: Butees::default(),
            };
            let fd = ajouter_depuis(p, Objet::Evenement(Arc::new(x)), 0)?;
            l.marquer(fd, drapeaux & O_CLOEXEC != 0);
            Ok(fd)
        }
        233 => {
            let Objet::Epoll(x) = objet(p, a[0])? else { return Err(-EINVAL) };
            let o = objet(p, a[2])?;
            let faible = Faible::de(&o)?;
            let mut t = x.surveilles.prendre();
            let deja = t.get(&a[2]).is_some_and(|s| s.objet.est(&o));
            if a[1] == 2 {
                return if deja { t.remove(&a[2]).map(|_| 0).ok_or(-ENOENT) } else { Err(-ENOENT) };
            }
            let mut b = [0u8; 12];
            if !e.lire(a[3], &mut b) {
                return Err(-EFAULT);
            }
            let evenements = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            let donnee = super::u64_(&b, 4);
            match a[1] {
                1 if deja => return Err(-EEXIST),
                3 if !deja => return Err(-ENOENT),
                1 | 3 => {}
                _ => return Err(-EINVAL),
            }
            t.insert(a[2], Surveille { objet: faible, evenements, donnee, dit: 0, butees: [0; 2], muet: false });
            drop(t);
            // Un autre fil attend peut-être déjà sur cet ensemble.
            CHANGE.signaler();
            Ok(0)
        }
        _ => {
            let Objet::Epoll(x) = objet(p, a[0])? else { return Err(-EINVAL) };
            let max = a[2] as i32;
            if !(1..=1 << 20).contains(&max) {
                return Err(-EINVAL);
            }
            let max = max.min(1024) as usize;
            let delai = u64::try_from(a[3] as i32).unwrap_or(u64::MAX);
            let fin = horloge::ns().saturating_add(delai.saturating_mul(1_000_000));
            // `epoll_pwait` : ce masque de signaux le temps d'attendre.
            let t = crate::taches::courante();
            let ancien = if n == 281 && a[4] != 0 { Some(t.masque_linux.swap(lire_u64(e, a[4])? & !super::IMBLOCABLES, Ordering::Relaxed)) } else { None };
            let r = loop {
                let r = x.recolter(max, true);
                let reste = fin.saturating_sub(horloge::ns()).div_ceil(1_000_000);
                if !r.is_empty() || reste == 0 {
                    break Ok(r);
                }
                if let Err(x) = ici(attendre_sur(p, &CHANGE, reste.min(5), || x.pret())) {
                    break Err(x);
                }
            };
            if let Some(m) = ancien {
                if r.is_err() && super::prochain(l, t.masque_linux.load(Ordering::Relaxed)).is_some() {
                    // Le signal sera donné sous ce masque ; l'ancien revient après son gestionnaire.
                    t.masque_rendu.store(m, Ordering::Relaxed);
                } else {
                    t.masque_linux.store(m, Ordering::Relaxed);
                }
            }
            let r = r?;
            let mut b = Vec::with_capacity(12 * r.len());
            for (evenements, donnee) in &r {
                b.extend_from_slice(&evenements.to_le_bytes());
                b.extend_from_slice(&donnee.to_le_bytes());
            }
            ecrire(e, a[1], &b)?;
            Ok(r.len() as i64)
        }
    }
}
