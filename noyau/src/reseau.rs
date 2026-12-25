//! Le réseau : les cartes Ethernet (virtio-net, Intel e1000 et e1000e, Realtek RTL8111/8168) et la pile
//! (`reseau`, sans entrées-sorties). Une tâche lit les trames reçues, fait avancer les minuteries et envoie ce
//! que la pile a préparé ; les programmes et le monde s'en servent sous un verrou, puis attendent sur un signal.
//!
//! Le **pont** : une machine virtuelle (le caisson) se branche sur le même réseau que la carte, avec sa propre
//! adresse MAC ([`brancher`]) ; elle reçoit les trames qui lui sont adressées et les diffusions, et envoie les
//! siennes telles quelles. La carte passe alors en mode « tout recevoir » ; la pile ne garde que les siennes.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering, fence};

use reseau::{Ip, Mac, Pile};

use crate::memoire;
use crate::pci::Fonction;
use crate::taches::{self, Signal};
use crate::verrou::Verrou;
use crate::{horloge, virtio};

/// Une carte Ethernet.
pub trait Carte: Send {
    fn nom(&self) -> &'static str;
    fn mac(&self) -> Mac;
    /// Le câble est branché.
    fn lien(&self) -> bool;
    /// Confie une trame à la carte ; faux si sa file est pleine.
    fn envoyer(&mut self, trame: &[u8]) -> bool;
    /// Donne les trames reçues à `f`.
    fn recevoir(&mut self, f: &mut dyn FnMut(&[u8]));
    /// Recevoir aussi les trames adressées à d'autres (le pont).
    fn tout_recevoir(&mut self, _oui: bool) {}
}

/// Un port du pont : une machine virtuelle branchée sur le réseau de la carte.
pub struct Port {
    pub mac: Mac,
    recues: Verrou<VecDeque<Vec<u8>>>,
    /// Trames reçues, perdues (file pleine), envoyées.
    pub compteurs: [AtomicU64; 3],
}

/// Trames gardées pour un port qui ne les lit pas assez vite.
const PORT_FILE: usize = 256;

impl Port {
    /// La plus ancienne trame reçue.
    pub fn prendre(&self) -> Option<Vec<u8>> {
        self.recues.prendre().pop_front()
    }

    pub fn en_attente(&self) -> bool {
        !self.recues.prendre().is_empty()
    }

    fn deposer(&self, t: &[u8]) {
        let mut f = self.recues.prendre();
        if f.len() >= PORT_FILE {
            f.pop_front();
            self.compteurs[1].fetch_add(1, Ordering::Relaxed);
        }
        f.push_back(t.to_vec());
        self.compteurs[0].fetch_add(1, Ordering::Relaxed);
    }

    /// Envoie une trame de la machine virtuelle sur le réseau ; faux si la carte est pleine (ou absente).
    pub fn emettre(&self, t: &[u8]) -> bool {
        if t.len() < 14 || t.len() > 1514 {
            return false;
        }
        let mut g = INTERFACE.prendre();
        let Some(i) = g.as_mut() else { return false };
        let bon = i.carte.envoyer(t);
        if bon {
            self.compteurs[2].fetch_add(1, Ordering::Relaxed);
            TRAMES[1].fetch_add(1, Ordering::Relaxed);
        }
        bon
    }
}

static PORTS: Verrou<Vec<Arc<Port>>> = Verrou::new(Vec::new());
/// Les adresses déjà données aux ports (une par caisson lancé depuis le démarrage).
/// Branche une machine virtuelle sur le réseau ; `None` sans carte. Son adresse MAC est tirée de celle de la
/// carte (bit « administrée localement », le plus petit numéro libre : un caisson redémarré retrouve la sienne,
/// et son bail DHCP).
pub fn brancher() -> Option<Arc<Port>> {
    let mac = {
        let mut g = INTERFACE.prendre();
        let i = g.as_mut()?;
        i.carte.tout_recevoir(true);
        i.carte.mac()
    };
    let mut ports = PORTS.prendre();
    let n = (0..=255u8).find(|&n| !ports.iter().any(|q| q.mac[1] == 0x56 ^ n))?;
    let mac = [0x02, 0x56 ^ n, mac[2], mac[3], mac[4], mac[5]];
    let p = Arc::new(Port { mac, recues: Verrou::new(VecDeque::new()), compteurs: [const { AtomicU64::new(0) }; 3] });
    ports.push(p.clone());
    Some(p)
}

