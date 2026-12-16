//! L'équipe : une tâche du monde par cœur (en plus de celle du jeu), qui se partagent les travaux découpés en
//! morceaux (`executer`). La tâche du jeu travaille avec elles et attend que tout soit fait.
//!
//! Un travail est publié dans un seul mot de 64 bits : époque (16 bits), nombre de morceaux (24), prochain
//! morceau (24). Prendre un morceau est un échange atomique sur ce mot : on ne peut prendre que des morceaux du
//! travail en cours. Entre deux travaux, les tâches tournent un peu puis dorment (`attendre`).

use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::systeme::s;

/// Travail en cours : appelé avec (morceau, numéro du participant).
type Travail = dyn Fn(usize, usize) + Sync;

static MOT: AtomicU64 = AtomicU64::new(0);
static EPOQUE: AtomicU32 = AtomicU32::new(0);
static FAITS: AtomicUsize = AtomicUsize::new(0);
/// Pointeur vers le `&Travail` (gros pointeur) du travail en cours.
static TRAVAIL: AtomicPtr<&'static Travail> = AtomicPtr::new(core::ptr::null_mut());
static PARTICIPANTS: AtomicUsize = AtomicUsize::new(1);

pub const MAX: usize = 64;

/// Nombre de participants (la tâche du jeu, numéro 0, et les autres).
pub fn participants() -> usize {
    PARTICIPANTS.load(Ordering::Relaxed)
}

/// Lance une tâche par cœur en plus de la tâche du jeu.
pub fn lancer(coeurs: usize) {
    let n = coeurs.clamp(1, MAX);
    PARTICIPANTS.store(n, Ordering::Relaxed);
    for i in 1..n {
        (s().lancer)(boucle, i);
    }
}

extern "sysv64" fn boucle(numero: usize) {
    let mut vu = EPOQUE.load(Ordering::Acquire);
    loop {
        // Attendre un nouveau travail : d'abord en tournant, puis en dormant.
        let mut tours = 0u32;
        while EPOQUE.load(Ordering::Acquire) == vu {
            if tours < 20_000 {
                core::hint::spin_loop();
                tours += 1;
            } else {
                (s().attendre)(EPOQUE.as_ptr(), vu, 1000);
            }
        }
        vu = EPOQUE.load(Ordering::Acquire);
        travailler(numero);
    }
}

/// Prend et fait des morceaux du travail en cours tant qu'il en reste.
fn travailler(numero: usize) {
    loop {
        let m = MOT.load(Ordering::Acquire);
        let (total, prochain) = ((m >> 24) & 0xFF_FFFF, m & 0xFF_FFFF);
        if prochain >= total {
            return;
        }
        if MOT.compare_exchange_weak(m, m + 1, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            continue;
        }
        // Le travail ne change pas tant que ce morceau n'est pas compté fait.
        let t = unsafe { *TRAVAIL.load(Ordering::Acquire) };
        t(prochain as usize, numero);
        FAITS.fetch_add(1, Ordering::AcqRel);
    }
}

/// Fait `morceaux` appels de `f(morceau, participant)`, répartis sur tous les cœurs ; rend quand tout est fait.
/// Appelé seulement par la tâche du jeu.
pub fn executer(morceaux: usize, f: &(dyn Fn(usize, usize) + Sync)) {
    if morceaux == 0 {
        return;
    }
    assert!(morceaux < 1 << 24);
    if participants() == 1 || morceaux == 1 {
        for i in 0..morceaux {
            f(i, 0);
        }
        return;
    }
    // Le travail vit sur la pile de cet appel, qui ne rend qu'une fois tous les morceaux faits.
    let t: &'static Travail = unsafe { core::mem::transmute::<&(dyn Fn(usize, usize) + Sync), &'static Travail>(f) };
    let mut boite = t;
    TRAVAIL.store(&raw mut boite, Ordering::Release);
    FAITS.store(0, Ordering::Release);
    let epoque = (MOT.load(Ordering::Relaxed) >> 48).wrapping_add(1) & 0xFFFF;
    MOT.store((epoque << 48) | ((morceaux as u64) << 24), Ordering::Release);
    EPOQUE.fetch_add(1, Ordering::AcqRel);
    (s().reveiller)(EPOQUE.as_ptr());
    travailler(0);
    while FAITS.load(Ordering::Acquire) < morceaux {
        core::hint::spin_loop();
    }
}
