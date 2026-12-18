//! Démarrer Linux dans le caisson : le protocole de démarrage x86 (noyau `bzImage`, entrée 64 bits), comme le
//! ferait un chargeur. La page zéro (`boot_params`) est en 0x7000, la ligne de commande en 0x20000, le noyau
//! à son adresse préférée, le disque mémoire (`initrd`) en haut de la mémoire ; la carte de la mémoire (e820)
//! dit ce que l'invité peut utiliser. Le processeur part en mode 64 bits, RSI = la page zéro.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::carte::CarteReseau;
use super::disque::{CarteDisque, Disque};
use super::pc::{Console, Pc};
use super::{Depart, Fin, Invite, Memoire, Vue};
use crate::horloge;

const PAGE_ZERO: u64 = 0x7000;
const LIGNE: u64 = 0x20000;
const MIO: u64 = 1 << 20;

fn l16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn l32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn l64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// L'écran de l'invité : une mémoire d'image (32 bits par point, rouge en 16, vert en 8, bleu en 0) en haut de
/// sa mémoire, réservée dans sa carte e820 et annoncée comme celle d'un firmware (`screen_info`, type VESA) :
/// Linux s'en sert seul (`simpledrm` ou `simplefb`, puis la console `fbcon`).
pub const ECRAN_LARGEUR: u64 = appels::caisson::ECRAN_LARGEUR as u64;
pub const ECRAN_HAUTEUR: u64 = appels::caisson::ECRAN_HAUTEUR as u64;
pub const ECRAN_OCTETS: u64 = ECRAN_LARGEUR * ECRAN_HAUTEUR * 4;

/// L'adresse de la mémoire d'image d'un invité de `ram` octets (alignée sur 2 Mio).
pub fn adresse_ecran(ram: u64) -> u64 {
    (ram - ECRAN_OCTETS) & !(2 * MIO - 1)
}

