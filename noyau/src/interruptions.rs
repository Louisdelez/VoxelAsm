//! Interruptions et exceptions : la table IDT (commune à tous les cœurs), une entrée par vecteur, et la
//! répartition vers les gestionnaires enregistrés.
//!
//! Chaque entrée (16 octets, écrites en assembleur avec `.rept`) pousse un code d'erreur nul quand le processeur
//! n'en donne pas, puis le numéro du vecteur, et rejoint l'entrée commune qui sauve les registres et appelle
//! [`repartir`]. Les exceptions (0 à 31) du noyau arrêtent le système sur l'écran d'erreur, celles d'un programme
//! ne touchent que lui (`processus::faute`) ; les autres vecteurs vont au gestionnaire enregistré par
//! [`enregistrer`] ou [`allouer`].
//!
//! Venant d'un programme (anneau 3), l'entrée échange la base de GS (`swapgs`) pour retrouver les données du
//! cœur, et la sortie la rend. Les appels système (`syscall`, [`entree_appel`]) posent sur la pile du noyau le
//! même [`Cadre`] qu'une interruption et sortent par le même chemin (`iretq`).

use core::arch::{asm, global_asm, naked_asm};
use core::mem::size_of;
use core::sync::atomic::{AtomicUsize, Ordering};

pub const VECTEUR_HORLOGE: u8 = 0x20;
pub const VECTEUR_ACPI: u8 = 0x21;
pub const VECTEUR_ARRET: u8 = 0xF0;
pub const VECTEUR_INVALIDER: u8 = 0xF1;
/// Numéro de « vecteur » posé dans le cadre d'un appel système.
pub const APPEL_SYSTEME: u64 = 0x100;
pub const VECTEUR_ERREUR_APIC: u8 = 0xFE;
pub const VECTEUR_PARASITE: u8 = 0xFF;

/// Piles de secours (IST) : double faute, NMI, erreur matérielle.
pub const IST_DOUBLE_FAUTE: u8 = 1;
pub const IST_NMI: u8 = 2;
pub const IST_MACHINE: u8 = 3;

/// Ce que l'entrée commune laisse sur la pile.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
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

// Les 256 entrées, à 16 octets d'écart à partir de `entrees_interruptions`. Vecteurs avec code d'erreur :
// 8, 10 à 14, 17, 21, 29, 30.
global_asm!(
    ".pushsection .text.interruptions, \"ax\"",
    ".balign 16",
    ".global entrees_interruptions",
    "entrees_interruptions:",
    ".set vecteur, 0",
    ".rept 256",
    ".balign 16",
    ".if (vecteur == 8) || (vecteur >= 10 && vecteur <= 14) || (vecteur == 17) || (vecteur == 21) || (vecteur == 29) || (vecteur == 30)",
    ".else",
    "pushq $0",
    ".endif",
    "pushq $vecteur",
    "jmp {commune}",
    ".set vecteur, vecteur + 1",
    ".endr",
    ".popsection",
    commune = sym entree_commune,
    options(att_syntax)
);

unsafe extern "C" {
    static entrees_interruptions: u8;
}

#[unsafe(naked)]
unsafe extern "C" fn entree_commune() {
    naked_asm!(
        // Venue d'un programme (CS du cadre, après vecteur et code) : base de GS du noyau.
        "test byte ptr [rsp + 24], 3",
        "jz 2f",
        "swapgs",
        "2:",
        "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
        "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
        // La pile est alignée sur 16 ici (le processeur l'aligne avant de pousser son cadre).
        "mov rdi, rsp",
        "cld",
        "call {repartir}",
        "jmp {sortie}",
        repartir = sym repartir,
        sortie = sym sortie_commune,
    );
}

/// Reprend les registres d'un [`Cadre`] (au sommet de la pile) et y retourne, interruptions coupées.
#[unsafe(naked)]
unsafe extern "C" fn sortie_commune() -> ! {
    naked_asm!(
        "pop r15", "pop r14", "pop r13", "pop r12", "pop r11", "pop r10", "pop r9", "pop r8",
        "pop rbp", "pop rdi", "pop rsi", "pop rdx", "pop rcx", "pop rbx", "pop rax",
        "add rsp, 16",
        "test byte ptr [rsp + 8], 3",
        "jz 2f",
        "swapgs",
        "2:",
        "iretq",
    );
}

pub const SEGMENT_PROGRAMME_DONNEES: u64 = 0x18 | 3;
pub const SEGMENT_PROGRAMME_CODE: u64 = 0x20 | 3;

