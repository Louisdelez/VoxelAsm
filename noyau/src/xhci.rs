//! USB par les contrôleurs xHCI : contrôleur, anneaux, appareils, concentrateurs USB 2, claviers et souris (HID,
//! protocole « boot ») ; les clés et disques USB sont confiés à `msc`.
//!
//! Interruptions par message (MSI-X ou MSI) : l'interruption lit l'anneau d'événements, traite elle-même les
//! rapports des claviers et souris (et redemande le suivant), note la fin des commandes et des transferts, et
//! signale les branchements. Une tâche par contrôleur s'occupe des branchements (énumération, débranchement) ;
//! les concentrateurs sont interrogés quatre fois par seconde. Sans interruption, une tâche lit les événements
//! toutes les millisecondes.
//!
//! Repris de la version 1 : passage des ports des contrôleurs Intel 7 et 8 de l'EHCI au xHCI, reprise du
//! contrôleur au firmware (« USB legacy »), contextes de 64 octets, taille des paquets du point 0 relue pour les
//! appareils full speed, traducteurs de transactions pour les appareils lents derrière un concentrateur USB 2.
//! Un concentrateur USB 3 est laissé de côté : sa moitié USB 2, sur un port USB 2, porte les claviers et souris.

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering, fence};

use crate::pci::Fonction;
use crate::taches::{self, Exclusif, Signal};
use crate::verrou::Verrou;
use crate::{entrees, horloge, memoire, msc};

// Codes de fin.
pub const CC_SUCCES: u8 = 1;
pub const CC_BLOQUE: u8 = 6;
pub const CC_COURT: u8 = 13;

// Types de TRB.
const TRB_NORMAL: u32 = 1;
const TRB_SETUP: u32 = 2;
const TRB_DONNEES: u32 = 3;
const TRB_ETAT: u32 = 4;
const TRB_LIEN: u32 = 6;
const TRB_ACTIVER_EMPLACEMENT: u32 = 9;
const TRB_DESACTIVER_EMPLACEMENT: u32 = 10;
const TRB_ADRESSE: u32 = 11;
const TRB_CONFIGURER: u32 = 12;
const TRB_EVALUER: u32 = 13;
const TRB_REINIT_POINT: u32 = 14;
const TRB_DEQUEUE: u32 = 16;
const EV_TRANSFERT: u32 = 32;
const EV_COMMANDE: u32 = 33;
const EV_PORT: u32 = 34;

const CHAINE: u32 = 1 << 4;
const IOC: u32 = 1 << 5;

const HID_FILE: usize = 8;

// ---------------------------------------------------------------------------------------------------------------
// Anneaux

/// Anneau de TRB d'une page : 255 TRB et un lien vers le début.
pub struct Anneau {
    phys: u64,
    virt: u64,
    index: usize,
    cycle: u32,
}

impl Anneau {
    fn nouveau() -> Option<Anneau> {
        let (phys, virt) = memoire::dma(1)?;
        unsafe {
            let lien = (virt + 255 * 16) as *mut u32;
            lien.write_volatile(phys as u32);
            lien.add(1).write_volatile((phys >> 32) as u32);
            lien.add(3).write_volatile((TRB_LIEN << 10) | 2);
        }
        Some(Anneau { phys, virt, index: 0, cycle: 1 })
    }

    /// Ajoute un TRB (le bit de cycle est posé ici) ; rend son adresse physique.
    fn pousser(&mut self, parametre: u64, etat: u32, controle: u32) -> u64 {
        let t = (self.virt + self.index as u64 * 16) as *mut u32;
        unsafe {
            t.write_volatile(parametre as u32);
            t.add(1).write_volatile((parametre >> 32) as u32);
            t.add(2).write_volatile(etat);
            fence(Ordering::Release);
            t.add(3).write_volatile(controle | self.cycle);
        }
        let phys = self.phys + self.index as u64 * 16;
        self.index += 1;
        if self.index == 255 {
            let lien = (self.virt + 255 * 16) as *mut u32;
            unsafe { lien.add(3).write_volatile((TRB_LIEN << 10) | 2 | (controle & CHAINE) | self.cycle) };
            self.index = 0;
            self.cycle ^= 1;
        }
        phys
    }

    /// Position actuelle avec le bit de cycle (pour « Set TR Dequeue Pointer » et les contextes).
    fn position(&self) -> u64 {
        (self.phys + self.index as u64 * 16) | u64::from(self.cycle)
    }