/// Place le noyau, le disque mémoire et la ligne de commande dans la mémoire de l'invité ; rend son départ.
/// Avec `ecran`, une mémoire d'image ([`adresse_ecran`]).
pub fn charger(m: &Memoire, image: &[u8], initrd: &[u8], ligne: &str, ecran: bool) -> Result<Depart, String> {
    if image.len() < 0x1000 || &image[0x202..0x206] != b"HdrS" {
        return Err(String::from("pas un noyau Linux (bzImage)"));
    }
    let version = l16(image, 0x206);
    if version < 0x020C || l16(image, 0x236) & 1 == 0 {
        return Err(format!("protocole de demarrage {version:#x} sans entree 64 bits"));
    }
    let secteurs = match image[0x1F1] {
        0 => 4,
        n => usize::from(n),
    };
    let debut_pm = (secteurs + 1) * 512;
    let pm = image.get(debut_pm..).ok_or("noyau tronque")?;
    let relogeable = image[0x234] != 0;
    let preferee = l64(image, 0x258);
    let init_size = u64::from(l32(image, 0x260));
    let adresse = if relogeable && preferee >= MIO { preferee } else { MIO };
    let taille = m.taille();
    // Linux ne voit comme mémoire que ce qui est sous l'écran.
    let ram = if ecran { adresse_ecran(taille) } else { taille };
    let fin_noyau = adresse + init_size.max(pm.len() as u64);
    if fin_noyau + initrd.len() as u64 + 8 * MIO > ram {
        return Err(format!("memoire trop petite ({} Mio) pour ce noyau et son disque memoire", ram / MIO));
    }
    if !m.ecrire(adresse, pm) {
        return Err(String::from("noyau hors de la memoire"));
    }

    // La page zéro : l'entête du noyau recopiée, puis ce que le chargeur remplit.
    let mut bp = vec_zero(4096);
    let fin_entete = (0x202 + usize::from(image[0x201])).min(0x280);
    bp[0x1F1..fin_entete].copy_from_slice(&image[0x1F1..fin_entete]);
    bp[0x210] = 0xFF; // chargeur inconnu
    bp[0x211] |= 0x01 | 0x80; // chargé haut, tas utilisable
    bp[0x224..0x226].copy_from_slice(&(0xFE00u16 - 0x200).to_le_bytes());
    // Ligne de commande.
    let max_ligne = l32(image, 0x238) as usize;
    let mut l = ligne.as_bytes().to_vec();
    l.truncate(max_ligne.saturating_sub(1).max(255));
    l.push(0);
    m.ecrire(LIGNE, &l);
    bp[0x228..0x22C].copy_from_slice(&(LIGNE as u32).to_le_bytes());
    // Disque mémoire, en haut de la mémoire (sous la limite du noyau).
    if !initrd.is_empty() {
        let max = u64::from(l32(image, 0x22C)) + 1;
        let haut = ram.min(max).min(1 << 32);
        let a = (haut - initrd.len() as u64) & !0xFFF;
        if a < fin_noyau {
            return Err(String::from("disque memoire trop gros"));
        }
        m.ecrire(a, initrd);
        bp[0x218..0x21C].copy_from_slice(&(a as u32).to_le_bytes());
        bp[0x21C..0x220].copy_from_slice(&(initrd.len() as u32).to_le_bytes());
    }
    // La carte de la mémoire (e820) : 1 = utilisable, 2 = réservée.
    let mut carte: Vec<(u64, u64, u32)> = alloc::vec![(0, 0x9FC00, 1), (0x9FC00, 0x400, 2), (0xF0000, 0x10000, 2), (MIO, ram - MIO, 1)];
    if ecran {
        carte.push((ram, taille - ram, 2));
        // screen_info : mémoire d'image linéaire (VIDEO_TYPE_VLFB), x8r8g8b8.
        bp[0x0F] = 0x23;
        bp[0x12..0x14].copy_from_slice(&(ECRAN_LARGEUR as u16).to_le_bytes());
        bp[0x14..0x16].copy_from_slice(&(ECRAN_HAUTEUR as u16).to_le_bytes());
        bp[0x16..0x18].copy_from_slice(&32u16.to_le_bytes());
        bp[0x18..0x1C].copy_from_slice(&(ram as u32).to_le_bytes());
        bp[0x1C..0x20].copy_from_slice(&(((taille - ram) >> 16) as u32).to_le_bytes());
        bp[0x24..0x26].copy_from_slice(&((ECRAN_LARGEUR * 4) as u16).to_le_bytes());
        bp[0x26..0x2E].copy_from_slice(&[8, 16, 8, 8, 8, 0, 0, 0]);
    }
    for (i, (debut, taille, genre)) in carte.iter().enumerate() {
        let o = 0x2D0 + 20 * i;
        bp[o..o + 8].copy_from_slice(&debut.to_le_bytes());
        bp[o + 8..o + 16].copy_from_slice(&taille.to_le_bytes());
        bp[o + 16..o + 20].copy_from_slice(&genre.to_le_bytes());
    }
    bp[0x1E8] = carte.len() as u8;
    m.ecrire(PAGE_ZERO, &bp);

    let (cr3, gdt) = m.preparer_long();
    Ok(Depart { rip: adresse + 0x200, rsp: 0x8000, rsi: PAGE_ZERO, cr3, gdt })
}

fn vec_zero(n: usize) -> Vec<u8> {
    alloc::vec![0u8; n]
}

/// La ligne de commande de Linux dans le caisson : consoles sur l'écran et sur le port série, ni ACPI ni APIC ;
/// le bus PCI par les ports 0xCF8/0xCFC ; le clavier PS/2 sans souris.
pub const LIGNE_BASE: &str = "console=tty0 console=ttyS0,115200 earlyprintk=serial,ttyS0,115200 acpi=off noapic nolapic pci=conf1 \
    tsc=reliable nokaslr i8042.noaux i8042.nopnp panic=-1 rdinit=/init";

/// Un Linux qui tourne dans un caisson ; il s'arrête quand on le lâche.
pub struct Caisson {
    pub console: Arc<Console>,
    /// Une carte réseau est branchée sur le pont.
    pub reseau: bool,
    /// Son disque : ses demandes, pour le programme.
    pub disque: Option<Arc<Disque>>,
    /// Sa mémoire, pour lire son écran (à [`adresse_ecran`]).
    pub memoire: Vue,
    pub ecran: u64,
}

impl Caisson {
    /// Copie l'image de son écran ([`ECRAN_LARGEUR`] × [`ECRAN_HAUTEUR`] points de 32 bits).
    pub fn image(&self, sortie: &mut [u8]) -> bool {
        sortie.len() as u64 == ECRAN_OCTETS && self.memoire.lire(self.ecran, sortie)
    }
}

