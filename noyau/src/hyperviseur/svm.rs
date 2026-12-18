//! AMD-V (SVM) : le bloc de contrôle de l'invité (VMCB), son entrée (`vmrun`) et ses sorties.
//!
//! Le VMCB est une page : la zone de contrôle (interceptions, tables imbriquées, interruption à donner, raison
//! de la sortie) puis, en 0x400, l'état du processeur de l'invité. Les registres généraux autres que RAX et RSP
//! ne sont pas dans le VMCB : [`entrer`] les charge et les sauve. Une partie de l'état caché (FS, GS, TR, LDTR,
//! `syscall`, KernelGsBase) passe par `vmsave`/`vmload`, pour l'hôte comme pour l'invité.

use alloc::format;
use core::arch::naked_asm;
use core::sync::atomic::{AtomicU64, Ordering};

use super::{Bus, Depart, Divers, Fin};
use crate::coeurs::{self, MAX_COEURS};
use crate::cpu;
use crate::memoire;

const MSR_VM_CR: u32 = 0xC001_0114;
const MSR_HSAVE: u32 = 0xC001_0117;
const EFER_SVME: u64 = 1 << 12;

// Zone de contrôle.
const INTERCEPTIONS_3: usize = 0x00C;
const INTERCEPTIONS_4: usize = 0x010;
const IOPM: usize = 0x040;
const MSRPM: usize = 0x048;
const ASID: usize = 0x058;
const TLB: usize = 0x05C;
const V_INTR: usize = 0x060;
const OMBRE: usize = 0x068;
const CODE: usize = 0x070;
const INFO1: usize = 0x078;
const INFO2: usize = 0x080;
const INFO_INT: usize = 0x088;
const NP: usize = 0x090;
const EVENEMENT: usize = 0x0A8;
const N_CR3: usize = 0x0B0;
const PROPRE: usize = 0x0C0;
const NRIP: usize = 0x0C8;

// État de l'invité.
const ES: usize = 0x400;
const CS: usize = 0x410;
const SS: usize = 0x420;
const DS: usize = 0x430;
const FS: usize = 0x440;
const GS: usize = 0x450;
const GDTR: usize = 0x460;
const LDTR: usize = 0x470;
const IDTR: usize = 0x480;
const TR: usize = 0x490;
const CPL: usize = 0x4CB;
const EFER: usize = 0x4D0;
const CR4: usize = 0x548;
const CR3: usize = 0x550;
const CR0: usize = 0x558;
const DR7: usize = 0x560;
const DR6: usize = 0x568;
const RFLAGS: usize = 0x570;
const RIP: usize = 0x578;
const RSP: usize = 0x5D8;
const RAX: usize = 0x5F8;
const G_PAT: usize = 0x668;
const CR2: usize = 0x640;

// Raisons de sortie.
const S_EXCEPTION: u64 = 0x40;
const S_INTR: u64 = 0x60;
const S_VINTR: u64 = 0x64;
const S_CPUID: u64 = 0x72;
const S_HLT: u64 = 0x78;
const S_IOIO: u64 = 0x7B;
const S_MSR: u64 = 0x7C;
const S_SHUTDOWN: u64 = 0x7F;
const S_VMMCALL: u64 = 0x81;
const S_XSETBV: u64 = 0x8D;
const S_NPF: u64 = 0x400;

/// Zone de sauvegarde de l'hôte de chaque cœur (MSR VM_HSAVE_PA) ; 0 : SVM pas encore allumé sur ce cœur.
static HSAVE: [AtomicU64; MAX_COEURS] = [const { AtomicU64::new(0) }; MAX_COEURS];

pub fn disponible() -> bool {
    let Some(r) = cpu::cpuid_etendu(0x8000_0001) else { return false };
    if r[2] & (1 << 2) == 0 || cpu::cpuid_etendu(0x8000_000A).is_none_or(|f| f[3] & 1 == 0) {
        return false; // sans SVM, ou sans tables imbriquées
    }
    // SVMDIS : fermé par le firmware.
    unsafe { cpu::lire_msr(MSR_VM_CR) & (1 << 4) == 0 }
}