    /// Paramètre (adresse du tampon) du TRB à l'adresse physique `trb`.
    fn parametre(&self, trb: u64) -> Option<u64> {
        if trb < self.phys || trb >= self.phys + 4096 {
            return None;
        }
        Some(unsafe { ((self.virt + (trb - self.phys)) as *const u64).read_volatile() })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Contrôleur

#[derive(Clone, Copy, Debug)]
pub struct Fin {
    pub code: u8,
    pub emplacement: u8,
    /// Octets non transférés (événements de transfert).
    #[allow(dead_code)]
    pub reste: u32,
}

struct Evenements {
    phys: u64,
    virt: u64,
    index: usize,
    cycle: u32,
}

/// Fonction HID (clavier ou souris) servie depuis l'interruption.
struct Hid {
    emplacement: u8,
    dci: u8,
    clavier: bool,
    source: usize,
    anneau: Anneau,
    precedent: [u8; 8],
    /// Page des tampons des rapports (adresses rangées dans les TRB).
    _tampons: (u64, u64),
}

pub struct Xhci {
    pub numero: usize,
    cap: u64,
    op: u64,
    rt: u64,
    db: u64,
    ports: u8,
    contexte: u64,
    dcbaa: u64,
    commandes: Verrou<Anneau>,
    evenements: Verrou<Evenements>,
    fins: Verrou<BTreeMap<u64, Fin>>,
    pub signal: Signal,
    sonder: AtomicBool,
    /// Ports racine dont l'état a changé (bits), et le signal de la tâche des branchements.
    ports_changes: [AtomicU64; 4],
    signal_ports: Signal,
    hids: Verrou<Vec<Hid>>,
    appareils: Exclusif<BTreeMap<u8, Arc<Appareil>>>,
    /// Ports USB 3 (protocole « supporté » 3.x), en bits.
    usb3: [u64; 4],
}

static CONTROLEURS: Verrou<Vec<Arc<Xhci>>> = Verrou::new(Vec::new());
static SOURCES: AtomicU8 = AtomicU8::new(1);

fn lire(base: u64, r: u64) -> u32 {
    unsafe { ((base + r) as *const u32).read_volatile() }
}
fn ecrire(base: u64, r: u64, v: u32) {
    unsafe { ((base + r) as *mut u32).write_volatile(v) }
}
fn ecrire64(base: u64, r: u64, v: u64) {
    ecrire(base, r, v as u32);
    ecrire(base, r + 4, (v >> 32) as u32);
}
fn attendre_reg(base: u64, r: u64, masque: u32, valeur: u32, ms: u64) -> bool {
    let debut = horloge::ms();
    while lire(base, r) & masque != valeur {
        if horloge::ms() - debut > ms {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

const PORTSC: u64 = 0x400;
/// Bits de PORTSC à réécrire tels quels (ni effacés ni déclenchés par une écriture).
const PORT_NEUTRE: u32 = 0x4F00_FFE9;
const PORT_CHANGEMENTS: u32 = 0x00FE_0000;

fn interruption(i: usize) {
    let x = CONTROLEURS.prendre().get(i).cloned();
    if let Some(x) = x {
        ecrire(x.op, 0x04, 1 << 3); // USBSTS.EINT
        ecrire(x.rt, 0x20, lire(x.rt, 0x20) | 1); // IMAN.IP (IE gardé)
        x.lire_evenements();
    }
}

impl Xhci {
    fn sonnette(&self, emplacement: u8, cible: u8) {
        ecrire(self.db, 4 * u64::from(emplacement), u32::from(cible));
    }

    fn portsc(&self, port: u8) -> u64 {
        PORTSC + 0x10 * u64::from(port - 1)
    }

    /// Lit les événements en attente (depuis l'interruption, ou en sondant).
    fn lire_evenements(&self) {
        let mut ev = self.evenements.prendre();
        let mut lus = false;
        loop {
            let t = (ev.virt + ev.index as u64 * 16) as *const u32;
            let controle = unsafe { t.add(3).read_volatile() };
            if controle & 1 != ev.cycle {
                break;
            }
            fence(Ordering::Acquire);
            let parametre = unsafe { (t as *const u64).read_volatile() };
            let etat = unsafe { t.add(2).read_volatile() };
            let genre = (controle >> 10) & 0x3F;
            let code = (etat >> 24) as u8;
            let emplacement = (controle >> 24) as u8;
            match genre {
                EV_COMMANDE => {
                    self.fins.prendre().insert(parametre, Fin { code, emplacement, reste: 0 });
                }
                EV_TRANSFERT => {
                    let dci = ((controle >> 16) & 0x1F) as u8;
                    if !self.rapport_hid(emplacement, dci, parametre, code, etat & 0xFF_FFFF) {
                        self.fins.prendre().insert(parametre, Fin { code, emplacement, reste: etat & 0xFF_FFFF });
                    }
                }
                EV_PORT => {
                    let port = ((parametre >> 24) & 0xFF) as usize;
                    self.ports_changes[port / 64 % 4].fetch_or(1 << (port % 64), Ordering::Relaxed);
                    self.signal_ports.signaler();
                }
                _ => {}
            }
            ev.index += 1;
            if ev.index == 256 {
                ev.index = 0;
                ev.cycle ^= 1;
            }
            lus = true;
        }
        if lus {
            ecrire64(self.rt, 0x38, (ev.phys + ev.index as u64 * 16) | 8);
            drop(ev);
            self.signal.signaler();
        }
    }

    /// Attend la fin du TRB `trb` (commande ou transfert).
    fn attendre_fin(&self, trb: u64, ms: u64) -> Option<Fin> {
        let sonder = self.sonder.load(Ordering::Relaxed);
        let mut fin = None;
        self.signal.attendre_ou_sonder(sonder, ms, || {
            if sonder {
                self.lire_evenements();
            }
            fin = self.fins.prendre().remove(&trb);
            fin.is_some()
        });
        fin
    }

    fn commande(&self, parametre: u64, etat: u32, controle: u32) -> Option<Fin> {
        let trb = self.commandes.prendre().pousser(parametre, etat, controle);
        self.sonnette(0, 0);
        let f = self.attendre_fin(trb, 5000);
        if f.is_none() {
            crate::journal!("USB : commande {} sans réponse\n", (controle >> 10) & 0x3F);
        }
        f
    }

    /// Adresse d'un contexte (0 : contrôle d'entrée ou emplacement ; n : suivant) dans une page de contextes.
    fn ctx(&self, page: u64, n: u64) -> *mut u32 {
        (page + n * self.contexte) as *mut u32
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Appareils

pub struct Appareil {
    pub emplacement: u8,
    pub port_racine: u8,
    pub route: u32,
    pub profondeur: u8,
    pub vitesse: u8,
    /// Concentrateur parent (emplacement, port), s'il y en a un.
    pub parent: Option<(u8, u8)>,
    tt: (u8, u8),
    entree: (u64, u64),
    sortie: (u64, u64),
    ep0: Exclusif<(Anneau, (u64, u64))>,
    /// Anneaux des points bulk (pour msc), par DCI.
    pub anneaux: Verrou<BTreeMap<u8, Anneau>>,
    pub hub_ports: AtomicU8,
    pub description: Verrou<String>,
}

#[derive(Clone, Copy)]
pub struct Requete {
    pub type_requete: u8,
    pub requete: u8,
    pub valeur: u16,
    pub index: u16,
    pub longueur: u16,
}

impl Xhci {
    /// Transfert de contrôle sur le point 0 ; rend le code de fin et les données reçues.
    pub fn controle(&self, a: &Appareil, r: Requete, sortant: &[u8]) -> (u8, Vec<u8>) {
        let mut ep0 = a.ep0.prendre();
        let (anneau, tampon) = &mut *ep0;
        let entrant = r.type_requete & 0x80 != 0;
        let n = usize::from(r.longueur).min(4096);
        if !entrant && n > 0 {
            unsafe { core::ptr::copy_nonoverlapping(sortant.as_ptr(), tampon.1 as *mut u8, n.min(sortant.len())) };
        }
        let setup = u64::from(r.type_requete)
            | (u64::from(r.requete) << 8)
            | (u64::from(r.valeur) << 16)
            | (u64::from(r.index) << 32)
            | (u64::from(r.longueur) << 48);
        let trt = if n == 0 { 0 } else if entrant { 3 } else { 2 };
        anneau.pousser(setup, 8, (TRB_SETUP << 10) | (1 << 6) | (trt << 16));
        if n > 0 {
            anneau.pousser(tampon.0, n as u32, (TRB_DONNEES << 10) | if entrant { 1 << 16 } else { 0 });
        }
        let etat_entrant = n == 0 || !entrant;
        let trb = anneau.pousser(0, 0, (TRB_ETAT << 10) | IOC | if etat_entrant { 1 << 16 } else { 0 });
        self.sonnette(a.emplacement, 1);
        let fin = self.attendre_fin(trb, 2000);
        let code = fin.map_or(0, |f| f.code);
        if code != CC_SUCCES {
            // Point 0 arrêté (refus, erreur) : relancé à la suite de l'anneau.
            self.relancer_point(a.emplacement, 1, anneau);
            return (code, Vec::new());
        }
        let mut v = Vec::new();
        if entrant && n > 0 {
            v.extend_from_slice(unsafe { core::slice::from_raw_parts(tampon.1 as *const u8, n) });
        }
        (code, v)
    }

    /// Point arrêté sur erreur : remis en marche, à la position actuelle de son anneau.
    fn relancer_point(&self, emplacement: u8, dci: u8, anneau: &Anneau) {
        let cible = (u32::from(emplacement) << 24) | (u32::from(dci) << 16);
        self.commande(0, 0, (TRB_REINIT_POINT << 10) | cible);
        self.commande(anneau.position(), 0, (TRB_DEQUEUE << 10) | cible);
    }

    /// Transfert bulk de `octets` (au plus 64 Kio) depuis ou vers `tampon` (adresse physique, pages contiguës) ;
    /// rend la fin (code et octets non transférés).
    pub fn bulk(&self, a: &Appareil, dci: u8, tampon: u64, octets: u32, ms: u64) -> Option<Fin> {
        let trb = {
            let mut anneaux = a.anneaux.prendre();
            let anneau = anneaux.get_mut(&dci)?;
            // Un TRB par page (aucun ne franchit une frontière de 64 Kio).
            let mut fait = 0u32;
            loop {
                let adresse = tampon + u64::from(fait);
                let morceau = (4096 - (adresse % 4096) as u32).min(octets - fait);
                let dernier_morceau = fait + morceau >= octets;
                let trb = anneau.pousser(
                    adresse,
                    morceau,
                    (TRB_NORMAL << 10) | if dernier_morceau { IOC } else { CHAINE },
                );
                fait += morceau;
                if dernier_morceau {
                    break trb;
                }
            }
        };
        self.sonnette(a.emplacement, dci);
        let f = self.attendre_fin(trb, ms);
        if let Some(f) = f
            && f.code != CC_SUCCES
            && f.code != CC_COURT
        {
            let anneaux = a.anneaux.prendre();
            if let Some(anneau) = anneaux.get(&dci) {
                let position = anneau.position();
                drop(anneaux);
                let cible = (u32::from(a.emplacement) << 24) | (u32::from(dci) << 16);
                self.commande(0, 0, (TRB_REINIT_POINT << 10) | cible);
                self.commande(position, 0, (TRB_DEQUEUE << 10) | cible);
            }
        }
        f
    }

    /// Configure des points (contexte d'entrée préparé par `poser`) : « Configure Endpoint ».
    pub fn configurer_points(&self, a: &Appareil, points: &[(u8, u32, u16, u8, u16)]) -> bool {
        // (dci, genre, taille des paquets, intervalle, rafale)
        let e = a.entree.1;
        unsafe {
            core::ptr::write_bytes(e as *mut u8, 0, 4096);
            let mut ajoutes = 1u32;
            let mut max_dci = 1;
            // Contexte de l'emplacement repris de la sortie.
            core::ptr::copy_nonoverlapping(self.ctx(a.sortie.1, 0) as *const u8, self.ctx(e, 1) as *mut u8, self.contexte as usize);
            let mut anneaux = a.anneaux.prendre();
            for &(dci, genre, paquet, intervalle, rafale) in points {
                let Some(anneau) = Anneau::nouveau() else { return false };
                ajoutes |= 1 << dci;
                max_dci = max_dci.max(dci);
                let p = self.ctx(e, 1 + u64::from(dci));
                p.write(u32::from(intervalle) << 16);
                p.add(1).write((3 << 1) | (genre << 3) | (u32::from(rafale) << 8) | (u32::from(paquet) << 16));
                let pos = anneau.position();
                p.add(2).write(pos as u32);
                p.add(3).write((pos >> 32) as u32);
                let moyenne = if genre == 7 { u32::from(paquet) } else { 1024 };
                p.add(4).write(moyenne | if genre == 7 { u32::from(paquet) << 16 } else { 0 });
                anneaux.insert(dci, anneau);
            }
            drop(anneaux);
            let s = self.ctx(e, 1);
            s.write((s.read() & !(0x1F << 27)) | (u32::from(max_dci.max(1)) << 27));
            (e as *mut u32).add(1).write(ajoutes);
        }
        let f = self.commande(a.entree.0, 0, (TRB_CONFIGURER << 10) | (u32::from(a.emplacement) << 24));
        f.is_some_and(|f| f.code == CC_SUCCES)
    }

    /// Change le contexte de l'emplacement (concentrateur : nombre de ports, TT…) par « Configure Endpoint ».
    fn configurer_hub(&self, a: &Appareil, ports: u8, multi_tt: bool, ttt: u8) -> bool {
        let e = a.entree.1;
        unsafe {
            core::ptr::write_bytes(e as *mut u8, 0, 4096);
            core::ptr::copy_nonoverlapping(self.ctx(a.sortie.1, 0) as *const u8, self.ctx(e, 1) as *mut u8, self.contexte as usize);
            let s = self.ctx(e, 1);
            s.write(s.read() | (1 << 26) | if multi_tt { 1 << 25 } else { 0 });
            s.add(1).write((s.add(1).read() & 0x00FF_FFFF) | (u32::from(ports) << 24));
            if a.vitesse == 3 {
                s.add(2).write((s.add(2).read() & !(3 << 16)) | (u32::from(ttt) << 16));
            }
            (e as *mut u32).add(1).write(1);
        }
        let f = self.commande(a.entree.0, 0, (TRB_CONFIGURER << 10) | (u32::from(a.emplacement) << 24));
        f.is_some_and(|f| f.code == CC_SUCCES)
    }

    /// Ajoute une fonction HID servie depuis l'interruption, et demande ses premiers rapports.
    fn ajouter_hid(&self, a: &Appareil, dci: u8, clavier: bool) -> bool {
        let Some(tampons) = memoire::dma(1) else { return false };
        let Some(anneau) = a.anneaux.prendre().remove(&dci) else { return false };
        let source = usize::from(SOURCES.fetch_add(1, Ordering::Relaxed) % 7) + 1;
        let mut h = Hid { emplacement: a.emplacement, dci, clavier, source, anneau, precedent: [0; 8], _tampons: tampons };
        for i in 0..HID_FILE as u64 {
            h.anneau.pousser(tampons.0 + i * 64, 8, (TRB_NORMAL << 10) | IOC | (1 << 2));
        }
        self.hids.prendre().push(h);
        self.sonnette(a.emplacement, dci);
        true
    }

    /// Rapport d'un clavier ou d'une souris (depuis l'interruption) ; `false` : ce n'est pas un point HID.
    fn rapport_hid(&self, emplacement: u8, dci: u8, trb: u64, code: u8, reste: u32) -> bool {
        let mut hids = self.hids.prendre();
        let Some(h) = hids.iter_mut().find(|h| h.emplacement == emplacement && h.dci == dci) else { return false };
        let Some(tampon) = h.anneau.parametre(trb) else { return true };
        if code == CC_SUCCES || code == CC_COURT {
            let mut r = [0u8; 8];
            let n = 8usize.saturating_sub(reste as usize);
            unsafe { core::ptr::copy_nonoverlapping(memoire::ptr::<u8>(tampon), r.as_mut_ptr(), 8) };
            if h.clavier {
                clavier(h, &r);
            } else if n >= 3 {
                let molette = if n >= 4 { -i32::from(r[3] as i8) } else { 0 };
                entrees::souris(i32::from(r[1] as i8), i32::from(r[2] as i8), molette, r[0] & 7);
            }
            h.anneau.pousser(tampon, 8, (TRB_NORMAL << 10) | IOC | (1 << 2));
            self.sonnette(emplacement, dci);
        } else {
            crate::journal!("USB : rapport en erreur (code {}), emplacement {}\n", code, emplacement);
        }
        true
    }
}

/// Compare un rapport de clavier au précédent : touches appuyées et relâchées.
fn clavier(h: &mut Hid, r: &[u8; 8]) {
    if r[2..].iter().all(|&k| k == 1) {
        return; // trop de touches à la fois : rapport ignoré
    }
    let avant = h.precedent;
    for bit in 0..8 {
        let (a, b) = (avant[0] & (1 << bit) != 0, r[0] & (1 << bit) != 0);
        if a != b {
            entrees::touche(0xE0 + bit, b, h.source);
        }
    }
    for &k in &avant[2..] {
        if k > 3 && !r[2..].contains(&k) {
            entrees::touche(k, false, h.source);
        }
    }
    for &k in &r[2..] {
        if k > 3 && !avant[2..].contains(&k) {
            entrees::touche(k, true, h.source);
        }
    }
    h.precedent = *r;
}

// ---------------------------------------------------------------------------------------------------------------
// Démarrage du contrôleur

/// Reprend un contrôleur xHCI et lance sa tâche ; rend `false` s'il n'a pas pu démarrer.
pub fn init(f: &Fonction) -> bool {
    f.activer();
    // Intel 7 et 8 : tous les ports passent de l'EHCI au xHCI.
    if f.fabricant == 0x8086 && [0x1E31, 0x8C31, 0x9C31, 0x8CB1, 0x9CB1].contains(&f.modele) {
        f.ecrire32(0xD8, f.lire32(0xDC));
        f.ecrire32(0xD0, f.lire32(0xD4));
    }
    let Some(cap) = f.projeter(0) else { return false };
    let longueur = lire(cap, 0) & 0xFF;
    let op = cap + u64::from(longueur);
    let rt = cap + u64::from(lire(cap, 0x18) & !0x1F);
    let db = cap + u64::from(lire(cap, 0x14) & !3);
    let hcs1 = lire(cap, 4);
    let hcs2 = lire(cap, 8);
    let hcc1 = lire(cap, 0x10);
    let ports = (hcs1 >> 24) as u8;
    let emplacements = (hcs1 & 0xFF).min(64);
    let contexte = if hcc1 & 4 != 0 { 64 } else { 32 };

    // Capacités étendues : reprise au firmware, protocoles des ports.
    let mut usb3 = [0u64; 4];
    let mut p = u64::from(hcc1 >> 16) * 4;
    for _ in 0..64 {
        if p == 0 {
            break;
        }
        let c = cap + p;
        let v = lire(c, 0);
        match v & 0xFF {
            1 => {
                ecrire(c, 0, v | (1 << 24));
                if !attendre_reg(c, 0, 1 << 16, 0, 1000) {
                    ecrire(c, 0, lire(c, 0) & !(1 << 16));
                }
                ecrire(c, 4, (lire(c, 4) & 0x000E_1FEE) | 0xE000_0000);
            }
            2 if (v >> 24) >= 3 => {
                let w = lire(c, 8);
                let (debut, n) = ((w & 0xFF) as usize, ((w >> 8) & 0xFF) as usize);
                for port in debut..debut + n {
                    usb3[port / 64 % 4] |= 1 << (port % 64);
                }
            }
            _ => {}
        }
        let suivant = u64::from((v >> 8) & 0xFF) * 4;
        p = if suivant == 0 { 0 } else { p + suivant };
    }

    // Arrêt, réinitialisation.
    ecrire(op, 0, lire(op, 0) & !1);
    if !attendre_reg(op, 4, 1, 1, 100) {
        crate::journal!("USB : contrôleur xHCI qui ne s'arrête pas\n");
    }
    ecrire(op, 0, 2);
    horloge::attendre_us(1000);
    if !attendre_reg(op, 0, 2, 0, 1000) || !attendre_reg(op, 4, 1 << 11, 0, 1000) {
        crate::journal!("USB : contrôleur xHCI muet (réinitialisation)\n");
        return false;
    }
    if lire(op, 8) & 1 == 0 {
        crate::journal!("USB : pages de 4 Kio non gérées par le contrôleur\n");
        return false;
    }
    ecrire(op, 0x38, emplacements);
    let Some((dcbaa_phys, dcbaa)) = memoire::dma(1) else { return false };
    let travail = ((hcs2 >> 21) & 0x1F) << 5 | (hcs2 >> 27);
    if travail > 0 {
        let Some(liste) = memoire::dma(1) else { return false };
        for i in 0..u64::from(travail).min(512) {
            let Some(page) = memoire::dma(1) else { return false };
            unsafe { (liste.1 as *mut u64).add(i as usize).write(page.0) };
        }
        unsafe { (dcbaa as *mut u64).write(liste.0) };
    }
    ecrire64(op, 0x30, dcbaa_phys);
    let Some(commandes) = Anneau::nouveau() else { return false };
    ecrire64(op, 0x18, commandes.phys | 1);
    let Some((ev_phys, ev_virt)) = memoire::dma(1) else { return false };
    let Some((erst_phys, erst)) = memoire::dma(1) else { return false };
    unsafe {
        (erst as *mut u64).write(ev_phys);
        (erst as *mut u32).add(2).write(256);
    }
    ecrire(rt, 0x28, 1);
    ecrire64(rt, 0x38, ev_phys);
    ecrire64(rt, 0x30, erst_phys);

    let x = Arc::new(Xhci {
        numero: CONTROLEURS.prendre().len(),
        cap,
        op,
        rt,
        db,
        ports,
        contexte,
        dcbaa,
        commandes: Verrou::new(commandes),
        evenements: Verrou::new(Evenements { phys: ev_phys, virt: ev_virt, index: 0, cycle: 1 }),
        fins: Verrou::new(BTreeMap::new()),
        signal: Signal::new(),
        sonder: AtomicBool::new(true),
        ports_changes: [const { AtomicU64::new(0) }; 4],
        signal_ports: Signal::new(),
        hids: Verrou::new(Vec::new()),
        appareils: Exclusif::new(BTreeMap::new()),
        usb3,
    });
    let index = {
        let mut t = CONTROLEURS.prendre();
        t.push(x.clone());
        t.len() - 1
    };
    if f.interruption(interruption, index).is_some() {
        x.sonder.store(false, Ordering::Relaxed);
        ecrire(rt, 0x24, 1000); // modération : 250 µs
        ecrire(rt, 0x20, 3); // IMAN : IE
    }
    ecrire(op, 0, 1 | if x.sonder.load(Ordering::Relaxed) { 0 } else { 4 });
    if !attendre_reg(op, 4, 1, 0, 1000) {
        crate::journal!("USB : contrôleur xHCI qui ne démarre pas\n");
        return false;
    }
    let _ = x.cap;
    crate::journal!(
        "USB : contrôleur xHCI {}, {} ports, {} emplacements{}\n",
        x.numero,
        ports,
        emplacements,
        if x.sonder.load(Ordering::Relaxed) { ", sans interruption" } else { "" }
    );
    taches::lancer("usb", tache, index);
    if x.sonder.load(Ordering::Relaxed) {
        taches::lancer("usb-sondage", sondage, index);
    }
    true
}

/// Nombre de contrôleurs USB en marche.
pub fn nombre() -> usize {
    CONTROLEURS.prendre().len()
}

pub fn controleur(i: usize) -> Arc<Xhci> {
    CONTROLEURS.prendre()[i].clone()
}

fn sondage(i: usize) {
    let x = controleur(i);
    loop {
        x.lire_evenements();
        taches::dormir_ms(1);
    }
}

/// Tâche des branchements d'un contrôleur.
fn tache(i: usize) {
    let x = controleur(i);
    // Ports déjà occupés au démarrage (les alimentations peuvent mettre un instant).
    taches::dormir_ms(20);
    for port in 1..=x.ports {
        x.port_racine(port);
    }
    loop {
        x.signal_ports.attendre_que(250, || x.ports_changes.iter().any(|b| b.load(Ordering::Relaxed) != 0));
        for k in 0..4 {
            let bits = x.ports_changes[k].swap(0, Ordering::Relaxed);
            for b in 0..64 {
                if bits & (1 << b) != 0 && k * 64 + b >= 1 && k * 64 + b <= usize::from(x.ports) {
                    x.port_racine((k * 64 + b) as u8);
                }
            }
        }
        x.sonder_concentrateurs();
    }
}

impl Xhci {
    fn est_usb3(&self, port: u8) -> bool {
        self.usb3[usize::from(port) / 64 % 4] & (1 << (port % 64)) != 0
    }

    /// Un port racine a changé : branchement → énumération ; débranchement → appareils libérés.
    fn port_racine(&self, port: u8) {
        let r = self.portsc(port);
        let v = lire(self.op, r);
        ecrire(self.op, r, (v & PORT_NEUTRE) | (v & PORT_CHANGEMENTS));
        let present = v & 1 != 0;
        let deja = self.appareils.prendre().values().any(|a| a.port_racine == port && a.parent.is_none());
        if !present {
            if deja {
                self.detacher(|a| a.port_racine == port);
                crate::journal!("USB : débranché, port {}\n", port);
            }
            return;
        }
        if deja {
            return;
        }
        // Réinitialisation du port (USB 2 ; un port USB 3 s'active seul en général).
        if !(self.est_usb3(port) && v & 2 != 0) {
            let v = lire(self.op, r);
            ecrire(self.op, r, (v & PORT_NEUTRE) | (1 << 4));
            let debut = horloge::ms();
            while lire(self.op, r) & (1 << 21) == 0 && horloge::ms() - debut < 500 {
                taches::dormir_ms(1);
            }
            let v = lire(self.op, r);
            ecrire(self.op, r, (v & PORT_NEUTRE) | (v & PORT_CHANGEMENTS));
            taches::dormir_ms(10);
        }
        let v = lire(self.op, r);
        if v & 3 != 3 {
            return;
        }
        let vitesse = ((v >> 10) & 0xF) as u8;
        self.attacher(port, 0, 0, vitesse, None, (0, 0));
    }

    /// Libère les appareils pour lesquels `choix` est vrai, et ceux derrière eux.
    fn detacher(&self, choix: impl Fn(&Appareil) -> bool) {
        let mut a = self.appareils.prendre();
        let mut partir: Vec<u8> = a.values().filter(|x| choix(x)).map(|x| x.emplacement).collect();
        // Appareils derrière les concentrateurs qui partent.
        let mut k = 0;
        while k < partir.len() {
            let p = partir[k];
            for x in a.values() {
                if x.parent.is_some_and(|(h, _)| h == p) && !partir.contains(&x.emplacement) {
                    partir.push(x.emplacement);
                }
            }
            k += 1;
        }
        for e in partir {
            self.hids.prendre().retain(|h| h.emplacement != e);
            msc::detacher(self.numero, e);
            if let Some(app) = a.remove(&e) {
                self.commande(0, 0, (TRB_DESACTIVER_EMPLACEMENT << 10) | (u32::from(e) << 24));
                unsafe { (self.dcbaa as *mut u64).add(usize::from(e)).write(0) };
                drop(app);
            }
        }
    }

    /// Énumère un appareil : emplacement, adresse, descripteurs, configuration, pilote.
    fn attacher(&self, port: u8, route: u32, profondeur: u8, vitesse: u8, parent: Option<(u8, u8)>, tt: (u8, u8)) {
        let Some(f) = self.commande(0, 0, TRB_ACTIVER_EMPLACEMENT << 10) else { return };
        if f.code != CC_SUCCES || f.emplacement == 0 {
            crate::journal!("USB : plus d'emplacement libre (port {})\n", port);
            return;
        }
        let e = f.emplacement;
        let (Some(entree), Some(sortie), Some(anneau), Some(tampon)) = (memoire::dma(1), memoire::dma(1), Anneau::nouveau(), memoire::dma(1))
        else {
            return;
        };
        unsafe { (self.dcbaa as *mut u64).add(usize::from(e)).write(sortie.0) };
        let paquet: u16 = match vitesse {
            1 | 2 => 8,
            3 => 64,
            _ => 512,
        };
        unsafe {
            let i = entree.1 as *mut u32;
            i.add(1).write(3);
            let s = self.ctx(entree.1, 1);
            s.write(route | (u32::from(vitesse) << 20) | (1 << 27));
            s.add(1).write(u32::from(port) << 16);
            s.add(2).write(u32::from(tt.0) | (u32::from(tt.1) << 8));
            let p = self.ctx(entree.1, 2);
            p.add(1).write((3 << 1) | (4 << 3) | (u32::from(paquet) << 16));
            let pos = anneau.position();
            p.add(2).write(pos as u32);
            p.add(3).write((pos >> 32) as u32);
            p.add(4).write(8);
        }
        let a = Arc::new(Appareil {
            emplacement: e,
            port_racine: port,
            route,
            profondeur,
            vitesse,
            parent,
            tt,
            entree,
            sortie,
            ep0: Exclusif::new((anneau, tampon)),
            anneaux: Verrou::new(BTreeMap::new()),
            hub_ports: AtomicU8::new(0),
            description: Verrou::new(String::new()),
        });
        self.appareils.prendre().insert(e, a.clone());
        let ok = self.commande(entree.0, 0, (TRB_ADRESSE << 10) | (u32::from(e) << 24)).is_some_and(|f| f.code == CC_SUCCES);
        if !ok || !self.configurer(&a) {
            crate::journal!("USB : appareil muet, port {}\n", port);
            // L'emplacement reste pris (le port est occupé) ; rendu au débranchement.
        }
    }

    /// Descripteurs, configuration, pilotes.
    fn configurer(&self, a: &Arc<Appareil>) -> bool {
        let req = |t, r, v, i, l| Requete { type_requete: t, requete: r, valeur: v, index: i, longueur: l };
        let (code, d) = self.controle(a, req(0x80, 6, 0x0100, 0, 8), &[]);
        if code != CC_SUCCES || d.len() < 8 {
            return false;
        }
        if a.vitesse == 1 && d[7] != 8 && d[7] != 0 {
            // Full speed : taille annoncée des paquets du point 0 (Evaluate Context).
            unsafe {
                core::ptr::write_bytes(a.entree.1 as *mut u8, 0, 4096);
                (a.entree.1 as *mut u32).add(1).write(2);
                core::ptr::copy_nonoverlapping(self.ctx(a.sortie.1, 1) as *const u8, self.ctx(a.entree.1, 2) as *mut u8, self.contexte as usize);
                let p = self.ctx(a.entree.1, 2).add(1);
                p.write((p.read() & 0xFFFF) | (u32::from(d[7]) << 16));
            }
            self.commande(a.entree.0, 0, (TRB_EVALUER << 10) | (u32::from(a.emplacement) << 24));
        }
        let (code, dd) = self.controle(a, req(0x80, 6, 0x0100, 0, 18), &[]);
        if code != CC_SUCCES || dd.len() < 18 {
            return false;
        }
        let (fabricant, produit) = (u16::from_le_bytes([dd[8], dd[9]]), u16::from_le_bytes([dd[10], dd[11]]));
        let (code, c) = self.controle(a, req(0x80, 6, 0x0200, 0, 9), &[]);
        if code != CC_SUCCES || c.len() < 9 {
            return false;
        }
        let total = u16::from_le_bytes([c[2], c[3]]).min(4096);
        let (code, c) = self.controle(a, req(0x80, 6, 0x0200, 0, total), &[]);
        if code != CC_SUCCES || c.len() < 9 {
            return false;
        }
        let configuration = c[5];

        // Interfaces : (classe, sous-classe, protocole, numéro) et leurs points.
        struct Interface {
            classe: u32,
            numero: u8,
            points: Vec<(u8, u8, u16, u8, u8)>, // adresse, attributs, paquet, intervalle, rafale
        }
        let mut interfaces: Vec<Interface> = Vec::new();
        let mut i = 0;
        while i + 2 <= c.len() {
            let l = usize::from(c[i]);
            if l < 2 || i + l > c.len() {
                break;
            }
            match c[i + 1] {
                4 if l >= 9 && c[i + 3] == 0 => interfaces.push(Interface {
                    classe: u32::from(c[i + 5]) | (u32::from(c[i + 6]) << 8) | (u32::from(c[i + 7]) << 16),
                    numero: c[i + 2],
                    points: Vec::new(),
                }),
                5 if l >= 7 => {
                    if let Some(it) = interfaces.last_mut() {
                        it.points.push((c[i + 2], c[i + 3], u16::from_le_bytes([c[i + 4], c[i + 5]]) & 0x7FF, c[i + 6], 0));
                    }
                }
                0x30 if l >= 6 => {
                    if let Some(p) = interfaces.last_mut().and_then(|it| it.points.last_mut()) {
                        p.4 = c[i + 2];
                    }
                }
                _ => {}
            }
            i += l;
        }

        let mut points = Vec::new();
        let mut hids = Vec::new();
        let mut stockage = None;
        let mut hub = None;
        let mut noms = Vec::new();
        for it in &interfaces {
            match it.classe {
                0x01_01_03 | 0x02_01_03 => {
                    if let Some(p) = it.points.iter().find(|p| p.0 & 0x80 != 0 && p.1 & 3 == 3) {
                        let dci = 2 * (p.0 & 0xF) + 1;
                        points.push((dci, 7, p.2, self.intervalle(a.vitesse, p.3), 0));
                        let est_clavier = it.classe == 0x01_01_03;
                        hids.push((dci, est_clavier, it.numero));
                        noms.push(if est_clavier { "clavier" } else { "souris" });
                    }
                }
                0x50_06_08 if stockage.is_none() => {
                    let entree = it.points.iter().find(|p| p.0 & 0x80 != 0 && p.1 & 3 == 2);
                    let sortie = it.points.iter().find(|p| p.0 & 0x80 == 0 && p.1 & 3 == 2);
                    if let (Some(e), Some(s)) = (entree, sortie) {
                        let (de, ds) = (2 * (e.0 & 0xF) + 1, 2 * (s.0 & 0xF));
                        points.push((de, 6, e.2, 0, u16::from(e.4)));
                        points.push((ds, 2, s.2, 0, u16::from(s.4)));
                        stockage = Some((de, ds, it.numero));
                        noms.push("stockage");
                    }
                }
                c if c & 0xFF == 9 => {
                    hub = Some(c >> 16 == 2);
                    noms.push("concentrateur");
                }
                _ => {}
            }
        }
        let (code, _) = self.controle(a, req(0x00, 9, u16::from(configuration), 0, 0), &[]);
        if code != CC_SUCCES {
            return false;
        }
        if !points.is_empty() && !self.configurer_points(a, &points) {
            crate::journal!("USB : points refusés par le contrôleur\n");
            return false;
        }
        let lieu = if let Some((h, p)) = a.parent { alloc::format!("concentrateur {} port {}", h, p) } else { alloc::format!("port {}", a.port_racine) };
        let vitesse = ["?", "full speed", "low speed", "high speed", "SuperSpeed", "SuperSpeed+"].get(usize::from(a.vitesse)).copied().unwrap_or("?");
        let description = if noms.is_empty() {
            alloc::format!("appareil {:04x}:{:04x} sans pilote", fabricant, produit)
        } else {
            noms.join(" et ")
        };
        crate::journal!("USB : {}, {} ({}, {:04x}:{:04x})\n", description, lieu, vitesse, fabricant, produit);
        *a.description.prendre() = description;
        for (dci, est_clavier, interface) in hids {
            // Protocole « boot », sans répétition des rapports identiques.
            self.controle(a, req(0x21, 0x0B, 0, u16::from(interface), 0), &[]);
            if est_clavier {
                self.controle(a, req(0x21, 0x0A, 0, u16::from(interface), 0), &[]);
            }
            self.ajouter_hid(a, dci, est_clavier);
        }
        if let Some((de, ds, interface)) = stockage {
            msc::attacher(self, a.clone(), de, ds, interface);
        }
        if let Some(multi_tt) = hub {
            self.preparer_hub(a, multi_tt);
        }
        true
    }

    /// Intervalle d'un point d'interruption au format du contrôleur (2^n × 125 µs).
    fn intervalle(&self, vitesse: u8, b_interval: u8) -> u8 {
        if vitesse >= 3 {
            b_interval.clamp(1, 16) - 1
        } else {
            let ms = u32::from(b_interval.max(1));
            ((31 - ms.leading_zeros()) as u8 + 3).clamp(3, 10)
        }
    }

    // --- Concentrateurs (USB 2) ---

    fn preparer_hub(&self, a: &Arc<Appareil>, multi_tt: bool) {
        if a.vitesse >= 4 || a.profondeur >= 4 {
            crate::journal!("USB : concentrateur USB 3 ou trop profond, laissé de côté\n");
            return;
        }
        let req = |t, r, v, i, l| Requete { type_requete: t, requete: r, valeur: v, index: i, longueur: l };
        let (code, d) = self.controle(a, req(0xA0, 6, 0x2900, 0, 9), &[]);
        if code != CC_SUCCES || d.len() < 7 {
            return;
        }
        let ports = d[2].min(15);
        let attente = u64::from(d[5]) * 2;
        let ttt = ((u16::from_le_bytes([d[3], d[4]]) >> 5) & 3) as u8;
        if !self.configurer_hub(a, ports, multi_tt, ttt) {
            return;
        }
        for p in 1..=ports {
            self.controle(a, req(0x23, 3, 8, u16::from(p), 0), &[]); // PORT_POWER
        }
        taches::dormir_ms(attente.max(100));
        a.hub_ports.store(ports, Ordering::Relaxed);
        for p in 1..=ports {
            self.port_hub(a, p);
        }
    }

    fn etat_port_hub(&self, a: &Appareil, p: u8) -> Option<u32> {
        let (code, d) =
            self.controle(a, Requete { type_requete: 0xA3, requete: 0, valeur: 0, index: u16::from(p), longueur: 4 }, &[]);
        (code == CC_SUCCES && d.len() >= 4).then(|| u32::from_le_bytes([d[0], d[1], d[2], d[3]]))
    }

    fn port_hub(&self, a: &Arc<Appareil>, p: u8) {
        let req = |t, r, v, i, l| Requete { type_requete: t, requete: r, valeur: v, index: i, longueur: l };
        let Some(etat) = self.etat_port_hub(a, p) else { return };
        if etat & (1 << 16) != 0 {
            self.controle(a, req(0x23, 1, 16, u16::from(p), 0), &[]); // C_PORT_CONNECTION effacé
        }
        let occupe = self.appareils.prendre().values().any(|x| x.parent == Some((a.emplacement, p)));
        if etat & 1 == 0 {
            if occupe {
                self.detacher(|x| x.parent == Some((a.emplacement, p)));
                crate::journal!("USB : débranché, concentrateur {} port {}\n", a.emplacement, p);
            }
            return;
        }
        if occupe {
            return;
        }
        self.controle(a, req(0x23, 3, 4, u16::from(p), 0), &[]); // PORT_RESET
        let debut = horloge::ms();
        let mut etat = 0;
        while horloge::ms() - debut < 500 {
            taches::dormir_ms(10);
            etat = self.etat_port_hub(a, p).unwrap_or(0);
            if etat & (1 << 20) != 0 {
                break;
            }
        }
        self.controle(a, req(0x23, 1, 20, u16::from(p), 0), &[]); // C_PORT_RESET effacé
        taches::dormir_ms(10);
        if etat & 3 != 3 {
            return;
        }
        let vitesse = if etat & (1 << 9) != 0 {
            2
        } else if etat & (1 << 10) != 0 {
            3
        } else {
            1
        };
        let route = a.route | (u32::from(p.min(15)) << (4 * a.profondeur));
        // Appareil lent derrière un concentrateur high speed : ce concentrateur traduit ; sinon, la traduction
        // éventuelle du concentrateur est reprise.
        let tt = if vitesse < 3 && a.vitesse == 3 { (a.emplacement, p) } else { a.tt };
        self.attacher(a.port_racine, route, a.profondeur + 1, vitesse, Some((a.emplacement, p)), tt);
    }

    fn sonder_concentrateurs(&self) {
        let hubs: Vec<Arc<Appareil>> = self.appareils.prendre().values().filter(|a| a.hub_ports.load(Ordering::Relaxed) > 0).cloned().collect();
        for h in hubs {
            for p in 1..=h.hub_ports.load(Ordering::Relaxed) {
                if let Some(etat) = self.etat_port_hub(&h, p) {
                    let occupe = self.appareils.prendre().values().any(|x| x.parent == Some((h.emplacement, p)));
                    if (etat & 1 != 0) != occupe || etat & (1 << 16) != 0 {
                        self.port_hub(&h, p);
                    }
                }
            }
        }
    }
}

