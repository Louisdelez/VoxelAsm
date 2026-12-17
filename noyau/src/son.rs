//! Son : contrôleur Intel HD Audio (HDA), ou carte son virtio (`virtio-sound`, machines virtuelles).
//!
//! HDA : les codecs sont parcourus (CORB et RIRB), un chemin est réglé de chaque sortie branchée (haut-parleur,
//! ligne, casque) jusqu'à un convertisseur, et un flux de sortie joue en boucle un tampon de 8 périodes (48 kHz,
//! 16 bits, stéréo). Virtio : un flux de sortie réglé par la file de commande, des périodes posées sur la file
//! d'émission et rendues une fois jouées.
//!
//! Le moteur du monde mélange ses sons (et ceux des programmes) et les dépose dans un anneau ; une tâche de
//! pompe les recopie vers la carte, juste devant la lecture (silence s'il n'y a rien). Pas d'interruption : la
//! pompe se réveille toutes les 4 ms.

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::pci::Fonction;
use crate::verrou::Verrou;
use crate::{horloge, memoire, taches};

pub const FREQUENCE: u32 = 48_000;
/// Trames par période, et périodes du tampon cyclique (4096 trames, 85 ms).
const PERIODE: usize = 512;
const PERIODES: usize = 8;
const TRAMES: usize = PERIODE * PERIODES;
/// La pompe garde ce nombre de trames d'avance sur la lecture (32 ms).
const AVANCE: u64 = 1536;
/// L'anneau des producteurs : 1/4 de seconde.
const ANNEAU: usize = services::SON_ANNEAU;
/// Format du flux : 48 kHz, 16 bits, 2 voies.
const FORMAT: u16 = 0x0011;
const FLUX: u32 = 1;

struct Anneau {
    trames: Vec<[i16; 2]>,
    lu: u64,
    ecrit: u64,
}

static ANNEAU_SORTIE: Verrou<Option<Anneau>> = Verrou::new(None);
static PRESENT: AtomicBool = AtomicBool::new(false);
/// Trames jouées depuis le démarrage, et trames manquantes (silence ajouté faute de son).
static JOUEES: AtomicU64 = AtomicU64::new(0);
static MANQUEES: AtomicU64 = AtomicU64::new(0);

pub fn present() -> bool {
    PRESENT.load(Ordering::Acquire)
}

/// Place libre dans l'anneau (trames) ; 0 sans carte son.
pub fn place() -> usize {
    match ANNEAU_SORTIE.prendre().as_ref() {
        Some(a) => ANNEAU - (a.ecrit - a.lu) as usize,
        None => 0,
    }
}

/// Dépose des trames (gauche, droite) ; rend le nombre prises (l'anneau peut être plein).
pub fn ecrire(t: &[[i16; 2]]) -> usize {
    let mut g = ANNEAU_SORTIE.prendre();
    let Some(a) = g.as_mut() else { return 0 };
    let n = t.len().min(ANNEAU - (a.ecrit - a.lu) as usize);
    for &x in &t[..n] {
        a.trames[(a.ecrit % ANNEAU as u64) as usize] = x;
        a.ecrit += 1;
    }
    n
}

/// Prend `sortie.len()` trames de l'anneau (silence au-delà de ce qu'il a) ; compte jouées et manquées.
fn prendre_trames(sortie: &mut [[i16; 2]]) {
    let mut g = ANNEAU_SORTIE.prendre();
    let Some(a) = g.as_mut() else { return };
    let n = sortie.len();
    let dispo = ((a.ecrit - a.lu) as usize).min(n);
    for (k, x) in sortie.iter_mut().enumerate() {
        *x = if k < dispo {
            let v = a.trames[(a.lu % ANNEAU as u64) as usize];
            a.lu += 1;
            v
        } else {
            [0, 0]
        };
    }
    drop(g);
    JOUEES.fetch_add(dispo as u64, Ordering::Relaxed);
    MANQUEES.fetch_add((n - dispo) as u64, Ordering::Relaxed);
}

