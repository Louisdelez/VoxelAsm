//! Les périphériques d'un PC simple, émulés pour l'invité : deux contrôleurs d'interruptions 8259 en cascade,
//! la minuterie 8254 (canal 0 : interruption 0 ; canal 2 et port 0x61 : l'étalonnage du TSC par Linux), le
//! port série 16550 (COM1, interruption 4 : la console du caisson), l'horloge CMOS (date de l'hôte) et le
//! contrôleur du clavier (absent, sauf sa commande de redémarrage), et la boîte d'échange du caisson (ports
//! `0x5F0`–`0x5F7`, `appels::caisson::BOITE`) par laquelle Linux demande des fichiers. Un bus PCI (accès par
//! les ports `0xCF8`/`0xCFC`) porte un pont vers l'hôte et, si le caisson a le réseau, la carte virtio-net
//! ([`super::carte`], appareil 3, interruption 11), s'il a un disque, la carte virtio-blk ([`super::disque`],
//! appareil 4, interruption 10). Les autres ports répondent « rien ».

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::Bus;
use super::clavier::I8042;
use super::carte::{self, CarteReseau};
use super::disque::{self, CarteDisque};
use crate::horloge;
use crate::taches::{self, Signal};
use crate::verrou::Verrou;

const BOITE: u16 = appels::caisson::BOITE;
const ECHANGE_MAX: usize = appels::caisson::ECHANGE_MAX;

/// Fréquence de la minuterie 8254.
const PIT_HZ: u64 = 1_193_182;

/// La console du caisson : ce que l'invité écrit sur son port série, ce qu'on lui tape.
pub struct Console {
    pub sortie: Verrou<VecDeque<u8>>,
    pub entree: Verrou<VecDeque<u8>>,
    /// Les touches du clavier PS/2 (codes du jeu 1), pour l'écran graphique.
    pub clavier: Verrou<VecDeque<u8>>,
    /// Arrêter l'invité (demandé par l'hôte).
    pub arreter: AtomicBool,
    /// Octets écrits par l'invité depuis son départ.
    pub ecrits: AtomicU64,
    /// L'invité s'est arrêté.
    pub fini: AtomicBool,
    /// Sonne quand l'invité écrit, demande un échange ou s'arrête.
    pub signal: Signal,
    pub echange: Verrou<Echange>,
}

/// La boîte d'échange : une demande de l'invité à la fois, et sa réponse.
#[derive(Default)]
pub struct Echange {
    /// La demande que l'invité écrit.
    demande: Vec<u8>,
    /// Envoyée, pas encore prise par le programme du caisson.
    envoyee: Option<Vec<u8>>,
    /// Prise : sa réponse est attendue (numéro de la demande).
    prise: Option<u64>,
    /// Numéro de la demande en cours (une demande effacée ne reçoit pas la réponse d'une ancienne).
    numero: u64,
    reponse: Vec<u8>,
    lu: usize,
    prete: bool,
}

impl Echange {
    /// La demande envoyée, si elle tient dans `capacite` octets.
    pub fn prendre(&mut self, capacite: usize) -> Result<Vec<u8>, usize> {
        match self.envoyee.take() {
            Some(d) if d.len() > capacite => {
                let n = d.len();
                self.envoyee = Some(d);
                Err(n)
            }
            Some(d) => {
                self.prise = Some(self.numero);
                Ok(d)
            }
            None => Err(0),
        }
    }

    /// La réponse à la demande prise ; faux s'il n'y en a pas (ou si l'invité l'a abandonnée).
    pub fn repondre(&mut self, r: Vec<u8>) -> bool {
        if self.prise.take() != Some(self.numero) {
            return false;
        }
        self.reponse = r;
        self.lu = 0;
        self.prete = true;
        true
    }

    fn effacer(&mut self) {
        self.demande.clear();
        self.envoyee = None;
        self.prise = None;
        self.numero += 1;
        self.reponse = Vec::new();
        self.lu = 0;
        self.prete = false;
    }

