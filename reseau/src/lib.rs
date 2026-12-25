//! La pile réseau du système, sans entrées-sorties : on lui donne les trames Ethernet reçues et l'heure, elle
//! rend les trames à émettre. Le noyau y branche ses pilotes de cartes ; les tests (sur le Mac) relient deux
//! piles par un lien qui perd, double et mélange les trames.
//!
//! - Ethernet, ARP (cache, file d'attente des paquets dont on cherche l'adresse), IPv4 sans fragments, ICMP
//!   (répond aux échos, en envoie) ;
//! - UDP (prises liées à un port, diffusion) ; TCP ([`tcp`]) : connexions sortantes et entrantes, fenêtres,
//!   retransmissions, segments hors d'ordre gardés, fermeture propre ou brutale ;
//! - boucle locale (127.0.0.0/8, et sa propre adresse) : les paquets reviennent sans passer par la carte
//!   ([`Pile::boucler`]) ; rien de 127.0.0.0/8 n'est accepté de la carte ;
//! - DHCP ([`dhcp`]), adresse de lien local (169.254.x.y) si personne ne répond ; DNS ([`dns`]) ; NTP ([`ntp`]).
//!
//! Le temps est donné en millisecondes (n'importe quelle origine, qui ne recule pas).

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod dhcp;
pub mod dns;
pub mod ntp;
pub mod tcp;
#[cfg(test)]
mod tests;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

pub type Ip = [u8; 4];
pub type Mac = [u8; 6];
/// Une prise (UDP ou TCP) ou une demande (DNS, ping).
pub type Id = u32;

pub const DIFFUSION: Ip = [255; 4];
/// Toutes les adresses de la machine (écouter).
pub const TOUTES: Ip = [0; 4];
/// La machine elle-même.
pub const LOCALE: Ip = [127, 0, 0, 1];
pub const MAC_DIFFUSION: Mac = [0xFF; 6];
pub const MTU: usize = 1500;
/// Taille d'une trame complète (sans la somme de contrôle Ethernet).
pub const TRAME_MAX: usize = MTU + 14;

const ETHER_IP: u16 = 0x0800;
const ETHER_ARP: u16 = 0x0806;
const ICMP: u8 = 1;
pub(crate) const TCP: u8 = 6;
const UDP: u8 = 17;

/// Un paquet attend son adresse Ethernet au plus tant.
const ARP_ATTENTE: u64 = 3000;
const ARP_DUREE: u64 = 300_000;
/// Datagrammes gardés par prise UDP.
const UDP_FILE: usize = 128;
/// Paquets en route dans la boucle locale.
const BOUCLE_MAX: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erreur {
    /// Pas encore d'adresse (DHCP en cours).
    PasDAdresse,
    /// Port déjà pris.
    PortPris,
    /// Prise ou demande inconnue.
    Inconnue,
    /// Connexion refusée (rien n'écoute).
    Refusee,
    /// Pas de réponse.
    Delai,
    /// Connexion coupée par l'autre bout.
    Reinitialisee,
    /// Connexion fermée.
    Fermee,
    /// Nom inconnu (DNS).
    Introuvable,
    /// Trop gros (un datagramme dépasse ce que tient une trame).
    Trop,
}

/// Les adresses de la machine sur son réseau.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Adresses {
    pub ip: Ip,
    pub masque: Ip,
    /// [0; 4] : pas de passerelle (réseau local seulement).
    pub passerelle: Ip,
    pub dns: Ip,
}

impl Adresses {
    fn local(&self, d: Ip) -> bool {
        (0..4).all(|k| d[k] & self.masque[k] == self.ip[k] & self.masque[k])
    }
    fn diffusion_locale(&self) -> Ip {
        core::array::from_fn(|k| self.ip[k] | !self.masque[k])
    }
}

/// D'où viennent les adresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origine {
    Aucune,
    Dhcp,
    /// 169.254.x.y : personne n'a répondu au DHCP (deux machines reliées directement).
    LienLocal,
    Fixe,
}

pub struct Udp {
    /// L'adresse à laquelle elle est liée ([`TOUTES`] : n'importe laquelle).
    adresse: Ip,
    port: u16,
    /// Le seul correspondant écouté, s'il y en a un.
    distant: Option<(Ip, u16)>,
    file: VecDeque<(Ip, u16, Vec<u8>)>,
}

