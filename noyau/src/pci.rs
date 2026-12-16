//! Bus PCI et PCI Express : liste des fonctions, registres de configuration, zones de registres (BAR),
//! interruptions par message (MSI-X, sinon MSI).
//!
//! L'espace de configuration est lu en mémoire (PCI Express, table ACPI MCFG), sinon par les ports 0xCF8/0xCFC
//! (ancienne machine : 256 premiers octets seulement, ce qui suffit pour les capacités usuelles). Tous les bus du
//! segment 0 sont parcourus.

extern crate alloc;

use alloc::vec::Vec;

use crate::verrou::{UneFois, Verrou};
use crate::{acpi, coeurs, cpu, interruptions, memoire};

#[derive(Clone, Copy)]
pub struct Fonction {
    pub bus: u8,
    pub appareil: u8,
    pub fonction: u8,
    pub fabricant: u16,
    pub modele: u16,
    /// Classe, sous-classe et interface (0x010802 : NVMe…).
    pub classe: u32,
    /// Registres de configuration en mémoire (PCI Express), sinon 0.
    config: u64,
}

struct Ecam {
    base: u64,
    premier: u8,
    dernier: u8,
}

static ECAM: UneFois<Ecam> = UneFois::new();
static FONCTIONS: UneFois<Vec<Fonction>> = UneFois::new();
static PORTS: Verrou<()> = Verrou::new(());

fn config_ecam(bus: u8, appareil: u8, fonction: u8) -> u64 {
    match ECAM.lire() {
        Some(e) if bus >= e.premier && bus <= e.dernier => {
            e.base + ((u64::from(bus - e.premier) << 20) | (u64::from(appareil) << 15) | (u64::from(fonction) << 12))
        }
        _ => 0,
    }
}

fn adresse_port(f: &Fonction, registre: u16) -> u32 {
    0x8000_0000 | (u32::from(f.bus) << 16) | (u32::from(f.appareil) << 11) | (u32::from(f.fonction) << 8) | (u32::from(registre) & 0xFC)
}

impl Fonction {
    fn nue(bus: u8, appareil: u8, fonction: u8) -> Fonction {
        Fonction { bus, appareil, fonction, fabricant: 0, modele: 0, classe: 0, config: config_ecam(bus, appareil, fonction) }
    }

    pub fn lire32(&self, registre: u16) -> u32 {
        if self.config != 0 {
            unsafe { ((self.config + u64::from(registre & !3)) as *const u32).read_volatile() }
        } else if registre < 256 {
            let _g = PORTS.prendre();
            unsafe {
                cpu::sortie32(0xCF8, adresse_port(self, registre));
                cpu::entree32(0xCFC)
            }
        } else {
            0xFFFF_FFFF
        }
    }

    pub fn ecrire32(&self, registre: u16, v: u32) {
        if self.config != 0 {
            unsafe { ((self.config + u64::from(registre & !3)) as *mut u32).write_volatile(v) };
        } else if registre < 256 {
            let _g = PORTS.prendre();
            unsafe {
                cpu::sortie32(0xCF8, adresse_port(self, registre));
                cpu::sortie32(0xCFC, v);
            }
        }
    }

    pub fn lire16(&self, registre: u16) -> u16 {
        (self.lire32(registre) >> ((registre & 2) * 8)) as u16
    }

    pub fn lire8(&self, registre: u16) -> u8 {
        (self.lire32(registre) >> ((registre & 3) * 8)) as u8
    }

    /// Écrit 16 bits sans toucher aux 16 autres du même mot (sauf les bits d'état « effacés en écrivant 1 » du
    /// registre d'état, laissés à 0 quand on écrit la commande).
    pub fn ecrire16(&self, registre: u16, v: u16) {
        let decalage = (registre & 2) * 8;
        let mut mot = self.lire32(registre);
        if registre & !3 == 4 {
            mot &= 0xFFFF; // registre d'état : ne rien effacer par mégarde
        }
        mot = (mot & !(0xFFFF << decalage)) | (u32::from(v) << decalage);
        self.ecrire32(registre, mot);
    }