/// Débranche un port ; la carte ne reçoit plus tout quand il n'en reste aucun.
pub fn debrancher(p: &Arc<Port>) {
    let vide = {
        let mut ports = PORTS.prendre();
        ports.retain(|q| !Arc::ptr_eq(q, p));
        ports.is_empty()
    };
    if vide {
        if let Some(i) = INTERFACE.prendre().as_mut() {
            i.carte.tout_recevoir(false);
        }
    }
}

/// Une trame reçue par la carte : aux ports concernés (diffusions : à tous), et à la pile sauf si elle est
/// pour un port.
fn aiguiller(t: &[u8], pile: &mut Pile, maintenant: u64) {
    if t.len() >= 14 {
        let dst = &t[..6];
        let ports = PORTS.prendre();
        if dst[0] & 1 != 0 {
            for p in ports.iter() {
                p.deposer(t);
            }
        } else if let Some(p) = ports.iter().find(|p| p.mac == dst) {
            p.deposer(t);
            return;
        }
    }
    pile.recevoir(t, maintenant);
}

struct Interface {
    carte: Box<dyn Carte>,
    pile: Pile,
}

static INTERFACE: Verrou<Option<Interface>> = Verrou::new(None);
/// Avance à chaque trame reçue ou chaque changement de la pile : les attentes revérifient leur condition.
pub static CHANGE: Signal = Signal::new();
/// L'heure du réseau (NTP) : millisecondes depuis 1970 à l'instant `horloge::ns()` noté.
static HEURE: Verrou<Option<(u64, u64)>> = Verrou::new(None);
static TRAMES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

const ANNEAU: usize = 32;
const TAMPON: usize = 2048;

/// Envoie ce que la pile a préparé ; vrai si la boucle locale a servi (quelqu'un attend peut-être ici même).
fn vider(i: &mut Interface) -> bool {
    let boucle = i.pile.boucler();
    while let Some(t) = i.pile.trame_a_envoyer() {
        if !i.carte.envoyer(&t) {
            // File pleine : la trame est perdue (TCP la renverra).
            break;
        }
        TRAMES[1].fetch_add(1, Ordering::Relaxed);
    }
    boucle
}

/// Fait `f` sur la pile (si une carte est là), puis envoie ce qu'elle a préparé.
pub fn avec<R>(f: impl FnOnce(&mut Pile) -> R) -> Option<R> {
    let mut g = INTERFACE.prendre();
    let i = g.as_mut()?;
    i.pile.minuter(horloge::ms());
    let r = f(&mut i.pile);
    let boucle = vider(i);
    drop(g);
    if boucle {
        CHANGE.signaler();
    }
    Some(r)
}

pub fn present() -> bool {
    INTERFACE.prendre().is_some()
}

/// Le serveur de noms : celui des options, sinon celui que le réseau a donné.
pub fn serveur_dns() -> Option<Ip> {
    avec(|p| p.serveur_dns.map(|x| x.0).or(p.adresses.map(|a| a.dns).filter(|d| *d != [0; 4]))).flatten()
}

/// Attend que `condition` soit vraie (vérifiée à chaque changement), au plus `delai_ms`.
pub fn attendre(delai_ms: u64, mut condition: impl FnMut(&mut Pile) -> bool) -> bool {
    CHANGE.attendre_que(delai_ms, || avec(&mut condition).unwrap_or(true))
}

/// L'état de la carte, pour l'appel `RESEAU_ETAT`.
pub fn etat() -> Option<appels::reseau::EtatReseau> {
    let g = INTERFACE.prendre();
    let i = g.as_ref()?;
    let a = i.pile.adresses.unwrap_or_default();
    Some(appels::reseau::EtatReseau {
        mac: i.carte.mac(),
        origine: match i.pile.origine {
            reseau::Origine::Aucune => 0,
            reseau::Origine::Dhcp => 1,
            reseau::Origine::LienLocal => 2,
            reseau::Origine::Fixe => 3,
        },
        lien: u8::from(i.carte.lien()),
        ip: a.ip,
        masque: a.masque,
        passerelle: a.passerelle,
        dns: a.dns,
        recues: TRAMES[0].load(Ordering::Relaxed),
        emises: TRAMES[1].load(Ordering::Relaxed),
    })
}

/// L'heure du réseau, en secondes depuis 1970, si NTP a répondu.
pub fn date_unix() -> Option<i64> {
    let (ms, ns) = (*HEURE.prendre())?;
    Some(((ms + (horloge::ns() - ns) / 1_000_000) / 1000) as i64)
}