/// Une prise d'échos ICMP (`ping`) : son identifiant, les réponses reçues (expéditeur, message entier).
struct Echos {
    ident: u16,
    file: VecDeque<(Ip, Vec<u8>)>,
}

pub struct Pile {
    pub mac: Mac,
    pub adresses: Option<Adresses>,
    pub origine: Origine,
    /// Serveur DNS imposé (adresse, port) ; sinon celui du DHCP, port 53.
    pub serveur_dns: Option<(Ip, u16)>,
    arp: BTreeMap<Ip, (Mac, u64)>,
    arp_demandes: BTreeMap<Ip, u64>,
    attente_arp: Vec<(Ip, Vec<u8>, u64)>,
    sortie: VecDeque<Vec<u8>>,
    boucle: VecDeque<Vec<u8>>,
    udp: BTreeMap<Id, Udp>,
    icmp: BTreeMap<Id, Echos>,
    pub(crate) tcp: tcp::Connexions,
    echos: BTreeMap<Id, (Ip, u16, u64, Option<u64>)>,
    id_suivant: Id,
    port_suivant: u16,
    hasard: u64,
    ident_ip: u16,
    pub(crate) maintenant: u64,
    pub(crate) dhcp: dhcp::Client,
    pub(crate) dns: dns::Resolveur,
    /// Ce qui s'est passé (adresse obtenue…), pour le journal du système.
    pub evenements: VecDeque<String>,
    /// Trames reçues et émises, ignorées.
    pub compteurs: [u64; 3],
}

#[inline]
pub(crate) fn u16_(d: &[u8], i: usize) -> u16 {
    u16::from_be_bytes([d[i], d[i + 1]])
}
#[inline]
pub(crate) fn u32_(d: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]])
}
pub(crate) fn ip_(d: &[u8], i: usize) -> Ip {
    [d[i], d[i + 1], d[i + 2], d[i + 3]]
}

/// Somme de contrôle de l'Internet (complément à un), à partir d'une somme déjà commencée.
pub(crate) fn somme(mut s: u32, d: &[u8]) -> u32 {
    let mut i = 0;
    while i + 1 < d.len() {
        s += u32::from(u16_(d, i));
        i += 2;
    }
    if i < d.len() {
        s += u32::from(d[i]) << 8;
    }
    s
}

pub(crate) fn finir_somme(mut s: u32) -> u16 {
    while s >> 16 != 0 {
        s = (s & 0xFFFF) + (s >> 16);
    }
    !(s as u16)
}

/// Somme de l'en-tête fictif de TCP et UDP.
pub(crate) fn pseudo(src: Ip, dst: Ip, proto: u8, longueur: usize) -> u32 {
    somme(somme(0, &src), &dst) + u32::from(proto) + longueur as u32
}

