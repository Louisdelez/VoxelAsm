//! Les cœurs du processeur : données propres à chacun (adressées par le registre GS), GDT et TSS de chacun, et
//! démarrage des autres cœurs (INIT, puis deux SIPI vers une page de démarrage placée sous 1 Mio).
//!
//! Un cœur réveillé commence en mode réel 16 bits au début de la page de démarrage ; le code de cette page
//! (écrit en assembleur ci-dessous) passe en mode protégé, puis active les tables des pages du noyau et le mode
//! long, et saute à [`entree_coeur`] avec sa pile.

extern crate alloc;

use alloc::boxed::Box;
use core::arch::{asm, global_asm};
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use crate::interruptions::{self, IST_DOUBLE_FAUTE, IST_MACHINE, IST_NMI};
use crate::taches::Tache;
use crate::{acpi, apic, cpu, horloge, memoire, taches};

pub const MAX_COEURS: usize = 64;
const PAGES_PILE: u64 = 16; // 64 Kio
const PAGES_PILE_SECOURS: u64 = 4;

#[repr(C, packed)]
#[derive(Default)]
struct Tss {
    _r0: u32,
    rsp: [u64; 3],
    _r1: u64,
    ist: [u64; 7],
    _r2: u64,
    _r3: u16,
    iomap: u16,
}

/// Données propres à un cœur ; `GS:0` pointe dessus. `pile_noyau` et `pile_programme` (à des places fixes, lues
/// par l'entrée des appels système) : haut de la pile du noyau de la tâche en cours, et pile du programme le
/// temps de passer sur celle-ci.
#[repr(C)]
pub struct Coeur {
    soi: *const Coeur,
    pub pile_noyau: AtomicU64,
    pub pile_programme: AtomicU64,
    pub index: u32,
    pub apic: u32,
    /// Tâche en cours, tâche d'attente de ce cœur, tâche quittée au dernier changement (à remettre en file).
    pub tache: AtomicPtr<Tache>,
    pub attente: AtomicPtr<Tache>,
    pub quittee: AtomicPtr<Tache>,
    pub tics: AtomicU64,
    pub changements: AtomicU64,
    pub tranche: AtomicU32,
    /// Temps (ns) : depuis quand la tâche en cours est comptée, calcul des programmes, du noyau et du monde, repos.
    pub compte: AtomicU64,
    pub temps_programmes: AtomicU64,
    pub temps_systeme: AtomicU64,
    pub repos: AtomicU64,
    tss: core::cell::UnsafeCell<Tss>,
    gdt: [u64; 7],
}

unsafe impl Sync for Coeur {}

/// Places de `pile_noyau` et `pile_programme` (pour l'assembleur).
pub const PLACE_PILE_NOYAU: usize = core::mem::offset_of!(Coeur, pile_noyau);
pub const PLACE_TACHE: usize = core::mem::offset_of!(Coeur, tache);
pub const PLACE_PILE_PROGRAMME: usize = core::mem::offset_of!(Coeur, pile_programme);

/// GDT de chaque cœur : code et données du noyau, données et code des programmes (dans cet ordre, imposé par
/// `syscall`/`sysret`), puis la TSS (deux entrées).
pub const SELECTEUR_TSS: u16 = 0x28;
const GDT: [u64; 7] = [0, 0x00AF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF, 0x00CF_F200_0000_FFFF, 0x00AF_FA00_0000_FFFF, 0, 0];

impl Coeur {
    /// Pile du noyau de la tâche qui prend le cœur : interruptions venues d'un programme (TSS) et appels
    /// système.
    pub fn regler_pile_noyau(&self, haut: u64) {
        self.pile_noyau.store(haut, Ordering::Relaxed);
        unsafe { (&raw mut (*self.tss.get()).rsp).cast::<u64>().write_unaligned(haut) };
    }
}

static COEURS: [AtomicPtr<Coeur>; MAX_COEURS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; MAX_COEURS];
static NB: AtomicU32 = AtomicU32::new(0);

pub fn nombre() -> usize {
    NB.load(Ordering::Acquire) as usize
}

pub fn coeur(i: usize) -> Option<&'static Coeur> {
    unsafe { COEURS.get(i)?.load(Ordering::Acquire).as_ref() }
}

/// Le cœur qui appelle.
pub fn courant() -> &'static Coeur {
    let p: *const Coeur;
    unsafe { asm!("mov {}, gs:[0]", out(reg) p, options(nostack, readonly, preserves_flags)) };
    unsafe { &*p }
}

/// La tâche qui tourne sur ce cœur, lue en une instruction (rien ne peut la déplacer pendant la lecture).
pub fn tache_courante() -> *mut Tache {
    let t: *mut Tache;
    unsafe { asm!("mov {}, gs:[{}]", out(reg) t, const PLACE_TACHE, options(nostack, readonly, preserves_flags)) };
    t
}

/// Vrai une fois que le cœur qui appelle a ses données (GS) : avant, `courant()` n'a pas de sens.
pub fn pret() -> bool {
    unsafe { cpu::lire_msr(cpu::MSR_GS_BASE) != 0 }
}

