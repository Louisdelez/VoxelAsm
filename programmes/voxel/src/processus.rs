//! Le processus : arguments, objets reçus du parent, fin, lancement et attente d'autres programmes, signaux.

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use appels::{ATTENDRE, ENVOYER_SIGNAL, LANCER, NUMERO, QUITTER};

use crate::Resultat;
use crate::appel::{appel, appel0, appel1, appel2, resultat};

static ARGUMENTS: AtomicUsize = AtomicUsize::new(0);
static LONGUEUR: AtomicUsize = AtomicUsize::new(0);
static OBJETS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn poser_depart(arguments: *const u8, longueur: usize, objets: u64) {
    ARGUMENTS.store(arguments as usize, Ordering::Relaxed);
    LONGUEUR.store(longueur, Ordering::Relaxed);
    OBJETS.store(objets, Ordering::Relaxed);
}

/// Les arguments donnés au lancement.
pub fn arguments() -> &'static str {
    let p = ARGUMENTS.load(Ordering::Relaxed) as *const u8;
    if p.is_null() {
        return "";
    }
    let b = unsafe { core::slice::from_raw_parts(p, LONGUEUR.load(Ordering::Relaxed)) };
    core::str::from_utf8(b).unwrap_or("")
}

/// Nombre d'objets transmis par le parent : ce sont les objets 3, 4…
pub fn objets_recus() -> u32 {
    OBJETS.load(Ordering::Relaxed) as u32
}

/// Numéro de ce processus.
pub fn numero() -> u64 {
    appel0(NUMERO) as u64
}

/// Fin du processus (tous ses fils).
pub fn quitter(code: i32) -> ! {
    appel1(QUITTER, code as i64 as u64);
    unreachable!()
}

/// Lance un programme (`/VOXELASM/PROGRAMMES/ECHO.ELF`…) avec ces arguments, ces droits (au plus les siens) et
/// ces objets (qui deviennent ses objets 3, 4…). Rend son numéro.
pub fn lancer(chemin: &str, arguments: &str, droits: u32, objets: &[u32]) -> Resultat<u64> {
    let mut liste = [u32::MAX; 17];
    for (i, &o) in objets.iter().take(16).enumerate() {
        liste[i] = o;
    }
    resultat(appel(
        LANCER,
        chemin.as_ptr() as u64,
        chemin.len() as u64,
        arguments.as_ptr() as u64,
        arguments.len() as u64,
        u64::from(droits),
        liste.as_ptr() as u64,
    ))
}

/// Attend la fin d'un processus lancé par celui-ci ; rend son code de fin.
pub fn attendre(pid: u64) -> Resultat<i64> {
    let r = appel1(ATTENDRE, pid);
    if r < 0 && r > -100 { Err(crate::Erreur(r)) } else { Ok(r) }
}

/// Envoie un signal à un processus (soi-même, ses enfants, ou tous avec le droit des signaux).
pub fn envoyer_signal(pid: u64, signal: u32) -> Resultat<()> {
    resultat(appel2(ENVOYER_SIGNAL, pid, u64::from(signal))).map(|_| ())
}