/// Entrée des appels système (`syscall` : `rcx` = retour, `r11` = drapeaux, interruptions coupées par SFMASK).
/// Passe sur la pile du noyau de la tâche et y pose un [`Cadre`] comme celui d'une interruption.
#[unsafe(naked)]
unsafe extern "C" fn entree_appel() {
    naked_asm!(
        "swapgs",
        "mov gs:[{programme}], rsp",
        "mov rsp, gs:[{noyau}]",
        "push {ss}",
        "push qword ptr gs:[{programme}]",
        "push r11",
        "push {cs}",
        "push rcx",
        "push 0",
        "push {appel}",
        "push rax", "push rbx", "push rcx", "push rdx", "push rsi", "push rdi", "push rbp",
        "push r8", "push r9", "push r10", "push r11", "push r12", "push r13", "push r14", "push r15",
        "mov rdi, rsp",
        "cld",
        "call {appel_systeme}",
        "jmp {sortie}",
        programme = const crate::coeurs::PLACE_PILE_PROGRAMME,
        noyau = const crate::coeurs::PLACE_PILE_NOYAU,
        ss = const SEGMENT_PROGRAMME_DONNEES,
        cs = const SEGMENT_PROGRAMME_CODE,
        appel = const APPEL_SYSTEME,
        appel_systeme = sym appel_systeme,
        sortie = sym sortie_commune,
    );
}

extern "sysv64" fn appel_systeme(cadre: &mut Cadre) {
    crate::processus::appel(cadre);
    crate::processus::avant_retour(cadre);
    crate::cpu::couper_interruptions();
}

/// Premier passage d'un fil en mode programme : `entree(a, b, c)` sur la pile `pile`, interruptions permises.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn entrer_programme(entree: u64, pile: u64, a: u64, b: u64, c: u64) -> ! {
    naked_asm!(
        "cli",
        "push {ss}",
        "push rsi",
        "push 0x202",
        "push {cs}",
        "push rdi",
        "push 0",
        "push 0",
        // rax, rbx, rcx, rdx (= c), rsi (= b), rdi (= a), rbp, r8 à r15
        "push 0", "push 0", "push 0", "push r8", "push rcx", "push rdx", "push 0",
        "push 0", "push 0", "push 0", "push 0", "push 0", "push 0", "push 0", "push 0",
        "jmp {sortie}",
        ss = const SEGMENT_PROGRAMME_DONNEES,
        cs = const SEGMENT_PROGRAMME_CODE,
        sortie = sym sortie_commune,
    );
}

/// Premier passage d'un fil en mode programme avec tous ses registres (`cadre`, posé sur la pile du noyau de la
/// tâche : tout ce qui est plus haut sur cette pile est abandonné). Le fil d'un `clone` de Linux.
#[unsafe(naked)]
pub unsafe extern "sysv64" fn entrer_cadre(cadre: *const Cadre) -> ! {
    naked_asm!("cli", "mov rsp, rdi", "jmp {sortie}", sortie = sym sortie_commune);
}

/// Règle `syscall` sur le cœur qui appelle.
pub fn preparer_appels() {
    use crate::cpu::{self, MSR_EFER, MSR_LSTAR, MSR_SFMASK, MSR_STAR};
    unsafe {
        cpu::ecrire_msr(MSR_EFER, cpu::lire_msr(MSR_EFER) | 1);
        // Noyau : CS 0x08, SS 0x10 ; retour (sysret) : SS 0x18, CS 0x20.
        cpu::ecrire_msr(MSR_STAR, (0x10u64 << 48) | (u64::from(SEGMENT_CODE) << 32));
        cpu::ecrire_msr(MSR_LSTAR, entree_appel as *const () as u64);
        // Coupés à l'entrée : interruptions, direction, pas à pas, contrôle d'alignement.
        cpu::ecrire_msr(MSR_SFMASK, 0x4_0700);
    }
}

pub type Gestionnaire = fn(&mut Cadre);

static GESTIONNAIRES: [AtomicUsize; 256] = [const { AtomicUsize::new(0) }; 256];

/// Enregistre le gestionnaire d'un vecteur (32 à 255).
pub fn enregistrer(vecteur: u8, g: Gestionnaire) {
    assert!(vecteur >= 32);
    GESTIONNAIRES[vecteur as usize].store(g as usize, Ordering::Release);
}

/// Vecteurs donnés aux périphériques (MSI, MSI-X, entrées des IOAPIC).
const PREMIER_PERIPHERIQUE: usize = 0x30;
const DERNIER_PERIPHERIQUE: usize = 0xDF;

/// Gestionnaires des périphériques : fonction et argument (le pilote y retrouve son appareil).
static PERIPHERIQUES: [(AtomicUsize, AtomicUsize); 256] = [const { (AtomicUsize::new(0), AtomicUsize::new(0)) }; 256];

