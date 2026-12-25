//! Les réveils des programmes Linux (`alarm`, `setitimer` en temps réel) : SIGALRM à l'heure dite, une fois ou
//! régulièrement. Une tâche du noyau attend la plus proche échéance ; elle naît avec le premier réveil.

use alloc::collections::BTreeMap;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{Processus, Signal, Verrou, envoyer};
use crate::{horloge, taches};

const SIGALRM: u32 = 14;
/// Le plus court intervalle entre deux réveils réguliers.
const PAS_MIN: u64 = 1_000_000;

/// Par processus : l'échéance et l'intervalle (0 : une seule fois), en nanosecondes.
static REVEILS: Verrou<BTreeMap<u64, (u64, u64)>> = Verrou::new(BTreeMap::new());
/// Sonne quand un réveil est posé.
static POSE: Signal = Signal::new();
static POSES: AtomicU64 = AtomicU64::new(0);

/// Pose le réveil d'un processus (`dans` nul : l'enlève) ; rend l'ancien : ce qui restait, son intervalle.
pub fn poser(p: &Processus, dans: u64, intervalle: u64) -> (u64, u64) {
    let maintenant = horloge::ns();
    let ancien = {
        let mut t = REVEILS.prendre();
        if dans == 0 {
            t.remove(&p.pid)
        } else {
            let intervalle = if intervalle == 0 { 0 } else { intervalle.max(PAS_MIN) };
            t.insert(p.pid, (maintenant.saturating_add(dans), intervalle))
        }
    };
    if dans != 0 {
        static LANCEE: AtomicBool = AtomicBool::new(false);
        if !LANCEE.swap(true, Ordering::AcqRel) {
            taches::lancer("réveils", tache, 0);
        }
        POSES.fetch_add(1, Ordering::Release);
        POSE.signaler();
    }
    reste(ancien, maintenant)
}

/// Le réveil d'un processus : ce qui reste, son intervalle (0 : aucun).
pub fn lire(p: &Processus) -> (u64, u64) {
    reste(REVEILS.prendre().get(&p.pid).copied(), horloge::ns())
}

fn reste(r: Option<(u64, u64)>, maintenant: u64) -> (u64, u64) {
    r.map_or((0, 0), |(fin, pas)| (fin.saturating_sub(maintenant).max(1), pas))
}

fn tache(_: usize) {
    loop {
        let vus = POSES.load(Ordering::Acquire);
        let maintenant = horloge::ns();
        let mut a_sonner = alloc::vec::Vec::new();
        let prochaine = {
            let mut t = REVEILS.prendre();
            t.retain(|pid, (fin, pas)| {
                if *fin > maintenant {
                    return true;
                }
                a_sonner.push(*pid);
                // Les échéances manquées ne se rattrapent pas.
                *fin = maintenant + *pas;
                *pas != 0
            });
            t.values().map(|x| x.0).min()
        };
        for pid in a_sonner {
            match crate::processus::chercher(pid).filter(|p| !p.fini.load(Ordering::Acquire)) {
                Some(p) => envoyer(&p, SIGALRM),
                None => {
                    REVEILS.prendre().remove(&pid);
                }
            }
        }
        let attente = prochaine.map_or(u64::MAX, |x| x.saturating_sub(horloge::ns()).div_ceil(1_000_000));
        POSE.attendre_que(attente, || POSES.load(Ordering::Acquire) != vus);
    }
}
