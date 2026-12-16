//! Tables ACPI : la liste des tables (RSDT ou XSDT), la MADT (cœurs, contrôleurs d'interruptions), la FADT
//! (gestion de l'alimentation, minuterie PM), la HPET, et la valeur de `\_S5` (extinction) lue dans la DSDT.
//!
//! Pas encore d'interpréteur AML : `\_S5` est retrouvé en cherchant son nom suivi d'un paquet dans le code AML,
//! ce qui suffit sur la grande majorité des machines (et dans QEMU).

extern crate alloc;

use alloc::vec::Vec;

use crate::memoire;
use crate::verrou::UneFois;

/// Une adresse au format ACPI (Generic Address Structure).
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct Adresse {
    /// 0 : mémoire, 1 : ports d'entrée-sortie.
    pub espace: u8,
    pub largeur: u8,
    pub adresse: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Cpu {
    pub apic: u32,
    pub actif: bool,
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)]
pub struct IoApic {
    pub id: u8,
    pub adresse: u64,
    pub gsi_base: u32,
}

/// Redirection d'une interruption ISA (Interrupt Source Override).
#[derive(Clone, Copy, Debug)]
pub struct Redirection {
    pub irq: u8,
    pub gsi: u32,
    pub drapeaux: u16,
}

#[derive(Debug, Default)]
pub struct Fadt {
    pub sci: u16,
    pub smi_cmd: u32,
    pub acpi_enable: u8,
    pub pm1a_evt: u32,
    pub pm1b_evt: u32,
    pub pm1a_cnt: u32,
    pub pm1b_cnt: u32,
    pub pm_tmr: u32,
    pub pm1_evt_len: u8,
    pub gpe0: u32,
    pub gpe0_len: u8,
    pub gpe1: u32,
    pub gpe1_len: u8,
    pub tmr_32: bool,
    pub reinit: Option<(Adresse, u8)>,
    pub materiel_reduit: bool,
    /// Registre CMOS du siècle (0 : aucun).
    pub siecle: u8,
    pub dsdt: u64,
}

pub struct Acpi {
    pub revision: u8,
    pub oem: [u8; 6],
    pub tables: Vec<([u8; 4], u64, u32)>,
    pub cpus: Vec<Cpu>,
    pub ioapics: Vec<IoApic>,
    pub redirections: Vec<Redirection>,
    pub apic_local: u64,
    pub fadt: Option<Fadt>,
    pub hpet: Option<u64>,
    pub s5: Option<(u8, u8)>,
}

static ACPI: UneFois<Acpi> = UneFois::new();

pub fn acpi() -> Option<&'static Acpi> {
    ACPI.lire()
}

fn octets(phys: u64, n: usize) -> &'static [u8] {
    unsafe { core::slice::from_raw_parts(memoire::ptr::<u8>(phys), n) }
}

fn u16_(t: &[u8], o: usize) -> u16 {
    t.get(o..o + 2).map_or(0, |b| u16::from_le_bytes(b.try_into().unwrap()))
}
fn u32_(t: &[u8], o: usize) -> u32 {
    t.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()))
}
fn u64_(t: &[u8], o: usize) -> u64 {
    t.get(o..o + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()))
}
fn adresse(t: &[u8], o: usize) -> Adresse {
    Adresse { espace: t.get(o).copied().unwrap_or(0), largeur: t.get(o + 1).copied().unwrap_or(0), adresse: u64_(t, o + 4) }
}

fn somme_juste(t: &[u8]) -> bool {
    t.iter().fold(0u8, |s, &o| s.wrapping_add(o)) == 0
}

/// Une table entière à partir de son adresse physique, si sa longueur et sa somme sont plausibles.
fn table(phys: u64) -> Option<&'static [u8]> {
    if phys == 0 {
        return None;
    }
    let longueur = u32_(octets(phys, 8), 4) as usize;
    if !(36..=16 << 20).contains(&longueur) {
        return None;
    }
    let t = octets(phys, longueur);
    somme_juste(t).then_some(t)
}

impl Acpi {
    pub fn table(&self, signature: &[u8; 4]) -> Option<&'static [u8]> {
        self.tables.iter().find(|t| &t.0 == signature).and_then(|t| table(t.1))
    }
}

/// Lit les tables à partir de la RSDP (adresse physique).
pub fn init(rsdp: u64) -> Option<&'static Acpi> {
    if rsdp == 0 {
        return None;
    }
    let r = octets(rsdp, 36);
    if &r[..8] != b"RSD PTR " || !somme_juste(&r[..20]) {
        return None;
    }
    let revision = r[15];
    let (racine, largeur) = if revision >= 2 && u64_(r, 24) != 0 { (u64_(r, 24), 8) } else { (u64::from(u32_(r, 16)), 4) };
    let racine = table(racine)?;
    let mut a = Acpi {
        revision,
        oem: r[9..15].try_into().unwrap(),
        tables: Vec::new(),
        cpus: Vec::new(),
        ioapics: Vec::new(),
        redirections: Vec::new(),
        apic_local: 0xFEE0_0000,
        fadt: None,
        hpet: None,
        s5: None,
    };
    let mut o = 36;
    while o + largeur <= racine.len() {
        let p = if largeur == 8 { u64_(racine, o) } else { u64::from(u32_(racine, o)) };
        if let Some(t) = table(p) {
            a.tables.push((t[..4].try_into().unwrap(), p, t.len() as u32));
        }
        o += largeur;
    }
    if let Some(m) = a.table(b"APIC") {
        a.lire_madt(m);
    }
    if let Some(f) = a.table(b"FACP") {
        a.fadt = Some(lire_fadt(f));
    }
    if let Some(h) = a.table(b"HPET") {
        let g = adresse(h, 40);
        if g.espace == 0 && g.adresse != 0 {
            a.hpet = Some(g.adresse);
        }
    }
    if let Some(f) = &a.fadt {
        a.s5 = table(f.dsdt).and_then(chercher_s5);
        if a.s5.is_none() {
            a.s5 = a.tables.iter().filter(|t| &t.0 == b"SSDT").filter_map(|t| table(t.1)).find_map(chercher_s5);
        }
    }
    Some(ACPI.poser(a))
}

