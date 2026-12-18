//! Intel VT-x (VMX) : la structure de contrôle de l'invité (VMCS), son entrée (`vmlaunch`, `vmresume`) et ses
//! sorties, avec les tables de pages étendues (EPT).
//!
//! Chaque cœur qui fait tourner un invité passe en mode VMX (`vmxon`, CR4.VMXE). La VMCS ne se lit et ne
//! s'écrit que par `vmread`/`vmwrite`, sur le cœur où elle est chargée (`vmptrld`) : le processeur virtuel reste
//! donc sur un cœur ([`crate::taches::fixer`]), et la VMCS n'est préparée qu'une fois là. Contrairement à SVM,
//! une sortie ne rend à l'hôte ni ses registres de `syscall` (STAR, LSTAR, CSTAR, SFMASK), ni KernelGsBase, ni
//! CR2 : [`Vcpu::tourner`] et [`entrer`] les échangent. Les registres généraux (RAX compris) sont chargés et
//! sauvés par [`entrer`] ; RSP, RIP et RFLAGS sont dans la VMCS.
//!
//! Écrit d'après le manuel d'Intel (volume 3C), sans banc d'essai : QEMU sans KVM n'émule pas VT-x. À essayer
//! sur une vraie machine Intel.

use alloc::format;
use alloc::string::String;
use core::arch::naked_asm;
use core::sync::atomic::{AtomicU64, Ordering};

use super::{Bus, Depart, Divers, Fin};
use crate::coeurs::{self, MAX_COEURS};
use crate::cpu;
use crate::memoire;

// --- Registres spéciaux de VMX ----------------------------------------------------------------------------------

const MSR_FEATURE_CONTROL: u32 = 0x3A;
const MSR_VMX_BASIC: u32 = 0x480;
const MSR_VMX_PINBASED: u32 = 0x481;
const MSR_VMX_PROCBASED: u32 = 0x482;
const MSR_VMX_EXIT: u32 = 0x483;
const MSR_VMX_ENTRY: u32 = 0x484;
const MSR_VMX_CR0_FIXED0: u32 = 0x486;
const MSR_VMX_CR0_FIXED1: u32 = 0x487;
const MSR_VMX_CR4_FIXED0: u32 = 0x488;
const MSR_VMX_CR4_FIXED1: u32 = 0x489;
const MSR_VMX_PROCBASED2: u32 = 0x48B;
const MSR_VMX_EPT_VPID: u32 = 0x48C;
const MSR_VMX_TRUE_PINBASED: u32 = 0x48D;
const MSR_VMX_TRUE_PROCBASED: u32 = 0x48E;
const MSR_VMX_TRUE_EXIT: u32 = 0x48F;
const MSR_VMX_TRUE_ENTRY: u32 = 0x490;
const MSR_PAT: u32 = 0x277;
const MSR_SYSENTER_CS: u32 = 0x174;
const MSR_SYSENTER_ESP: u32 = 0x175;
const MSR_SYSENTER_EIP: u32 = 0x176;
const MSR_FS_BASE: u32 = 0xC000_0100;
const MSR_GS_BASE: u32 = 0xC000_0101;
/// Échangés à la main à chaque entrée et sortie : la VMCS ne les connaît pas.
const MSR_ECHANGES: [u32; 5] = [0xC000_0081, 0xC000_0082, 0xC000_0083, 0xC000_0084, 0xC000_0102];
const CR4_VMXE: u64 = 1 << 13;

// --- Champs de la VMCS ------------------------------------------------------------------------------------------

const G_ES: u64 = 0x800; // sélecteurs de l'invité : ES, CS, SS, DS, FS, GS, LDTR, TR de 2 en 2
const H_ES: u64 = 0xC00; // de l'hôte : ES, CS, SS, DS, FS, GS, TR
const MSR_BITMAP: u64 = 0x2004;
const EPT: u64 = 0x201A;
const PHYSIQUE_INVITE: u64 = 0x2400;
const LIEN_VMCS: u64 = 0x2800;
const G_DEBUGCTL: u64 = 0x2802;
const G_PAT: u64 = 0x2804;
const G_EFER: u64 = 0x2806;
const H_PAT: u64 = 0x2C00;
const H_EFER: u64 = 0x2C02;
const PIN: u64 = 0x4000;
const PROC: u64 = 0x4002;
const EXCEPTIONS: u64 = 0x4004;
const CR3_CIBLES: u64 = 0x400A;
const SORTIE: u64 = 0x400C;
const SORTIE_MSR_SAUVES: u64 = 0x400E;
const SORTIE_MSR_CHARGES: u64 = 0x4010;
const ENTREE: u64 = 0x4012;
const ENTREE_MSR_CHARGES: u64 = 0x4014;
const ENTREE_EVENEMENT: u64 = 0x4016;
const ENTREE_ERREUR: u64 = 0x4018;
const ENTREE_LONGUEUR: u64 = 0x401A;
const PROC2: u64 = 0x401E;
const ERREUR_INSTRUCTION: u64 = 0x4400;
const RAISON: u64 = 0x4402;
const SORTIE_EVENEMENT: u64 = 0x4404;
const VECTORISATION: u64 = 0x4408;
const VECTORISATION_ERREUR: u64 = 0x440A;
const LONGUEUR: u64 = 0x440C;
const G_LIMITE: u64 = 0x4800; // limites ES… TR de 2 en 2, puis GDTR 0x4810, IDTR 0x4812
const G_DROITS: u64 = 0x4814; // droits d'accès ES… TR de 2 en 2
const INTERRUPTIBILITE: u64 = 0x4824;
const ACTIVITE: u64 = 0x4826;
const G_SYSENTER_CS: u64 = 0x482A;
const H_SYSENTER_CS: u64 = 0x4C00;
const MASQUE_CR0: u64 = 0x6000;
const MASQUE_CR4: u64 = 0x6002;
const OMBRE_CR0: u64 = 0x6004;
const OMBRE_CR4: u64 = 0x6006;
const QUALIFICATION: u64 = 0x6400;
const G_CR0: u64 = 0x6800;
const G_CR3: u64 = 0x6802;
const G_CR4: u64 = 0x6804;
const G_BASE: u64 = 0x6806; // bases ES… TR de 2 en 2, puis GDTR 0x6816, IDTR 0x6818
const G_DR7: u64 = 0x681A;
const G_RSP: u64 = 0x681C;
const G_RIP: u64 = 0x681E;
const G_RFLAGS: u64 = 0x6820;
const G_DEBUG_EN_ATTENTE: u64 = 0x6822;
const G_SYSENTER_ESP: u64 = 0x6824;
const G_SYSENTER_EIP: u64 = 0x6826;
const H_CR0: u64 = 0x6C00;
const H_CR3: u64 = 0x6C02;
const H_CR4: u64 = 0x6C04;
const H_FS_BASE: u64 = 0x6C06;
const H_GS_BASE: u64 = 0x6C08;
const H_TR_BASE: u64 = 0x6C0A;
const H_GDTR_BASE: u64 = 0x6C0C;
const H_IDTR_BASE: u64 = 0x6C0E;
const H_SYSENTER_ESP: u64 = 0x6C10;
const H_SYSENTER_EIP: u64 = 0x6C12;
const H_RIP: u64 = 0x6C16;

