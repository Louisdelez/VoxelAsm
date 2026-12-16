//! Fils d'exécution d'un même processus, et un verrou qui dort au lieu de tourner (attentes sur une adresse).

use alloc::boxed::Box;
use alloc::sync::Arc;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicU32, Ordering};

use appels::{ATTENDRE_ADRESSE, FIL, FIL_NUMERO, FIN_FIL, PROJETER, REVEILLER_ADRESSE, RETIRER};

use crate::appel::{appel0, appel1, appel2, appel3, resultat};
use crate::{Erreur, Resultat};

const PAGES_PILE: u64 = 32; // 128 Kio

/// Dort tant que `mot` vaut `valeur` (au plus `delai_ms`, `u64::MAX` : sans limite).
pub fn attendre_adresse(mot: &AtomicU32, valeur: u32, delai_ms: u64) {
    appel3(ATTENDRE_ADRESSE, mot as *const AtomicU32 as u64, u64::from(valeur), delai_ms);
}

pub fn reveiller_adresse(mot: &AtomicU32) {
    appel1(REVEILLER_ADRESSE, mot as *const AtomicU32 as u64);
}

/// Numéro du fil qui appelle.
pub fn numero() -> u64 {
    appel0(FIL_NUMERO) as u64
}

/// Un fil lancé : [`Fil::rejoindre`] attend sa fin et rend ce que sa fonction a rendu.
pub struct Fil<T> {
    pile: u64,
    resultat: Arc<UnsafeCell<Option<T>>>,
    pub numero: u64,
}

unsafe impl<T: Send> Send for Fil<T> {}

struct Depart {
    f: Box<dyn FnOnce()>,
    fini: *const AtomicU32,
}

/// Lance `f` dans un nouveau fil du processus.
pub fn lancer<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Resultat<Fil<T>> {
    let pile = resultat(appel1(PROJETER, PAGES_PILE))?;
    let haut = pile + PAGES_PILE * 4096;
    // Le mot « fini » en haut de la pile : le fil l'écrit en dernier, sans plus toucher sa pile ensuite.
    let fini = (haut - 16) as *const AtomicU32;
    let resultat = Arc::new(UnsafeCell::new(None));
    let r2 = resultat.clone();
    struct Envoi<T>(Arc<UnsafeCell<Option<T>>>);
    unsafe impl<T: Send> Send for Envoi<T> {}
    let envoi = Envoi(r2);
    let depart = Box::new(Depart {
        f: Box::new(move || {
            let envoi = envoi;
            let v = f();
            unsafe { *envoi.0.get() = Some(v) };
        }),
        fini,
    });
    let arg = Box::into_raw(depart) as u64;
    let r = appel3(FIL, entree as *const () as u64, haut - 32, arg);
    if r < 0 {
        drop(unsafe { Box::from_raw(arg as *mut Depart) });
        appel2(RETIRER, pile, PAGES_PILE);
        return Err(Erreur(r));
    }
    Ok(Fil { pile, resultat, numero: r as u64 })
}

extern "sysv64" fn entree(depart: u64) -> ! {
    let d = unsafe { Box::from_raw(depart as *mut Depart) };
    let fini = d.fini;
    (d.f)();
    unsafe {
        core::arch::asm!(
            "mov dword ptr [rdi], 1",
            "syscall",
            "mov eax, {fin}",
            "syscall",
            "ud2",
            fin = const FIN_FIL,
            in("rdi") fini,
            in("rax") REVEILLER_ADRESSE,
            options(noreturn)
        )
    }
}

impl<T> Fil<T> {
    /// Attend la fin du fil ; rend sa pile au noyau et ce que sa fonction a rendu.
    pub fn rejoindre(self) -> T {
        let fini = unsafe { &*((self.pile + PAGES_PILE * 4096 - 16) as *const AtomicU32) };
        while fini.load(Ordering::Acquire) == 0 {
            attendre_adresse(fini, 0, 1000);
        }
        let v = unsafe { (*self.resultat.get()).take() }.expect("fil sans résultat");
        appel2(RETIRER, self.pile, PAGES_PILE);
        v
    }
}

/// Verrou entre fils : 0 libre, 1 pris, 2 pris et attendu.
pub struct Verrou<T> {
    etat: AtomicU32,
    valeur: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for Verrou<T> {}
unsafe impl<T: Send> Send for Verrou<T> {}

pub struct Garde<'a, T> {
    v: &'a Verrou<T>,
}

impl<T> Verrou<T> {
    pub const fn new(v: T) -> Self {
        Verrou { etat: AtomicU32::new(0), valeur: UnsafeCell::new(v) }
    }

    pub fn prendre(&self) -> Garde<'_, T> {
        if self.etat.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.etat.swap(2, Ordering::Acquire) != 0 {
                attendre_adresse(&self.etat, 2, u64::MAX);
            }
        }
        Garde { v: self }
    }
}

impl<T> Deref for Garde<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.v.valeur.get() }
    }
}

impl<T> DerefMut for Garde<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.v.valeur.get() }
    }
}

impl<T> Drop for Garde<'_, T> {
    fn drop(&mut self) {
        if self.v.etat.swap(0, Ordering::Release) == 2 {
            reveiller_adresse(&self.v.etat);
        }
    }
}
