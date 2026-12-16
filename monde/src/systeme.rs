//! Ce que le moteur demande au noyau : mémoire (allocateur global), journal, temps, panne. Et les fonctions de
//! copie que le compilateur appelle (`memcpy`…), absentes de `core` pour cette cible.

// Les fonctions de copie sont écrites ici exprès (sans elles, l'édition des liens échoue).
#![allow(suspicious_runtime_symbol_definitions)]

use core::alloc::{GlobalAlloc, Layout};
use core::fmt::Write;
use core::sync::atomic::{AtomicPtr, Ordering};

use services::Services;

static SERVICES: AtomicPtr<Services> = AtomicPtr::new(core::ptr::null_mut());

pub fn brancher(s: &'static Services) {
    SERVICES.store(s as *const Services as *mut Services, Ordering::Release);
}

#[inline]
pub fn s() -> &'static Services {
    unsafe { &*SERVICES.load(Ordering::Relaxed) }
}

/// Temps depuis le démarrage, en nanosecondes.
#[inline]
pub fn ns() -> u64 {
    (s().ns)()
}

pub fn journal(texte: &str) {
    (s().journal)(texte.as_ptr(), texte.len());
}

/// Écrit dans le journal : `journal!("…", …)`.
#[macro_export]
macro_rules! journal {
    ($($a:tt)*) => { $crate::systeme::journal(&alloc::format!($($a)*)) };
}

pub fn panne(texte: &str) -> ! {
    (s().panne)(texte.as_ptr(), texte.len())
}

struct Allocateur;

unsafe impl GlobalAlloc for Allocateur {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        (s().allouer)(l.size(), l.align())
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        (s().liberer)(p, l.size(), l.align())
    }
}

#[global_allocator]
static ALLOCATEUR: Allocateur = Allocateur;

/// Texte de taille fixe (pour le message de panique, sans allouer).
struct Tampon {
    octets: [u8; 256],
    n: usize,
}

impl Write for Tampon {
    fn write_str(&mut self, t: &str) -> core::fmt::Result {
        for &o in t.as_bytes() {
            if self.n < self.octets.len() {
                self.octets[self.n] = o;
                self.n += 1;
            }
        }
        Ok(())
    }
}

#[panic_handler]
fn panique(info: &core::panic::PanicInfo) -> ! {
    let mut t = Tampon { octets: [0; 256], n: 0 };
    let _ = write!(t, "{}", info.message());
    if let Some(l) = info.location() {
        let _ = write!(t, " ({}:{})", l.file(), l.line());
    }
    // Couper proprement en UTF-8.
    let mut n = t.n;
    while core::str::from_utf8(&t.octets[..n]).is_err() {
        n -= 1;
    }
    panne(core::str::from_utf8(&t.octets[..n]).unwrap_or("panique"))
}

// --- Copies de mémoire (appelées par le code produit par le compilateur) ----------------------------------------

#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    unsafe {
        core::arch::asm!("rep movsb", inout("rdi") d => _, inout("rsi") s => _, inout("rcx") n => _,
            options(nostack, preserves_flags));
    }
    d
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memmove(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    if (d as usize).wrapping_sub(s as usize) >= n {
        // Pas de recouvrement gênant : en avant.
        unsafe { memcpy(d, s, n) }
    } else {
        // Destination au-dessus de la source : en arrière.
        unsafe {
            core::arch::asm!("std", "rep movsb", "cld", inout("rdi") d.add(n).wrapping_sub(1) => _,
                inout("rsi") s.add(n).wrapping_sub(1) => _, inout("rcx") n => _, options(nostack));
        }
        d
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memset(d: *mut u8, c: i32, n: usize) -> *mut u8 {
    unsafe {
        core::arch::asm!("rep stosb", inout("rdi") d => _, inout("rcx") n => _, in("al") c as u8,
            options(nostack, preserves_flags));
    }
    d
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    let mut i = 0;
    while i < n {
        let (x, y) = unsafe { (core::ptr::read_volatile(a.add(i)), core::ptr::read_volatile(b.add(i))) };
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        i += 1;
    }
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn bcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    unsafe { memcmp(a, b, n) }
}

// --- Déroulement de pile ----------------------------------------------------------------------------------------
// La bibliothèque `alloc` de cette cible est compilée pour dérouler la pile après une panique ; ici une panique
// arrête tout (`panic = "abort"`) : ces deux fonctions ne sont jamais appelées, mais l'édition des liens les veut.

#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

#[unsafe(no_mangle)]
extern "C" fn _Unwind_Resume() -> ! {
    panne("deroulement de pile impossible")
}
