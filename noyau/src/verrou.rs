//! Verrou à attente active : protège une valeur partagée entre les cœurs (et, plus tard, les interruptions).

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering};

pub struct Verrou<T> {
    pris: AtomicBool,
    valeur: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Verrou<T> {}

pub struct Garde<'a, T> {
    verrou: &'a Verrou<T>,
}

impl<T> Verrou<T> {
    pub const fn new(valeur: T) -> Self {
        Verrou { pris: AtomicBool::new(false), valeur: UnsafeCell::new(valeur) }
    }

    pub fn prendre(&self) -> Garde<'_, T> {
        while self.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.pris.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
        Garde { verrou: self }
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
    }
}
