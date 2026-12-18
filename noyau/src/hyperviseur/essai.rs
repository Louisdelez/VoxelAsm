//! L'essai de l'hyperviseur (option `test-caisson`) : un petit invité en mode 64 bits écrit sur son port série,
//! lit la marque de l'hyperviseur (`cpuid`), lit un registre spécial qui n'existe pas pour lui (faute rattrapée
//! par son propre gestionnaire), remplit et relit 4 Mio de sa mémoire, puis s'arrête (`hlt` sans interruptions).
//! Ses résultats passent par le port 0xF4.

use alloc::string::String;
use alloc::vec::Vec;
use core::arch::global_asm;

use super::{Bus, Depart, Fin, Invite};
use crate::horloge;

global_asm!(
    ".pushsection .rodata.invite_essai, \"a\"",
    ".globl invite_essai_debut",
    ".globl invite_essai_fin",
    "invite_essai_debut:",
    // Message sur le port série.
    "    lea rsi, [rip + .Linvite_message]",
    ".Linvite_ecrire:",
    "    lodsb",
    "    test al, al",
    "    jz .Linvite_cpuid",
    "    mov dx, 0x3F8",
    "    out dx, al",
    "    jmp .Linvite_ecrire",
    // La marque de l'hyperviseur : EBX, ECX, EDX vers le port 0xF4.
    ".Linvite_cpuid:",
    "    mov eax, 0x40000000",
    "    cpuid",
    "    mov r9d, edx",
    "    mov dx, 0xF4",
    "    mov eax, ebx",
    "    out dx, eax",
    "    mov eax, ecx",
    "    out dx, eax",
    "    mov eax, r9d",
    "    out dx, eax",
    // Une table des interruptions à soi (une seule porte, la 13 : faute de protection), puis rdmsr d'un registre
    // inconnu : la faute arrive au gestionnaire, qui saute l'instruction.
    "    lea rax, [rip + .Linvite_faute]",
    "    lea rdi, [rip + .Linvite_idt + 13 * 16]",
    "    mov word ptr [rdi], ax",
    "    mov word ptr [rdi + 2], 0x10",
    "    mov word ptr [rdi + 4], 0x8E00",
    "    shr rax, 16",
    "    mov word ptr [rdi + 6], ax",
    "    shr rax, 16",
    "    mov dword ptr [rdi + 8], eax",
    "    lea rax, [rip + .Linvite_idt]",
    "    mov [rip + .Linvite_idtr + 2], rax",
    "    lidt [rip + .Linvite_idtr]",
    "    mov ecx, 0x12345",
    "    rdmsr",
    "    mov dx, 0xF4",
    "    mov eax, [rip + .Linvite_fautes]",
    "    out dx, eax",
    // 4 Mio écrits puis relus.
    "    mov rdi, 0x400000",
    "    mov rcx, 0x80000",
    "    xor rax, rax",
    "    mov r8, 0x9E3779B97F4A7C15",
    ".Linvite_remplir:",
    "    mov [rdi], rax",
    "    add rax, r8",
    "    add rdi, 8",
    "    dec rcx",
    "    jnz .Linvite_remplir",
    "    mov rdi, 0x400000",
    "    mov rcx, 0x80000",
    "    xor rbx, rbx",
    ".Linvite_relire:",
    "    add rbx, [rdi]",
    "    rol rbx, 1",
    "    add rdi, 8",
    "    dec rcx",
    "    jnz .Linvite_relire",
    "    mov dx, 0xF4",
    "    mov eax, ebx",
    "    out dx, eax",
    "    shr rbx, 32",
    "    mov eax, ebx",
    "    out dx, eax",
    "    cli",
    "    hlt",
    // Gestionnaire de la faute : compte, saute rdmsr (2 octets), retire le code d'erreur, revient.
    ".Linvite_faute:",
    "    add dword ptr [rip + .Linvite_fautes], 1",
    "    add qword ptr [rsp + 8], 2",
    "    add rsp, 8",
    "    iretq",
    ".Linvite_message:",
    "    .asciz \"Invite : bonjour du caisson\\n\"",
    "    .balign 16",
    ".Linvite_idtr:",
    "    .word 16 * 32 - 1",
    "    .quad 0",
    "    .balign 16",
    ".Linvite_fautes:",
    "    .long 0",
    "    .balign 16",
    ".Linvite_idt:",
    "    .zero 16 * 32",
    "invite_essai_fin:",
    ".popsection",
);