/// Cherche la carte : la première reconnue sert.
pub fn init(f: &Fonction, options: &str) -> Option<String> {
    if present() {
        return None;
    }
    let carte: Result<Box<dyn Carte>, &'static str> = match (f.fabricant, f.modele) {
        (virtio::FABRICANT, 0x1000 | 0x1041) => VirtioNet::ouvrir(f).map(|c| Box::new(c) as Box<dyn Carte>),
        // 82540EM, 82545EM, 82574L (e1000e), 82579LM, I217, I219 : le même jeu de registres de base.
        (0x8086, 0x100E | 0x100F | 0x10D3 | 0x1502 | 0x153A | 0x15A3 | 0x156F | 0x15B8 | 0x15BC) => {
            E1000::ouvrir(f).map(|c| Box::new(c) as Box<dyn Carte>)
        }
        (0x10EC, 0x8168 | 0x8161 | 0x8136) => Rtl8168::ouvrir(f).map(|c| Box::new(c) as Box<dyn Carte>),
        _ => return None,
    };
    let carte = match carte {
        Ok(c) => c,
        Err(e) => return Some(alloc::format!("carte {:04x}:{:04x} : {}", f.fabricant, f.modele, e)),
    };
    let mac = carte.mac();
    let graine = horloge::ns() ^ u64::from(u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]])).rotate_left(17) ^ crate::cpu::aleatoire();
    let mut pile = Pile::new(mac, graine);
    pile.minuter(horloge::ms());
    // Réglages par les options : dns=a.b.c.d[:port], ip=a.b.c.d/masque/passerelle.
    for o in options.split_ascii_whitespace() {
        if let Some(v) = o.strip_prefix("dns=") {
            let (ip, port) = v.split_once(':').map_or((v, 53), |(a, p)| (a, p.parse().unwrap_or(53)));
            if let Some(ip) = reseau::lire_ip(ip) {
                pile.serveur_dns = Some((ip, port));
            }
        }
        if let Some(v) = o.strip_prefix("ip=") {
            let mut c = v.split('/').map(reseau::lire_ip);
            if let (Some(Some(ip)), Some(Some(masque))) = (c.next(), c.next()) {
                let passerelle = c.next().flatten().unwrap_or([0; 4]);
                pile.configurer(reseau::Adresses { ip, masque, passerelle, dns: passerelle });
            }
        }
    }
    if pile.adresses.is_none() {
        pile.dhcp_commencer();
    }
    let nom = carte.nom();
    let texte = alloc::format!(
        "{} {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, lien {}",
        nom,
        mac[0],
        mac[1],
        mac[2],
        mac[3],
        mac[4],
        mac[5],
        if carte.lien() { "établi" } else { "absent" }
    );
    *INTERFACE.prendre() = Some(Interface { carte, pile });
    let ntp = options.split_ascii_whitespace().find_map(|o| o.strip_prefix("ntp=")).map(String::from);
    taches::lancer("réseau", tache, 0);
    taches::lancer("heure-réseau", heure, Box::into_raw(Box::new(ntp)) as usize);
    Some(texte)
}

/// La tâche du réseau : trames reçues, minuteries, trames à envoyer.
fn tache(_: usize) {
    loop {
        let mut recues = 0u64;
        let mut evenements = Vec::new();
        {
            let mut g = INTERFACE.prendre();
            let Some(i) = g.as_mut() else { return };
            let t = horloge::ms();
            let Interface { carte, pile } = i;
            carte.recevoir(&mut |trame| {
                aiguiller(trame, pile, t);
                recues += 1;
            });
            pile.minuter(t);
            vider(i);
            evenements.extend(i.pile.evenements.drain(..));
        }
        TRAMES[0].fetch_add(recues, Ordering::Relaxed);
        for e in &evenements {
            journal!("Réseau : {}\n", e);
        }
        if recues > 0 || !evenements.is_empty() {
            CHANGE.signaler();
        }
        // Les minuteries de la pile vont à la dizaine de millisecondes ; les trames, elles, n'attendent pas.
        if recues == 0 {
            taches::dormir_ms(1);
        } else {
            taches::ceder();
        }
        // Un réveil régulier pour les attentes (délais de TCP, du DNS).
        CHANGE.signaler();
    }
}