impl Acpi {
    fn lire_madt(&mut self, m: &[u8]) {
        self.apic_local = u64::from(u32_(m, 36));
        let mut o = 44;
        while o + 2 <= m.len() {
            let (genre, longueur) = (m[o], m[o + 1] as usize);
            if longueur < 2 || o + longueur > m.len() {
                break;
            }
            let e = &m[o..o + longueur];
            match genre {
                0 if longueur >= 8 => {
                    let drapeaux = u32_(e, 4);
                    if drapeaux & 3 != 0 {
                        self.cpus.push(Cpu { apic: u32::from(e[3]), actif: drapeaux & 1 != 0 });
                    }
                }
                9 if longueur >= 16 => {
                    let drapeaux = u32_(e, 8);
                    let apic = u32_(e, 4);
                    if drapeaux & 3 != 0 && !self.cpus.iter().any(|c| c.apic == apic) {
                        self.cpus.push(Cpu { apic, actif: drapeaux & 1 != 0 });
                    }
                }
                1 if longueur >= 12 => {
                    self.ioapics.push(IoApic { id: e[2], adresse: u64::from(u32_(e, 4)), gsi_base: u32_(e, 8) })
                }
                2 if longueur >= 10 => {
                    self.redirections.push(Redirection { irq: e[3], gsi: u32_(e, 4), drapeaux: u16_(e, 8) })
                }
                5 if longueur >= 12 => self.apic_local = u64_(e, 4),
                _ => {}
            }
            o += longueur;
        }
    }
}

fn lire_fadt(f: &[u8]) -> Fadt {
    let drapeaux = u32_(f, 112);
    let mut r = Fadt {
        sci: u16_(f, 46),
        smi_cmd: u32_(f, 48),
        acpi_enable: f.get(52).copied().unwrap_or(0),
        pm1a_evt: u32_(f, 56),
        pm1b_evt: u32_(f, 60),
        pm1a_cnt: u32_(f, 64),
        pm1b_cnt: u32_(f, 68),
        pm_tmr: u32_(f, 76),
        pm1_evt_len: f.get(88).copied().unwrap_or(0),
        gpe0: u32_(f, 80),
        gpe0_len: f.get(92).copied().unwrap_or(0),
        gpe1: u32_(f, 84),
        gpe1_len: f.get(93).copied().unwrap_or(0),
        tmr_32: drapeaux & (1 << 8) != 0,
        reinit: None,
        materiel_reduit: drapeaux & (1 << 20) != 0,
        siecle: f.get(108).copied().unwrap_or(0),
        dsdt: u64::from(u32_(f, 40)),
    };
    if f.len() >= 129 && drapeaux & (1 << 10) != 0 {
        r.reinit = Some((adresse(f, 116), f[128]));
    }
    // Champs 64 bits (ACPI 2.0 et plus) quand ils sont remplis, en ports d'entrée-sortie.
    let x = |o: usize, ancien: u32| -> u32 {
        let g = adresse(f, o);
        if f.len() >= o + 12 && g.espace == 1 && g.adresse != 0 && g.adresse <= 0xFFFF { g.adresse as u32 } else { ancien }
    };
    if f.len() >= 148 && u64_(f, 140) != 0 {
        r.dsdt = u64_(f, 140);
    }
    r.pm1a_evt = x(148, r.pm1a_evt);
    r.pm1b_evt = x(160, r.pm1b_evt);
    r.pm1a_cnt = x(172, r.pm1a_cnt);
    r.pm1b_cnt = x(184, r.pm1b_cnt);
    r.pm_tmr = x(208, r.pm_tmr);
    r.gpe0 = x(220, r.gpe0);
    r.gpe1 = x(232, r.gpe1);
    r
}

/// `\_S5` : SLP_TYPa et SLP_TYPb, cherchés dans le code AML (`Name (_S5, Package () { a, b, … })`).
fn chercher_s5(t: &[u8]) -> Option<(u8, u8)> {
    let aml = t.get(36..)?;
    let mut i = 0;
    while i + 4 < aml.len() {
        if &aml[i..i + 4] == b"_S5_" && i >= 1 && (aml[i - 1] == 0x08 || (i >= 2 && aml[i - 1] == b'\\' && aml[i - 2] == 0x08)) {
            let mut p = i + 4;
            if *aml.get(p)? != 0x12 {
                i += 1;
                continue;
            }
            p += 1;
            // Longueur du paquet : 1 à 4 octets (les 2 bits hauts du premier donnent le nombre d'octets en plus).
            p += 1 + (*aml.get(p)? >> 6) as usize;
            p += 1; // nombre d'éléments
            let valeur = |p: &mut usize| -> Option<u8> {
                let o = *aml.get(*p)?;
                *p += 1;
                Some(match o {
                    0x0A => {
                        *p += 1;
                        *aml.get(*p - 1)?
                    }
                    0x00 => 0,
                    0x01 => 1,
                    0xFF => 0xFF,
                    0x0B => {
                        *p += 2;
                        *aml.get(*p - 2)?
                    }
                    _ => return None,
                })
            };
            let a = valeur(&mut p)?;
            let b = valeur(&mut p).unwrap_or(0);
            return Some((a & 7, b & 7));
        }
        i += 1;
    }
    None
}