pub fn description() -> alloc::string::String {
    let f = cpu::cpuid(0x8000_000A);
    format!(
        "revision {}, {} ASID, tables imbriquees{}",
        f[0] & 0xFF,
        f[1],
        if f[3] & (1 << 3) != 0 { ", instruction suivante sauvee" } else { "" }
    )
}

/// Allume SVM sur le cœur qui appelle (interruptions coupées).
fn activer_coeur() -> u64 {
    let c = coeurs::courant().index as usize;
    let h = HSAVE[c].load(Ordering::Relaxed);
    if h != 0 {
        return h;
    }
    let h = memoire::cadre().expect("plus de memoire (SVM)");
    unsafe {
        cpu::ecrire_msr(cpu::MSR_EFER, cpu::lire_msr(cpu::MSR_EFER) | EFER_SVME);
        cpu::ecrire_msr(MSR_HSAVE, h);
    }
    HSAVE[c].store(h, Ordering::Relaxed);
    h
}

/// Registres généraux de l'invité que `vmrun` ne sauve pas (dans l'ordre de [`entrer`]).
#[repr(C)]
#[derive(Default)]
pub struct Registres {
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
}

pub struct Vcpu {
    vmcb: u64,
    /// État caché de l'hôte (`vmsave`/`vmload`), propre à ce processeur virtuel.
    hote: u64,
    iopm: u64,
    msrpm: u64,
    pub regs: Registres,
    dernier_coeur: u32,
    nrip: bool,
    divers: Divers,
    pub sorties: u64,
    /// Les dernières sorties (code, rip, info 1, info 2, événement interrompu, événement donné), pour le
    /// diagnostic d'une panne.
    trace: [[u64; 6]; 16],
}

// Le processeur virtuel ne change de tâche qu'avec elle.
unsafe impl Send for Vcpu {}

impl Drop for Vcpu {
    fn drop(&mut self) {
        memoire::liberer_cadre(self.vmcb);
        memoire::liberer_cadre(self.hote);
        for i in 0..3 {
            memoire::liberer_cadre(self.iopm + i * memoire::PAGE);
        }
        for i in 0..2 {
            memoire::liberer_cadre(self.msrpm + i * memoire::PAGE);
        }
    }
}

/// Les registres spéciaux laissés à l'invité (ils sont dans le VMCB, chargés et sauvés par `vmload`/`vmsave`).
const MSR_LIBRES: [u32; 10] =
    [0x174, 0x175, 0x176, 0xC000_0081, 0xC000_0082, 0xC000_0083, 0xC000_0084, 0xC000_0100, 0xC000_0101, 0xC000_0102];