/// Demande l'heure (NTP) une fois une adresse obtenue ; puis toutes les heures.
fn heure(arg: usize) {
    let serveur = *unsafe { Box::from_raw(arg as *mut Option<String>) };
    let serveur = serveur.unwrap_or_else(|| String::from("pool.ntp.org"));
    let (nom, port) = serveur.split_once(':').map_or((serveur.as_str(), 123), |(a, p)| (a, p.parse().unwrap_or(123)));
    loop {
        attendre(u64::MAX, |p| p.adresses.is_some());
        match demander_heure(nom, port) {
            Ok(ms) => {
                let avant = crate::processus::date_rtc();
                *HEURE.prendre() = Some((ms, horloge::ns()));
                let ecart = avant.map_or(alloc::string::String::from("?"), |a| alloc::format!("{}", ms as i64 / 1000 - a));
                journal!("Réseau : heure NTP {} ({} s depuis 1970, écart avec l'horloge de la carte mère : {} s)\n", serveur, ms / 1000, ecart);
                taches::dormir_ms(3_600_000);
            }
            Err(e) => {
                journal!("Réseau : heure NTP {} : {:?}\n", serveur, e);
                taches::dormir_ms(60_000);
            }
        }
    }
}

fn demander_heure(nom: &str, port: u16) -> Result<u64, reseau::Erreur> {
    let ip = resoudre(nom, 6000)?;
    let u = avec(|p| p.udp_ouvrir(0)).ok_or(reseau::Erreur::PasDAdresse)??;
    let mut reponse = None;
    for _ in 0..3 {
        avec(|p| p.udp_envoyer(u, ip, port, &reseau::ntp::demande()));
        attendre(2000, |p| {
            while let Ok(Some((src, _, d))) = p.udp_recevoir(u) {
                if src == ip {
                    reponse = reseau::ntp::lire(&d);
                }
            }
            reponse.is_some()
        });
        if reponse.is_some() {
            break;
        }
    }
    avec(|p| p.udp_fermer(u));
    reponse.ok_or(reseau::Erreur::Delai)
}

/// Résout un nom (bloquant, au plus `delai_ms`).
pub fn resoudre(nom: &str, delai_ms: u64) -> Result<Ip, reseau::Erreur> {
    let id = avec(|p| p.resoudre(nom)).ok_or(reseau::Erreur::PasDAdresse)??;
    let mut r = None;
    attendre(delai_ms, |p| {
        r = p.resolution(id);
        r.is_some()
    });
    if r.is_none() {
        avec(|p| p.resolution_oublier(id));
    }
    r.unwrap_or(Err(reseau::Erreur::Delai))
}

// --- Prises (des programmes et du monde) ----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GenrePrise {
    Tcp,
    Ecouteur,
    Udp,
    /// Échos ICMP (`ping`).
    Echos,
}

/// Une prise de la pile réseau ; rendue à la pile (fermée proprement) quand plus personne ne la tient.
pub struct Prise {
    pub id: reseau::Id,
    pub genre: GenrePrise,
}

impl Drop for Prise {
    fn drop(&mut self) {
        let (id, genre) = (self.id, self.genre);
        avec(|p| match genre {
            GenrePrise::Udp => p.udp_fermer(id),
            GenrePrise::Echos => p.icmp_fermer(id),
            _ => p.tcp_liberer(id),
        });
    }
}

/// L'erreur de la pile en code d'erreur des appels (négatif).
pub fn erreur_reseau(e: reseau::Erreur) -> i64 {
    use appels::*;
    use ::reseau::Erreur::*;
    -match e {
        PasDAdresse => ERESEAU,
        PortPris => EPRIS,
        Inconnue => EOBJET,
        Refusee => EREFUSE,
        Delai => EDELAI,
        Reinitialisee => ECOUPE,
        Fermee => EFERME,
        Introuvable => ENOM,
        Trop => ETROP,
    }
}

/// La pile réseau (ERESEAU s'il n'y a pas de carte).
pub fn pile<T>(f: impl FnOnce(&mut Pile) -> Result<T, reseau::Erreur>) -> Result<T, i64> {
    avec(f).ok_or(-appels::ERESEAU)?.map_err(erreur_reseau)
}

// --- Pilotes -------------------------------------------------------------------------------------------------

/// Anneau de tampons DMA : `n` tampons de `TAMPON` octets.
struct Tampons {
    phys: u64,
    virt: u64,
}

impl Tampons {
    fn new(n: usize) -> Result<Tampons, &'static str> {
        let (phys, virt) = memoire::dma((n * TAMPON).div_ceil(4096) as u64).ok_or("pas de mémoire")?;
        Ok(Tampons { phys, virt })
    }
    fn phys(&self, k: usize) -> u64 {
        self.phys + (k * TAMPON) as u64
    }
    fn tranche(&self, k: usize, n: usize) -> &mut [u8] {
        unsafe { core::slice::from_raw_parts_mut((self.virt + (k * TAMPON) as u64) as *mut u8, n.min(TAMPON)) }
    }
}