/// Crée les données du cœur `index`, avec ses piles de secours, et les rend.
fn creer(index: u32, apic: u32) -> &'static mut Coeur {
    let mut c = Box::new(Coeur {
        soi: core::ptr::null(),
        pile_noyau: AtomicU64::new(0),
        pile_programme: AtomicU64::new(0),
        index,
        apic,
        tache: AtomicPtr::new(core::ptr::null_mut()),
        attente: AtomicPtr::new(core::ptr::null_mut()),
        quittee: AtomicPtr::new(core::ptr::null_mut()),
        tics: AtomicU64::new(0),
        changements: AtomicU64::new(0),
        tranche: AtomicU32::new(0),
        compte: AtomicU64::new(0),
        temps_programmes: AtomicU64::new(0),
        temps_systeme: AtomicU64::new(0),
        repos: AtomicU64::new(0),
        tss: core::cell::UnsafeCell::new(Tss::default()),
        gdt: GDT,
    });
    let mut ist = [0u64; 7];
    for n in [IST_DOUBLE_FAUTE, IST_NMI, IST_MACHINE] {
        ist[n as usize - 1] = memoire::nouvelle_pile(PAGES_PILE_SECOURS).expect("piles de secours").1;
    }
    c.tss.get_mut().ist = ist;
    c.tss.get_mut().iomap = size_of::<Tss>() as u16;
    let c = Box::leak(c);
    c.soi = c as *const Coeur;
    let tss = c.tss.get() as u64;
    let limite = (size_of::<Tss>() - 1) as u64;
    c.gdt[5] = (limite & 0xFFFF) | ((tss & 0xFF_FFFF) << 16) | (0x89 << 40) | (((limite >> 16) & 0xF) << 48) | (((tss >> 24) & 0xFF) << 56);
    c.gdt[6] = tss >> 32;
    COEURS[index as usize].store(c, Ordering::Release);
    c
}

/// Charge les tables du cœur qui appelle (GDT avec TSS, IDT) et pointe GS sur ses données.
fn installer(c: &'static Coeur) {
    unsafe {
        interruptions::charger_gdt(c.gdt.as_ptr() as u64, (size_of::<[u64; 7]>() - 1) as u16);
        asm!("ltr {:x}", in(reg) SELECTEUR_TSS, options(nostack));
        cpu::ecrire_msr(cpu::MSR_GS_BASE, c as *const Coeur as u64);
        cpu::ecrire_msr(cpu::MSR_GS_NOYAU, 0);
    }
    interruptions::charger();
    interruptions::preparer_appels();
}

/// Le premier cœur : ses données, sa tâche d'attente (le fil de démarrage), son APIC.
pub fn init_premier() {
    apic::preparer();
    apic::allumer_coeur();
    let c = creer(0, apic::id());
    installer(c);
    taches::adopter(c, "démarrage", false);
    NB.store(1, Ordering::Release);
}

// ---------------------------------------------------------------------------------------------------------------
// Page de démarrage des autres cœurs

global_asm!(
    ".pushsection .rodata.demarrage_coeurs, \"a\"",
    ".balign 16",
    ".global depart_debut",
    "depart_debut:",
    ".code16",
    "cli",
    "cld",
    "movw %cs, %ax",
    "movw %ax, %ds",
    "xorl %ebx, %ebx",
    "movw %ax, %bx",
    "shll $4, %ebx",
    "lgdtl depart_gdtr - depart_debut",
    "movl %cr0, %eax",
    "orl $1, %eax",
    "movl %eax, %cr0",
    // jmp far 0x08:depart_32 (adresse posée par le noyau)
    ".byte 0x66, 0xEA",
    ".global depart_saut32",
    "depart_saut32:",
    ".long 0",
    ".word 0x08",
    ".code32",
    ".global depart_32",
    "depart_32:",
    "movw $0x10, %ax",
    "movw %ax, %ds",
    "movw %ax, %es",
    "movw %ax, %ss",
    "movl $0x6A0, %eax", // PAE, PGE, OSFXSR, OSXMMEXCPT
    "movl %eax, %cr4",
    "movl (depart_cr3 - depart_debut)(%ebx), %eax",
    "movl %eax, %cr3",
    "movl $0xC0000080, %ecx",
    "rdmsr",
    "orl $0x900, %eax", // mode long, pages non exécutables
    "wrmsr",
    "movl $0x80010033, %eax", // pagination, WP, NE, ET, MP, mode protégé
    "movl %eax, %cr0",
    ".byte 0xEA",
    ".global depart_saut64",
    "depart_saut64:",
    ".long 0",
    ".word 0x18",
    ".code64",
    ".global depart_64",
    "depart_64:",
    "movl %ebx, %ebx", // haut des registres indéfini après le changement de mode
    "movq (depart_pile - depart_debut)(%rbx), %rsp",
    "movl (depart_index - depart_debut)(%rbx), %edi",
    "jmpq *(depart_entree - depart_debut)(%rbx)",
    ".balign 8",
    ".global depart_gdt",
    "depart_gdt:",
    ".quad 0, 0x00CF9A000000FFFF, 0x00CF92000000FFFF, 0x00AF9A000000FFFF",
    "depart_gdtr:",
    ".word 31",
    ".global depart_gdtr_base",
    "depart_gdtr_base:",
    ".long 0",
    ".balign 8",
    ".global depart_cr3",
    "depart_cr3: .long 0",
    ".global depart_index",
    "depart_index: .long 0",
    ".global depart_pile",
    "depart_pile: .quad 0",
    ".global depart_entree",
    "depart_entree: .quad 0",
    ".global depart_fin",
    "depart_fin:",
    ".popsection",
    options(att_syntax)
);