/// Écrit une adresse IPv4 en texte.
pub fn texte_ip(ip: Ip) -> String {
    alloc::format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

/// Lit « a.b.c.d ».
pub fn lire_ip(t: &str) -> Option<Ip> {
    let mut ip = [0u8; 4];
    let mut n = 0;
    for (k, p) in t.split('.').enumerate() {
        if k >= 4 || p.is_empty() || p.len() > 3 || !p.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        ip[k] = p.parse().ok()?;
        n += 1;
    }
    (n == 4).then_some(ip)
}

impl Pile {
    /// Une pile pour la carte `mac` ; `graine` : du hasard (numéros de séquence, ports, identifiants DHCP).
    pub fn new(mac: Mac, graine: u64) -> Pile {
        Pile {
            mac,
            adresses: None,
            origine: Origine::Aucune,
            serveur_dns: None,
            arp: BTreeMap::new(),
            arp_demandes: BTreeMap::new(),
            attente_arp: Vec::new(),
            sortie: VecDeque::new(),
            boucle: VecDeque::new(),
            udp: BTreeMap::new(),
            icmp: BTreeMap::new(),
            tcp: tcp::Connexions::default(),
            echos: BTreeMap::new(),
            id_suivant: 1,
            port_suivant: 49152 + (graine % 8192) as u16,
            hasard: graine | 1,
            ident_ip: graine as u16,
            maintenant: 0,
            dhcp: dhcp::Client::default(),
            dns: dns::Resolveur::default(),
            evenements: VecDeque::new(),
            compteurs: [0; 3],
        }
    }

    pub(crate) fn hasard(&mut self) -> u64 {
        self.hasard ^= self.hasard << 13;
        self.hasard ^= self.hasard >> 7;
        self.hasard ^= self.hasard << 17;
        self.hasard
    }

    pub(crate) fn nouvel_id(&mut self) -> Id {
        self.id_suivant = self.id_suivant.wrapping_add(1).max(1);
        self.id_suivant
    }

    /// Un port libre (49152 à 65535), ni en UDP ni en TCP.
    pub(crate) fn port_ephemere(&mut self) -> u16 {
        for _ in 0..16384 {
            self.port_suivant = if self.port_suivant >= 65535 { 49152 } else { self.port_suivant + 1 };
            let p = self.port_suivant;
            if !self.udp.values().any(|u| u.port == p) && !self.tcp.port_pris(p) {
                return p;
            }
        }
        0
    }

    pub(crate) fn evenement(&mut self, t: String) {
        if self.evenements.len() < 64 {
            self.evenements.push_back(t);
        }
    }

    /// Des adresses fixes (pas de DHCP).
    pub fn configurer(&mut self, a: Adresses) {
        self.adresses = Some(a);
        self.origine = Origine::Fixe;
        self.dhcp.arreter();
        self.annoncer();
    }

    /// Change d'adresses (DHCP, lien local) : les autres machines l'apprennent par une annonce ARP.
    pub(crate) fn adopter(&mut self, a: Adresses, origine: Origine) {
        let change = self.adresses != Some(a);
        self.adresses = Some(a);
        self.origine = origine;
        if change {
            let t = alloc::format!(
                "adresse {} ({}), masque {}, passerelle {}, dns {}",
                texte_ip(a.ip),
                match origine {
                    Origine::Dhcp => "DHCP",
                    Origine::LienLocal => "lien local",
                    _ => "fixe",
                },
                texte_ip(a.masque),
                texte_ip(a.passerelle),
                texte_ip(a.dns)
            );
            self.evenement(t);
            self.annoncer();
        }
    }

    fn annoncer(&mut self) {
        if let Some(a) = self.adresses {
            self.envoyer_arp(1, MAC_DIFFUSION, a.ip, a.ip);
        }
    }

    /// La prochaine trame à émettre.
    pub fn trame_a_envoyer(&mut self) -> Option<Vec<u8>> {
        let t = self.sortie.pop_front()?;
        self.compteurs[1] += 1;
        Some(t)
    }

    /// Des trames attendent d'être émises.
    pub fn a_emettre(&self) -> bool {
        !self.sortie.is_empty()
    }

    fn emettre(&mut self, dst: Mac, ether: u16, corps: &[u8]) {
        let mut t = Vec::with_capacity((14 + corps.len()).max(60));
        t.extend_from_slice(&dst);
        t.extend_from_slice(&self.mac);
        t.extend_from_slice(&ether.to_be_bytes());
        t.extend_from_slice(corps);
        t.resize(t.len().max(60), 0);
        if self.sortie.len() < 4096 {
            self.sortie.push_back(t);
        }
    }

    // --- Réception ----------------------------------------------------------------------------------------

    /// Une trame reçue (sans la somme de contrôle Ethernet).
    pub fn recevoir(&mut self, t: &[u8], maintenant: u64) {
        self.maintenant = self.maintenant.max(maintenant);
        self.compteurs[0] += 1;
        if t.len() < 14 {
            return;
        }
        let dst: Mac = t[..6].try_into().unwrap();
        if dst != self.mac && dst != MAC_DIFFUSION {
            self.compteurs[2] += 1;
            return;
        }
        match u16_(t, 12) {
            ETHER_ARP => self.recevoir_arp(&t[14..]),
            ETHER_IP => self.recevoir_ip(&t[14..], false),
            _ => self.compteurs[2] += 1,
        }
    }

    fn recevoir_arp(&mut self, d: &[u8]) {
        if d.len() < 28 || u16_(d, 0) != 1 || u16_(d, 2) != ETHER_IP || d[4] != 6 || d[5] != 4 {
            return;
        }
        let op = u16_(d, 6);
        let sha: Mac = d[8..14].try_into().unwrap();
        let spa = ip_(d, 14);
        let tpa = ip_(d, 24);
        if spa != [0; 4] {
            self.apprendre(spa, sha);
        }
        if op == 1
            && let Some(a) = self.adresses
            && tpa == a.ip
            && spa != a.ip
        {
            self.envoyer_arp(2, sha, a.ip, spa);
        }
    }

    fn apprendre(&mut self, ip: Ip, mac: Mac) {
        self.arp.insert(ip, (mac, self.maintenant));
        self.arp_demandes.remove(&ip);
        // Les paquets qui l'attendaient partent.
        let mut k = 0;
        while k < self.attente_arp.len() {
            if self.attente_arp[k].0 == ip {
                let (_, p, _) = self.attente_arp.remove(k);
                self.emettre(mac, ETHER_IP, &p);
            } else {
                k += 1;
            }
        }
    }

    fn envoyer_arp(&mut self, op: u16, cible_mac: Mac, src: Ip, cible: Ip) {
        let mut d = [0u8; 28];
        d[0..2].copy_from_slice(&1u16.to_be_bytes());
        d[2..4].copy_from_slice(&ETHER_IP.to_be_bytes());
        d[4] = 6;
        d[5] = 4;
        d[6..8].copy_from_slice(&op.to_be_bytes());
        d[8..14].copy_from_slice(&self.mac);
        d[14..18].copy_from_slice(&src);
        if op == 2 {
            d[18..24].copy_from_slice(&cible_mac);
        }
        d[24..28].copy_from_slice(&cible);
        self.emettre(cible_mac, ETHER_ARP, &d);
    }

    /// Donne à la pile les paquets qu'elle s'est envoyés (boucle locale), et ceux qu'ils provoquent ; vrai s'il y
    /// en avait. À appeler après toute opération.
    pub fn boucler(&mut self) -> bool {
        let mut fait = 0;
        while fait < BOUCLE_MAX
            && let Some(p) = self.boucle.pop_front()
        {
            self.recevoir_ip(&p, true);
            fait += 1;
        }
        fait > 0
    }

    /// `d` est-elle une adresse de cette machine ?
    pub fn est_a_nous(&self, d: Ip) -> bool {
        d[0] == 127 || self.adresses.is_some_and(|a| a.ip == d)
    }

    /// L'adresse d'où part ce qui va vers `dst`.
    pub fn source(&self, dst: Ip) -> Ip {
        if dst[0] == 127 { LOCALE } else { self.adresses.map_or(TOUTES, |a| a.ip) }
    }

    /// Peut-on envoyer vers `dst` ?
    fn joignable(&self, dst: Ip) -> Result<(), Erreur> {
        if dst[0] == 127 || self.adresses.is_some() { Ok(()) } else { Err(Erreur::PasDAdresse) }
    }

    fn recevoir_ip(&mut self, d: &[u8], boucle: bool) {
        if d.len() < 20 || d[0] >> 4 != 4 {
            return;
        }
        let ihl = usize::from(d[0] & 15) * 4;
        let total = usize::from(u16_(d, 2));
        if ihl < 20 || total < ihl || total > d.len() || finir_somme(somme(0, &d[..ihl])) != 0 {
            self.compteurs[2] += 1;
            return;
        }
        // Pas de fragments.
        if u16_(d, 6) & 0x3FFF != 0 {
            self.compteurs[2] += 1;
            return;
        }
        let (src, dst, proto) = (ip_(d, 12), ip_(d, 16), d[9]);
        let pour_nous = match self.adresses {
            _ if boucle => true,
            // Une adresse de la boucle locale ne vient jamais de la carte.
            _ if src[0] == 127 || dst[0] == 127 => false,
            Some(a) => dst == a.ip || dst == DIFFUSION || dst == a.diffusion_locale(),
            // Sans adresse, on prend tout (une offre DHCP peut arriver à l'adresse proposée).
            None => true,
        };
        if !pour_nous {
            self.compteurs[2] += 1;
            return;
        }
        let corps = &d[ihl..total];
        match proto {
            ICMP => self.recevoir_icmp(src, dst, corps),
            UDP => self.recevoir_udp(src, dst, corps),
            TCP => tcp::recevoir(self, src, dst, corps),
            _ => {}
        }
    }

    fn recevoir_icmp(&mut self, src: Ip, dst: Ip, d: &[u8]) {
        if d.len() < 8 || finir_somme(somme(0, d)) != 0 {
            return;
        }
        match d[0] {
            // Écho : on répond (pas à une diffusion).
            8 if dst != DIFFUSION => {
                let mut r = d.to_vec();
                r[0] = 0;
                r[2] = 0;
                r[3] = 0;
                let s = finir_somme(somme(0, &r));
                r[2..4].copy_from_slice(&s.to_be_bytes());
                let _ = self.envoyer_ip(src, ICMP, &r);
            }
            0 => {
                let (ident, seq) = (u16_(d, 4), u16_(d, 6));
                let t = self.maintenant;
                for e in self.echos.values_mut() {
                    if e.0 == src && e.1 == ident && seq == 1 && e.3.is_none() {
                        e.3 = Some(t - e.2);
                    }
                }
                if let Some(e) = self.icmp.values_mut().find(|e| e.ident == ident)
                    && e.file.len() < UDP_FILE
                {
                    e.file.push_back((src, d.to_vec()));
                }
            }
            _ => {}
        }
    }

    fn recevoir_udp(&mut self, src: Ip, dst: Ip, d: &[u8]) {
        if d.len() < 8 {
            return;
        }
        let longueur = usize::from(u16_(d, 4));
        if longueur < 8 || longueur > d.len() {
            return;
        }
        let d = &d[..longueur];
        if u16_(d, 6) != 0 && finir_somme(somme(pseudo(src, dst, UDP, longueur), d)) != 0 {
            self.compteurs[2] += 1;
            return;
        }
        let (sport, dport) = (u16_(d, 0), u16_(d, 2));
        let corps = &d[8..];
        if dport == dhcp::PORT_CLIENT {
            dhcp::recevoir(self, corps);
            return;
        }
        if self.dns.prise(dport) {
            dns::recevoir(self, src, sport, corps);
            return;
        }
        if let Some(u) = self.udp.values_mut().find(|u| u.port == dport)
            && (u.adresse == TOUTES || u.adresse == dst)
            && u.distant.is_none_or(|x| x == (src, sport))
            && u.file.len() < UDP_FILE
        {
            u.file.push_back((src, sport, corps.to_vec()));
        }
    }

    // --- Émission IP ------------------------------------------------------------------------------------------

    /// Envoie un paquet IP (cherche l'adresse Ethernet du prochain saut s'il le faut).
    pub(crate) fn envoyer_ip(&mut self, dst: Ip, proto: u8, corps: &[u8]) -> Result<(), Erreur> {
        if corps.len() + 20 > MTU {
            return Err(Erreur::Trop);
        }
        let src = self.source(dst);
        let mut p = Vec::with_capacity(20 + corps.len());
        p.extend_from_slice(&[0x45, 0]);
        p.extend_from_slice(&((20 + corps.len()) as u16).to_be_bytes());
        self.ident_ip = self.ident_ip.wrapping_add(1);
        p.extend_from_slice(&self.ident_ip.to_be_bytes());
        p.extend_from_slice(&0x4000u16.to_be_bytes());
        p.extend_from_slice(&[64, proto, 0, 0]);
        p.extend_from_slice(&src);
        p.extend_from_slice(&dst);
        let s = finir_somme(somme(0, &p));
        p[10..12].copy_from_slice(&s.to_be_bytes());
        p.extend_from_slice(corps);
        if self.est_a_nous(dst) {
            if self.boucle.len() < BOUCLE_MAX {
                self.boucle.push_back(p);
            }
            return Ok(());
        }
        // Le prochain saut.
        let saut = match self.adresses {
            _ if dst == DIFFUSION => None,
            Some(a) if dst == a.diffusion_locale() => None,
            Some(a) if a.local(dst) => Some(dst),
            Some(a) if a.passerelle != [0; 4] => Some(a.passerelle),
            Some(_) => Some(dst),
            None => return Err(Erreur::PasDAdresse),
        };
        match saut {
            None => self.emettre(MAC_DIFFUSION, ETHER_IP, &p),
            Some(s) => match self.arp.get(&s) {
                Some(&(mac, _)) => self.emettre(mac, ETHER_IP, &p),
                None => {
                    if self.attente_arp.len() < 256 {
                        self.attente_arp.push((s, p, self.maintenant));
                    }
                    if !self.arp_demandes.contains_key(&s) {
                        self.arp_demandes.insert(s, self.maintenant);
                        let src = self.adresses.map_or([0; 4], |a| a.ip);
                        self.envoyer_arp(1, MAC_DIFFUSION, src, s);
                    }
                }
            },
        }
        Ok(())
    }

    pub(crate) fn envoyer_udp(&mut self, sport: u16, dst: Ip, dport: u16, corps: &[u8]) -> Result<(), Erreur> {
        if corps.len() + 28 > MTU {
            return Err(Erreur::Trop);
        }
        let src = self.source(dst);
        let n = 8 + corps.len();
        let mut d = Vec::with_capacity(n);
        d.extend_from_slice(&sport.to_be_bytes());
        d.extend_from_slice(&dport.to_be_bytes());
        d.extend_from_slice(&(n as u16).to_be_bytes());
        d.extend_from_slice(&[0, 0]);
        d.extend_from_slice(corps);
        let s = match finir_somme(somme(pseudo(src, dst, UDP, n), &d)) {
            0 => 0xFFFF,
            s => s,
        };
        d[6..8].copy_from_slice(&s.to_be_bytes());
        self.envoyer_ip(dst, UDP, &d)
    }

    // --- Temps ----------------------------------------------------------------------------------------------

    /// Fait avancer les minuteries (retransmissions, DHCP, DNS, ARP) ; à appeler souvent (toutes les 10 ms).
    pub fn minuter(&mut self, maintenant: u64) {
        self.maintenant = self.maintenant.max(maintenant);
        let t = self.maintenant;
        // ARP : on redemande chaque seconde ; les paquets qui attendent trop sont perdus.
        self.attente_arp.retain(|x| t - x.2 < ARP_ATTENTE);
        let a_redemander: Vec<Ip> = self.arp_demandes.iter().filter(|x| t - *x.1 >= 1000).map(|x| *x.0).collect();
        for ip in a_redemander {
            if self.attente_arp.iter().any(|x| x.0 == ip) {
                self.arp_demandes.insert(ip, t);
                let src = self.adresses.map_or([0; 4], |a| a.ip);
                self.envoyer_arp(1, MAC_DIFFUSION, src, ip);
            } else {
                self.arp_demandes.remove(&ip);
            }
        }
        self.arp.retain(|_, x| t - x.1 < ARP_DUREE);
        dhcp::minuter(self);
        dns::minuter(self);
        tcp::minuter(self);
    }

    // --- UDP ------------------------------------------------------------------------------------------------

    /// Une prise UDP liée au port `port` (0 : un port libre) ; rend son numéro.
    pub fn udp_ouvrir(&mut self, port: u16) -> Result<Id, Erreur> {
        self.udp_ouvrir_sur(TOUTES, port)
    }

    /// De même, pour les seuls datagrammes envoyés à `adresse`.
    pub fn udp_ouvrir_sur(&mut self, adresse: Ip, port: u16) -> Result<Id, Erreur> {
        let port = if port == 0 { self.port_ephemere() } else { port };
        if port == 0 || port == dhcp::PORT_CLIENT || self.udp.values().any(|u| u.port == port) {
            return Err(Erreur::PortPris);
        }
        let id = self.nouvel_id();
        self.udp.insert(id, Udp { adresse, port, distant: None, file: VecDeque::new() });
        Ok(id)
    }

    /// N'écoute plus que ce correspondant (`None` : tout le monde) ; ce qui attendait des autres est oublié.
    pub fn udp_lier(&mut self, id: Id, distant: Option<(Ip, u16)>) {
        if let Some(u) = self.udp.get_mut(&id) {
            u.distant = distant;
            u.file.retain(|x| distant.is_none_or(|d| d == (x.0, x.1)));
        }
    }

    pub fn udp_port(&self, id: Id) -> Option<u16> {
        self.udp.get(&id).map(|u| u.port)
    }

    pub fn udp_envoyer(&mut self, id: Id, dst: Ip, port: u16, d: &[u8]) -> Result<(), Erreur> {
        let sport = self.udp.get(&id).ok_or(Erreur::Inconnue)?.port;
        self.joignable(dst)?;
        self.envoyer_udp(sport, dst, port, d)
    }

    /// Le plus ancien datagramme reçu : (expéditeur, son port, contenu).
    pub fn udp_recevoir(&mut self, id: Id) -> Result<Option<(Ip, u16, Vec<u8>)>, Erreur> {
        Ok(self.udp.get_mut(&id).ok_or(Erreur::Inconnue)?.file.pop_front())
    }

    /// Le même, laissé dans la file.
    pub fn udp_regarder(&self, id: Id) -> Result<Option<(Ip, u16, Vec<u8>)>, Erreur> {
        Ok(self.udp.get(&id).ok_or(Erreur::Inconnue)?.file.front().cloned())
    }

    pub fn udp_attend(&self, id: Id) -> bool {
        self.udp.get(&id).is_some_and(|u| !u.file.is_empty())
    }

    pub fn udp_fermer(&mut self, id: Id) {
        self.udp.remove(&id);
    }

    // --- Prises d'échos ICMP -----------------------------------------------------------------------------

    /// Une prise d'échos : elle envoie des demandes d'écho et reçoit leurs réponses, rien d'autre.
    pub fn icmp_ouvrir(&mut self) -> Id {
        let ident = loop {
            let x = self.hasard() as u16;
            if x != 0 && !self.icmp.values().any(|e| e.ident == x) && !self.echos.values().any(|e| e.1 == x) {
                break x;
            }
        };
        let id = self.nouvel_id();
        self.icmp.insert(id, Echos { ident, file: VecDeque::new() });
        id
    }

    pub fn icmp_ident(&self, id: Id) -> Option<u16> {
        self.icmp.get(&id).map(|e| e.ident)
    }

    /// Envoie la demande d'écho `d` (message ICMP entier) ; son identifiant devient celui de la prise.
    pub fn icmp_envoyer(&mut self, id: Id, dst: Ip, d: &[u8]) -> Result<(), Erreur> {
        let ident = self.icmp.get(&id).ok_or(Erreur::Inconnue)?.ident;
        if d.len() < 8 || d[0] != 8 || d[1] != 0 {
            return Err(Erreur::Inconnue);
        }
        self.joignable(dst)?;
        let mut d = d.to_vec();
        d[2..4].copy_from_slice(&[0, 0]);
        d[4..6].copy_from_slice(&ident.to_be_bytes());
        let s = finir_somme(somme(0, &d));
        d[2..4].copy_from_slice(&s.to_be_bytes());
        self.envoyer_ip(dst, ICMP, &d)
    }

    pub fn icmp_recevoir(&mut self, id: Id) -> Result<Option<(Ip, Vec<u8>)>, Erreur> {
        Ok(self.icmp.get_mut(&id).ok_or(Erreur::Inconnue)?.file.pop_front())
    }

    pub fn icmp_attend(&self, id: Id) -> bool {
        self.icmp.get(&id).is_some_and(|e| !e.file.is_empty())
    }

    pub fn icmp_fermer(&mut self, id: Id) {
        self.icmp.remove(&id);
    }

    // --- Écho (ping) -------------------------------------------------------------------------------------

    /// Envoie un écho ICMP ; [`Pile::echo_resultat`] dit le temps de l'aller-retour.
    pub fn echo(&mut self, dst: Ip) -> Result<Id, Erreur> {
        let id = self.nouvel_id();
        let ident = id as u16;
        let mut d = alloc::vec![8u8, 0, 0, 0];
        d.extend_from_slice(&ident.to_be_bytes());
        d.extend_from_slice(&1u16.to_be_bytes());
        d.extend_from_slice(b"VoxelAsm");
        let s = finir_somme(somme(0, &d));
        d[2..4].copy_from_slice(&s.to_be_bytes());
        self.envoyer_ip(dst, ICMP, &d)?;
        self.echos.insert(id, (dst, ident, self.maintenant, None));
        Ok(id)
    }

    /// Le temps de l'aller-retour (ms) s'il est revenu ; retire la demande une fois lue.
    pub fn echo_resultat(&mut self, id: Id) -> Option<u64> {
        let r = self.echos.get(&id)?.3;
        if r.is_some() {
            self.echos.remove(&id);
        }
        r
    }

    pub fn echo_oublier(&mut self, id: Id) {
        self.echos.remove(&id);
    }
}