/// virtio-net (QEMU, nuages) : file 0 en réception, file 1 en émission ; en-tête de 12 octets.
struct VirtioNet {
    a: virtio::Appareil,
    rx: virtio::File,
    tx: virtio::File,
    rx_t: Tampons,
    tx_t: Tampons,
    mac: Mac,
    envoyees: usize,
}

const VIRTIO_NET_MAC: u32 = 1 << 5;
const VIRTIO_NET_STATUT: u32 = 1 << 16;
const ENTETE_VIRTIO: usize = 12;

impl VirtioNet {
    fn ouvrir(f: &Fonction) -> Result<VirtioNet, &'static str> {
        let a = virtio::Appareil::ouvrir_avec(f, VIRTIO_NET_MAC | VIRTIO_NET_STATUT)?;
        let mac = core::array::from_fn(|k| a.config8(k as u64));
        let rx = a.file(0, ANNEAU as u16)?;
        let tx = a.file(1, ANNEAU as u16)?;
        let mut c = VirtioNet { rx, tx, rx_t: Tampons::new(ANNEAU)?, tx_t: Tampons::new(ANNEAU)?, mac, envoyees: 0, a };
        c.a.demarrer();
        for k in 0..c.rx.taille {
            c.rx.descripteur(k, c.rx_t.phys(k as usize), TAMPON as u32, true, None);
            c.rx.poser(k);
        }
        Ok(c)
    }
}

impl Carte for VirtioNet {
    fn nom(&self) -> &'static str {
        "virtio-net"
    }
    fn mac(&self) -> Mac {
        self.mac
    }
    fn lien(&self) -> bool {
        // Sans l'option d'état, le lien est toujours là.
        self.a.config8(6) & 1 == 1 || self.a.config8(6) == 0
    }
    fn envoyer(&mut self, t: &[u8]) -> bool {
        while self.tx.rendue().is_some() {}
        if self.tx.en_vol() >= self.tx.taille || t.len() + ENTETE_VIRTIO > TAMPON {
            return false;
        }
        let k = self.envoyees % usize::from(self.tx.taille);
        let b = self.tx_t.tranche(k, ENTETE_VIRTIO + t.len());
        b[..ENTETE_VIRTIO].fill(0);
        b[ENTETE_VIRTIO..].copy_from_slice(t);
        fence(Ordering::SeqCst);
        self.tx.descripteur(k as u16, self.tx_t.phys(k), (ENTETE_VIRTIO + t.len()) as u32, false, None);
        self.tx.poser(k as u16);
        self.envoyees += 1;
        true
    }
    fn recevoir(&mut self, f: &mut dyn FnMut(&[u8])) {
        while let Some((tete, n)) = self.rx.rendue() {
            let k = usize::from(tete % self.rx.taille);
            let n = n as usize;
            if n > ENTETE_VIRTIO {
                f(&self.rx_t.tranche(k, n)[ENTETE_VIRTIO..]);
            }
            self.rx.descripteur(k as u16, self.rx_t.phys(k), TAMPON as u32, true, None);
            self.rx.poser(k as u16);
        }
    }
}

/// Intel e1000 (82540EM…) et e1000e (82574L, I217, I219) : descripteurs « anciens » de 16 octets.
struct E1000 {
    nom: &'static str,
    r: u64,
    rx_d: (u64, u64),
    tx_d: (u64, u64),
    rx_t: Tampons,
    tx_t: Tampons,
    rx_k: usize,
    tx_k: usize,
    mac: Mac,
}

mod e1000 {
    pub const CTRL: u64 = 0x0000;
    pub const STATUT: u64 = 0x0008;
    pub const EERD: u64 = 0x0014;
    pub const IMC: u64 = 0x00D8;
    pub const ICR: u64 = 0x00C0;
    pub const RCTL: u64 = 0x0100;
    pub const TCTL: u64 = 0x0400;
    pub const TIPG: u64 = 0x0410;
    pub const RDBAL: u64 = 0x2800;
    pub const RDBAH: u64 = 0x2804;
    pub const RDLEN: u64 = 0x2808;
    pub const RDH: u64 = 0x2810;
    pub const RDT: u64 = 0x2818;
    pub const TDBAL: u64 = 0x3800;
    pub const TDBAH: u64 = 0x3804;
    pub const TDLEN: u64 = 0x3808;
    pub const TDH: u64 = 0x3810;
    pub const TDT: u64 = 0x3818;
    pub const MTA: u64 = 0x5200;
    pub const RAL: u64 = 0x5400;
    pub const RAH: u64 = 0x5404;
}