/// (trames jouées, trames manquées)
pub fn bilan() -> (u64, u64) {
    (JOUEES.load(Ordering::Relaxed), MANQUEES.load(Ordering::Relaxed))
}

// --- Contrôleur ---------------------------------------------------------------------------------------------------

struct Hda {
    base: u64,
    corb: (u64, u64),
    rirb: (u64, u64),
    corb_n: u16,
    rirb_n: u16,
    rirb_lu: u16,
}

fn l8(b: u64, r: u64) -> u8 {
    unsafe { ((b + r) as *const u8).read_volatile() }
}
fn l16(b: u64, r: u64) -> u16 {
    unsafe { ((b + r) as *const u16).read_volatile() }
}
fn l32(b: u64, r: u64) -> u32 {
    unsafe { ((b + r) as *const u32).read_volatile() }
}
fn e8(b: u64, r: u64, v: u8) {
    unsafe { ((b + r) as *mut u8).write_volatile(v) }
}
fn e16(b: u64, r: u64, v: u16) {
    unsafe { ((b + r) as *mut u16).write_volatile(v) }
}
fn e32(b: u64, r: u64, v: u32) {
    unsafe { ((b + r) as *mut u32).write_volatile(v) }
}

/// Attend que `condition` soit vraie (au plus `ms` millisecondes).
fn attendre(ms: u64, mut condition: impl FnMut() -> bool) -> bool {
    let debut = horloge::ms();
    while !condition() {
        if horloge::ms() - debut > ms {
            return false;
        }
        core::hint::spin_loop();
    }
    true
}

/// Taille d'un anneau CORB ou RIRB (registre de taille) : la plus grande permise.
fn taille_anneau(b: u64, r: u64) -> (u16, u8) {
    let cap = l8(b, r) >> 4;
    if cap & 4 != 0 {
        (256, 2)
    } else if cap & 2 != 0 {
        (16, 1)
    } else {
        (2, 0)
    }
}

impl Hda {
    /// Une commande à un codec ; rend la réponse.
    fn commande(&mut self, codec: u32, nid: u32, verbe: u32) -> Option<u32> {
        let b = self.base;
        let mot = (codec << 28) | ((nid & 0x7F) << 20) | (verbe & 0xF_FFFF);
        let wp = (l16(b, 0x48) & 0xFF).wrapping_add(1) % self.corb_n;
        unsafe { (self.corb.1 as *mut u32).add(usize::from(wp)).write_volatile(mot) };
        e16(b, 0x48, wp);
        let attendu = (self.rirb_lu + 1) % self.rirb_n;
        if !attendre(20, || l16(b, 0x58) & 0xFF == attendu) {
            return None;
        }
        self.rirb_lu = attendu;
        e8(b, 0x5D, 0x5); // réponses lues : le contrôleur reprend le CORB
        Some(unsafe { (self.rirb.1 as *const u32).add(usize::from(attendu) * 2).read_volatile() })
    }

    fn verbe(&mut self, c: u32, nid: u32, v: u32, donnee: u32) -> Option<u32> {
        self.commande(c, nid, (v << 8) | (donnee & 0xFF))
    }

    /// Verbe à 4 bits et donnée de 16 bits (format, gain).
    fn verbe4(&mut self, c: u32, nid: u32, v: u32, donnee: u32) -> Option<u32> {
        self.commande(c, nid, (v << 16) | (donnee & 0xFFFF))
    }

    fn parametre(&mut self, c: u32, nid: u32, p: u32) -> u32 {
        self.verbe(c, nid, 0xF00, p).unwrap_or(0)
    }

    /// Les entrées d'un nœud (liste de connexions).
    fn connexions(&mut self, c: u32, nid: u32) -> Vec<u32> {
        let p = self.parametre(c, nid, 0x0E);
        let (n, long) = (p & 0x7F, p & 0x80 != 0);
        let par = if long { 2 } else { 4 };
        let mut v = Vec::new();
        let mut i = 0;
        while i < n.min(32) {
            let r = self.verbe(c, nid, 0xF02, i).unwrap_or(0);
            for k in 0..par {
                if i + k < n {
                    let e = if long { (r >> (16 * k)) & 0xFFFF } else { (r >> (8 * k)) & 0xFF };
                    // Les plages (bit haut) ne sont pas suivies : rares, et seulement entre convertisseurs.
                    v.push(e & if long { 0x7FFF } else { 0x7F });
                }
            }
            i += par;
        }
        v
    }