    fn lire(&mut self, n: usize) -> u32 {
        let mut v = [0u8; 4];
        let fin = (self.lu + n).min(self.reponse.len());
        v[..fin - self.lu].copy_from_slice(&self.reponse[self.lu..fin]);
        self.lu = fin;
        u32::from_le_bytes(v)
    }

    fn etat(&self) -> u32 {
        if self.envoyee.is_some() || self.prise.is_some() {
            0
        } else if self.prete {
            1
        } else {
            2
        }
    }
}

/// Ce que la console garde de la sortie de l'invité (le reste est oublié, du plus ancien au plus récent).
const SORTIE_MAX: usize = 64 * 1024;

impl Console {
    pub fn nouvelle() -> Arc<Console> {
        Arc::new(Console {
            sortie: Verrou::new(VecDeque::new()),
            entree: Verrou::new(VecDeque::new()),
            clavier: Verrou::new(VecDeque::new()),
            arreter: AtomicBool::new(false),
            ecrits: AtomicU64::new(0),
            fini: AtomicBool::new(false),
            signal: Signal::new(),
            echange: Verrou::new(Echange::default()),
        })
    }

    /// Des octets tapés pour l'invité.
    pub fn taper(&self, octets: &[u8]) {
        self.entree.prendre().extend(octets);
    }
}

// --- 8259 ----------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Pic {
    irr: u8,
    imr: u8,
    isr: u8,
    base: u8,
    /// Étape de l'initialisation (0 : finie ; 2, 3, 4 : mot attendu).
    init: u8,
    icw4: bool,
    simple: bool,
    lire_isr: bool,
    auto_eoi: bool,
}

impl Pic {
    fn commande(&mut self, v: u8) {
        if v & 0x10 != 0 {
            // ICW1
            self.init = 2;
            self.icw4 = v & 1 != 0;
            self.simple = v & 2 != 0;
            self.imr = 0;
            self.isr = 0;
            self.irr = 0;
            self.lire_isr = false;
        } else if v & 0x08 != 0 {
            // OCW3
            if v & 2 != 0 {
                self.lire_isr = v & 1 != 0;
            }
        } else {
            // OCW2 : fin d'interruption
            match v >> 5 {
                1 => {
                    // non spécifique : la plus prioritaire en service
                    if self.isr != 0 {
                        self.isr &= self.isr - 1;
                    }
                }
                3 => self.isr &= !(1 << (v & 7)),
                _ => {}
            }
        }
    }

    fn donnee(&mut self, v: u8) {
        match self.init {
            2 => {
                self.base = v & 0xF8;
                self.init = if self.simple { if self.icw4 { 4 } else { 0 } } else { 3 };
            }
            3 => self.init = if self.icw4 { 4 } else { 0 },
            4 => {
                self.auto_eoi = v & 2 != 0;
                self.init = 0;
            }
            _ => self.imr = v,
        }
    }

    fn lire(&self, commande: bool) -> u8 {
        if !commande {
            self.imr
        } else if self.lire_isr {
            self.isr
        } else {
            self.irr
        }
    }

    /// La ligne la plus prioritaire qui peut être servie.
    fn prete(&self) -> Option<u8> {
        let demandes = self.irr & !self.imr;
        if demandes == 0 {
            return None;
        }
        let n = demandes.trailing_zeros() as u8;
        // Une ligne plus prioritaire (ou la même) en service la bloque.
        if self.isr != 0 && self.isr.trailing_zeros() as u8 <= n {
            return None;
        }
        Some(n)
    }

    fn prendre(&mut self, n: u8) -> u8 {
        self.irr &= !(1 << n);
        if !self.auto_eoi {
            self.isr |= 1 << n;
        }
        self.base + n
    }
}