impl Vcpu {
    pub fn nouveau(n_cr3: u64) -> Option<Vcpu> {
        let vmcb = memoire::cadre()?;
        let hote = memoire::cadre()?;
        let iopm = memoire::cadres_contigus(3, u64::MAX)?;
        let msrpm = memoire::cadres_contigus(2, u64::MAX)?;
        // Toutes les entrées-sorties et tous les registres spéciaux sortent, sauf ceux du VMCB.
        unsafe {
            core::ptr::write_bytes(memoire::ptr::<u8>(iopm), 0xFF, 3 * 4096);
            core::ptr::write_bytes(memoire::ptr::<u8>(msrpm), 0xFF, 2 * 4096);
        }
        let bits = memoire::ptr::<u8>(msrpm);
        let libre = |msr: u32, lecture: bool, ecriture: bool| {
            let base = match msr {
                0..=0x1FFF => 0,
                0xC000_0000..=0xC000_1FFF => 0x800,
                _ => 0x1000,
            };
            let n = (msr & 0x1FFF) as usize * 2;
            let octet = unsafe { bits.add(base + n / 8) };
            unsafe {
                if lecture {
                    *octet &= !(1 << (n % 8));
                }
                if ecriture {
                    *octet &= !(2 << (n % 8));
                }
            }
        };
        for m in MSR_LIBRES {
            libre(m, true, true);
        }
        libre(0x10, true, false); // le TSC se lit sans sortir

        let mut v = Vcpu { vmcb, hote, iopm, msrpm, regs: Registres::default(), dernier_coeur: u32::MAX, nrip: false, divers: Divers::default(), sorties: 0, trace: [[0; 6]; 16] };
        v.nrip = cpu::cpuid(0x8000_000A)[3] & (1 << 3) != 0;
        // INTR, VINTR? non (à la demande), CPUID, HLT, IOIO, MSR, SHUTDOWN ; INVD.
        v.e32(INTERCEPTIONS_3, (1 << 0) | (1 << 18) | (1 << 22) | (1 << 24) | (1 << 27) | (1 << 28) | (1 << 31));
        // VMRUN (obligatoire), VMMCALL, VMLOAD, VMSAVE, STGI, CLGI, SKINIT, MONITOR, MWAIT, XSETBV.
        v.e32(INTERCEPTIONS_4, 0b111_1111 | (1 << 10) | (1 << 11) | (1 << 13));
        v.e64(IOPM, iopm);
        v.e64(MSRPM, msrpm);
        v.e32(ASID, 1);
        v.e64(V_INTR, 1 << 24); // V_INTR_MASKING : le IF de l'hôte garde les vraies interruptions
        v.e64(NP, 1);
        v.e64(N_CR3, n_cr3);
        Some(v)
    }

    fn l64(&self, o: usize) -> u64 {
        unsafe { memoire::ptr::<u8>(self.vmcb).add(o).cast::<u64>().read() }
    }
    fn e64(&mut self, o: usize, v: u64) {
        unsafe { memoire::ptr::<u8>(self.vmcb).add(o).cast::<u64>().write(v) }
    }
    fn e32(&mut self, o: usize, v: u32) {
        unsafe { memoire::ptr::<u8>(self.vmcb).add(o).cast::<u32>().write(v) }
    }
    fn e8(&mut self, o: usize, v: u8) {
        unsafe { memoire::ptr::<u8>(self.vmcb).add(o).write(v) }
    }
    fn segment(&mut self, o: usize, selecteur: u16, attributs: u16, limite: u32, base: u64) {
        let p = unsafe { memoire::ptr::<u8>(self.vmcb).add(o) };
        unsafe {
            p.cast::<u16>().write(selecteur);
            p.add(2).cast::<u16>().write(attributs);
            p.add(4).cast::<u32>().write(limite);
            p.add(8).cast::<u64>().write(base);
        }
    }

    /// Le processeur de l'invité en mode 64 bits, segments plats (code 0x10, données 0x18).
    pub fn etat_long(&mut self, d: &Depart) {
        self.segment(CS, 0x10, 0x29B, 0xFFFF_FFFF, 0);
        for o in [ES, SS, DS, FS, GS] {
            self.segment(o, 0x18, 0xC93, 0xFFFF_FFFF, 0);
        }
        self.segment(GDTR, 0, 0, 0x1F, d.gdt);
        self.segment(IDTR, 0, 0, 0, 0);
        self.segment(LDTR, 0, 0x82, 0, 0);
        self.segment(TR, 0, 0x8B, 0x67, 0);
        self.e8(CPL, 0);
        self.e64(EFER, 0x500 | EFER_SVME | (1 << 11)); // LME, LMA, NXE
        self.e64(CR0, 0x8005_0033); // PG, AM, WP, NE, ET, MP, PE
        self.e64(CR4, 0x20 | 0x600); // PAE, OSFXSR, OSXMMEXCPT
        self.e64(CR3, d.cr3);
        self.e64(DR6, 0xFFFF_0FF0);
        self.e64(DR7, 0x400);
        self.e64(RFLAGS, 2);
        self.e64(RIP, d.rip);
        self.e64(RSP, d.rsp);
        self.e64(RAX, 0);
        self.e64(G_PAT, 0x0007_0406_0007_0406);
        self.regs = Registres { rsi: d.rsi, ..Registres::default() };
    }