impl E1000 {
    fn l(&self, r: u64) -> u32 {
        unsafe { ((self.r + r) as *const u32).read_volatile() }
    }
    fn e(&self, r: u64, v: u32) {
        unsafe { ((self.r + r) as *mut u32).write_volatile(v) }
    }

    fn ouvrir(f: &Fonction) -> Result<E1000, &'static str> {
        use e1000::*;
        f.activer();
        let r = f.projeter(0).ok_or("registres absents")?;
        let rx_d = memoire::dma(1).ok_or("pas de mémoire")?;
        let tx_d = memoire::dma(1).ok_or("pas de mémoire")?;
        let nom = if f.modele == 0x100E || f.modele == 0x100F { "Intel e1000" } else { "Intel e1000e" };
        let mut c = E1000 { nom, r, rx_d, tx_d, rx_t: Tampons::new(ANNEAU)?, tx_t: Tampons::new(ANNEAU)?, rx_k: 0, tx_k: 0, mac: [0; 6] };
        // L'adresse : celle que la carte a chargée de sa mémoire (avant de la remettre à zéro), sinon l'EEPROM.
        let (bas, haut) = (c.l(RAL), c.l(RAH));
        c.mac = if haut & (1 << 31) != 0 {
            [bas as u8, (bas >> 8) as u8, (bas >> 16) as u8, (bas >> 24) as u8, haut as u8, (haut >> 8) as u8]
        } else {
            let mut m = [0u8; 6];
            for k in 0..3 {
                let w = c.eeprom(k as u32).ok_or("adresse illisible")?;
                m[2 * k] = w as u8;
                m[2 * k + 1] = (w >> 8) as u8;
            }
            m
        };
        c.e(IMC, 0xFFFF_FFFF);
        c.e(CTRL, c.l(CTRL) | (1 << 26));
        horloge::attendre_us(20_000);
        for _ in 0..1000 {
            if c.l(CTRL) & (1 << 26) == 0 {
                break;
            }
            horloge::attendre_us(100);
        }
        c.e(IMC, 0xFFFF_FFFF);
        let _ = c.l(ICR);
        // Lien : négociation automatique ; ni remise à zéro du lien ni VLAN.
        let ctrl = (c.l(CTRL) | (1 << 6) | (1 << 5)) & !((1 << 3) | (1 << 31) | (1 << 30) | (1 << 7));
        c.e(CTRL, ctrl);
        c.e(RAL, u32::from_le_bytes([c.mac[0], c.mac[1], c.mac[2], c.mac[3]]));
        c.e(RAH, u32::from(u16::from_le_bytes([c.mac[4], c.mac[5]])) | (1 << 31));
        for k in 0..128 {
            c.e(MTA + 4 * k, 0);
        }
        // Réception : chaque descripteur pointe son tampon.
        for k in 0..ANNEAU {
            let d = (c.rx_d.1 + 16 * k as u64) as *mut u64;
            unsafe {
                d.write_volatile(c.rx_t.phys(k));
                d.add(1).write_volatile(0);
            }
        }
        c.e(RDBAL, c.rx_d.0 as u32);
        c.e(RDBAH, (c.rx_d.0 >> 32) as u32);
        c.e(RDLEN, (ANNEAU * 16) as u32);
        c.e(RDH, 0);
        c.e(RDT, (ANNEAU - 1) as u32);
        // EN, diffusions acceptées, somme Ethernet retirée, tampons de 2048 octets.
        c.e(RCTL, (1 << 1) | (1 << 15) | (1 << 26));
        unsafe { core::ptr::write_bytes(c.tx_d.1 as *mut u8, 0, 4096) };
        c.e(TDBAL, c.tx_d.0 as u32);
        c.e(TDBAH, (c.tx_d.0 >> 32) as u32);
        c.e(TDLEN, (ANNEAU * 16) as u32);
        c.e(TDH, 0);
        c.e(TDT, 0);
        // EN, trames courtes complétées, seuil de collision, distance de collision (duplex intégral).
        c.e(TCTL, (1 << 1) | (1 << 3) | (0x0F << 4) | (0x40 << 12));
        c.e(TIPG, 0x0060_200A);
        Ok(c)
    }

    fn eeprom(&self, mot: u32) -> Option<u16> {
        // Deux formats : 82540 (adresse au bit 8, fini au bit 4) et 82574 et suivants (bit 2, fini au bit 1).
        for (decalage, fini) in [(8, 1 << 4), (2, 1 << 1)] {
            self.e(e1000::EERD, 1 | (mot << decalage));
            for _ in 0..1000 {
                let v = self.l(e1000::EERD);
                if v & fini != 0 {
                    return Some((v >> 16) as u16);
                }
                horloge::attendre_us(10);
            }
        }
        None
    }
}