// Segments, dans l'ordre des champs.
const ES: u64 = 0;
const CS: u64 = 1;
const SS: u64 = 2;
const DS: u64 = 3;
const FS: u64 = 4;
const GS: u64 = 5;
const LDTR: u64 = 6;
const TR: u64 = 7;

// Contrôles.
const PIN_INTERRUPTIONS: u32 = 1 << 0;
const PIN_NMI: u32 = 1 << 3;
const PROC_FENETRE: u32 = 1 << 2;
const PROC_HLT: u32 = 1 << 7;
const PROC_MWAIT: u32 = 1 << 10;
const PROC_ES: u32 = 1 << 24; // toutes les entrées-sorties sortent
const PROC_MSR_BITMAP: u32 = 1 << 28;
const PROC_MONITOR: u32 = 1 << 29;
const PROC_SECONDAIRES: u32 = 1 << 31;
const PROC2_EPT: u32 = 1 << 1;
const PROC2_RDTSCP: u32 = 1 << 3;
const PROC2_INVPCID: u32 = 1 << 12;
const SORTIE_64: u32 = 1 << 9;
const SORTIE_SAUVER_PAT: u32 = 1 << 18;
const SORTIE_CHARGER_PAT: u32 = 1 << 19;
const SORTIE_SAUVER_EFER: u32 = 1 << 20;
const SORTIE_CHARGER_EFER: u32 = 1 << 21;
const ENTREE_64: u32 = 1 << 9;
const ENTREE_PAT: u32 = 1 << 14;
const ENTREE_EFER: u32 = 1 << 15;

// Raisons de sortie.
const R_EXCEPTION: u32 = 0;
const R_INTERRUPTION: u32 = 1;
const R_TRIPLE_FAUTE: u32 = 2;
const R_FENETRE: u32 = 7;
const R_CPUID: u32 = 10;
const R_HLT: u32 = 12;
const R_INVD: u32 = 13;
const R_VMCALL: u32 = 18;
const R_CR: u32 = 28;
const R_ES: u32 = 30;
const R_RDMSR: u32 = 31;
const R_WRMSR: u32 = 32;
const R_ETAT_INVALIDE: u32 = 33;
const R_MWAIT: u32 = 36;
const R_MONITOR: u32 = 39;
const R_EPT: u32 = 48;
const R_EPT_MAUVAISE: u32 = 49;
const R_XSETBV: u32 = 55;

/// Zone VMXON de chaque cœur ; 0 : VMX pas encore allumé sur ce cœur.
static VMXON: [AtomicU64; MAX_COEURS] = [const { AtomicU64::new(0) }; MAX_COEURS];

fn msr(m: u32) -> u64 {
    unsafe { cpu::lire_msr(m) }
}

/// VT-x est là, permis par le firmware, avec les tables étendues à 4 niveaux en mémoire normale (WB).
pub fn disponible() -> bool {
    if cpu::cpuid(1)[2] & (1 << 5) == 0 {
        return false;
    }
    let fc = msr(MSR_FEATURE_CONTROL);
    // Verrouillé sans VMX hors SMX : fermé par le firmware.
    if fc & 1 != 0 && fc & (1 << 2) == 0 {
        return false;
    }
    // Contrôles secondaires et EPT possibles ; EPT à 4 niveaux, en WB.
    if (msr(MSR_VMX_PROCBASED) >> 32) as u32 & PROC_SECONDAIRES == 0 || (msr(MSR_VMX_PROCBASED2) >> 32) as u32 & PROC2_EPT == 0 {
        return false;
    }
    let cap = msr(MSR_VMX_EPT_VPID);
    cap & (1 << 6) != 0 && cap & (1 << 14) != 0
}