    /// Avance RIP après une instruction émulée de `n` octets.
    fn suivante(&mut self, n: u64) {
        let rip = if self.nrip { self.l64(NRIP) } else { self.l64(RIP) + n };
        self.e64(RIP, rip);
        self.e64(OMBRE, 0);
    }

    /// Faute de protection générale pour l'invité.
    fn faute_gp(&mut self) {
        self.e64(EVENEMENT, 13 | (3 << 8) | (1 << 11) | (1 << 31));
    }

    fn rax(&self) -> u64 {
        self.l64(RAX)
    }

    pub fn tourner(&mut self, bus: &mut dyn Bus) -> Fin {
        // Le processeur virtuel reste sur un cœur : son état de virtualisation et ce que le TLB sait de
        // l'invité ne passent pas d'un cœur à l'autre.
        let coeur = super::fixer_coeur();
        journal!("Caisson : processeur virtuel sur le coeur {}\n", coeur);
        loop {
            if bus.arret() {
                return Fin::Arret;
            }
            bus.mettre_a_jour();
            self.donner_interruption(bus);
            cpu::couper_interruptions();
            activer_coeur();
            let c = coeurs::courant().index;
            // Changement de cœur : ce que le TLB de ce cœur sait de l'invité peut être vieux.
            self.e8(TLB, u8::from(c != self.dernier_coeur));
            self.dernier_coeur = c;
            self.e32(PROPRE, 0);
            let donne = self.l64(EVENEMENT);
            unsafe { entrer(&mut self.regs, self.vmcb, self.hote) };
            cpu::permettre_interruptions();
            self.trace[(self.sorties % 16) as usize] =
                [self.l64(CODE), self.l64(RIP), self.l64(INFO1), self.l64(INFO2), self.l64(INFO_INT), donne];
            self.sorties += 1;
            // Un événement que la sortie a interrompu (interruption, exception) est redonné.
            let interrompu = self.l64(INFO_INT);
            if interrompu & (1 << 31) != 0 {
                self.e64(EVENEMENT, interrompu);
            }
            let code = self.l64(CODE);
            match code {
                S_INTR | S_VINTR => {
                    // Une vraie interruption de l'hôte (déjà servie), ou l'invité peut en recevoir une.
                    if code == S_VINTR {
                        self.e64(V_INTR, 1 << 24);
                        let i3 = self.l64(INTERCEPTIONS_3) as u32 & !(1 << 4);
                        self.e32(INTERCEPTIONS_3, i3);
                    }
                }
                S_CPUID => {
                    let r = super::cpuid(self.rax() as u32, self.regs.rcx as u32);
                    self.e64(RAX, u64::from(r[0]));
                    self.regs.rbx = u64::from(r[1]);
                    self.regs.rcx = u64::from(r[2]);
                    self.regs.rdx = u64::from(r[3]);
                    self.suivante(2);
                }
                S_IOIO => {
                    let info = self.l64(INFO1);
                    let port = (info >> 16) as u16;
                    let taille = if info & (1 << 4) != 0 {
                        1
                    } else if info & (1 << 5) != 0 {
                        2
                    } else {
                        4
                    };
                    if info & (1 << 2) != 0 {
                        return Fin::Panne(format!("entree-sortie en chaine sur le port {port:#x}, rip {:#x}", self.l64(RIP)));
                    }
                    if info & 1 != 0 {
                        let v = u64::from(bus.entree(port, taille));
                        let rax = self.rax();
                        let r = match taille {
                            1 => (rax & !0xFF) | (v & 0xFF),
                            2 => (rax & !0xFFFF) | (v & 0xFFFF),
                            _ => v & 0xFFFF_FFFF,
                        };
                        self.e64(RAX, r);
                    } else {
                        bus.sortie(port, taille, self.rax() as u32);
                    }
                    let suivant = self.l64(INFO2);
                    self.e64(RIP, suivant);
                    self.e64(OMBRE, 0);
                }
                S_MSR => {
                    let msr = self.regs.rcx as u32;
                    if self.l64(INFO1) == 0 {
                        let v = match msr {
                            0xC000_0080 => Some(self.l64(EFER) & !EFER_SVME),
                            0x277 => Some(self.l64(G_PAT)),
                            _ => super::msr_lire(msr, &mut self.divers),
                        };
                        match v {
                            Some(v) => {
                                self.e64(RAX, v & 0xFFFF_FFFF);
                                self.regs.rdx = v >> 32;
                                self.suivante(2);
                            }
                            None => self.faute_gp(),
                        }
                    } else {
                        let v = (self.rax() & 0xFFFF_FFFF) | (self.regs.rdx << 32);
                        let bon = match msr {
                            0xC000_0080 => {
                                let lma = self.l64(EFER) & (1 << 10);
                                self.e64(EFER, (v & !(1 << 10)) | lma | EFER_SVME);
                                true
                            }
                            0x277 => {
                                self.e64(G_PAT, v);
                                true
                            }
                            _ => super::msr_ecrire(msr, v, &mut self.divers),
                        };
                        if bon {
                            self.suivante(2);
                        } else {
                            self.faute_gp();
                        }
                    }
                }
                S_HLT => {
                    self.suivante(1);
                    if self.l64(RFLAGS) & (1 << 9) == 0 {
                        return Fin::Arret;
                    }
                    if !bus.en_attente() {
                        bus.attendre(10_000_000);
                    }
                }
                S_XSETBV => self.faute_gp(),
                S_VMMCALL => {
                    // Pas d'appels à l'hyperviseur : #UD.
                    self.e64(EVENEMENT, 6 | (3 << 8) | (1 << 31));
                }
                S_SHUTDOWN => {
                    self.journal_panne();
                    return Fin::Panne(format!("triple faute, rip {:#x}", self.l64(RIP)));
                }
                S_NPF => {
                    return Fin::Panne(format!(
                        "acces hors de la memoire de l'invite : {:#x} (code {:#x}), rip {:#x}",
                        self.l64(INFO2),
                        self.l64(INFO1),
                        self.l64(RIP)
                    ));
                }
                c if (S_EXCEPTION..S_EXCEPTION + 32).contains(&c) => {
                    return Fin::Panne(format!("exception {} de l'invite, rip {:#x}", c - S_EXCEPTION, self.l64(RIP)));
                }
                0x80..=0x87 => {
                    // Instructions de virtualisation : #UD pour l'invité.
                    self.e64(EVENEMENT, 6 | (3 << 8) | (1 << 31));
                }
                0x76 | 0x8A | 0x8B => self.suivante(2), // INVD, MONITOR, MWAIT : sans effet
                u64::MAX => return Fin::Panne(format!("etat de l'invite refuse par le processeur (VMEXIT_INVALID), rip {:#x}", self.l64(RIP))),
                c => return Fin::Panne(format!("sortie {c:#x} non prise en charge, rip {:#x}, info {:#x}", self.l64(RIP), self.l64(INFO1))),
            }
        }
    }