unsafe extern "C" {
    static invite_essai_debut: u8;
    static invite_essai_fin: u8;
}

/// Les périphériques de l'invité d'essai : port série (journal), port 0xF4 (résultats).
struct BusEssai {
    ligne: String,
    resultats: Vec<u32>,
}

impl Bus for BusEssai {
    fn entree(&mut self, port: u16, _taille: u8) -> u32 {
        match port {
            0x3FD => 0x60, // ligne de la liaison série : prête à émettre
            _ => 0xFFFF_FFFF,
        }
    }
    fn sortie(&mut self, port: u16, _taille: u8, valeur: u32) {
        match port {
            0x3F8 => {
                let c = valeur as u8;
                if c == b'\n' {
                    journal!("Caisson : {}\n", self.ligne);
                    self.ligne.clear();
                } else {
                    self.ligne.push(c as char);
                }
            }
            0xF4 => self.resultats.push(valeur),
            _ => {}
        }
    }
}

/// Ce que l'invité doit trouver en relisant sa mémoire.
fn somme_attendue() -> u64 {
    let (mut v, mut s) = (0u64, 0u64);
    for _ in 0..0x80000 {
        s = s.wrapping_add(v).rotate_left(1);
        v = v.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }
    s
}

pub fn essai(_: usize) {
    let mut invite = match Invite::nouveau(16 << 20) {
        Ok(i) => i,
        Err(e) => {
            journal!("Caisson : essai impossible ({})\n", e);
            return;
        }
    };
    let code = unsafe {
        let debut = &raw const invite_essai_debut;
        let fin = &raw const invite_essai_fin;
        core::slice::from_raw_parts(debut, fin as usize - debut as usize)
    };
    const CODE: u64 = 0x10000;
    invite.memoire.ecrire(CODE, code);
    let (cr3, gdt) = invite.memoire.preparer_long();
    invite.demarrer_long(&Depart { rip: CODE, rsp: 0x80000, rsi: 0, cr3, gdt });
    let mut bus = BusEssai { ligne: String::new(), resultats: Vec::new() };
    let debut = horloge::ns();
    let fin = invite.tourner(&mut bus);
    let ms = (horloge::ns() - debut) / 1_000_000;
    let r = &bus.resultats;
    match fin {
        Fin::Arret => journal!("Caisson : essai arrete apres {} ms, {} sorties\n", ms, invite.sorties()),
        Fin::Panne(p) => journal!("Caisson : essai en panne ({})\n", p),
    }
    if r.len() >= 3 {
        let mut m = [0u8; 12];
        for (i, v) in r[..3].iter().enumerate() {
            m[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        match core::str::from_utf8(&m) {
            Ok(t) => journal!("Caisson : l'invite voit l'hyperviseur {}\n", t),
            Err(_) => journal!("Caisson : marque illisible {:x?}\n", &r[..3]),
        }
    }
    if let Some(f) = r.get(3) {
        journal!("Caisson : registre special inconnu : {} faute(s) rattrapee(s) par l'invite\n", f);
    }
    if r.len() >= 6 {
        let s = u64::from(r[4]) | u64::from(r[5]) << 32;
        let relu = invite.memoire.lire64(0x400000 + 8).unwrap_or(0);
        journal!(
            "Caisson : 4 Mio ecrits et relus par l'invite : {} ; vus par l'hote : {}\n",
            if s == somme_attendue() { "somme juste" } else { "somme fausse" },
            if relu == 0x9E37_79B9_7F4A_7C15 { "justes" } else { "faux" }
        );
    }
}