pub fn description() -> String {
    let basic = msr(MSR_VMX_BASIC);
    let p2 = (msr(MSR_VMX_PROCBASED2) >> 32) as u32;
    format!(
        "revision {}, tables etendues (EPT){}{}",
        basic & 0x7FFF_FFFF,
        if p2 & (1 << 7) != 0 { ", invite sans restriction" } else { "" },
        if p2 & (1 << 5) != 0 { ", VPID" } else { "" }
    )
}

/// Un contrôle : les bits voulus, plus ceux qui doivent être à 1, si le processeur permet chacun ; `None`
/// sinon. Les MSR « TRUE » disent ce qui peut vraiment être à 0 (bit 55 de VMX_BASIC).
fn controle(voulu: u32, ancien: u32, vrai: u32) -> Option<u32> {
    let m = if msr(MSR_VMX_BASIC) & (1 << 55) != 0 { msr(vrai) } else { msr(ancien) };
    let (doit, peut) = (m as u32, (m >> 32) as u32);
    (voulu & !peut == 0).then_some(voulu | doit)
}

/// Les bits que CR0 ou CR4 doivent avoir en mode VMX.
fn ajuster(v: u64, fixe0: u32, fixe1: u32) -> u64 {
    (v | msr(fixe0)) & msr(fixe1)
}

/// Allume VMX sur le cœur qui appelle (interruptions coupées) : contrôle des fonctions, CR4.VMXE, `vmxon`.
fn activer_coeur() -> Result<(), &'static str> {
    let c = coeurs::courant().index as usize;
    if VMXON[c].load(Ordering::Relaxed) != 0 {
        return Ok(());
    }
    let fc = msr(MSR_FEATURE_CONTROL);
    if fc & 1 == 0 {
        // Pas verrouillé : on permet VMX hors SMX, et on verrouille (comme le ferait le firmware).
        unsafe { cpu::ecrire_msr(MSR_FEATURE_CONTROL, fc | 1 | (1 << 2)) };
    }
    let zone = memoire::cadre().ok_or("plus de memoire (VMX)")?;
    let revision = (msr(MSR_VMX_BASIC) & 0x7FFF_FFFF) as u32;
    unsafe { memoire::ptr::<u32>(zone).write(revision) };
    unsafe {
        let cr0 = ajuster(cpu::cr0(), MSR_VMX_CR0_FIXED0, MSR_VMX_CR0_FIXED1);
        cpu::ecrire_cr0(cr0);
        cpu::ecrire_cr4(ajuster(cpu::cr4() | CR4_VMXE, MSR_VMX_CR4_FIXED0, MSR_VMX_CR4_FIXED1));
    }
    let mut echec: u8;
    unsafe {
        core::arch::asm!("vmxon [{}]", "setna {}", in(reg) &zone, out(reg_byte) echec, options(nostack));
    }
    if echec != 0 {
        return Err("vmxon refuse");
    }
    VMXON[c].store(zone, Ordering::Relaxed);
    Ok(())
}

fn lire(champ: u64) -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("vmread {}, {}", out(reg) v, in(reg) champ, options(nostack)) };
    v
}

fn ecrire(champ: u64, v: u64) {
    unsafe { core::arch::asm!("vmwrite {}, {}", in(reg) champ, in(reg) v, options(nostack)) };
}

/// Registres de l'invité que la VMCS ne garde pas (dans l'ordre de [`entrer`]).
#[repr(C)]
#[derive(Default)]
pub struct Registres {
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    pub cr2: u64,
}

impl Registres {
    /// Le registre général numéro `n` (codage des instructions : 0 RAX … 15 R15 ; 4, RSP, est dans la VMCS).
    fn general(&mut self, n: u64) -> Option<&mut u64> {
        Some(match n {
            0 => &mut self.rax,
            1 => &mut self.rcx,
            2 => &mut self.rdx,
            3 => &mut self.rbx,
            5 => &mut self.rbp,
            6 => &mut self.rsi,
            7 => &mut self.rdi,
            8 => &mut self.r8,
            9 => &mut self.r9,
            10 => &mut self.r10,
            11 => &mut self.r11,
            12 => &mut self.r12,
            13 => &mut self.r13,
            14 => &mut self.r14,
            15 => &mut self.r15,
            _ => return None,
        })
    }
}

/// Un processeur virtuel VT-x.
pub struct Vcpu {
    vmcs: u64,
    msr_bitmap: u64,
    eptp: u64,
    pub regs: Registres,
    depart: Option<Depart>,
    /// Les registres de `syscall` et KernelGsBase de l'invité (ordre de [`MSR_ECHANGES`]).
    echanges: [u64; 5],
    /// RDTSCP et INVPCID permis à l'invité (sinon cachés dans `cpuid`).
    rdtscp: bool,
    invpcid: bool,
    /// La VMCS a été chargée (`vmptrld`) sur le cœur du processeur virtuel.
    chargee: bool,
    lance: bool,
    divers: Divers,
    pub sorties: u64,
    trace: [[u64; 5]; 16],
}

// Le processeur virtuel ne change de tâche qu'avec elle.
unsafe impl Send for Vcpu {}

