//! Allocation de mémoire : classes de tailles (16 octets à 2 Kio) découpées dans des blocs de 64 Kio demandés au
//! noyau, et les grandes allocations directement en pages (`projeter`/`retirer`).

use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;
use core::sync::atomic::{AtomicBool, Ordering};

use appels::{PROJETER, RETIRER};

use crate::appel::{appel1, appel2};

const PAGE: usize = 4096;
const CLASSES: usize = 8; // 16, 32 … 2048
const BLOC: usize = 64 * 1024;

struct Allocateur {
    pris: AtomicBool,
    libres: core::cell::UnsafeCell<[*mut u8; CLASSES]>,
}

unsafe impl Sync for Allocateur {}

#[global_allocator]
static ALLOCATEUR: Allocateur = Allocateur { pris: AtomicBool::new(false), libres: core::cell::UnsafeCell::new([null_mut(); CLASSES]) };

fn classe(l: &Layout) -> Option<usize> {
    let t = l.size().max(l.align()).max(16);
    if t > 2048 {
        return None;
    }
    Some(t.next_power_of_two().trailing_zeros() as usize - 4)
}

fn pages(l: &Layout) -> u64 {
    l.size().div_ceil(PAGE) as u64
}

impl Allocateur {
    fn prendre(&self) {
        while self.pris.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
    }
    fn rendre(&self) {
        self.pris.store(false, Ordering::Release);
    }
}

unsafe impl GlobalAlloc for Allocateur {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(c) = classe(&l) else {
            if l.align() > PAGE {
                return null_mut();
            }
            let r = appel1(PROJETER, pages(&l));
            return if r < 0 { null_mut() } else { r as *mut u8 };
        };
        self.prendre();
        let libres = unsafe { &mut *self.libres.get() };
        if libres[c].is_null() {
            // Un bloc neuf découpé pour cette classe.
            let r = appel1(PROJETER, (BLOC / PAGE) as u64);
            if r < 0 {
                self.rendre();
                return null_mut();
            }
            let taille = 16 << c;
            let base = r as *mut u8;
            let mut i = BLOC - taille;
            loop {
                unsafe {
                    let p = base.add(i);
                    *(p as *mut *mut u8) = libres[c];
                    libres[c] = p;
                }
                if i == 0 {
                    break;
                }
                i -= taille;
            }
        }
        let p = libres[c];
        libres[c] = unsafe { *(p as *mut *mut u8) };
        self.rendre();
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(c) = classe(&l) else {
            appel2(RETIRER, p as u64, pages(&l));
            return;
        };
        self.prendre();
        let libres = unsafe { &mut *self.libres.get() };
        unsafe { *(p as *mut *mut u8) = libres[c] };
        libres[c] = p;
        self.rendre();
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { self.alloc(l) };
        // Les grandes allocations sont des pages neuves, déjà à zéro.
        if !p.is_null() && classe(&l).is_some() {
            unsafe { core::ptr::write_bytes(p, 0, l.size()) };
        }
        p
    }
}