    /// Un chemin d'un nœud jusqu'à un convertisseur de sortie : (nœud, entrée choisie) ; le dernier est le
    /// convertisseur.
    fn chemin(&mut self, c: u32, nid: u32, profondeur: u32, types: &[(u32, u32)]) -> Option<Vec<(u32, u32)>> {
        let genre = types.iter().find(|t| t.0 == nid)?.1;
        if genre == 0 {
            return Some(vec![(nid, 0)]);
        }
        if profondeur == 0 || !matches!(genre, 2..=4) {
            return None;
        }
        for (i, e) in self.connexions(c, nid).into_iter().enumerate() {
            if let Some(mut suite) = self.chemin(c, e, profondeur - 1, types) {
                suite.insert(0, (nid, i as u32));
                return Some(suite);
            }
        }
        None
    }

    /// Ouvre les amplificateurs d'un nœud (sortie, et entrée `entree`) à 0 dB.
    fn ouvrir_amplis(&mut self, c: u32, nid: u32, entree: u32) {
        let caps = self.parametre(c, nid, 0x09);
        if caps & (1 << 2) != 0 {
            let amp = if caps & (1 << 3) != 0 { self.parametre(c, nid, 0x12) } else { 0 };
            let amp = if amp == 0 { self.parametre(c, 1, 0x12) } else { amp };
            self.verbe4(c, nid, 0x3, 0xB000 | (amp & 0x7F));
        }
        if caps & (1 << 1) != 0 {
            let amp = if caps & (1 << 3) != 0 { self.parametre(c, nid, 0x0D) } else { 0 };
            self.verbe4(c, nid, 0x3, 0x7000 | ((entree & 0xF) << 8) | (amp & 0x7F));
        }
    }

    /// Règle les sorties du codec `c` ; rend leur description.
    fn regler_codec(&mut self, c: u32) -> Vec<String> {
        let mut faits = Vec::new();
        let racine = self.parametre(c, 0, 0x04);
        let (debut, n) = ((racine >> 16) & 0xFF, racine & 0xFF);
        for fg in debut..debut + n.min(8) {
            if self.parametre(c, fg, 0x05) & 0xFF != 1 {
                continue;
            }
            self.verbe(c, fg, 0x705, 0); // D0
            let w = self.parametre(c, fg, 0x04);
            let (wd, wn) = ((w >> 16) & 0xFF, (w & 0xFF).min(96));
            let types: Vec<(u32, u32)> = (wd..wd + wn).map(|nid| (nid, (self.parametre(c, nid, 0x09) >> 20) & 0xF)).collect();
            // Broches de sortie branchées (ligne, haut-parleur, casque) ; à défaut, toute broche de sortie.
            let mut broches: Vec<(u32, u32)> = Vec::new();
            let mut autres: Vec<(u32, u32)> = Vec::new();
            for &(nid, t) in &types {
                if t != 4 || self.parametre(c, nid, 0x0C) & (1 << 4) == 0 {
                    continue;
                }
                let conf = self.verbe(c, nid, 0xF1C, 0).unwrap_or(0);
                let (liaison, appareil) = (conf >> 30, (conf >> 20) & 0xF);
                if liaison != 1 && appareil <= 2 {
                    broches.push((nid, appareil));
                } else {
                    autres.push((nid, appareil));
                }
            }
            if broches.is_empty() {
                broches = autres;
            }

            for (broche, appareil) in broches {
                let Some(chemin) = self.chemin(c, broche, 5, &types) else { continue };
                for &(nid, entree) in &chemin {
                    self.verbe(c, nid, 0x705, 0);
                    if self.connexions(c, nid).len() > 1 {
                        self.verbe(c, nid, 0x701, entree);
                    }
                    self.ouvrir_amplis(c, nid, entree);
                }
                let pincaps = self.parametre(c, broche, 0x0C);
                self.verbe(c, broche, 0x707, 0x40 | if appareil == 2 { 0x80 } else { 0 });
                if pincaps & (1 << 16) != 0 {
                    self.verbe(c, broche, 0x70C, 0x02); // EAPD
                }
                let dac = chemin.last().unwrap().0;
                self.verbe(c, dac, 0x706, FLUX << 4);
                self.verbe4(c, dac, 0x2, u32::from(FORMAT));
                let nom = match appareil {
                    0 => "ligne",
                    1 => "haut-parleur",
                    2 => "casque",
                    _ => "sortie",
                };
                faits.push(format!("{} {} -> convertisseur {}", nom, broche, dac));
            }
        }
        faits
    }
}