impl Vcpu {
    /// `racine` : la racine des tables étendues (EPT).
    pub fn nouveau(racine: u64) -> Option<Vcpu> {
        let vmcs = memoire::cadre()?;
        let msr_bitmap = memoire::cadre()?;
        unsafe { memoire::ptr::<u32>(vmcs).write((msr(MSR_VMX_BASIC) & 0x7FFF_FFFF) as u32) };
        // Tous les registres spéciaux sortent, sauf ceux que la VMCS garde et ceux qu'on échange.
        unsafe { core::ptr::write_bytes(memoire::ptr::<u8>(msr_bitmap), 0xFF, 4096) };
        let bits = memoire::ptr::<u8>(msr_bitmap);
        let libre = |m: u32, lecture: bool, ecriture: bool| {
            let (base, n) = match m {
                0..=0x1FFF => (0, m as usize),
                0xC000_0000..=0xC000_1FFF => (0x400, (m & 0x1FFF) as usize),
                _ => return,
            };
            unsafe {
                if lecture {
                    *bits.add(base + n / 8) &= !(1 << (n % 8));
                }
                if ecriture {
                    *bits.add(0x800 + base + n / 8) &= !(1 << (n % 8));
                }
            }
        };
        for m in [MSR_SYSENTER_CS, MSR_SYSENTER_ESP, MSR_SYSENTER_EIP, MSR_FS_BASE, MSR_GS_BASE].into_iter().chain(MSR_ECHANGES) {
            libre(m, true, true);
        }
        libre(0x10, true, false); // le TSC se lit sans sortir
        // EPT : 4 niveaux (3 = 4 − 1), mémoire normale (6 = WB).
        let eptp = racine | (3 << 3) | 6;
        Some(Vcpu {
            vmcs,
            msr_bitmap,
            eptp,
            regs: Registres::default(),
            depart: None,
            echanges: [0; 5],
            rdtscp: false,
            invpcid: false,
            chargee: false,
            lance: false,
            divers: Divers::default(),
            sorties: 0,
            trace: [[0; 5]; 16],
        })
    }

    /// L'état de départ (mode 64 bits) : écrit dans la VMCS une fois sur le cœur du processeur virtuel.
    pub fn etat_long(&mut self, d: &Depart) {
        self.regs = Registres { rsi: d.rsi, ..Registres::default() };
        self.depart = Some(Depart { rip: d.rip, rsp: d.rsp, rsi: d.rsi, cr3: d.cr3, gdt: d.gdt });
    }

    /// Prépare la VMCS (sur le cœur où elle servira) : contrôles, état de départ de l'invité.
    fn preparer(&mut self) -> Result<(), String> {
        let vmcs = self.vmcs;
        let mut echec: u8;
        unsafe {
            core::arch::asm!("vmclear [{0}]", "vmptrld [{0}]", "setna {1}", in(reg) &vmcs, out(reg_byte) echec, options(nostack));
        }
        if echec != 0 {
            return Err(String::from("vmptrld refuse"));
        }
        self.chargee = true;
        let pin = controle(PIN_INTERRUPTIONS | PIN_NMI, MSR_VMX_PINBASED, MSR_VMX_TRUE_PINBASED).ok_or("controles des broches")?;
        let proc = controle(PROC_HLT | PROC_MWAIT | PROC_ES | PROC_MSR_BITMAP | PROC_MONITOR | PROC_SECONDAIRES, MSR_VMX_PROCBASED, MSR_VMX_TRUE_PROCBASED)
            .ok_or("controles du processeur")?;
        let permis2 = (msr(MSR_VMX_PROCBASED2) >> 32) as u32;
        self.rdtscp = permis2 & PROC2_RDTSCP != 0;
        self.invpcid = permis2 & PROC2_INVPCID != 0;
        let proc2 = PROC2_EPT | (permis2 & (PROC2_RDTSCP | PROC2_INVPCID));
        let sortie = controle(
            SORTIE_64 | SORTIE_SAUVER_PAT | SORTIE_CHARGER_PAT | SORTIE_SAUVER_EFER | SORTIE_CHARGER_EFER,
            MSR_VMX_EXIT,
            MSR_VMX_TRUE_EXIT,
        )
        .ok_or("controles de sortie")?;
        let entree = controle(ENTREE_64 | ENTREE_PAT | ENTREE_EFER, MSR_VMX_ENTRY, MSR_VMX_TRUE_ENTRY).ok_or("controles d'entree")?;
        ecrire(PIN, u64::from(pin));
        ecrire(PROC, u64::from(proc));
        ecrire(PROC2, u64::from(proc2));
        ecrire(SORTIE, u64::from(sortie));
        ecrire(ENTREE, u64::from(entree));
        ecrire(EXCEPTIONS, 0);
        ecrire(CR3_CIBLES, 0);
        ecrire(SORTIE_MSR_SAUVES, 0);
        ecrire(SORTIE_MSR_CHARGES, 0);
        ecrire(ENTREE_MSR_CHARGES, 0);
        ecrire(MSR_BITMAP, self.msr_bitmap);
        ecrire(EPT, self.eptp);
        ecrire(LIEN_VMCS, u64::MAX);
        // CR4.VMXE appartient à l'hôte : l'invité voit son ombre (sans VMXE). Les bits de CR0 imposés par VMX
        // (PE, NE, PG) aussi : les changer fait sortir.
        let cr0_fixe = msr(MSR_VMX_CR0_FIXED0) & !(1u64 << 63);
        ecrire(MASQUE_CR0, cr0_fixe);
        ecrire(MASQUE_CR4, CR4_VMXE);
        // L'invité ; Linux entre en mode 64 bits, CS 0x10, données 0x18.
        let d = self.depart.take().ok_or("pas d'etat de depart")?;
        let cr0 = 0x8005_0033u64; // PG, AM, WP, NE, ET, MP, PE
        let cr4 = 0x20 | 0x600; // PAE, OSFXSR, OSXMMEXCPT
        ecrire(G_CR0, ajuster(cr0, MSR_VMX_CR0_FIXED0, MSR_VMX_CR0_FIXED1));
        ecrire(OMBRE_CR0, cr0);
        ecrire(G_CR4, ajuster(cr4 | CR4_VMXE, MSR_VMX_CR4_FIXED0, MSR_VMX_CR4_FIXED1));
        ecrire(OMBRE_CR4, cr4);
        ecrire(G_CR3, d.cr3);
        let segment = |s: u64, selecteur: u64, droits: u64, limite: u64, base: u64| {
            ecrire(G_ES + 2 * s, selecteur);
            ecrire(G_DROITS + 2 * s, droits);
            ecrire(G_LIMITE + 2 * s, limite);
            ecrire(G_BASE + 2 * s, base);
        };
        segment(CS, 0x10, 0xA09B, 0xFFFF_FFFF, 0);
        for s in [ES, SS, DS, FS, GS] {
            segment(s, 0x18, 0xC093, 0xFFFF_FFFF, 0);
        }
        segment(LDTR, 0, 0x1_0000, 0, 0); // inutilisable
        segment(TR, 0, 0x8B, 0x67, 0);
        ecrire(G_BASE + 16, d.gdt); // GDTR
        ecrire(G_LIMITE + 16, 0x1F);
        ecrire(G_BASE + 18, 0); // IDTR
        ecrire(G_LIMITE + 18, 0);
        ecrire(G_DR7, 0x400);
        ecrire(G_DEBUGCTL, 0);
        ecrire(G_DEBUG_EN_ATTENTE, 0);
        ecrire(G_RSP, d.rsp);
        ecrire(G_RIP, d.rip);
        ecrire(G_RFLAGS, 2);
        ecrire(G_EFER, 0x500 | (1 << 11)); // LME, LMA, NXE
        ecrire(G_PAT, 0x0007_0406_0007_0406);
        ecrire(G_SYSENTER_CS, 0);
        ecrire(G_SYSENTER_ESP, 0);
        ecrire(G_SYSENTER_EIP, 0);
        ecrire(INTERRUPTIBILITE, 0);
        ecrire(ACTIVITE, 0);
        // Ce que le TLB savait d'anciennes tables étendues à la même adresse est oublié.
        let descripteur = [self.eptp, 0u64];
        let genre = if msr(MSR_VMX_EPT_VPID) & (1 << 25) != 0 { 1u64 } else { 2 };
        unsafe { core::arch::asm!("invept {}, [{}]", in(reg) genre, in(reg) &descripteur, options(nostack)) };
        Ok(())
    }