// --- 8254 ----------------------------------------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct Canal {
    mode: u8,
    acces: u8,
    recharge: u64,
    debut: u64,
    programme: bool,
    latch: Option<u16>,
    statut: Option<u8>,
    lire_haut: bool,
    ecrire_haut: bool,
    bas: u8,
    /// Mode 0 : l'interruption est déjà levée.
    levee: bool,
}

impl Canal {
    fn ecoule(&self, maintenant: u64) -> u64 {
        ((u128::from(maintenant.saturating_sub(self.debut)) * u128::from(PIT_HZ)) / 1_000_000_000) as u64
    }

    fn valeur(&self, maintenant: u64) -> u16 {
        let e = self.ecoule(maintenant);
        let r = self.recharge.max(1);
        match self.mode {
            2 | 3 => (r - e % r) as u16,
            _ => (r.wrapping_sub(e) & 0xFFFF) as u16,
        }
    }

    fn sortie(&self, maintenant: u64) -> bool {
        match self.mode {
            0 | 1 | 4 | 5 => self.programme && self.ecoule(maintenant) >= self.recharge,
            _ => true,
        }
    }

    fn periode_ns(&self) -> u64 {
        (self.recharge.max(1) * 1_000_000_000 / PIT_HZ).max(1)
    }

    fn lire(&mut self, maintenant: u64) -> u8 {
        if let Some(s) = self.statut.take() {
            return s;
        }
        let v = self.latch.unwrap_or_else(|| self.valeur(maintenant));
        let r = match self.acces {
            1 => {
                self.latch = None;
                v as u8
            }
            2 => {
                self.latch = None;
                (v >> 8) as u8
            }
            _ => {
                let haut = self.lire_haut;
                self.lire_haut = !haut;
                if haut {
                    self.latch = None;
                    (v >> 8) as u8
                } else {
                    v as u8
                }
            }
        };
        r
    }

    fn ecrire(&mut self, v: u8, maintenant: u64) {
        let charger = |c: &mut Canal, n: u64| {
            c.recharge = if n == 0 { 0x10000 } else { n };
            c.debut = maintenant;
            c.programme = true;
            c.levee = false;
        };
        match self.acces {
            1 => charger(self, u64::from(v)),
            2 => charger(self, u64::from(v) << 8),
            _ => {
                if self.ecrire_haut {
                    let n = u64::from(self.bas) | u64::from(v) << 8;
                    charger(self, n);
                } else {
                    self.bas = v;
                }
                self.ecrire_haut = !self.ecrire_haut;
            }
        }
    }
}

// --- 16550 ---------------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Uart {
    ier: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    dll: u8,
    dlm: u8,
    fifo: bool,
    /// L'émetteur est vide et l'invité ne l'a pas encore appris (interruption THRE).
    thre: bool,
    ligne: bool,
}

// --- Le PC ---------------------------------------------------------------------------------------------------------

pub struct Pc {
    console: Arc<Console>,
    maitre: Pic,
    esclave: Pic,
    pit: [Canal; 3],
    /// Prochaine interruption du canal 0 (périodique).
    prochain: u64,
    port61: u8,
    rafraichir: bool,
    uart: Uart,
    cmos: u8,
    /// Redémarrage demandé par l'invité (contrôleur du clavier, ou port 0xCF9).
    pub redemarrage: bool,
    /// Ce que l'invité écrit va aussi au journal du noyau, ligne à ligne (essais).
    journal: bool,
    ligne: String,
    /// L'adresse de configuration PCI choisie (port 0xCF8).
    pci: u32,
    /// Les périphériques du bus PCI (après le pont vers l'hôte).
    fonctions: Vec<Fonction>,
    /// Le contrôleur du clavier.
    i8042: I8042,
}

/// Un périphérique virtio de l'invité.
enum Peripherique {
    Reseau(CarteReseau),
    Disque(CarteDisque),
}

/// Un périphérique sur le bus PCI : son numéro d'appareil, son registre de commande, sa zone de ports (BAR 0),
/// sa ligne d'interruption.
struct Fonction {
    appareil: u32,
    p: Peripherique,
    commande: u16,
    bar: u32,
    irq: u8,
}