    /// RIP et RSP de l'invité (diagnostic).
    pub fn rip_rsp(&self) -> (u64, u64) {
        (self.l64(RIP), self.l64(RSP))
    }

    /// CR3 de l'invité (diagnostic).
    pub fn cr3(&self) -> u64 {
        self.l64(CR3)
    }

    /// Écrit au journal l'état de l'invité et ses dernières sorties.
    fn journal_panne(&self) {
        journal!(
            "Caisson : panne : rip {:#x} rsp {:#x} rflags {:#x} cr0 {:#x} cr2 {:#x} cr3 {:#x} cr4 {:#x} efer {:#x}\n",
            self.l64(RIP),
            self.l64(RSP),
            self.l64(RFLAGS),
            self.l64(CR0),
            self.l64(CR2),
            self.l64(CR3),
            self.l64(CR4),
            self.l64(EFER)
        );
        journal!(
            "Caisson : panne : idtr {:#x}/{:#x} gdtr {:#x}/{:#x} cs {:#x} ss {:#x} interrompu {:#x} v_intr {:#x}\n",
            self.l64(IDTR + 8),
            self.l64(IDTR + 4) as u32,
            self.l64(GDTR + 8),
            self.l64(GDTR + 4) as u32,
            self.l64(CS) as u16,
            self.l64(SS) as u16,
            self.l64(INFO_INT),
            self.l64(V_INTR)
        );
        for k in 0..16 {
            let n = self.sorties.wrapping_sub(16 - k);
            if n >= self.sorties {
                continue;
            }
            let t = self.trace[(n % 16) as usize];
            journal!(
                "Caisson : sortie {} : code {:#x} rip {:#x} info {:#x} {:#x} interrompu {:#x} donne {:#x}\n",
                n,
                t[0],
                t[1],
                t[2],
                t[3],
                t[4],
                t[5]
            );
        }
    }