    /// L'état de l'hôte que la sortie rétablit (le cœur, sa pile pour les interruptions, ses tables).
    fn etat_hote(&self) {
        ecrire(H_CR0, cpu::cr0());
        ecrire(H_CR3, cpu::cr3());
        ecrire(H_CR4, cpu::cr4());
        let selecteur = |s: &str| -> u64 {
            let v: u16;
            unsafe {
                match s {
                    "cs" => core::arch::asm!("mov {:x}, cs", out(reg) v, options(nomem, nostack)),
                    "ss" => core::arch::asm!("mov {:x}, ss", out(reg) v, options(nomem, nostack)),
                    "ds" => core::arch::asm!("mov {:x}, ds", out(reg) v, options(nomem, nostack)),
                    "es" => core::arch::asm!("mov {:x}, es", out(reg) v, options(nomem, nostack)),
                    "fs" => core::arch::asm!("mov {:x}, fs", out(reg) v, options(nomem, nostack)),
                    "gs" => core::arch::asm!("mov {:x}, gs", out(reg) v, options(nomem, nostack)),
                    _ => core::arch::asm!("str {:x}", out(reg) v, options(nomem, nostack)),
                }
            }
            u64::from(v & !7) // RPL et TI à 0
        };
        ecrire(H_ES, selecteur("es"));
        ecrire(H_ES + 2, selecteur("cs"));
        ecrire(H_ES + 4, selecteur("ss"));
        ecrire(H_ES + 6, selecteur("ds"));
        ecrire(H_ES + 8, selecteur("fs"));
        ecrire(H_ES + 10, selecteur("gs"));
        let tr = selecteur("tr");
        ecrire(H_ES + 12, tr);
        let mut gdtr = [0u8; 10];
        let mut idtr = [0u8; 10];
        unsafe {
            core::arch::asm!("sgdt [{}]", in(reg) gdtr.as_mut_ptr(), options(nostack));
            core::arch::asm!("sidt [{}]", in(reg) idtr.as_mut_ptr(), options(nostack));
        }
        let gdt = u64::from_le_bytes(gdtr[2..10].try_into().unwrap());
        let idt = u64::from_le_bytes(idtr[2..10].try_into().unwrap());
        // La base du TSS, dans son descripteur (16 octets) de la GDT.
        let d = unsafe { core::slice::from_raw_parts((gdt + tr) as *const u8, 16) };
        let base_tr = u64::from(d[2]) | u64::from(d[3]) << 8 | u64::from(d[4]) << 16 | u64::from(d[7]) << 24
            | u64::from(u32::from_le_bytes(d[8..12].try_into().unwrap())) << 32;
        ecrire(H_TR_BASE, base_tr);
        ecrire(H_GDTR_BASE, gdt);
        ecrire(H_IDTR_BASE, idt);
        ecrire(H_FS_BASE, msr(MSR_FS_BASE));
        ecrire(H_GS_BASE, msr(MSR_GS_BASE));
        ecrire(H_SYSENTER_CS, msr(MSR_SYSENTER_CS));
        ecrire(H_SYSENTER_ESP, msr(MSR_SYSENTER_ESP));
        ecrire(H_SYSENTER_EIP, msr(MSR_SYSENTER_EIP));
        ecrire(H_EFER, msr(cpu::MSR_EFER));
        ecrire(H_PAT, msr(MSR_PAT));
        ecrire(H_RIP, retour_invite as *const () as u64);
    }