unsafe extern "C" {
    static depart_debut: u8;
    static depart_saut32: u8;
    static depart_32: u8;
    static depart_saut64: u8;
    static depart_64: u8;
    static depart_gdt: u8;
    static depart_gdtr_base: u8;
    static depart_cr3: u8;
    static depart_index: u8;
    static depart_pile: u8;
    static depart_entree: u8;
    static depart_fin: u8;
}

fn decalage(s: *const u8) -> u64 {
    s as u64 - &raw const depart_debut as u64
}

static ARRIVE: AtomicBool = AtomicBool::new(false);

/// Démarre les autres cœurs listés par l'ACPI, un par un ; rend le nombre de cœurs en marche.
pub fn demarrer_autres(a: &acpi::Acpi) -> usize {
    let soi = apic::id();
    let autres: alloc::vec::Vec<u32> = a.cpus.iter().filter(|c| c.actif && c.apic != soi).map(|c| c.apic).collect();
    if autres.is_empty() {
        return 1;
    }
    let Some(page) = memoire::page_basse() else {
        crate::journal!("Cœurs : pas de page libre sous 1 Mio, un seul cœur\n");
        return 1;
    };
    memoire::projeter(page, page, memoire::PAGE, memoire::ECRITURE);
    let taille = decalage(&raw const depart_fin) as usize;
    let p = memoire::ptr::<u8>(page);
    unsafe {
        core::ptr::copy_nonoverlapping(&raw const depart_debut, p, taille);
        let poser32 = |s: *const u8, v: u32| (p.add(decalage(s) as usize) as *mut u32).write_unaligned(v);
        let poser64 = |s: *const u8, v: u64| (p.add(decalage(s) as usize) as *mut u64).write_unaligned(v);
        poser32(&raw const depart_saut32, (page + decalage(&raw const depart_32)) as u32);
        poser32(&raw const depart_saut64, (page + decalage(&raw const depart_64)) as u32);
        poser32(&raw const depart_gdtr_base, (page + decalage(&raw const depart_gdt)) as u32);
        poser32(&raw const depart_cr3, memoire::tables() as u32);
        poser64(&raw const depart_entree, (entree_coeur as extern "sysv64" fn(u32) -> !) as usize as u64);
        let mut n = 1u32;
        for apic_id in autres {
            if n as usize >= MAX_COEURS {
                break;
            }
            let c = creer(n, apic_id);
            let (_, haut) = memoire::nouvelle_pile(PAGES_PILE).expect("pile d'un cœur");
            poser32(&raw const depart_index, n);
            poser64(&raw const depart_pile, haut - 8);
            ARRIVE.store(false, Ordering::SeqCst);
            apic::envoyer(apic_id, apic::IPI_INIT);
            horloge::attendre_us(10_000);
            for _ in 0..2 {
                apic::envoyer(apic_id, apic::IPI_DEMARRAGE | (page >> 12) as u32);
                let debut = horloge::ns();
                while !ARRIVE.load(Ordering::SeqCst) && horloge::ns() - debut < 200_000 {
                    core::hint::spin_loop();
                }
                if ARRIVE.load(Ordering::SeqCst) {
                    break;
                }
            }
            // Laisse jusqu'à 200 ms de plus à un cœur lent.
            let debut = horloge::ns();
            while !ARRIVE.load(Ordering::SeqCst) && horloge::ns() - debut < 200_000_000 {
                core::hint::spin_loop();
            }
            if !ARRIVE.load(Ordering::SeqCst) {
                crate::journal!("Cœurs : le cœur APIC {} ne répond pas, arrêt du démarrage des cœurs\n", apic_id);
                COEURS[n as usize].store(core::ptr::null_mut(), Ordering::Release);
                let _ = c;
                break;
            }
            n += 1;
            NB.store(n, Ordering::Release);
        }
        n as usize
    }
}

/// Premier code Rust d'un cœur démarré (pile neuve, tables du noyau, interruptions coupées).
extern "sysv64" fn entree_coeur(index: u32) -> ! {
    unsafe { cpu::regler_coeur() };
    let c = coeur(index as usize).expect("cœur inconnu");
    installer(c);
    apic::allumer_coeur();
    taches::adopter(c, "attente", true);
    apic::demarrer_minuterie(taches::FREQUENCE);
    ARRIVE.store(true, Ordering::SeqCst);
    taches::attendre()
}