impl Carte for E1000 {
    fn nom(&self) -> &'static str {
        self.nom
    }
    fn mac(&self) -> Mac {
        self.mac
    }
    fn lien(&self) -> bool {
        self.l(e1000::STATUT) & 2 != 0
    }
    fn tout_recevoir(&mut self, oui: bool) {
        // UPE et MPE : toutes les trames, pas seulement les nôtres.
        let r = self.l(e1000::RCTL);
        self.e(e1000::RCTL, if oui { r | (1 << 3) | (1 << 4) } else { r & !((1 << 3) | (1 << 4)) });
    }

    fn envoyer(&mut self, t: &[u8]) -> bool {
        let d = (self.tx_d.1 + 16 * self.tx_k as u64) as *mut u8;
        unsafe {
            // Un descripteur déjà servi doit être rendu (DD) avant d'être repris.
            let cmd = d.add(11).read_volatile();
            if cmd != 0 && d.add(12).read_volatile() & 1 == 0 {
                return false;
            }
            self.tx_t.tranche(self.tx_k, t.len()).copy_from_slice(t);
            (d as *mut u64).write_volatile(self.tx_t.phys(self.tx_k));
            (d.add(8) as *mut u16).write_volatile(t.len() as u16);
            d.add(10).write_volatile(0);
            d.add(12).write_volatile(0);
            // Fin de trame, somme Ethernet ajoutée, état rendu.
            d.add(11).write_volatile(1 | 2 | 8);
        }
        fence(Ordering::SeqCst);
        self.tx_k = (self.tx_k + 1) % ANNEAU;
        self.e(e1000::TDT, self.tx_k as u32);
        true
    }
    fn recevoir(&mut self, f: &mut dyn FnMut(&[u8])) {
        loop {
            let d = (self.rx_d.1 + 16 * self.rx_k as u64) as *mut u8;
            let statut = unsafe { d.add(12).read_volatile() };
            if statut & 1 == 0 {
                break;
            }
            fence(Ordering::SeqCst);
            let (n, erreurs) = unsafe { ((d.add(8) as *const u16).read_volatile() as usize, d.add(13).read_volatile()) };
            if statut & 2 != 0 && erreurs == 0 {
                f(self.rx_t.tranche(self.rx_k, n));
            }
            unsafe { d.add(12).write_volatile(0) };
            let rendu = self.rx_k;
            self.rx_k = (self.rx_k + 1) % ANNEAU;
            self.e(e1000::RDT, rendu as u32);
        }
    }
}

/// Realtek RTL8111/8168 (et 8101) : descripteurs de 16 octets, bit « à la carte » (OWN).
struct Rtl8168 {
    r: u64,
    rx_d: (u64, u64),
    tx_d: (u64, u64),
    rx_t: Tampons,
    tx_t: Tampons,
    rx_k: usize,
    tx_k: usize,
    mac: Mac,
}

const OWN: u32 = 1 << 31;
const EOR: u32 = 1 << 30;
const FS: u32 = 1 << 29;
const LS: u32 = 1 << 28;

impl Rtl8168 {
    fn l8(&self, r: u64) -> u8 {
        unsafe { ((self.r + r) as *const u8).read_volatile() }
    }
    fn e8(&self, r: u64, v: u8) {
        unsafe { ((self.r + r) as *mut u8).write_volatile(v) }
    }
    fn e16(&self, r: u64, v: u16) {
        unsafe { ((self.r + r) as *mut u16).write_volatile(v) }
    }
    fn e32(&self, r: u64, v: u32) {
        unsafe { ((self.r + r) as *mut u32).write_volatile(v) }
    }
    fn l32(&self, r: u64) -> u32 {
        unsafe { ((self.r + r) as *const u32).read_volatile() }
    }