    fn suivante(&mut self) {
        ecrire(G_RIP, lire(G_RIP) + lire(LONGUEUR));
        // Une instruction émulée met fin au blocage par STI ou MOV SS.
        ecrire(INTERRUPTIBILITE, lire(INTERRUPTIBILITE) & !3);
    }

    /// Une exception pour l'invité (`erreur` : son code, s'il en a un).
    fn exception(&mut self, vecteur: u8, erreur: Option<u32>) {
        let mut v = u64::from(vecteur) | (3 << 8) | (1 << 31);
        if let Some(e) = erreur {
            v |= 1 << 11;
            ecrire(ENTREE_ERREUR, u64::from(e));
        }
        ecrire(ENTREE_EVENEMENT, v);
    }

    pub fn tourner(&mut self, bus: &mut dyn Bus) -> Fin {
        let coeur = super::fixer_coeur();
        journal!("Caisson : processeur virtuel sur le coeur {}\n", coeur);
        cpu::couper_interruptions();
        let pret = activer_coeur().map_err(String::from).and_then(|_| self.preparer());
        cpu::permettre_interruptions();
        if let Err(e) = pret {
            return Fin::Panne(format!("VT-x : {e}"));
        }
        let fin = self.boucle(bus);
        cpu::permettre_interruptions();
        fin
    }

    /// Entrées et sorties de l'invité. Une sortie est traitée interruptions coupées : la VMCS chargée sur ce
    /// cœur pourrait sinon changer (un autre caisson fixé au même cœur).
    fn boucle(&mut self, bus: &mut dyn Bus) -> Fin {
        let mut hote = [0u64; 5];
        loop {
            cpu::permettre_interruptions();
            if bus.arret() {
                return Fin::Arret;
            }
            bus.mettre_a_jour();
            cpu::couper_interruptions();
            // Une autre VMCS a pu être chargée sur ce cœur entre-temps.
            let vmcs = self.vmcs;
            unsafe { core::arch::asm!("vmptrld [{}]", in(reg) &vmcs, options(nostack)) };
            self.donner_interruption(bus);
            self.etat_hote();
            let donne = lire(ENTREE_EVENEMENT);
            for (k, &m) in MSR_ECHANGES.iter().enumerate() {
                hote[k] = msr(m);
                unsafe { cpu::ecrire_msr(m, self.echanges[k]) };
            }
            let echec = unsafe { entrer(&mut self.regs, u64::from(self.lance)) };
            for (k, &m) in MSR_ECHANGES.iter().enumerate() {
                self.echanges[k] = msr(m);
                unsafe { cpu::ecrire_msr(m, hote[k]) };
            }
            if echec != 0 {
                return Fin::Panne(format!("VT-x : entree refusee (erreur {})", lire(ERREUR_INSTRUCTION)));
            }
            self.lance = true;
            let raison = lire(RAISON) as u32;
            // Une NMI de l'hôte, arrivée pendant l'invité : on la lui rend.
            if raison & 0xFFFF == R_EXCEPTION && (lire(SORTIE_EVENEMENT) >> 8) & 7 == 2 {
                unsafe { core::arch::asm!("int 2", options(nostack)) };
            }
            self.trace[(self.sorties % 16) as usize] = [u64::from(raison), lire(G_RIP), lire(QUALIFICATION), lire(VECTORISATION), donne];
            self.sorties += 1;
            ecrire(ENTREE_EVENEMENT, 0);
            // Un événement que la sortie a interrompu est redonné.
            let interrompu = lire(VECTORISATION);
            if interrompu & (1 << 31) != 0 {
                ecrire(ENTREE_EVENEMENT, interrompu & !(1 << 12));
                if interrompu & (1 << 11) != 0 {
                    ecrire(ENTREE_ERREUR, lire(VECTORISATION_ERREUR));
                }
                // Événements logiciels : la longueur de l'instruction.
                if matches!((interrompu >> 8) & 7, 4 | 5 | 6) {
                    ecrire(ENTREE_LONGUEUR, lire(LONGUEUR));
                }
            }
            if raison & (1 << 31) != 0 {
                self.journal_panne();
                return Fin::Panne(match raison & 0xFFFF {
                    R_ETAT_INVALIDE => format!("VT-x : etat de l'invite refuse (qualification {:#x})", lire(QUALIFICATION)),
                    r => format!("VT-x : entree manquee (raison {r})"),
                });
            }
            match raison & 0xFFFF {
                R_INTERRUPTION | R_EXCEPTION => {}
                R_FENETRE => {
                    ecrire(PROC, lire(PROC) & !u64::from(PROC_FENETRE));
                }
                R_TRIPLE_FAUTE => {
                    self.journal_panne();
                    return Fin::Panne(format!("triple faute, rip {:#x}", lire(G_RIP)));
                }
                R_CPUID => {
                    let mut r = super::cpuid(self.regs.rax as u32, self.regs.rcx as u32);
                    if self.regs.rax as u32 == 7 && !self.invpcid {
                        r[1] &= !(1 << 10);
                    }
                    if self.regs.rax as u32 == 0x8000_0001 && !self.rdtscp {
                        r[3] &= !(1 << 27);
                    }
                    self.regs.rax = u64::from(r[0]);
                    self.regs.rbx = u64::from(r[1]);
                    self.regs.rcx = u64::from(r[2]);
                    self.regs.rdx = u64::from(r[3]);
                    self.suivante();
                }
                R_ES => {
                    let q = lire(QUALIFICATION);
                    let taille = (q & 7) as u8 + 1;
                    let port = (q >> 16) as u16;
                    if q & (1 << 4) != 0 {
                        return Fin::Panne(format!("entree-sortie en chaine sur le port {port:#x}, rip {:#x}", lire(G_RIP)));
                    }
                    if q & (1 << 3) != 0 {
                        let v = u64::from(bus.entree(port, taille));
                        let rax = self.regs.rax;
                        self.regs.rax = match taille {
                            1 => (rax & !0xFF) | (v & 0xFF),
                            2 => (rax & !0xFFFF) | (v & 0xFFFF),
                            _ => v & 0xFFFF_FFFF,
                        };
                    } else {
                        bus.sortie(port, taille, self.regs.rax as u32);
                    }
                    self.suivante();
                }
                R_RDMSR => {
                    let m = self.regs.rcx as u32;
                    let v = match m {
                        0xC000_0080 => Some(lire(G_EFER)),
                        MSR_PAT => Some(lire(G_PAT)),
                        _ => super::msr_lire(m, &mut self.divers),
                    };
                    match v {
                        Some(v) => {
                            self.regs.rax = v & 0xFFFF_FFFF;
                            self.regs.rdx = v >> 32;
                            self.suivante();
                        }
                        None => self.exception(13, Some(0)),
                    }
                }
                R_WRMSR => {
                    let m = self.regs.rcx as u32;
                    let v = (self.regs.rax & 0xFFFF_FFFF) | (self.regs.rdx << 32);
                    let bon = match m {
                        0xC000_0080 => {
                            // LMA suit le mode de l'invité (contrôle d'entrée « IA-32e »).
                            let lma = lire(G_EFER) & (1 << 10);
                            ecrire(G_EFER, (v & !(1 << 10)) | lma);
                            true
                        }
                        MSR_PAT => {
                            ecrire(G_PAT, v);
                            true
                        }
                        _ => super::msr_ecrire(m, v, &mut self.divers),
                    };
                    if bon {
                        self.suivante();
                    } else {
                        self.exception(13, Some(0));
                    }
                }
                R_HLT => {
                    self.suivante();
                    if lire(G_RFLAGS) & (1 << 9) == 0 {
                        return Fin::Arret;
                    }
                    if !bus.en_attente() {
                        cpu::permettre_interruptions();
                        bus.attendre(10_000_000);
                    }
                }
                R_CR => {
                    if let Err(p) = self.registre_controle() {
                        self.journal_panne();
                        return Fin::Panne(p);
                    }
                }
                R_INVD | R_MWAIT | R_MONITOR => self.suivante(),
                R_XSETBV => self.exception(13, Some(0)),
                R_VMCALL | 19..=27 | 50 | 53 => self.exception(6, None), // instructions de virtualisation : #UD
                R_EPT => {
                    return Fin::Panne(format!(
                        "acces hors de la memoire de l'invite : {:#x} (qualification {:#x}), rip {:#x}",
                        lire(PHYSIQUE_INVITE),
                        lire(QUALIFICATION),
                        lire(G_RIP)
                    ));
                }
                R_EPT_MAUVAISE => return Fin::Panne(format!("tables etendues mal formees ({:#x})", lire(PHYSIQUE_INVITE))),
                r => {
                    self.journal_panne();
                    return Fin::Panne(format!("sortie {r} non prise en charge, rip {:#x}, qualification {:#x}", lire(G_RIP), lire(QUALIFICATION)));
                }
            }
        }
    }

