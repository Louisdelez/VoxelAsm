//! Le processeur : ports d'entrée-sortie, registres spéciaux (MSR, CR), identification, compteur de temps.

use core::arch::asm;

pub unsafe fn sortie8(port: u16, valeur: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") valeur, options(nomem, nostack, preserves_flags)) };
}

pub unsafe fn entree8(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags)) };
    v
}

pub unsafe fn sortie16(port: u16, valeur: u16) {
    unsafe { asm!("out dx, ax", in("dx") port, in("ax") valeur, options(nomem, nostack, preserves_flags)) };
}

pub unsafe fn entree16(port: u16) -> u16 {
    let v: u16;
    unsafe { asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack, preserves_flags)) };
    v
}

#[allow(dead_code)]
pub unsafe fn sortie32(port: u16, valeur: u32) {
    unsafe { asm!("out dx, eax", in("dx") port, in("eax") valeur, options(nomem, nostack, preserves_flags)) };
}

pub unsafe fn entree32(port: u16) -> u32 {
    let v: u32;
    unsafe { asm!("in eax, dx", in("dx") port, out("eax") v, options(nomem, nostack, preserves_flags)) };
    v
}

pub unsafe fn lire_msr(msr: u32) -> u64 {
    let (bas, haut): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") msr, out("eax") bas, out("edx") haut, options(nomem, nostack)) };
    (u64::from(haut) << 32) | u64::from(bas)
}

pub unsafe fn ecrire_msr(msr: u32, valeur: u64) {
    unsafe {
        asm!("wrmsr", in("ecx") msr, in("eax") valeur as u32, in("edx") (valeur >> 32) as u32, options(nostack))
    };
}

pub const MSR_APIC_BASE: u32 = 0x1B;
pub const MSR_PAT: u32 = 0x277;
pub const MSR_EFER: u32 = 0xC000_0080;
pub const MSR_GS_BASE: u32 = 0xC000_0101;
/// Base de GS échangée par `swapgs` (celle du programme quand le noyau tourne, et inversement).
pub const MSR_GS_NOYAU: u32 = 0xC000_0102;
pub const MSR_FS_BASE: u32 = 0xC000_0100;
pub const MSR_STAR: u32 = 0xC000_0081;
pub const MSR_LSTAR: u32 = 0xC000_0082;
pub const MSR_SFMASK: u32 = 0xC000_0084;

/// Arrête le cœur pour de bon (interruptions coupées).
pub fn arreter() -> ! {
    loop {
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) };
    }
}

pub fn cr2() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr2", out(reg) v, options(nomem, nostack)) };
    v
}

#[allow(dead_code)]
pub fn cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nomem, nostack)) };
    v
}

pub fn cr0() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr0", out(reg) v, options(nomem, nostack)) };
    v
}

pub unsafe fn ecrire_cr0(v: u64) {
    unsafe { asm!("mov cr0, {}", in(reg) v, options(nostack)) };
}

pub fn cr4() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr4", out(reg) v, options(nomem, nostack)) };
    v
}

pub unsafe fn ecrire_cr4(v: u64) {
    unsafe { asm!("mov cr4, {}", in(reg) v, options(nostack)) };
}

pub fn invalider_page(adresse: u64) {
    unsafe { asm!("invlpg [{}]", in(reg) adresse, options(nostack, preserves_flags)) };
}

pub fn tsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Vrai si les interruptions sont permises (drapeau IF).
pub fn interruptions_permises() -> bool {
    let rflags: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) rflags, options(nomem, preserves_flags)) };
    rflags & (1 << 9) != 0
}

pub fn couper_interruptions() {
    unsafe { asm!("cli", options(nomem, nostack)) };
}

pub fn permettre_interruptions() {
    unsafe { asm!("sti", options(nomem, nostack)) };
}

/// Du hasard : l'instruction RDRAND si le processeur l'a, sinon le compteur de cycles mélangé.
pub fn aleatoire() -> u64 {
    if cpuid(1)[2] & (1 << 30) != 0 {
        for _ in 0..10 {
            let (v, ok): (u64, u8);
            unsafe { core::arch::asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack)) };
            if ok != 0 {
                return v;
            }
        }
    }
    let t = tsc();
    (t ^ (t >> 29)).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ crate::horloge::ns().rotate_left(17)
}

pub fn cpuid(feuille: u32) -> [u32; 4] {
    let r = core::arch::x86_64::__cpuid(feuille);
    [r.eax, r.ebx, r.ecx, r.edx]
}

/// Le processeur connaît-il la feuille étendue `feuille` (0x8000_00xx) ?
pub fn cpuid_etendu(feuille: u32) -> Option<[u32; 4]> {
    (cpuid(0x8000_0000)[0] >= feuille).then(|| cpuid(feuille))
}

pub fn pages_1g() -> bool {
    cpuid_etendu(0x8000_0001).is_some_and(|r| r[3] & (1 << 26) != 0)
}

pub fn x2apic() -> bool {
    cpuid(1)[2] & (1 << 21) != 0
}

/// Nom du processeur (« marque »), espaces de tête retirés.
pub fn nom(tampon: &mut [u8; 48]) -> &str {
    if cpuid_etendu(0x8000_0004).is_none() {
        return "inconnu";
    }
    for (i, feuille) in (0x8000_0002..=0x8000_0004).enumerate() {
        for (j, r) in cpuid(feuille).iter().enumerate() {
            tampon[i * 16 + j * 4..i * 16 + j * 4 + 4].copy_from_slice(&r.to_le_bytes());
        }
    }
    let n = tampon.iter().position(|&o| o == 0).unwrap_or(48);
    core::str::from_utf8(&tampon[..n]).unwrap_or("?").trim()
}

/// Réglages communs à tous les cœurs, une fois nos tables des pages en place : pages non exécutables (NXE),
/// pages globales, protection en écriture même pour le noyau (WP), PAT (entrée 1 = combinaison d'écritures),
/// SSE permis (pour le code du monde, plus tard).
pub unsafe fn regler_coeur() {
    unsafe {
        ecrire_msr(MSR_EFER, lire_msr(MSR_EFER) | (1 << 11));
        // PAT : WB, WC, UC-, UC, puis la même chose (au lieu de WB, WT, UC-, UC par défaut).
        ecrire_msr(MSR_PAT, 0x0007_0106_0007_0106);
        ecrire_cr0((cr0() | (1 << 16) | (1 << 5) | (1 << 1)) & !((1 << 30) | (1 << 29) | (1 << 2) | (1 << 3)));
        ecrire_cr4(cr4() | (1 << 7) | (1 << 9) | (1 << 10));
    }
}