/// Démarre le contrôleur HDA `f` ; rend une description pour le journal.
pub fn init(f: &Fonction) -> Option<String> {
    if present() {
        return None;
    }
    f.activer();
    let b = f.projeter(0)?;
    // Remise à zéro du contrôleur, puis sortie de remise à zéro ; les codecs se signalent.
    e32(b, 0x08, l32(b, 0x08) & !1);
    if !attendre(100, || l32(b, 0x08) & 1 == 0) {
        return Some(String::from("le contrôleur ne se remet pas à zéro"));
    }
    horloge::attendre_us(100);
    e32(b, 0x08, l32(b, 0x08) | 1);
    if !attendre(100, || l32(b, 0x08) & 1 == 1) {
        return Some(String::from("le contrôleur ne démarre pas"));
    }
    horloge::attendre_us(1000);
    let codecs = l16(b, 0x0E);
    let gcap = l16(b, 0x00);
    let (entrees, sorties) = (u64::from((gcap >> 8) & 0xF), (gcap >> 12) & 0xF);
    if codecs == 0 || sorties == 0 {
        return Some(format!("pas de codec ou pas de flux de sortie (codecs {codecs:#x}, flux {sorties})"));
    }
    // CORB et RIRB.
    let (Some(corb), Some(rirb), Some(bdl), Some(tampon)) = (memoire::dma(1), memoire::dma(1), memoire::dma(1), memoire::dma((TRAMES as u64 * 4).div_ceil(4096)))
    else {
        return Some(String::from("pas de mémoire"));
    };
    e8(b, 0x4C, 0);
    e8(b, 0x5C, 0);
    attendre(10, || l8(b, 0x4C) & 2 == 0 && l8(b, 0x5C) & 2 == 0);
    let (corb_n, cs) = taille_anneau(b, 0x4E);
    let (rirb_n, rs) = taille_anneau(b, 0x5E);
    e8(b, 0x4E, (l8(b, 0x4E) & !3) | cs);
    e8(b, 0x5E, (l8(b, 0x5E) & !3) | rs);
    e32(b, 0x40, corb.0 as u32);
    e32(b, 0x44, (corb.0 >> 32) as u32);
    e32(b, 0x50, rirb.0 as u32);
    e32(b, 0x54, (rirb.0 >> 32) as u32);
    // Pointeur de lecture du CORB remis à zéro (bit 15, puis relâché), pointeur d'écriture du RIRB aussi.
    e16(b, 0x4A, 1 << 15);
    attendre(10, || l16(b, 0x4A) & (1 << 15) != 0);
    e16(b, 0x4A, 0);
    attendre(10, || l16(b, 0x4A) & (1 << 15) == 0);
    e16(b, 0x48, 0);
    e16(b, 0x58, 1 << 15);
    e16(b, 0x5A, 0xFF);
    e8(b, 0x4C, 2);
    // RIRB en marche, avec l'état « réponses » (sans interruption : elles sont coupées au niveau global). Sans
    // lui, certains contrôleurs s'arrêtent au bout de 255 réponses.
    e8(b, 0x5C, 3);
    let mut h = Hda { base: b, corb, rirb, corb_n, rirb_n, rirb_lu: 0 };
    let mut sorties_faites = Vec::new();
    let mut ids = Vec::new();
    for c in 0..15u32 {
        if codecs & (1 << c) == 0 {
            continue;
        }
        let id = h.parametre(c, 0, 0x00);
        ids.push(format!("{:04x}:{:04x}", id >> 16, id & 0xFFFF));
        sorties_faites.extend(h.regler_codec(c));
    }
    if sorties_faites.is_empty() {
        return Some(format!("codec {} sans sortie utilisable", ids.join(" ")));
    }
    // Le tampon cyclique et sa liste de descripteurs.
    for i in 0..PERIODES {
        let d = (bdl.1 + i as u64 * 16) as *mut u32;
        let adresse = tampon.0 + (i * PERIODE * 4) as u64;
        unsafe {
            d.write_volatile(adresse as u32);
            d.add(1).write_volatile((adresse >> 32) as u32);
            d.add(2).write_volatile((PERIODE * 4) as u32);
            d.add(3).write_volatile(0);
        }
    }
    let sd = 0x80 + entrees * 0x20;
    e8(b, sd, 1);
    attendre(10, || l8(b, sd) & 1 == 1);
    e8(b, sd, 0);
    attendre(10, || l8(b, sd) & 1 == 0);
    e32(b, sd + 0x08, (TRAMES * 4) as u32);
    e16(b, sd + 0x0C, (PERIODES - 1) as u16);
    e16(b, sd + 0x12, FORMAT);
    e32(b, sd + 0x18, bdl.0 as u32);
    e32(b, sd + 0x1C, (bdl.0 >> 32) as u32);
    e8(b, sd + 2, (FLUX << 4) as u8);
    e8(b, sd + 3, 0x1C); // états effacés
    *ANNEAU_SORTIE.prendre() = Some(Anneau { trames: vec![[0; 2]; ANNEAU], lu: 0, ecrit: 0 });
    e8(b, sd, 2); // en marche
    // L'adresse du flux et du tampon pour la pompe.
    *POMPE.prendre() = Some((b + sd, tampon.1));
    PRESENT.store(true, Ordering::Release);
    taches::lancer("son", pompe, 0);
    Some(format!("Intel HD Audio, codec {}, {}, 48 kHz stéréo", ids.join(" "), sorties_faites.join(", ")))
}