    /// `mov` vers CR0 ou CR4 qui touche un bit gardé par l'hôte ; `mov` vers ou depuis CR3 et CR8, sur les
    /// processeurs qui ne permettent pas de laisser passer ces accès (contrôles forcés à 1).
    fn registre_controle(&mut self) -> Result<(), String> {
        let q = lire(QUALIFICATION);
        let (cr, acces, reg) = (q & 15, (q >> 4) & 3, (q >> 8) & 15);
        if acces == 1 {
            // Lecture : CR3 (dans la VMCS) ou CR8 (priorité des tâches : toujours 0, pas d'APIC local).
            let v = match cr {
                3 => lire(G_CR3),
                8 => 0,
                _ => return Err(format!("lecture de CR{cr} non prise en charge")),
            };
            match reg {
                4 => ecrire(G_RSP, v),
                r => *self.regs.general(r).ok_or("registre inconnu")? = v,
            }
            self.suivante();
            return Ok(());
        }
        if acces != 0 {
            return Err(format!("acces {acces} a CR{cr} non pris en charge"));
        }
        let v = match reg {
            4 => lire(G_RSP),
            r => *self.regs.general(r).ok_or("registre inconnu")?,
        };
        match cr {
            // Sans VPID, chaque entrée vide déjà le TLB de l'invité ; le bit 63 (« sans vidage ») n'est pas
            // une adresse.
            3 => ecrire(G_CR3, v & !(1u64 << 63)),
            8 => {}
            4 => {
                if v & CR4_VMXE != 0 {
                    self.exception(13, Some(0));
                    return Ok(());
                }
                ecrire(G_CR4, ajuster(v | CR4_VMXE, MSR_VMX_CR4_FIXED0, MSR_VMX_CR4_FIXED1));
                ecrire(OMBRE_CR4, v);
            }
            0 => {
                let fixe = lire(MASQUE_CR0);
                if v & fixe != fixe {
                    return Err(format!("l'invite quitte le mode protege pagine (CR0 {v:#x})"));
                }
                ecrire(G_CR0, ajuster(v, MSR_VMX_CR0_FIXED0, MSR_VMX_CR0_FIXED1));
                ecrire(OMBRE_CR0, v);
            }
            _ => return Err(format!("ecriture de CR{cr} non prise en charge")),
        }
        self.suivante();
        Ok(())
    }

