//! Disques NVMe, avec interruptions (MSI-X ou MSI) : une file d'administration et une file d'entrées-sorties,
//! une commande à la fois (la tâche qui la donne attend sa fin sans tourner). Tous les espaces de noms actifs
//! deviennent des disques.

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::disques::{self, Peripherique};
use crate::pci::Fonction;
use crate::taches::{Exclusif, Signal};
use crate::verrou::Verrou;
use crate::{horloge, memoire};

const ENTREES: u16 = 64; // par file (une page de soumission : 64 × 64 octets)
const TAMPON_PAGES: u64 = 16;

struct File {
    sq: (u64, u64),
    cq: (u64, u64),
    queue: u16,
    tete: u16,
    phase: bool,
    numero: u16,
}

struct Etat {
    admin: File,
    es: File,
    tampon: (u64, u64),
    /// Liste des pages du tampon (PRP), pour les transferts de plus de deux pages.
    prp: (u64, u64),
    identifiant: u16,
}

struct Controleur {
    base: u64,
    pas: u64,
    signal: Signal,
    sonder: AtomicBool,
    etat: Exclusif<Etat>,
    max_pages: AtomicU32,
}

static CONTROLEURS: Verrou<Vec<Arc<Controleur>>> = Verrou::new(Vec::new());
static NUMERO: AtomicU32 = AtomicU32::new(0);

fn lire32(base: u64, r: u64) -> u32 {
    unsafe { ((base + r) as *const u32).read_volatile() }
}
fn ecrire32(base: u64, r: u64, v: u32) {
    unsafe { ((base + r) as *mut u32).write_volatile(v) }
}
fn ecrire64(base: u64, r: u64, v: u64) {
    ecrire32(base, r, v as u32);
    ecrire32(base, r + 4, (v >> 32) as u32);
}

fn interruption(i: usize) {
    if let Some(c) = CONTROLEURS.prendre().get(i) {
        c.signal.signaler();
    }
}

#[derive(Default, Clone, Copy)]
struct Commande {
    opcode: u8,
    nsid: u32,
    prp1: u64,
    prp2: u64,
    cdw10: u32,
    cdw11: u32,
    cdw12: u32,
}

impl Controleur {
    fn sonnette(&self, n: u64, v: u16) {
        ecrire32(self.base, 0x1000 + n * self.pas, u32::from(v));
    }

    /// Donne une commande et attend sa fin ; rend (réussie, dword 0 de la réponse).
    fn executer(&self, e: &mut Etat, admin: bool, c: Commande) -> (bool, u32) {
        e.identifiant = e.identifiant.wrapping_add(1);
        let id = e.identifiant;
        let f = if admin { &mut e.admin } else { &mut e.es };
        unsafe {
            let s = (f.sq.1 + u64::from(f.queue) * 64) as *mut u32;
            core::ptr::write_bytes(s, 0, 16);
            s.write_volatile(u32::from(c.opcode) | (u32::from(id) << 16));
            s.add(1).write_volatile(c.nsid);
            s.add(6).write_volatile(c.prp1 as u32);
            s.add(7).write_volatile((c.prp1 >> 32) as u32);
            s.add(8).write_volatile(c.prp2 as u32);
            s.add(9).write_volatile((c.prp2 >> 32) as u32);
            s.add(10).write_volatile(c.cdw10);
            s.add(11).write_volatile(c.cdw11);
            s.add(12).write_volatile(c.cdw12);
        }
        f.queue = (f.queue + 1) % ENTREES;
        self.sonnette(2 * u64::from(f.numero), f.queue);
        let entree = |f: &File| (f.cq.1 + u64::from(f.tete) * 16) as *const u32;
        let fini = {
            let f = &*f;
            self.signal.attendre_ou_sonder(self.sonder.load(Ordering::Relaxed), 10_000, || {
                let dw3 = unsafe { entree(f).add(3).read_volatile() };
                (dw3 & (1 << 16) != 0) == f.phase
            })
        };
        if !fini {
            crate::journal!("NVMe : pas de réponse (commande {:#x})\n", c.opcode);
            return (false, 0);
        }
        let (dw0, dw3) = unsafe { (entree(f).read_volatile(), entree(f).add(3).read_volatile()) };
        f.tete += 1;
        if f.tete == ENTREES {
            f.tete = 0;
            f.phase = !f.phase;
        }
        self.sonnette(2 * u64::from(f.numero) + 1, f.tete);
        let etat = (dw3 >> 17) & 0x7FFF;
        if etat != 0 || dw3 & 0xFFFF != u32::from(id) {
            crate::journal!("NVMe : commande {:#x} refusée (état {:#x})\n", c.opcode, etat);
        }
        (etat == 0, dw0)
    }

