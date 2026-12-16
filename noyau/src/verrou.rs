//! Verrous et cellules partagées entre les cœurs.
//!
//! [`Verrou`] : attente active, interruptions coupées tant qu'il est pris (un gestionnaire d'interruption qui
//! voudrait le même verrou sur le même cœur ne peut donc pas l'attendre à jamais).
//! [`UneFois`] : valeur posée une seule fois au démarrage, lue ensuite sans verrou.

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::cpu;

pub struct Verrou<T> {
    pris: AtomicBool,
    valeur: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Verrou<T> {}
unsafe impl<T: Send> Send for Verrou<T> {}

pub struct Garde<'a, T> {
    verrou: &'a Verrou<T>,
    interruptions: bool,
}

impl<T> Verrou<T> {
    pub const fn new(valeur: T) -> Self {
        Verrou { pris: AtomicBool::new(false), valeur: UnsafeCell::new(valeur) }
    }

    pub fn prendre(&self) -> Garde<'_, T> {
        let interruptions = cpu::interruptions_permises();
        cpu::couper_interruptions();
        while self.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.pris.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
        Garde { verrou: self, interruptions }
    }

    /// Accès sans verrou, pour l'écran d'erreur seulement (plus rien d'autre ne tourne).
    ///
    /// # Sûreté
    /// Aucun autre accès ne doit avoir lieu en même temps.
    #[allow(dead_code)]
    pub unsafe fn forcer(&self) -> &mut T {
        unsafe { &mut *self.valeur.get() }
    }
}

impl<T> Deref for Garde<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.verrou.valeur.get() }
    }
}

impl<T> DerefMut for Garde<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.verrou.valeur.get() }
    }
}

impl<T> Drop for Garde<'_, T> {
    fn drop(&mut self) {
        self.verrou.pris.store(false, Ordering::Release);
        if self.interruptions {
            cpu::permettre_interruptions();
        }
    }
}

/// Valeur écrite une fois (au démarrage), puis lue par tous sans verrou.
pub struct UneFois<T> {
    etat: AtomicU8, // 0 vide, 1 en cours d'écriture, 2 prête
    valeur: UnsafeCell<MaybeUninit<T>>,
}

unsafe impl<T: Send + Sync> Sync for UneFois<T> {}

impl<T> UneFois<T> {
    pub const fn new() -> Self {
        UneFois { etat: AtomicU8::new(0), valeur: UnsafeCell::new(MaybeUninit::uninit()) }
    }

    /// Pose la valeur ; une seconde fois est une erreur du noyau.
    pub fn poser(&self, v: T) -> &T {
        assert!(self.etat.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok(), "UneFois posée deux fois");
        unsafe { (*self.valeur.get()).write(v) };
        self.etat.store(2, Ordering::Release);
        self.lire().unwrap()
    }

    pub fn lire(&self) -> Option<&T> {
        (self.etat.load(Ordering::Acquire) == 2).then(|| unsafe { (*self.valeur.get()).assume_init_ref() })
    }
}