    /// Une interruption de ses périphériques pour l'invité : tout de suite s'il peut la recevoir, sinon à la
    /// sortie « fenêtre d'interruption ».
    fn donner_interruption(&mut self, bus: &mut dyn Bus) {
        if lire(ENTREE_EVENEMENT) & (1 << 31) != 0 || !bus.en_attente() {
            return;
        }
        let peut = lire(G_RFLAGS) & (1 << 9) != 0 && lire(INTERRUPTIBILITE) & 3 == 0;
        if peut {
            if let Some(v) = bus.interruption() {
                ecrire(ENTREE_EVENEMENT, u64::from(v) | (1 << 31));
            }
        } else {
            ecrire(PROC, lire(PROC) | u64::from(PROC_FENETRE));
        }
    }

    pub fn cr3(&self) -> u64 {
        lire(G_CR3)
    }

    pub fn rip_rsp(&self) -> (u64, u64) {
        (lire(G_RIP), lire(G_RSP))
    }

    fn journal_panne(&self) {
        journal!(
            "Caisson : panne : rip {:#x} rsp {:#x} rflags {:#x} cr0 {:#x} cr2 {:#x} cr3 {:#x} cr4 {:#x} efer {:#x}\n",
            lire(G_RIP),
            lire(G_RSP),
            lire(G_RFLAGS),
            lire(G_CR0),
            self.regs.cr2,
            lire(G_CR3),
            lire(G_CR4),
            lire(G_EFER)
        );
        for k in 0..16 {
            let n = self.sorties.wrapping_sub(16 - k);
            if n >= self.sorties {
                continue;
            }
            let t = self.trace[(n % 16) as usize];
            journal!("Caisson : sortie {} : raison {} rip {:#x} qualification {:#x} interrompu {:#x} donne {:#x}\n", n, t[0], t[1], t[2], t[3], t[4]);
        }
    }
}

impl Drop for Vcpu {
    fn drop(&mut self) {
        // Sur le cœur du processeur virtuel (la tâche y est fixée) : la VMCS n'est plus chargée nulle part.
        let vmcs = self.vmcs;
        if self.chargee {
            unsafe { core::arch::asm!("vmclear [{}]", in(reg) &vmcs, options(nostack)) };
        }
        memoire::liberer_cadre(self.vmcs);
        memoire::liberer_cadre(self.msr_bitmap);
    }
}

/// Entre dans l'invité (`vmlaunch` la première fois, puis `vmresume`) : registres généraux et CR2 de l'invité,
/// RSP de l'hôte écrit dans la VMCS. À la sortie, le processeur revient à [`retour_invite`] (RIP de l'hôte),
/// avec la pile d'ici : on y sauve les registres de l'invité. Rend 0, ou 1 si l'entrée a échoué. Appelé
/// interruptions coupées ; la sortie les laisse coupées (RFLAGS de l'hôte = 2).
#[unsafe(naked)]
unsafe extern "sysv64" fn entrer(regs: *mut Registres, lance: u64) -> u64 {
    naked_asm!(
        "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15",
        "push rdi",
        "mov rax, 0x6C14", // RSP de l'hôte
        "vmwrite rax, rsp",
        "mov rax, [rdi + 120]",
        "mov cr2, rax",
        "mov rax, [rdi]",
        "mov rbx, [rdi + 8]",
        "mov rcx, [rdi + 16]",
        "mov rdx, [rdi + 24]",
        "mov rbp, [rdi + 48]",
        "mov r8, [rdi + 56]",
        "mov r9, [rdi + 64]",
        "mov r10, [rdi + 72]",
        "mov r11, [rdi + 80]",
        "mov r12, [rdi + 88]",
        "mov r13, [rdi + 96]",
        "mov r14, [rdi + 104]",
        "mov r15, [rdi + 112]",
        "test rsi, rsi",
        "mov rsi, [rdi + 32]",
        "mov rdi, [rdi + 40]",
        "jnz 2f",
        "vmlaunch",
        "jmp 3f",
        "2:",
        "vmresume",
        "3:",
        // Échec de l'entrée : rien n'a changé dans l'invité.
        "pop rdi",
        "mov rax, 1",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp",
        "ret",
        ".global retour_invite",
        "retour_invite:",
        "push rax",
        "mov rax, [rsp + 8]",
        "mov [rax + 8], rbx",
        "mov [rax + 16], rcx",
        "mov [rax + 24], rdx",
        "mov [rax + 32], rsi",
        "mov [rax + 40], rdi",
        "mov [rax + 48], rbp",
        "mov [rax + 56], r8",
        "mov [rax + 64], r9",
        "mov [rax + 72], r10",
        "mov [rax + 80], r11",
        "mov [rax + 88], r12",
        "mov [rax + 96], r13",
        "mov [rax + 104], r14",
        "mov [rax + 112], r15",
        "mov rbx, cr2",
        "mov [rax + 120], rbx",
        "pop rbx",
        "mov [rax], rbx",
        "pop rdi",
        "xor eax, eax",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp",
        "ret",
    );
}

unsafe extern "C" {
    /// L'adresse où une sortie de l'invité revient (étiquette dans [`entrer`]).
    fn retour_invite();
}