/// Donne un vecteur libre à un périphérique : `f(arg)` sera appelée à chaque interruption, la fin d'interruption
/// étant signalée à l'APIC ensuite. `None` : plus de vecteur libre.
pub fn allouer(f: fn(usize), arg: usize) -> Option<u8> {
    static ALLOCATION: crate::verrou::Verrou<()> = crate::verrou::Verrou::new(());
    let _g = ALLOCATION.prendre();
    let v = (PREMIER_PERIPHERIQUE..=DERNIER_PERIPHERIQUE).find(|&v| PERIPHERIQUES[v].0.load(Ordering::Relaxed) == 0)?;
    PERIPHERIQUES[v].1.store(arg, Ordering::Relaxed);
    PERIPHERIQUES[v].0.store(f as usize, Ordering::Release);
    Some(v as u8)
}

extern "sysv64" fn repartir(cadre: &mut Cadre) {
    let v = (cadre.vecteur & 0xFF) as usize;
    let programme = cadre.cs & 3 == 3;
    if v < 32 {
        // NMI, double faute et erreur matérielle concernent la machine, pas le programme.
        if !programme || matches!(v, 2 | 8 | 18) {
            crate::panne::exception(cadre);
        }
        crate::processus::faute(cadre);
    } else {
        repartir_interruption(v, cadre);
    }
    if programme {
        crate::processus::avant_retour(cadre);
    }
}

fn repartir_interruption(v: usize, cadre: &mut Cadre) {
    let f = PERIPHERIQUES[v].0.load(Ordering::Acquire);
    if f != 0 {
        let f: fn(usize) = unsafe { core::mem::transmute(f) };
        f(PERIPHERIQUES[v].1.load(Ordering::Relaxed));
        crate::apic::fin();
        return;
    }
    let g = GESTIONNAIRES[v].load(Ordering::Acquire);
    if g == 0 {
        if v as u8 != VECTEUR_PARASITE {
            crate::journal!("Interruption inattendue : vecteur {:#x}\n", v);
            crate::apic::fin();
        }
        return;
    }
    let g: Gestionnaire = unsafe { core::mem::transmute(g) };
    g(cadre);
}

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

static mut IDT: [Porte; 256] =
    [Porte { adresse_bas: 0, segment: 0, ist: 0, attributs: 0, adresse_milieu: 0, adresse_haut: 0, zero: 0 }; 256];

#[repr(C, packed)]
pub struct Descripteur {
    pub limite: u16,
    pub base: u64,
}

pub const SEGMENT_CODE: u16 = 0x08;
pub const SEGMENT_DONNEES: u16 = 0x10;

/// Remplit l'IDT (une fois, sur le premier cœur).
pub fn preparer() {
    let base = &raw const entrees_interruptions as u64;
    let idt = &raw mut IDT;
    for v in 0..256usize {
        let a = base + 16 * v as u64;
        let ist = match v {
            8 => IST_DOUBLE_FAUTE,
            2 => IST_NMI,
            18 => IST_MACHINE,
            _ => 0,
        };
        unsafe {
            (*idt)[v] = Porte {
                adresse_bas: a as u16,
                segment: SEGMENT_CODE,
                ist,
                attributs: 0x8E,
                adresse_milieu: (a >> 16) as u16,
                adresse_haut: (a >> 32) as u32,
                zero: 0,
            };
        }
    }
}

/// Charge l'IDT sur le cœur qui appelle.
pub fn charger() {
    let d = Descripteur { limite: (size_of::<[Porte; 256]>() - 1) as u16, base: &raw const IDT as u64 };
    unsafe { asm!("lidt [{}]", in(reg) &d, options(nostack)) };
}

// GDT de démarrage (avant que chaque cœur ait la sienne, avec sa TSS : coeurs.rs).
static GDT_DEMARRAGE: [u64; 3] = [0, 0x00AF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF];

/// Charge une GDT et recharge les segments (code 0x08, données 0x10).
pub unsafe fn charger_gdt(base: u64, limite: u16) {
    let d = Descripteur { limite, base };
    unsafe {
        asm!(
            "lgdt [{d}]",
            "push {code}",
            "lea {t}, [rip + 2f]",
            "push {t}",
            "retfq",
            "2:",
            "mov {s:e}, {donnees}",
            "mov ds, {s:e}",
            "mov es, {s:e}",
            "mov ss, {s:e}",
            "xor {s:e}, {s:e}",
            "mov fs, {s:e}",
            "mov gs, {s:e}",
            d = in(reg) &d,
            code = const SEGMENT_CODE,
            donnees = const SEGMENT_DONNEES,
            t = out(reg) _,
            s = out(reg) _,
        );
    }
}

/// Premières tables du processeur, avant tout le reste.
pub fn init_demarrage() {
    unsafe { charger_gdt(GDT_DEMARRAGE.as_ptr() as u64, (size_of::<[u64; 3]>() - 1) as u16) };
    preparer();
    charger();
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