static POMPE: Verrou<Option<(u64, u64)>> = Verrou::new(None);

/// Garde le tampon du contrôleur rempli juste devant la position de lecture.
fn pompe(_: usize) {
    let (sd, tampon) = loop {
        if let Some(p) = *POMPE.prendre() {
            break p;
        }
        taches::dormir_ms(1);
    };
    let t = tampon as *mut [i16; 2];
    let mut dernier = 0u64;
    let mut joue = 0u64;
    let mut ecrit = 0u64;
    let mut avant = horloge::ns();
    loop {
        let pos = u64::from(l32(sd, 0x04)) / 4 % TRAMES as u64;
        // La position ne dit que le reste modulo le tampon : réveillée en retard (un seul cœur chargé), la pompe
        // compte les tours entiers d'après l'horloge.
        let maintenant = horloge::ns();
        let selon_horloge = (maintenant - avant) * u64::from(FREQUENCE) / 1_000_000_000;
        avant = maintenant;
        let mut pas = (pos + TRAMES as u64 - dernier) % TRAMES as u64;
        while pas + TRAMES as u64 / 2 < selon_horloge {
            pas += TRAMES as u64;
        }
        joue += pas;
        dernier = pos;
        if ecrit < joue {
            ecrit = joue; // en retard : on reprend à la lecture
        }
        let jusqu_a = joue + AVANCE;
        if ecrit < jusqu_a {
            let n = (jusqu_a - ecrit) as usize;
            let mut morceau = [[0i16; 2]; AVANCE as usize];
            prendre_trames(&mut morceau[..n]);
            for (k, &x) in morceau[..n].iter().enumerate() {
                unsafe { t.add(((ecrit + k as u64) % TRAMES as u64) as usize).write_volatile(x) };
            }
            ecrit = jusqu_a;
        }
        taches::dormir_ms(4);
    }
}

