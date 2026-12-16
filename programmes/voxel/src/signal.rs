//! Signaux : un gestionnaire par signal, appelé sur le fil qui revient dans le programme (pour les fautes : le
//! fil fautif). Le gestionnaire reçoit le contexte interrompu ; s'il revient, le fil reprend là où il était.

use core::sync::atomic::{AtomicUsize, Ordering};

use appels::{Contexte, GERER_SIGNAL, RETOUR_SIGNAL, SIGNAUX};

use crate::Resultat;
use crate::appel::{appel1, appel2, resultat};

static GESTIONNAIRES: [AtomicUsize; SIGNAUX as usize] = [const { AtomicUsize::new(0) }; SIGNAUX as usize];

/// `f(signal, contexte)` sera appelée à chaque signal `signal`.
pub fn gerer(signal: u32, f: fn(u32, &Contexte)) -> Resultat<()> {
    if signal >= SIGNAUX {
        return Err(crate::Erreur(-appels::EINVALIDE));
    }
    GESTIONNAIRES[signal as usize].store(f as usize, Ordering::Release);
    resultat(appel2(GERER_SIGNAL, u64::from(signal), trampoline as *const () as u64)).map(|_| ())
}

/// Le signal est ignoré.
pub fn ignorer(signal: u32) -> Resultat<()> {
    resultat(appel2(GERER_SIGNAL, u64::from(signal), 1)).map(|_| ())
}

extern "sysv64" fn trampoline(signal: u64, contexte: *mut Contexte) -> ! {
    let f = GESTIONNAIRES[signal as usize % SIGNAUX as usize].load(Ordering::Acquire);
    if f != 0 {
        let f: fn(u32, &Contexte) = unsafe { core::mem::transmute(f) };
        f(signal as u32, unsafe { &*contexte });
    }
    appel1(RETOUR_SIGNAL, contexte as u64);
    unreachable!()
}