    /// Lecture ou écriture par le tampon du contrôleur.
    fn transfert(&self, nsid: u32, ecriture: bool, lba: u64, n: u32, octets: usize, e: &mut Etat) -> bool {
        let pages = octets.div_ceil(4096) as u64;
        let prp2 = match pages {
            0 | 1 => 0,
            2 => e.tampon.0 + 4096,
            _ => e.prp.0,
        };
        let c = Commande {
            opcode: if ecriture { 0x01 } else { 0x02 },
            nsid,
            prp1: e.tampon.0,
            prp2,
            cdw10: lba as u32,
            cdw11: (lba >> 32) as u32,
            cdw12: n - 1,
        };
        self.executer(e, false, c).0
    }
}

struct EspaceDeNoms {
    c: Arc<Controleur>,
    nsid: u32,
    taille_secteur: u32,
}

impl Peripherique for EspaceDeNoms {
    fn lire(&self, lba: u64, n: u32, tampon: &mut [u8]) -> bool {
        let mut e = self.c.etat.prendre();
        let octets = (n * self.taille_secteur) as usize;
        if !self.c.transfert(self.nsid, false, lba, n, octets, &mut e) {
            return false;
        }
        unsafe { core::ptr::copy_nonoverlapping(e.tampon.1 as *const u8, tampon.as_mut_ptr(), octets) };
        true
    }

    fn ecrire(&self, lba: u64, n: u32, donnees: &[u8]) -> bool {
        let mut e = self.c.etat.prendre();
        let octets = (n * self.taille_secteur) as usize;
        unsafe { core::ptr::copy_nonoverlapping(donnees.as_ptr(), e.tampon.1 as *mut u8, octets) };
        self.c.transfert(self.nsid, true, lba, n, octets, &mut e)
    }

    fn vider(&self) -> bool {
        let mut e = self.c.etat.prendre();
        self.c.executer(&mut e, false, Commande { opcode: 0x00, nsid: self.nsid, ..Default::default() }).0
    }

    fn max_secteurs(&self) -> u32 {
        self.c.max_pages.load(Ordering::Relaxed) * 4096 / self.taille_secteur
    }
}

fn attendre_pret(base: u64, pret: bool, ms: u64) -> bool {
    let debut = horloge::ms();
    loop {
        let csts = lire32(base, 0x1C);
        if csts & 2 != 0 {
            return false; // erreur fatale du contrôleur
        }
        if (csts & 1 != 0) == pret {
            return true;
        }
        if horloge::ms() - debut > ms {
            return false;
        }
        core::hint::spin_loop();
    }
}

fn nouvelle_file(numero: u16) -> Option<File> {
    Some(File { sq: memoire::dma(1)?, cq: memoire::dma(1)?, queue: 0, tete: 0, phase: true, numero })
}