impl Fonction {
    fn ports(&self) -> u16 {
        match self.p {
            Peripherique::Reseau(_) => carte::PORTS,
            Peripherique::Disque(_) => disque::PORTS,
        }
    }

    /// Le registre derrière un port, si c'en est un.
    fn registre(&self, port: u16) -> Option<u16> {
        let base = (self.bar & 0xFFFC) as u16;
        (self.commande & 1 != 0 && (base..base + self.ports()).contains(&port)).then(|| port - base)
    }

    fn lire(&mut self, r: u16, taille: u8) -> u32 {
        match &mut self.p {
            Peripherique::Reseau(c) => c.lire(r, taille),
            Peripherique::Disque(d) => d.lire(r, taille),
        }
    }

    fn ecrire(&mut self, r: u16, valeur: u32) {
        match &mut self.p {
            Peripherique::Reseau(c) => c.ecrire(r, valeur),
            Peripherique::Disque(d) => d.ecrire(r, valeur),
        }
    }

    fn lever(&mut self) -> bool {
        match &mut self.p {
            Peripherique::Reseau(c) => c.lever(),
            Peripherique::Disque(d) => d.lever(),
        }
    }

    /// Ce qui est arrivé de l'hôte entre chez l'invité (trames reçues, réponses du disque).
    fn pomper(&mut self) {
        match &mut self.p {
            Peripherique::Reseau(c) => c.recevoir(),
            Peripherique::Disque(d) => d.pomper(),
        }
    }

    fn en_attente(&self) -> bool {
        match &self.p {
            Peripherique::Reseau(c) => c.en_attente(),
            Peripherique::Disque(d) => d.en_attente(),
        }
    }

    /// Identifiant (fabricant, appareil), classe, sous-système : virtio « à l'ancienne » (1AF4:1000 réseau,
    /// 1AF4:1001 disque, révision 0 ; le sous-système dit le genre).
    fn identite(&self) -> (u32, u32, u32) {
        match self.p {
            Peripherique::Reseau(_) => (0x1000_1AF4, 0x0200_0000, 0x0001_1AF4),
            Peripherique::Disque(_) => (0x1001_1AF4, 0x0100_0000, 0x0002_1AF4),
        }
    }
}

/// Le pont vers l'hôte, appareil 0 du bus PCI.
const PCI_PONT: u32 = 0;

impl Pc {
    pub fn nouveau(console: Arc<Console>, journal: bool, carte: Option<CarteReseau>, disque: Option<CarteDisque>) -> Pc {
        let mut fonctions = Vec::new();
        if let Some(c) = carte {
            fonctions.push(Fonction { appareil: 3, p: Peripherique::Reseau(c), commande: 0, bar: 0xC001, irq: 11 });
        }
        if let Some(d) = disque {
            fonctions.push(Fonction { appareil: 4, p: Peripherique::Disque(d), commande: 0, bar: 0xC041, irq: 10 });
        }
        Pc {
            console,
            maitre: Pic { imr: 0xFF, ..Pic::default() },
            esclave: Pic { imr: 0xFF, ..Pic::default() },
            pit: [Canal::default(); 3],
            prochain: 0,
            port61: 0,
            rafraichir: false,
            uart: Uart { thre: false, ..Uart::default() },
            cmos: 0,
            redemarrage: false,
            journal,
            ligne: String::new(),
            pci: 0,
            fonctions,
            i8042: I8042::nouveau(),
        }
    }

