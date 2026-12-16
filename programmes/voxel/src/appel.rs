//! Les appels système, tels quels (voir la caisse `appels` pour leurs numéros et leurs arguments).

use crate::{Erreur, Resultat};

/// Appel système à six arguments ; rend `rax` (négatif : erreur).
#[inline(always)]
pub fn appel(n: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> i64 {
    let r: i64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") n as i64 => r,
            in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, in("r8") e, in("r9") f,
            lateout("rcx") _, lateout("r11") _,
            options(nostack)
        );
    }
    r
}

#[inline(always)]
pub fn appel0(n: u64) -> i64 {
    appel(n, 0, 0, 0, 0, 0, 0)
}
#[inline(always)]
pub fn appel1(n: u64, a: u64) -> i64 {
    appel(n, a, 0, 0, 0, 0, 0)
}
#[inline(always)]
pub fn appel2(n: u64, a: u64, b: u64) -> i64 {
    appel(n, a, b, 0, 0, 0, 0)
}
#[inline(always)]
pub fn appel3(n: u64, a: u64, b: u64, c: u64) -> i64 {
    appel(n, a, b, c, 0, 0, 0)
}
#[inline(always)]
pub fn appel4(n: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    appel(n, a, b, c, d, 0, 0)
}

/// Résultat d'un appel : erreur s'il est négatif.
pub fn resultat(r: i64) -> Resultat<u64> {
    if r < 0 { Err(Erreur(r)) } else { Ok(r as u64) }
}