    pub fn nom(&self) -> &'static str {
        nom_classe(self.classe)
    }

    /// Accès à la mémoire et maîtrise du bus permis, anciennes interruptions (INTx) coupées.
    pub fn activer(&self) {
        let c = self.lire16(4);
        self.ecrire16(4, c | 0x2 | 0x4 | 0x400);
    }

    /// Zone de registres `n` (0 à 5) : (adresse physique, taille), si c'est une zone en mémoire attribuée.
    pub fn zone(&self, n: u16) -> Option<(u64, u64)> {
        let r = 0x10 + 4 * n;
        let bas = self.lire32(r);
        if bas & 1 != 0 {
            return None; // ports d'entrée-sortie
        }
        let large = (bas >> 1) & 3 == 2;
        let haut = if large { self.lire32(r + 4) } else { 0 };
        let adresse = (u64::from(haut) << 32) | u64::from(bas & !0xF);
        if adresse == 0 {
            return None;
        }
        // Taille : toute la zone à 1, relue, puis remise ; décodage de la mémoire coupé pendant ce temps.
        let commande = self.lire16(4);
        self.ecrire16(4, commande & !0x2);
        self.ecrire32(r, 0xFFFF_FFFF);
        let masque_bas = self.lire32(r) & !0xF;
        self.ecrire32(r, bas);
        let mut masque = u64::from(masque_bas) | 0xFFFF_FFFF_0000_0000;
        if large {
            self.ecrire32(r + 4, 0xFFFF_FFFF);
            masque = (u64::from(self.lire32(r + 4)) << 32) | u64::from(masque_bas);
            self.ecrire32(r + 4, haut);
        }
        self.ecrire16(4, commande);
        let taille = (!masque).wrapping_add(1);
        (taille != 0).then_some((adresse, taille))
    }

    /// Projette la zone de registres `n` (sans cache) et rend son adresse virtuelle.
    pub fn projeter(&self, n: u16) -> Option<u64> {
        let (adresse, taille) = self.zone(n)?;
        Some(memoire::projeter_es(adresse, taille, memoire::Cache::Aucun))
    }

    /// Position d'une capacité dans l'espace de configuration.
    pub fn capacite(&self, id: u8) -> Option<u16> {
        if self.lire16(6) & 0x10 == 0 {
            return None;
        }
        let mut p = u16::from(self.lire8(0x34) & 0xFC);
        for _ in 0..48 {
            if p < 0x40 {
                return None;
            }
            if self.lire8(p) == id {
                return Some(p);
            }
            p = u16::from(self.lire8(p + 1) & 0xFC);
        }
        None
    }

    /// Interruption par message : un vecteur alloué, `f(arg)` appelée à chaque interruption, dirigée vers le
    /// premier cœur. MSI-X (entrée 0, les autres masquées) si l'appareil l'a, sinon MSI. `None` : ni l'un ni
    /// l'autre (le pilote lit alors ses registres régulièrement).
    pub fn interruption(&self, f: fn(usize), arg: usize) -> Option<u8> {
        let msix = self.capacite(0x11);
        let msi = self.capacite(0x05);
        if msix.is_none() && msi.is_none() {
            return None;
        }
        let vecteur = interruptions::allouer(f, arg)?;
        let apic = coeurs::coeur(0).map_or(0, |c| c.apic);
        let adresse = 0xFEE0_0000u32 | ((apic & 0xFF) << 12);
        if let Some(c) = msix {
            let controle = self.lire16(c + 2);
            let entrees = u64::from(controle & 0x7FF) + 1;
            let table = self.lire32(c + 4);
            let (base, _) = self.zone((table & 7) as u16)?;
            let t = memoire::projeter_es(base + u64::from(table & !7), entrees * 16, memoire::Cache::Aucun) as *mut u32;
            self.ecrire16(c + 2, controle | 0xC000); // en marche, tout masqué le temps du réglage
            unsafe {
                for i in 0..entrees as usize {
                    t.add(i * 4 + 3).write_volatile(1);
                }
                t.write_volatile(adresse);
                t.add(1).write_volatile(0);
                t.add(2).write_volatile(u32::from(vecteur));
                t.add(3).write_volatile(0);
            }
            self.ecrire16(c + 2, (controle | 0x8000) & !0x4000);
        } else if let Some(c) = msi {
            let controle = self.lire16(c + 2);
            self.ecrire32(c + 4, adresse);
            let donnees = if controle & 0x80 != 0 {
                self.ecrire32(c + 8, 0);
                c + 0xC
            } else {
                c + 8
            };
            self.ecrire16(donnees, u16::from(vecteur));
            if controle & 0x100 != 0 {
                let masque = if controle & 0x80 != 0 { c + 0x10 } else { c + 0xC };
                self.ecrire32(masque, 0);
            }
            self.ecrire16(c + 2, (controle & !0x70) | 1); // un seul message, en marche
        }
        Some(vecteur)
    }
}