    /// Un mot de 32 bits de la configuration PCI (`registre` multiple de 4) ; tout à 1 : pas d'appareil.
    fn pci_lire(&self, adresse: u32) -> u32 {
        let (bus, appareil, fonction, r) = ((adresse >> 16) & 0xFF, (adresse >> 11) & 0x1F, (adresse >> 8) & 7, adresse & 0xFC);
        if bus != 0 || fonction != 0 {
            return u32::MAX;
        }
        // Pont vers l'hôte (identifiant du pont « générique » de QEMU, sans particularités pour Linux).
        if appareil == PCI_PONT {
            return match r {
                0x00 => 0x0008_1B36,
                0x08 => 0x0600_0000,
                _ => 0,
            };
        }
        let Some(f) = self.fonctions.iter().find(|f| f.appareil == appareil) else { return u32::MAX };
        let (id, classe, sous) = f.identite();
        match r {
            0x00 => id,
            0x04 => u32::from(f.commande),
            0x08 => classe,
            0x10 => f.bar,
            0x2C => sous,
            0x3C => 0x0100 | u32::from(f.irq),
            _ => 0,
        }
    }

    fn pci_ecrire(&mut self, adresse: u32, octet: u32, taille: u8, valeur: u32) {
        if (adresse >> 16) & 0xFF != 0 || (adresse >> 8) & 7 != 0 {
            return;
        }
        let appareil = (adresse >> 11) & 0x1F;
        // Les octets écrits remplacent ceux du mot.
        let r = adresse & 0xFC;
        let masque = (if taille >= 4 { u32::MAX } else { (1u32 << (8 * taille)) - 1 }) << (8 * octet);
        let v = (self.pci_lire(adresse) & !masque) | ((valeur << (8 * octet)) & masque);
        let Some(f) = self.fonctions.iter_mut().find(|f| f.appareil == appareil) else { return };
        match r {
            0x04 => f.commande = (v & 0x7) as u16,
            // Zone de ports (l'invité y écrit tout à 1 pour en lire la taille).
            0x10 => f.bar = (v & !(u32::from(f.ports()) - 1)) | 1,
            0x3C => f.irq = v as u8,
            _ => {}
        }
    }

    /// Le périphérique et le registre derrière un port, si c'en est un.
    fn registre(&self, port: u16) -> Option<(usize, u16)> {
        self.fonctions.iter().enumerate().find_map(|(i, f)| f.registre(port).map(|r| (i, r)))
    }

    /// Les périphériques qui veulent une interruption (front montant) l'ont.
    fn interruptions(&mut self) {
        for i in 0..self.fonctions.len() {
            if self.fonctions[i].lever() {
                let irq = self.fonctions[i].irq;
                if irq < 16 {
                    self.lever(irq);
                }
            }
        }
    }

    /// Le clavier : une touche passe au contrôleur s'il est libre ; l'interruption 1 pour un octet à lire.
    fn clavier(&mut self) {
        if self.i8042.libre()
            && let Some(v) = self.console.clavier.prendre().pop_front()
        {
            self.i8042.touche(v);
        }
        if self.i8042.lever() {
            self.lever(1);
        }
    }

    fn lever(&mut self, irq: u8) {
        if irq < 8 {
            self.maitre.irr |= 1 << irq;
        } else {
            self.esclave.irr |= 1 << (irq - 8);
            self.maitre.irr |= 1 << 2;
        }
    }

    /// Le niveau de l'interruption du port série a pu changer : un front montant la lève.
    fn uart_ligne(&mut self) {
        let u = &self.uart;
        let donnees = u.ier & 1 != 0 && !self.console.entree.prendre().is_empty();
        let thre = u.ier & 2 != 0 && u.thre;
        let niveau = (donnees || thre) && u.mcr & 0x08 != 0;
        if niveau && !self.uart.ligne {
            self.lever(4);
        }
        self.uart.ligne = niveau;
    }