// --- Virtio ------------------------------------------------------------------------------------------------------

/// Codes des commandes virtio-sound.
const PCM_INFO: u32 = 0x0100;
const PCM_REGLER: u32 = 0x0101;
const PCM_PREPARER: u32 = 0x0102;
const PCM_DEMARRER: u32 = 0x0104;
const S_OK: u32 = 0x8000;
/// Format S16 et fréquence 48 kHz dans les listes de l'appareil.
const FMT_S16: u8 = 5;
const RATE_48000: u8 = 7;
/// Périodes posées d'avance sur la file d'émission (3 × 512 trames, 32 ms).
const EN_VOL: u16 = 3;

/// Envoie une commande sur la file de commande et attend la réponse (`reponse` : octets rendus par l'appareil).
fn commande(file: &mut crate::virtio::File, page: (u64, u64), requete: &[u32], reponse: usize) -> Option<u32> {
    let p = page.1 as *mut u32;
    for (k, &m) in requete.iter().enumerate() {
        unsafe { p.add(k).write_volatile(m) };
    }
    let r = (requete.len() * 4) as u64;
    file.descripteur(0, page.0, r as u32, false, Some(1));
    file.descripteur(1, page.0 + 512, reponse as u32, true, None);
    file.poser(0);
    let ok = attendre(200, || file.rendue().is_some());
    ok.then(|| unsafe { ((page.1 + 512) as *const u32).read_volatile() })
}

pub fn init_virtio(f: &Fonction) -> Option<String> {
    if present() {
        return None;
    }
    let a = match crate::virtio::Appareil::ouvrir(f) {
        Ok(a) => a,
        Err(e) => return Some(format!("virtio-sound : {e}")),
    };
    let flux = a.config32(4);
    let (Ok(mut ctl), Ok(tx)) = (a.file(0, 4), a.file(2, 2 * PERIODES as u16)) else {
        return Some(String::from("virtio-sound : files absentes"));
    };
    a.demarrer();
    let (Some(page), Some(tampons)) = (memoire::dma(1), memoire::dma(PERIODES as u64)) else {
        return Some(String::from("pas de mémoire"));
    };
    // Le premier flux de sortie qui sait jouer du 16 bits stéréo à 48 kHz.
    let n = flux.min(8);
    if commande(&mut ctl, page, &[PCM_INFO, 0, n, 32], 4 + 32 * n as usize) != Some(S_OK) {
        return Some(format!("virtio-sound : pas d'informations sur les flux ({flux} flux)"));
    }
    let info = |k: u32, o: u64| unsafe { ((page.1 + 512 + 4 + 32 * u64::from(k) + o) as *const u8).read_volatile() };
    let info64 = |k: u32, o: u64| unsafe { ((page.1 + 512 + 4 + 32 * u64::from(k) + o) as *const u64).read_unaligned() };
    let Some(id) = (0..n).find(|&k| {
        info(k, 24) == 0 && info64(k, 8) & (1 << FMT_S16) != 0 && info64(k, 16) & (1 << RATE_48000) != 0 && (info(k, 25)..=info(k, 26)).contains(&2)
    }) else {
        return Some(format!("virtio-sound : pas de flux de sortie 48 kHz stéréo ({flux} flux)"));
    };
    let periode = (PERIODE * 4) as u32;
    let regler = [PCM_REGLER, id, periode * PERIODES as u32, periode, 0, 2 | u32::from(FMT_S16) << 8 | u32::from(RATE_48000) << 16];
    if commande(&mut ctl, page, &regler, 4) != Some(S_OK) || commande(&mut ctl, page, &[PCM_PREPARER, id], 4) != Some(S_OK) {
        return Some(String::from("virtio-sound : réglage refusé"));
    }
    *ANNEAU_SORTIE.prendre() = Some(Anneau { trames: vec![[0; 2]; ANNEAU], lu: 0, ecrit: 0 });
    // Chaque période dans sa page : numéro du flux, trames, puis (à 3072) l'état rendu par l'appareil.
    for k in 0..PERIODES as u64 {
        unsafe { ((tampons.1 + 4096 * k) as *mut u32).write_volatile(id) };
    }
    let mut p = PompeVirtio { tx, tampons, prochaine: 0 };
    for _ in 0..EN_VOL {
        p.poser();
    }
    if commande(&mut ctl, page, &[PCM_DEMARRER, id], 4) != Some(S_OK) {
        return Some(String::from("virtio-sound : départ refusé"));
    }
    *POMPE_VIRTIO.prendre() = Some(p);
    PRESENT.store(true, Ordering::Release);
    taches::lancer("son", pompe_virtio, 0);
    Some(format!("virtio-sound, flux {id} sur {flux}, 48 kHz stéréo"))
}