/// Parcourt les bus ; à faire une fois, après l'ACPI.
pub fn init(a: Option<&acpi::Acpi>) -> &'static [Fonction] {
    if let Some(m) = a.and_then(|a| a.table(b"MCFG")) {
        // Entrées de 16 octets après l'en-tête (36 octets) et 8 octets réservés ; segment 0 seulement.
        let mut o = 44;
        while o + 16 <= m.len() {
            let base = u64::from_le_bytes(m[o..o + 8].try_into().unwrap());
            let segment = u16::from_le_bytes([m[o + 8], m[o + 9]]);
            let (premier, dernier) = (m[o + 10], m[o + 11]);
            if segment == 0 && base != 0 && dernier >= premier {
                let taille = (u64::from(dernier - premier) + 1) << 20;
                let v = memoire::projeter_es(base + (u64::from(premier) << 20), taille, memoire::Cache::Aucun);
                ECAM.poser(Ecam { base: v, premier, dernier });
                break;
            }
            o += 16;
        }
    }
    let mut liste = Vec::new();
    for bus in 0..=255u8 {
        for appareil in 0..32u8 {
            let f0 = Fonction::nue(bus, appareil, 0);
            if f0.lire16(0) == 0xFFFF {
                continue;
            }
            let multiple = f0.lire8(0x0E) & 0x80 != 0;
            for fonction in 0..if multiple { 8 } else { 1 } {
                let mut f = Fonction::nue(bus, appareil, fonction);
                let id = f.lire32(0);
                if id & 0xFFFF == 0xFFFF {
                    continue;
                }
                f.fabricant = id as u16;
                f.modele = (id >> 16) as u16;
                f.classe = f.lire32(8) >> 8;
                liste.push(f);
            }
        }
    }
    FONCTIONS.poser(liste)
}

pub fn ecam() -> bool {
    ECAM.lire().is_some()
}

fn nom_classe(c: u32) -> &'static str {
    match c >> 8 {
        0x0101 => "contrôleur IDE",
        0x0106 if c & 0xFF == 1 => "contrôleur SATA (AHCI)",
        0x0106 => "contrôleur SATA",
        0x0108 if c & 0xFF == 2 => "contrôleur NVMe",
        0x0100 | 0x0104 | 0x0107 => "contrôleur de stockage",
        0x0200 => "carte réseau Ethernet",
        0x0280 => "carte réseau sans fil",
        0x0300 => "carte graphique (VGA)",
        0x0302 | 0x0380 => "carte graphique",
        0x0401 => "carte son",
        0x0403 => "carte son (HD Audio)",
        0x0600 => "pont hôte",
        0x0601 => "pont ISA (LPC)",
        0x0604 => "pont PCI",
        0x0780 | 0x0700 => "contrôleur de communication",
        0x0805 => "lecteur de cartes SD",
        0x0C03 => match c & 0xFF {
            0x00 => "contrôleur USB 1 (UHCI)",
            0x10 => "contrôleur USB 1 (OHCI)",
            0x20 => "contrôleur USB 2 (EHCI)",
            0x30 => "contrôleur USB 3 (xHCI)",
            0x40 => "contrôleur USB 4",
            _ => "contrôleur USB",
        },
        0x0C05 => "contrôleur SMBus",
        0x0C80 | 0x1180 => "capteurs",
        0x0880 | 0x0800 => "périphérique système",
        _ => match c >> 16 {
            0x01 => "stockage",
            0x02 => "réseau",
            0x03 => "affichage",
            0x04 => "multimédia",
            0x06 => "pont",
            0x0C => "bus série",
            _ => "autre",
        },
    }
}