    fn uart_ecrire(&mut self, reg: u16, v: u8) {
        let dlab = self.uart.lcr & 0x80 != 0;
        match (reg, dlab) {
            (0, true) => self.uart.dll = v,
            (1, true) => self.uart.dlm = v,
            (0, false) => {
                self.emettre(v);
                self.uart.thre = true;
                self.uart.ligne = false; // nouvelle « montée » possible
            }
            (1, false) => {
                let avant = self.uart.ier;
                self.uart.ier = v & 0x0F;
                if v & 2 != 0 && avant & 2 == 0 {
                    self.uart.thre = true;
                }
            }
            (2, _) => {
                self.uart.fifo = v & 1 != 0;
                if v & 2 != 0 {
                    self.console.entree.prendre().clear();
                }
            }
            (3, _) => self.uart.lcr = v,
            (4, _) => self.uart.mcr = v & 0x1F,
            (7, _) => self.uart.scr = v,
            _ => {}
        }
        self.uart_ligne();
    }

    fn uart_lire(&mut self, reg: u16) -> u8 {
        let dlab = self.uart.lcr & 0x80 != 0;
        let r = match (reg, dlab) {
            (0, true) => self.uart.dll,
            (1, true) => self.uart.dlm,
            (0, false) => {
                let c = self.console.entree.prendre().pop_front().unwrap_or(0);
                self.uart.ligne = false;
                c
            }
            (1, false) => self.uart.ier,
            (2, _) => {
                let fifo = if self.uart.fifo { 0xC0 } else { 0 };
                let donnees = self.uart.ier & 1 != 0 && !self.console.entree.prendre().is_empty();
                if donnees {
                    fifo | 0x04
                } else if self.uart.ier & 2 != 0 && self.uart.thre {
                    self.uart.thre = false;
                    self.uart.ligne = false;
                    fifo | 0x02
                } else {
                    fifo | 0x01
                }
            }
            (3, _) => self.uart.lcr,
            (4, _) => self.uart.mcr,
            (5, _) => {
                let dr = u8::from(!self.console.entree.prendre().is_empty());
                0x60 | dr
            }
            // Porteuse, prêt : le terminal est toujours là ; en boucle locale, les sorties du modem.
            (6, _) => {
                if self.uart.mcr & 0x10 != 0 {
                    ((self.uart.mcr & 0x0F) << 4) & 0xF0
                } else {
                    0xB0
                }
            }
            (7, _) => self.uart.scr,
            _ => 0,
        };
        self.uart_ligne();
        r
    }

    fn emettre(&mut self, c: u8) {
        {
            let mut s = self.console.sortie.prendre();
            if s.len() >= SORTIE_MAX {
                s.pop_front();
            }
            s.push_back(c);
        }
        self.console.ecrits.fetch_add(1, Ordering::Relaxed);
        self.console.signal.signaler();
        if self.journal {
            match c {
                b'\n' => {
                    journal!("Caisson : {}\n", self.ligne);
                    self.ligne.clear();
                }
                b'\r' => {}
                c if c.is_ascii_graphic() || c == b' ' => {
                    if self.ligne.len() < 300 {
                        self.ligne.push(c as char);
                    }
                }
                _ => {}
            }
        }
    }

    fn cmos_lire(&self) -> u8 {
        let bcd = |v: u32| ((v / 10) << 4 | v % 10) as u8;
        let d = crate::rtc::maintenant();
        match (self.cmos & 0x7F, d) {
            (0x00, Some(d)) => bcd(d.seconde),
            (0x02, Some(d)) => bcd(d.minute),
            (0x04, Some(d)) => bcd(d.heure),
            (0x06, Some(d)) => bcd(d.jour_semaine() % 7 + 1),
            (0x07, Some(d)) => bcd(d.jour),
            (0x08, Some(d)) => bcd(d.mois),
            (0x09, Some(d)) => bcd(d.annee % 100),
            (0x32, Some(d)) => bcd(d.annee / 100),
            (0x0A, _) => 0x26,
            (0x0B, _) => 0x02, // 24 h, BCD
            (0x0D, _) => 0x80, // pile bonne
            _ => 0,
        }
    }
}