    fn ouvrir(f: &Fonction) -> Result<Rtl8168, &'static str> {
        f.activer();
        // Les registres en mémoire : zone 2 (zone 1 sur certaines cartes).
        let r = f.projeter(2).or_else(|| f.projeter(1)).ok_or("registres absents")?;
        let rx_d = memoire::dma(1).ok_or("pas de mémoire")?;
        let tx_d = memoire::dma(1).ok_or("pas de mémoire")?;
        let mut c = Rtl8168 { r, rx_d, tx_d, rx_t: Tampons::new(ANNEAU)?, tx_t: Tampons::new(ANNEAU)?, rx_k: 0, tx_k: 0, mac: [0; 6] };
        c.e8(0x37, 0x10);
        for _ in 0..1000 {
            if c.l8(0x37) & 0x10 == 0 {
                break;
            }
            horloge::attendre_us(100);
        }
        c.mac = core::array::from_fn(|k| c.l8(k as u64));
        for k in 0..ANNEAU {
            let d = (c.rx_d.1 + 16 * k as u64) as *mut u32;
            let fin = if k == ANNEAU - 1 { EOR } else { 0 };
            unsafe {
                d.add(1).write_volatile(0);
                (d.add(2) as *mut u64).write_volatile(c.rx_t.phys(k));
                d.write_volatile(OWN | fin | TAMPON as u32);
            }
        }
        unsafe { core::ptr::write_bytes(c.tx_d.1 as *mut u8, 0, 4096) };
        // Fin de l'anneau d'émission.
        unsafe { ((c.tx_d.1 + 16 * (ANNEAU as u64 - 1)) as *mut u32).write_volatile(EOR) };
        c.e8(0x50, 0xC0); // réglages déverrouillés
        c.e32(0x44, 0x0000_E70E); // diffusions, multidiffusions, notre adresse ; rafales DMA sans limite
        c.e8(0x37, 0x04); // émission en marche avant de la régler
        c.e32(0x40, 0x0300_0700);
        c.e16(0xDA, TAMPON as u16); // taille maximale reçue
        c.e8(0xEC, 0x3B);
        c.e32(0x20, c.tx_d.0 as u32);
        c.e32(0x24, (c.tx_d.0 >> 32) as u32);
        c.e32(0xE4, c.rx_d.0 as u32);
        c.e32(0xE8, (c.rx_d.0 >> 32) as u32);
        c.e8(0x37, 0x0C); // réception et émission
        c.e16(0x3C, 0); // pas d'interruptions : la tâche du réseau lit les anneaux
        c.e16(0x3E, 0xFFFF);
        c.e8(0x50, 0x00);
        Ok(c)
    }
}

impl Carte for Rtl8168 {
    fn nom(&self) -> &'static str {
        "Realtek RTL8168"
    }
    fn mac(&self) -> Mac {
        self.mac
    }
    fn lien(&self) -> bool {
        self.l8(0x6C) & 2 != 0
    }
    fn tout_recevoir(&mut self, oui: bool) {
        // AcceptAllPhys.
        let r = self.l32(0x44);
        self.e32(0x44, if oui { r | 1 } else { r & !1 });
    }

    fn envoyer(&mut self, t: &[u8]) -> bool {
        let d = (self.tx_d.1 + 16 * self.tx_k as u64) as *mut u32;
        let fin = if self.tx_k == ANNEAU - 1 { EOR } else { 0 };
        unsafe {
            if d.read_volatile() & OWN != 0 {
                return false;
            }
            self.tx_t.tranche(self.tx_k, t.len()).copy_from_slice(t);
            d.add(1).write_volatile(0);
            (d.add(2) as *mut u64).write_volatile(self.tx_t.phys(self.tx_k));
            fence(Ordering::SeqCst);
            d.write_volatile(OWN | fin | FS | LS | t.len() as u32);
        }
        fence(Ordering::SeqCst);
        self.tx_k = (self.tx_k + 1) % ANNEAU;
        self.e8(0x38, 0x40);
        true
    }
    fn recevoir(&mut self, f: &mut dyn FnMut(&[u8])) {
        loop {
            let d = (self.rx_d.1 + 16 * self.rx_k as u64) as *mut u32;
            let o = unsafe { d.read_volatile() };
            if o & OWN != 0 {
                break;
            }
            fence(Ordering::SeqCst);
            let n = (o & 0x3FFF) as usize;
            // Trame entière, sans erreur (bit 21), somme Ethernet (4 octets) retirée.
            if o & (FS | LS) == FS | LS && o & (1 << 21) == 0 && n > 4 {
                f(self.rx_t.tranche(self.rx_k, n - 4));
            }
            let fin = if self.rx_k == ANNEAU - 1 { EOR } else { 0 };
            unsafe { d.write_volatile(OWN | fin | TAMPON as u32) };
            self.rx_k = (self.rx_k + 1) % ANNEAU;
        }
    }
}