    /// Une interruption de ses périphériques à donner à l'invité : tout de suite s'il peut la recevoir, sinon
    /// on attend qu'il le puisse (sortie VINTR).
    fn donner_interruption(&mut self, bus: &mut dyn Bus) {
        if self.l64(EVENEMENT) & (1 << 31) != 0 || !bus.en_attente() {
            return;
        }
        let peut = self.l64(RFLAGS) & (1 << 9) != 0 && self.l64(OMBRE) & 1 == 0;
        if peut {
            if let Some(v) = bus.interruption() {
                self.e64(EVENEMENT, u64::from(v) | (1 << 31));
            }
        } else {
            // V_IRQ : sortie dès que l'invité accepte les interruptions.
            self.e64(V_INTR, (1 << 24) | (1 << 8) | (0xF << 16) | (1 << 20));
            let i3 = self.l64(INTERCEPTIONS_3) as u32 | (1 << 4);
            self.e32(INTERCEPTIONS_3, i3);
        }
    }
}

/// Entre dans l'invité : `clgi`, état caché de l'hôte sauvé et celui de l'invité chargé, registres de
/// l'invité, `vmrun` ; puis l'inverse à sa sortie. Revient interruptions coupées (GIF remis), une interruption
/// de l'hôte en attente est servie dès que l'appelant les permet.
#[unsafe(naked)]
unsafe extern "sysv64" fn entrer(regs: *mut Registres, vmcb: u64, hote: u64) {
    naked_asm!(
        "push rbp", "push rbx", "push r12", "push r13", "push r14", "push r15",
        "push rdi",
        "push rdx",
        "push rsi",
        "clgi",
        "mov rax, rdx",
        "vmsave rax",
        "mov rax, rsi",
        "vmload rax",
        "mov rbx, [rdi]",
        "mov rcx, [rdi + 8]",
        "mov rdx, [rdi + 16]",
        "mov rsi, [rdi + 24]",
        "mov rbp, [rdi + 40]",
        "mov r8, [rdi + 48]",
        "mov r9, [rdi + 56]",
        "mov r10, [rdi + 64]",
        "mov r11, [rdi + 72]",
        "mov r12, [rdi + 80]",
        "mov r13, [rdi + 88]",
        "mov r14, [rdi + 96]",
        "mov r15, [rdi + 104]",
        "mov rdi, [rdi + 32]",
        "sti",
        "vmrun rax",
        "mov rax, [rsp + 16]",
        "mov [rax], rbx",
        "mov [rax + 8], rcx",
        "mov [rax + 16], rdx",
        "mov [rax + 24], rsi",
        "mov [rax + 32], rdi",
        "mov [rax + 40], rbp",
        "mov [rax + 48], r8",
        "mov [rax + 56], r9",
        "mov [rax + 64], r10",
        "mov [rax + 72], r11",
        "mov [rax + 80], r12",
        "mov [rax + 88], r13",
        "mov [rax + 96], r14",
        "mov [rax + 104], r15",
        "mov rax, [rsp]",
        "vmsave rax",
        "mov rax, [rsp + 8]",
        "vmload rax",
        "cli",
        "stgi",
        "add rsp, 24",
        "pop r15", "pop r14", "pop r13", "pop r12", "pop rbx", "pop rbp",
        "ret",
    );
}