impl Bus for Pc {
    fn entree(&mut self, port: u16, taille: u8) -> u32 {
        let maintenant = horloge::ns();
        let v: u32 = match port {
            0x20 | 0x21 => u32::from(self.maitre.lire(port == 0x20)),
            0xA0 | 0xA1 => u32::from(self.esclave.lire(port == 0xA0)),
            0x40..=0x42 => u32::from(self.pit[(port - 0x40) as usize].lire(maintenant)),
            0x61 => {
                self.rafraichir = !self.rafraichir;
                let out2 = self.pit[2].sortie(maintenant);
                u32::from((self.port61 & 0x0F) | (u8::from(self.rafraichir) << 4) | (u8::from(out2) << 5))
            }
            0x3F8..=0x3FF => u32::from(self.uart_lire(port - 0x3F8)),
            0x71 => u32::from(self.cmos_lire()),
            0x70 => u32::from(self.cmos),
            0x60 => {
                let v = self.i8042.lire();
                self.clavier();
                u32::from(v)
            }
            0x64 => u32::from(self.i8042.etat()),
            p if p == BOITE => self.console.echange.prendre().lire(1),
            p if p == BOITE + 1 => self.console.echange.prendre().etat(),
            p if p == BOITE + 2 => {
                let e = self.console.echange.prendre();
                if e.prete { (e.reponse.len() - e.lu) as u32 } else { 0 }
            }
            p if p == BOITE + 4 => self.console.echange.prendre().lire(usize::from(taille)),
            0xCF8 if taille == 4 => self.pci,
            0xCFC..=0xCFF => {
                if self.pci & (1 << 31) == 0 {
                    u32::MAX
                } else {
                    self.pci_lire(self.pci) >> (8 * u32::from(port - 0xCFC))
                }
            }
            p => match self.registre(p) {
                Some((i, r)) => {
                    let v = self.fonctions[i].lire(r, taille);
                    self.interruptions();
                    v
                }
                None => 0xFFFF_FFFF,
            },
        };
        match taille {
            1 => v & 0xFF,
            2 => v & 0xFFFF,
            _ => v,
        }
    }

    fn sortie(&mut self, port: u16, taille: u8, valeur: u32) {
        let v = valeur as u8;
        let maintenant = horloge::ns();
        match port {
            0x20 => self.maitre.commande(v),
            0x21 => self.maitre.donnee(v),
            0xA0 => self.esclave.commande(v),
            0xA1 => self.esclave.donnee(v),
            0x40..=0x42 => {
                let n = (port - 0x40) as usize;
                self.pit[n].ecrire(v, maintenant);
                if n == 0 && self.pit[0].programme {
                    self.prochain = maintenant + self.pit[0].periode_ns();
                }
            }
            0x43 => {
                let canal = (v >> 6) as usize;
                if canal == 3 {
                    // Relecture : compte et/ou statut des canaux choisis.
                    for c in 0..3 {
                        if v & (2 << c) != 0 {
                            let k = &mut self.pit[c];
                            if v & 0x20 == 0 {
                                k.latch = Some(k.valeur(maintenant));
                                k.lire_haut = false;
                            }
                            if v & 0x10 == 0 {
                                k.statut = Some((u8::from(k.sortie(maintenant)) << 7) | (k.acces << 4) | (k.mode << 1));
                            }
                        }
                    }
                } else if v & 0x30 == 0 {
                    let k = &mut self.pit[canal];
                    k.latch = Some(k.valeur(maintenant));
                    k.lire_haut = false;
                } else {
                    let k = &mut self.pit[canal];
                    k.acces = (v >> 4) & 3;
                    k.mode = match (v >> 1) & 7 {
                        6 => 2,
                        7 => 3,
                        m => m,
                    };
                    k.programme = false;
                    k.lire_haut = false;
                    k.ecrire_haut = false;
                    k.latch = None;
                }
            }
            0x61 => {
                let avant = self.port61;
                self.port61 = v & 0x0F;
                // Le canal 2 repart quand sa porte s'ouvre.
                if avant & 1 == 0 && v & 1 != 0 {
                    self.pit[2].debut = maintenant;
                }
            }
            0x3F8..=0x3FF => self.uart_ecrire(port - 0x3F8, v),
            0x70 => self.cmos = v,
            0x60 => {
                self.redemarrage |= self.i8042.donnee(v);
                self.clavier();
            }
            0x64 => {
                self.redemarrage |= self.i8042.commande(v);
                self.clavier();
            }
            0xCF9 if v & 4 != 0 => self.redemarrage = true,
            0xCF8 if taille == 4 => self.pci = valeur,
            0xCFC..=0xCFF if self.pci & (1 << 31) != 0 => {
                self.pci_ecrire(self.pci, u32::from(port - 0xCFC), taille, valeur);
            }
            p if p == BOITE || p == BOITE + 4 => {
                let mut e = self.console.echange.prendre();
                let n = if p == BOITE { 1 } else { usize::from(taille) };
                if e.demande.len() + n <= ECHANGE_MAX {
                    e.demande.extend_from_slice(&valeur.to_le_bytes()[..n]);
                }
            }
            p if p == BOITE + 1 => {
                let mut e = self.console.echange.prendre();
                if v == 1 {
                    let d = core::mem::take(&mut e.demande);
                    e.effacer();
                    e.envoyee = Some(d);
                    drop(e);
                    self.console.signal.signaler();
                } else {
                    e.effacer();
                }
            }
            p => {
                if let Some((i, r)) = self.registre(p) {
                    self.fonctions[i].ecrire(r, valeur);
                    self.interruptions();
                }
            }
        }
    }

