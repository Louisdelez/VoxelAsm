//! Le processeur : ports d'entrée-sortie, identification, et tables à nous (GDT, IDT) pour que les exceptions
//! affichent l'écran d'erreur au lieu de redémarrer la machine.

use core::arch::{asm, naked_asm};
use core::mem::size_of;

pub unsafe fn sortie8(port: u16, valeur: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") valeur, options(nomem, nostack, preserves_flags)) };
}

pub unsafe fn entree8(port: u16) -> u8 {
    let v: u8;
    unsafe { asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack, preserves_flags)) };
    v
}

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

pub fn cpuid(feuille: u32) -> [u32; 4] {
    let r = core::arch::x86_64::__cpuid(feuille);
    [r.eax, r.ebx, r.ecx, r.edx]
}

/// Nom du processeur (« marque »), espaces de tête retirés.
pub fn nom(tampon: &mut [u8; 48]) -> &str {
    if cpuid(0x8000_0000)[0] < 0x8000_0004 {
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

// ---------------------------------------------------------------------------------------------------------------
// GDT : un segment de code 64 bits (0x08) et un de données (0x10).

const CODE: u16 = 0x08;

#[repr(C, packed)]
struct Descripteur {
    limite: u16,
    base: u64,
}

static GDT: [u64; 3] = [0, 0x00AF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF];

// ---------------------------------------------------------------------------------------------------------------
// IDT : les 32 exceptions du processeur.

#[repr(C)]
#[derive(Clone, Copy)]
struct Porte {
    adresse_bas: u16,
    segment: u16,
    ist: u8,
    attributs: u8,
    adresse_milieu: u16,
    adresse_haut: u32,
    zero: u32,
}

impl Porte {
    const VIDE: Porte =
        Porte { adresse_bas: 0, segment: 0, ist: 0, attributs: 0, adresse_milieu: 0, adresse_haut: 0, zero: 0 };

    fn vers(f: unsafe extern "C" fn()) -> Porte {
        let a = f as usize as u64;
        Porte {
            adresse_bas: a as u16,
            segment: CODE,
            ist: 0,
            attributs: 0x8E, // présente, porte d'interruption
            adresse_milieu: (a >> 16) as u16,
            adresse_haut: (a >> 32) as u32,
            zero: 0,
        }
    }
}

static mut IDT: [Porte; 32] = [Porte::VIDE; 32];

/// Ce que l'entrée commune des exceptions laisse sur la pile.
#[repr(C)]
#[derive(Debug)]
pub struct Cadre {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vecteur: u64,
    pub code: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

/// Entrée commune : sauvegarde les registres et appelle `exception` (qui ne revient pas).
#[unsafe(naked)]
unsafe extern "C" fn entree_commune() {
    naked_asm!(
        "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
        "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
        "mov rdi, rsp",
        "and rsp, -16",
        "call {gestion}",
        "ud2",
        gestion = sym exception,
    );
}

extern "sysv64" fn exception(cadre: &Cadre) -> ! {
    crate::panne::exception(cadre)
}

/// Une entrée par vecteur : pousse un code d'erreur nul si le processeur n'en donne pas, puis le vecteur.
macro_rules! entrees {
    ($($nom:ident $vecteur:literal $code:ident),* $(,)?) => {
        $(
            #[unsafe(naked)]
            unsafe extern "C" fn $nom() {
                entrees!(@corps $vecteur $code);
            }
        )*
        const ENTREES: [unsafe extern "C" fn(); 32] = [$($nom),*];
    };
    (@corps $vecteur:literal sans) => {
        naked_asm!("push 0", "push {v}", "jmp {c}", v = const $vecteur, c = sym entree_commune)
    };
    (@corps $vecteur:literal avec) => {
        naked_asm!("push {v}", "jmp {c}", v = const $vecteur, c = sym entree_commune)
    };
}

entrees! {
    e0 0 sans, e1 1 sans, e2 2 sans, e3 3 sans, e4 4 sans, e5 5 sans, e6 6 sans, e7 7 sans,
    e8 8 avec, e9 9 sans, e10 10 avec, e11 11 avec, e12 12 avec, e13 13 avec, e14 14 avec, e15 15 sans,
    e16 16 sans, e17 17 avec, e18 18 sans, e19 19 sans, e20 20 sans, e21 21 avec, e22 22 sans, e23 23 sans,
    e24 24 sans, e25 25 sans, e26 26 sans, e27 27 sans, e28 28 sans, e29 29 avec, e30 30 avec, e31 31 sans,
}

pub const NOMS_EXCEPTIONS: [&str; 32] = [
    "division par zéro",
    "débogage",
    "interruption non masquable",
    "point d'arrêt",
    "dépassement",
    "hors limites",
    "instruction invalide",
    "coprocesseur absent",
    "double faute",
    "?",
    "TSS invalide",
    "segment absent",
    "faute de pile",
    "protection générale",
    "défaut de page",
    "?",
    "erreur du calcul flottant x87",
    "accès mal aligné",
    "erreur matérielle (machine check)",
    "erreur du calcul flottant SIMD",
    "virtualisation",
    "protection du contrôle de flux",
    "?",
    "?",
    "?",
    "?",
    "?",
    "?",
    "injection de l'hyperviseur",
    "communication VMM",
    "sécurité",
    "?",
];

/// Installe la GDT et l'IDT du noyau.
pub fn init() {
    unsafe {
        let gdt = Descripteur { limite: (size_of::<[u64; 3]>() - 1) as u16, base: GDT.as_ptr() as u64 };
        asm!(
            "lgdt [{gdt}]",
            "push {code}",
            "lea {t}, [rip + 2f]",
            "push {t}",
            "retfq",
            "2:",
            "mov {d:e}, 0x10",
            "mov ds, {d:e}",
            "mov es, {d:e}",
            "mov ss, {d:e}",
            "mov fs, {d:e}",
            "mov gs, {d:e}",
            gdt = in(reg) &gdt,
            code = const CODE,
            t = out(reg) _,
            d = out(reg) _,
        );
        let idt = &raw mut IDT;
        for (i, e) in ENTREES.iter().enumerate() {
            (*idt)[i] = Porte::vers(*e);
        }
        let d = Descripteur { limite: (size_of::<[Porte; 32]>() - 1) as u16, base: idt as u64 };
        asm!("lidt [{}]", in(reg) &d, options(nostack));
    }
}