impl Drop for Caisson {
    fn drop(&mut self) {
        self.console.arreter.store(true, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Démarre Linux dans une tâche à lui (`memoire` octets) ; rend sa console. Avec `journal`, tout ce qu'il écrit
/// va aussi au journal du noyau, et sa fin. Avec `reseau`, une carte réseau branchée sur le pont (s'il y a une
/// carte sur la machine).
/// Avec `disque` (octets), un disque dont les demandes vont au programme ([`Caisson::disque`]).
pub fn demarrer(
    image: Vec<u8>,
    initrd: Vec<u8>,
    ligne: String,
    memoire: u64,
    journal: bool,
    reseau: bool,
    disque: Option<u64>,
) -> Result<Caisson, String> {
    let mut invite = Invite::nouveau(memoire).map_err(String::from)?;
    // L'invité lit le même TSC que l'hôte : sa fréquence, déjà mesurée par le noyau, lui évite de l'étalonner
    // (avec la minuterie émulée, chaque lecture sort vers l'hôte et l'étalonnage échoue).
    let ligne = format!("{ligne} tsc_early_khz={}", horloge::tsc_hz() / 1000);
    let depart = charger(&invite.memoire, &image, &initrd, &ligne, true)?;
    let ecran = adresse_ecran(invite.memoire.taille());
    let memoire = invite.memoire.vue();
    drop((image, initrd));
    invite.demarrer_long(&depart);
    let console = Console::nouvelle();
    let carte = if reseau { crate::reseau::brancher() } else { None };
    if let Some(p) = &carte {
        let m = p.mac;
        journal!(
            "Caisson : carte reseau {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} branchee sur le pont\n",
            m[0], m[1], m[2], m[3], m[4], m[5]
        );
    }
    let reseau = carte.is_some();
    let carte = carte.map(|p| CarteReseau::nouvelle(p, invite.memoire.vue()));
    let disque = disque.map(|octets| Disque::nouveau(octets, console.clone()));
    let carte_disque = disque.as_ref().map(|d| CarteDisque::nouvelle(d.clone(), invite.memoire.vue()));
    let pc = Pc::nouveau(console.clone(), journal, carte, carte_disque);
    let tache = Box::into_raw(Box::new((invite, pc, console.clone())));
    crate::taches::lancer_flottant("caisson", tourner, tache as usize);
    Ok(Caisson { console, reseau, disque, memoire, ecran })
}

/// Lit un fichier du système (`/SYSTEME/…`).
pub fn fichier(chemin: &str) -> Option<Vec<u8>> {
    let (v, c) = crate::processus::resoudre(chemin).ok()?;
    v.lire(&c).ok()
}

/// L'essai de l'option `test-linux` : Linux démarre, son programme init fait son essai (`voxel.essai`) et éteint.
pub fn essai() {
    let (Some(image), Some(initrd)) = (fichier("/SYSTEME/CAISSON/LINUX.BIN"), fichier("/SYSTEME/CAISSON/INITRD.IMG")) else {
        journal!("Caisson : pas de Linux dans /SYSTEME/CAISSON\n");
        return;
    };
    journal!("Caisson : Linux {} Kio, disque memoire {} Kio\n", image.len() / 1024, initrd.len() / 1024);
    let ligne = format!("{LIGNE_BASE} voxel.essai");
    match demarrer(image, initrd, ligne, 256 * MIO, true, true, None) {
        // Lâché, le caisson s'arrêterait : on attend la fin de Linux.
        Ok(c) => {
            while !c.console.fini.load(core::sync::atomic::Ordering::Acquire) {
                crate::taches::dormir_ms(100);
            }
        }
        Err(e) => journal!("Caisson : Linux ne peut pas demarrer ({})\n", e),
    }
}

fn tourner(arg: usize) {
    let (mut invite, mut pc, console) = *unsafe { Box::from_raw(arg as *mut (Invite, Pc, Arc<Console>)) };
    let debut = horloge::ns();
    let fin = invite.tourner(&mut pc);
    let s = (horloge::ns() - debut) / 1_000_000_000;
    let raison = match (&fin, pc.redemarrage) {
        (_, true) => String::from("redemarrage demande"),
        (Fin::Arret, _) => String::from("arrete"),
        (Fin::Panne(p), _) => format!("panne : {p}"),
    };
    journal!("Caisson : Linux s'est arrete apres {} s, {} sorties ({})\n", s, invite.sorties(), raison);
    // Ses périphériques (qui voient sa mémoire), puis sa mémoire, sont rendus avant qu'on le dise fini.
    drop(pc);
    drop(invite);
    console.fini.store(true, core::sync::atomic::Ordering::Release);
    console.signal.signaler();
}