struct PompeVirtio {
    tx: crate::virtio::File,
    tampons: (u64, u64),
    prochaine: u64,
}

impl PompeVirtio {
    /// Remplit la période suivante depuis l'anneau et la pose sur la file d'émission.
    fn poser(&mut self) {
        let k = self.prochaine % PERIODES as u64;
        self.prochaine += 1;
        let mut t = [[0i16; 2]; PERIODE];
        prendre_trames(&mut t);
        let d = (self.tampons.1 + 4096 * k + 4) as *mut [i16; 2];
        for (i, &x) in t.iter().enumerate() {
            unsafe { d.add(i).write_volatile(x) };
        }
        let (phys, tete) = (self.tampons.0 + 4096 * k, 2 * k as u16);
        self.tx.descripteur(tete, phys, 4 + (PERIODE * 4) as u32, false, Some(tete + 1));
        self.tx.descripteur(tete + 1, phys + 3072, 8, true, None);
        self.tx.poser(tete);
    }
}

static POMPE_VIRTIO: Verrou<Option<PompeVirtio>> = Verrou::new(None);

/// Chaque période rendue (jouée) est remplacée par la suivante.
fn pompe_virtio(_: usize) {
    let mut p = loop {
        if let Some(p) = POMPE_VIRTIO.prendre().take() {
            break p;
        }
        taches::dormir_ms(1);
    };
    loop {
        while p.tx.rendue().is_some() {}
        while p.tx.en_vol() < EN_VOL {
            p.poser();
        }
        taches::dormir_ms(4);
    }
}

/// Un ton d'essai (option `test-son`) : `hz` pendant `ms` millisecondes (sinus calculé en entiers).
pub fn ton(hz: u32, ms: u32) {
    let n = (FREQUENCE as u64 * u64::from(ms) / 1000) as usize;
    let mut phase = 0u32; // un tour = 2^32
    let pas = ((u64::from(hz) << 32) / u64::from(FREQUENCE)) as u32;
    let mut lot = Vec::with_capacity(1024);
    let mut faits = 0;
    while faits < n {
        lot.clear();
        for _ in 0..1024.min(n - faits) {
            let v = sinus(phase) / 4;
            lot.push([v, v]);
            phase = phase.wrapping_add(pas);
        }
        let mut k = 0;
        while k < lot.len() {
            k += ecrire(&lot[k..]);
            if k < lot.len() {
                taches::dormir_ms(5);
            }
        }
        faits += lot.len();
    }
}

/// Sinus d'une phase (un tour = 2^32), sur 16 bits : parabole de Bhaskara, en entiers.
fn sinus(phase: u32) -> i16 {
    // x dans [0, 2^16) pour une demi-période ; sin(πx) ≈ 16 x (1 − x) / (5 − 4 x (1 − x)).
    let demi = phase >> 31;
    let x = i64::from((phase << 1) >> 16); // 0..65536
    let p = x * (65536 - x) >> 16; // x(1−x), échelle 2^16 (max 16384)
    let v = (16 * p * 32767) / (5 * 65536 - 4 * p);
    let v = v.clamp(0, 32767) as i16;
    if demi == 0 { v } else { -v }
}