/// Reprend un contrôleur NVMe ; rend le nombre de disques ajoutés.
pub fn init(f: &Fonction) -> usize {
    f.activer();
    let Some(base) = f.projeter(0) else { return 0 };
    let cap = u64::from(lire32(base, 0)) | (u64::from(lire32(base, 4)) << 32);
    if (cap >> 48) & 0xF != 0 || (cap >> 37) & 1 == 0 {
        crate::journal!("NVMe : pages de 4 Kio ou jeu de commandes NVM non gérés\n");
        return 0;
    }
    let delai = ((cap >> 24) & 0xFF).max(1) * 500;
    let pas = 4 << ((cap >> 32) & 0xF);
    let entrees = ENTREES.min(((cap & 0xFFFF) + 1) as u16);
    if entrees < ENTREES {
        return 0;
    }
    // Arrêt (efface les files du firmware), files d'administration, redémarrage.
    ecrire32(base, 0x14, lire32(base, 0x14) & !1);
    if !attendre_pret(base, false, delai) {
        crate::journal!("NVMe : le contrôleur ne s'arrête pas\n");
        return 0;
    }
    let (Some(admin), Some(es), Some(tampon), Some(prp)) =
        (nouvelle_file(0), nouvelle_file(1), memoire::dma(TAMPON_PAGES), memoire::dma(1))
    else {
        return 0;
    };
    unsafe {
        for i in 0..TAMPON_PAGES {
            (prp.1 as *mut u64).add(i as usize).write(tampon.0 + (i + 1) * 4096);
        }
    }
    ecrire32(base, 0x24, (u32::from(ENTREES - 1) << 16) | u32::from(ENTREES - 1));
    ecrire64(base, 0x28, admin.sq.0);
    ecrire64(base, 0x30, admin.cq.0);
    ecrire32(base, 0x14, 0x0046_0001);
    if !attendre_pret(base, true, delai) {
        crate::journal!("NVMe : le contrôleur ne démarre pas\n");
        return 0;
    }
    let c = Arc::new(Controleur {
        base,
        pas,
        signal: Signal::new(),
        sonder: AtomicBool::new(true),
        etat: Exclusif::new(Etat { admin, es, tampon, prp, identifiant: 0 }),
        max_pages: AtomicU32::new(TAMPON_PAGES as u32),
    });
    let index = {
        let mut t = CONTROLEURS.prendre();
        t.push(c.clone());
        t.len() - 1
    };
    if f.interruption(interruption, index).is_some() {
        c.sonder.store(false, Ordering::Relaxed);
    }
    let mut e = c.etat.prendre();
    let t = e.tampon;
    // Contrôleur (CNS 1) : modèle, taille maximale d'un transfert (MDTS).
    if !c.executer(&mut e, true, Commande { opcode: 0x06, prp1: t.0, cdw10: 1, ..Default::default() }).0 {
        return 0;
    }
    let id = unsafe { core::slice::from_raw_parts(t.1 as *const u8, 4096) };
    let modele = String::from(String::from_utf8_lossy(&id[24..64]).trim());
    let mdts = id[77];
    let mut c_max = TAMPON_PAGES as u32;
    if mdts != 0 {
        c_max = c_max.min(1 << mdts.min(16));
    }
    // File d'entrées-sorties : fin (vecteur 0, interruptions permises) puis soumission.
    let (es_cq, es_sq) = (e.es.cq.0, e.es.sq.0);
    let taille = u32::from(ENTREES - 1) << 16;
    if !c.executer(&mut e, true, Commande { opcode: 0x05, prp1: es_cq, cdw10: taille | 1, cdw11: 0b11, ..Default::default() }).0
        || !c.executer(&mut e, true, Commande { opcode: 0x01, prp1: es_sq, cdw10: taille | 1, cdw11: (1 << 16) | 1, ..Default::default() }).0
    {
        return 0;
    }
    // Espaces de noms actifs (CNS 2).
    if !c.executer(&mut e, true, Commande { opcode: 0x06, prp1: t.0, cdw10: 2, ..Default::default() }).0 {
        return 0;
    }
    let liste: Vec<u32> = unsafe { core::slice::from_raw_parts(t.1 as *const u32, 1024) }
        .iter()
        .copied()
        .take_while(|&n| n != 0)
        .collect();
    drop(e);
    c.max_pages.store(c_max, Ordering::Relaxed);
    let numero = NUMERO.fetch_add(1, Ordering::Relaxed);
    let mut n = 0;
    for nsid in liste {
        let mut e = c.etat.prendre();
        let t = e.tampon;
        if !c.executer(&mut e, true, Commande { opcode: 0x06, nsid, prp1: t.0, cdw10: 0, ..Default::default() }).0 {
            continue;
        }
        let ns = unsafe { core::slice::from_raw_parts(t.1 as *const u8, 4096) };
        let secteurs = u64::from_le_bytes(ns[0..8].try_into().unwrap());
        let format = usize::from(ns[26] & 0xF);
        let lbads = ns[128 + 4 * format + 2];
        drop(e);
        if secteurs == 0 || !(9..=12).contains(&lbads) {
            continue;
        }
        let taille_secteur = 1u32 << lbads;
        let genre = if nsid == 1 { format!("NVMe {}", numero) } else { format!("NVMe {}, espace {}", numero, nsid) };
        disques::ajouter(genre, modele.clone(), taille_secteur, secteurs, Box::new(EspaceDeNoms { c: c.clone(), nsid, taille_secteur }));
        n += 1;
    }
    n
}