    fn arret(&self) -> bool {
        self.redemarrage || self.console.arreter.load(Ordering::Relaxed)
    }

    fn mettre_a_jour(&mut self) {
        let maintenant = horloge::ns();
        let c = self.pit[0];
        if c.programme {
            match c.mode {
                2 | 3 => {
                    if maintenant >= self.prochain {
                        self.lever(0);
                        let p = c.periode_ns();
                        self.prochain += p;
                        if maintenant > self.prochain + 20 * p {
                            self.prochain = maintenant + p;
                        }
                    }
                }
                // Coup unique (modes 0, 1, 4, 5) : Linux s'en sert pour le tick à la demande.
                0 | 1 | 4 | 5 if !c.levee && maintenant >= c.debut + c.periode_ns() => {
                    self.lever(0);
                    self.pit[0].levee = true;
                }
                _ => {}
            }
        }
        self.uart_ligne();
        self.clavier();
        for f in &mut self.fonctions {
            f.pomper();
        }
        self.interruptions();
    }

    fn en_attente(&self) -> bool {
        self.maitre.prete().is_some()
    }

    fn interruption(&mut self) -> Option<u8> {
        let n = self.maitre.prete()?;
        if n == 2 {
            if let Some(m) = self.esclave.prete() {
                self.maitre.prendre(2);
                return Some(self.esclave.prendre(m));
            }
            self.maitre.irr &= !(1 << 2);
            return None;
        }
        Some(self.maitre.prendre(n))
    }

    fn attendre(&mut self, max_ns: u64) {
        let maintenant = horloge::ns();
        let mut fin = maintenant + max_ns;
        let c = self.pit[0];
        if c.programme {
            match c.mode {
                2 | 3 => fin = fin.min(self.prochain),
                0 | 1 | 4 | 5 if !c.levee => fin = fin.min(c.debut + c.periode_ns()),
                _ => {}
            }
        }
        // L'invité attend : on dort, par tranches d'1 ms, jusqu'à son échéance ou une touche.
        while horloge::ns() < fin
            && self.console.entree.prendre().is_empty()
            && (self.console.clavier.prendre().is_empty() || !self.i8042.libre())
            && !self.arret()
            && !self.fonctions.iter().any(Fonction::en_attente)
        {
            taches::dormir_ms(1);
        }
    }
}
