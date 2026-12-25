//! TCP : connexions sortantes ([`Pile::tcp_connecter`]) et entrantes ([`Pile::tcp_ecouter`],
//! [`Pile::tcp_accepter`]), fenêtres glissantes, retransmissions (délai mesuré, doublé à chaque essai ;
//! retransmission rapide après trois accusés en double), segments arrivés en avance gardés, sondes de fenêtre
//! nulle, fermeture d'un côté puis de l'autre, ou brutale (RST).

use alloc::collections::{BTreeMap, VecDeque};
use alloc::vec::Vec;

use crate::{Erreur, Id, Ip, Pile, TCP, finir_somme, pseudo, somme, u16_, u32_};

const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

/// Octets gardés en réception et en émission, par connexion.
pub const RECEPTION: usize = 65535;
pub const EMISSION: usize = 256 * 1024;
const MSS: usize = crate::MTU - 40;
const RTO_DEPART: u64 = 1000;
const RTO_MIN: u64 = 200;
const RTO_MAX: u64 = 30_000;
const ESSAIS_SYN: u32 = 5;
const ESSAIS: u32 = 10;
/// Attente après la fermeture (« TIME-WAIT »), raccourcie.
const ATTENTE_FIN: u64 = 2000;
/// Une connexion abandonnée par son programme disparaît au plus tard après ce temps.
const ORPHELIN_MAX: u64 = 60_000;
/// Connexions entrantes pas encore acceptées, par port écouté.
const FILE_ACCEPTER: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Etat {
    SynEnvoye,
    SynRecu,
    Etabli,
    /// Fermée de notre côté (FIN envoyé ou à envoyer), l'autre peut encore envoyer.
    FinAttente1,
    FinAttente2,
    Fermeture,
    AttenteFin,
    /// L'autre a fermé ; on peut encore envoyer.
    AttenteFermeture,
    DernierAck,
    Ferme,
}

#[derive(Default)]
pub struct Connexions {
    liste: BTreeMap<Id, Tcp>,
    ecouteurs: BTreeMap<Id, Ecouteur>,
}

impl Connexions {
    pub(crate) fn port_pris(&self, port: u16) -> bool {
        self.liste.values().any(|c| c.port == port) || self.ecouteurs.values().any(|e| e.port == port)
    }

    /// Nombre de connexions (pour le journal).
    pub fn nombre(&self) -> usize {
        self.liste.len()
    }
}

struct Ecouteur {
    /// L'adresse écoutée ([`crate::TOUTES`] : n'importe laquelle).
    adresse: Ip,
    port: u16,
    prets: VecDeque<Id>,
}

struct Tcp {
    etat: Etat,
    port: u16,
    distant: Ip,
    dport: u16,
    /// L'écouteur qui l'a reçue (tant qu'elle n'est pas acceptée).
    parent: Option<Id>,
    /// Son programme l'a lâchée.
    orphelin: bool,
    erreur: Option<Erreur>,
    depuis: u64,
    // Émission.
    iss: u32,
    una: u32,
    nxt: u32,
    fenetre: u32,
    mss: usize,
    envoi: VecDeque<u8>,
    /// Numéro de séquence du premier octet de `envoi`.
    debut: u32,
    fin_voulue: bool,
    fin_envoyee: bool,
    sonde: bool,
    rto: u64,
    echeance: Option<u64>,
    essais: u32,
    srtt: Option<u64>,
    rttvar: u64,
    mesure: Option<(u32, u64)>,
    doublons: u32,
    // Réception.
    rcv: u32,
    recu: VecDeque<u8>,
    hors_ordre: BTreeMap<u32, Vec<u8>>,
    fin_hors_ordre: Option<u32>,
    fin_recue: bool,
    fenetre_annoncee: usize,
}

/// a < b dans l'espace des numéros de séquence.
fn avant(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}
fn avant_ou(a: u32, b: u32) -> bool {
    !avant(b, a)
}

struct Segment<'a> {
    src: Ip,
    sport: u16,
    dport: u16,
    seq: u32,
    ack: u32,
    drapeaux: u8,
    fenetre: u32,
    mss: Option<usize>,
    donnees: &'a [u8],
}

impl Tcp {
    fn new(port: u16, distant: Ip, dport: u16, iss: u32, maintenant: u64) -> Tcp {
        Tcp {
            etat: Etat::Ferme,
            port,
            distant,
            dport,
            parent: None,
            orphelin: false,
            erreur: None,
            depuis: maintenant,
            iss,
            una: iss,
            nxt: iss.wrapping_add(1),
            fenetre: 0,
            mss: 536,
            envoi: VecDeque::new(),
            debut: iss.wrapping_add(1),
            fin_voulue: false,
            fin_envoyee: false,
            sonde: false,
            rto: RTO_DEPART,
            echeance: None,
            essais: 0,
            srtt: None,
            rttvar: 0,
            mesure: None,
            doublons: 0,
            rcv: 0,
            recu: VecDeque::new(),
            hors_ordre: BTreeMap::new(),
            fin_hors_ordre: None,
            fin_recue: false,
            fenetre_annoncee: RECEPTION,
        }
    }

    fn place(&self) -> usize {
        RECEPTION.saturating_sub(self.recu.len())
    }

    /// Les données (et le FIN) peuvent partir.
    fn synchronisee(&self) -> bool {
        !matches!(self.etat, Etat::SynEnvoye | Etat::SynRecu | Etat::Ferme)
    }

    fn changer(&mut self, e: Etat, maintenant: u64) {
        self.etat = e;
        self.depuis = maintenant;
    }

    fn sortir(&mut self, p: &mut Pile, seq: u32, drapeaux: u8, donnees: &[u8]) {
        let syn = drapeaux & SYN != 0;
        let n = 20 + if syn { 4 } else { 0 } + donnees.len();
        let mut d = Vec::with_capacity(n);
        d.extend_from_slice(&self.port.to_be_bytes());
        d.extend_from_slice(&self.dport.to_be_bytes());
        d.extend_from_slice(&seq.to_be_bytes());
        let ack = if drapeaux & ACK != 0 { self.rcv } else { 0 };
        d.extend_from_slice(&ack.to_be_bytes());
        d.push(if syn { 6 << 4 } else { 5 << 4 });
        d.push(drapeaux);
        let f = self.place().min(65535);
        self.fenetre_annoncee = f;
        d.extend_from_slice(&(f as u16).to_be_bytes());
        d.extend_from_slice(&[0, 0, 0, 0]);
        if syn {
            d.extend_from_slice(&[2, 4]);
            d.extend_from_slice(&(MSS as u16).to_be_bytes());
        }
        d.extend_from_slice(donnees);
        let src = p.source(self.distant);
        let s = finir_somme(somme(pseudo(src, self.distant, TCP, n), &d));
        d[16..18].copy_from_slice(&s.to_be_bytes());
        let _ = p.envoyer_ip(self.distant, TCP, &d);
    }

    fn armer(&mut self, maintenant: u64) {
        if self.echeance.is_none() {
            self.echeance = Some(maintenant + self.rto);
        }
    }

    /// Envoie ce qui peut partir : données dans la fenêtre, puis le FIN.
    fn emettre(&mut self, p: &mut Pile) {
        let t = p.maintenant;
        match self.etat {
            Etat::SynEnvoye => {
                if self.nxt == self.iss.wrapping_add(1) && self.echeance.is_none() {
                    self.sortir(p, self.iss, SYN, &[]);
                    self.armer(t);
                }
                return;
            }
            Etat::SynRecu => {
                if self.echeance.is_none() {
                    self.sortir(p, self.iss, SYN | ACK, &[]);
                    self.armer(t);
                }
                return;
            }
            Etat::Ferme | Etat::AttenteFin | Etat::FinAttente2 => return,
            _ => {}
        }
        loop {
            if self.fin_envoyee {
                break;
            }
            let decalage = self.nxt.wrapping_sub(self.debut) as usize;
            let dispo = self.envoi.len().saturating_sub(decalage);
            let en_vol = self.nxt.wrapping_sub(self.una) as usize;
            let mut fenetre = (self.fenetre as usize).saturating_sub(en_vol);
            if self.sonde && dispo > 0 && fenetre == 0 && en_vol == 0 {
                fenetre = 1;
            }
            self.sonde = false;
            if dispo > 0 && fenetre > 0 {
                let n = dispo.min(self.mss).min(fenetre);
                let morceau: Vec<u8> = self.envoi.range(decalage..decalage + n).copied().collect();
                let seq = self.nxt;
                self.sortir(p, seq, ACK | PSH, &morceau);
                self.nxt = self.nxt.wrapping_add(n as u32);
                if self.mesure.is_none() {
                    self.mesure = Some((self.nxt, t));
                }
                self.armer(t);
                continue;
            }
            if dispo == 0 && self.fin_voulue && matches!(self.etat, Etat::FinAttente1 | Etat::DernierAck | Etat::Fermeture) {
                let seq = self.nxt;
                self.sortir(p, seq, FIN | ACK, &[]);
                self.nxt = self.nxt.wrapping_add(1);
                self.fin_envoyee = true;
                self.armer(t);
            }
            // Fenêtre fermée avec des données à envoyer : une sonde partira à l'échéance.
            if dispo > 0 && fenetre == 0 && en_vol == 0 {
                self.armer(t);
            }
            break;
        }
    }

    /// Le FIN envoyé a été reçu.
    fn fin_accusee(&self) -> bool {
        self.fin_envoyee && self.una == self.nxt
    }

    /// Un accusé de réception valable (`una` < ack ≤ `nxt`) : les octets reçus quittent le tampon.
    fn avancer(&mut self, ack: u32, maintenant: u64) {
        let mut n = ack.wrapping_sub(self.una) as usize;
        if self.una == self.iss {
            n -= 1; // le SYN
        }
        let donnees = n.min(self.envoi.len());
        self.envoi.drain(..donnees);
        self.debut = self.debut.wrapping_add(donnees as u32);
        self.una = ack;
        self.essais = 0;
        self.doublons = 0;
        if let Some((fin, depuis)) = self.mesure
            && avant_ou(fin, ack)
        {
            let r = maintenant - depuis;
            match self.srtt {
                None => {
                    self.srtt = Some(r);
                    self.rttvar = r / 2;
                }
                Some(s) => {
                    self.rttvar = (3 * self.rttvar + s.abs_diff(r)) / 4;
                    self.srtt = Some((7 * s + r) / 8);
                }
            }
            self.rto = (self.srtt.unwrap() + (4 * self.rttvar).max(10)).clamp(RTO_MIN, RTO_MAX);
            self.mesure = None;
        }
        self.echeance = (self.una != self.nxt).then_some(maintenant + self.rto);
    }
}

fn lire_segment(src: Ip, dst: Ip, d: &[u8]) -> Option<Segment<'_>> {
    if d.len() < 20 {
        return None;
    }
    let entete = usize::from(d[12] >> 4) * 4;
    if entete < 20 || entete > d.len() || finir_somme(somme(pseudo(src, dst, TCP, d.len()), d)) != 0 {
        return None;
    }
    let mut mss = None;
    let mut i = 20;
    while i < entete {
        match d[i] {
            0 => break,
            1 => i += 1,
            k => {
                let l = usize::from(*d.get(i + 1)?);
                if l < 2 || i + l > entete {
                    break;
                }
                if k == 2 && l == 4 {
                    mss = Some(usize::from(u16_(d, i + 2)));
                }
                i += l;
            }
        }
    }
    Some(Segment {
        src,
        sport: u16_(d, 0),
        dport: u16_(d, 2),
        seq: u32_(d, 4),
        ack: u32_(d, 8),
        drapeaux: d[13],
        fenetre: u32::from(u16_(d, 14)),
        mss,
        donnees: &d[entete..],
    })
}

/// Un segment reçu.
pub(crate) fn recevoir(p: &mut Pile, src: Ip, dst: Ip, d: &[u8]) {
    let Some(s) = lire_segment(src, dst, d) else {
        p.compteurs[2] += 1;
        return;
    };
    let id = p.tcp.liste.iter().find(|(_, c)| c.port == s.dport && c.distant == s.src && c.dport == s.sport).map(|x| *x.0);
    match id {
        Some(id) => {
            let mut c = p.tcp.liste.remove(&id).unwrap();
            segment(p, id, &mut c, &s);
            p.tcp.liste.insert(id, c);
        }
        None => {
            let ecouteur = p.tcp.ecouteurs.iter().find(|x| x.1.port == s.dport && (x.1.adresse == crate::TOUTES || x.1.adresse == dst)).map(|x| *x.0);
            match ecouteur {
                Some(e) if s.drapeaux & (SYN | ACK | RST) == SYN => {
                    let en_cours = p.tcp.liste.values().filter(|c| c.parent == Some(e)).count();
                    if en_cours >= FILE_ACCEPTER {
                        return;
                    }
                    let iss = p.hasard() as u32;
                    let mut c = Tcp::new(s.dport, s.src, s.sport, iss, p.maintenant);
                    c.etat = Etat::SynRecu;
                    c.parent = Some(e);
                    c.rcv = s.seq.wrapping_add(1);
                    c.fenetre = s.fenetre;
                    c.mss = s.mss.unwrap_or(536).clamp(64, MSS);
                    c.emettre(p);
                    let id = p.nouvel_id();
                    p.tcp.liste.insert(id, c);
                }
                _ => reinitialiser(p, dst, &s),
            }
        }
    }
}

/// Répond par un RST à un segment qui ne va nulle part.
fn reinitialiser(p: &mut Pile, _dst: Ip, s: &Segment) {
    if s.drapeaux & RST != 0 {
        return;
    }
    let mut c = Tcp::new(s.dport, s.src, s.sport, 0, p.maintenant);
    if s.drapeaux & ACK != 0 {
        c.sortir(p, s.ack, RST, &[]);
    } else {
        let n = s.donnees.len() as u32 + u32::from(s.drapeaux & SYN != 0) + u32::from(s.drapeaux & FIN != 0);
        c.rcv = s.seq.wrapping_add(n);
        c.sortir(p, 0, RST | ACK, &[]);
    }
}

fn segment(p: &mut Pile, id: Id, c: &mut Tcp, s: &Segment) {
    let t = p.maintenant;
    if c.etat == Etat::SynEnvoye {
        let ack_bon = s.drapeaux & ACK != 0 && s.ack == c.iss.wrapping_add(1);
        if s.drapeaux & ACK != 0 && !ack_bon {
            if s.drapeaux & RST == 0 {
                c.sortir(p, s.ack, RST, &[]);
            }
            return;
        }
        if s.drapeaux & RST != 0 {
            if ack_bon {
                c.erreur = Some(Erreur::Refusee);
                c.changer(Etat::Ferme, t);
                c.echeance = None;
            }
            return;
        }
        if s.drapeaux & SYN != 0 {
            c.rcv = s.seq.wrapping_add(1);
            c.mss = s.mss.unwrap_or(536).clamp(64, MSS);
            c.fenetre = s.fenetre;
            if ack_bon {
                c.una = s.ack;
                c.echeance = None;
                c.essais = 0;
                c.changer(Etat::Etabli, t);
                c.sortir(p, c.nxt, ACK, &[]);
                c.emettre(p);
            } else {
                c.changer(Etat::SynRecu, t);
                c.echeance = None;
                c.emettre(p);
            }
        }
        return;
    }
    if c.etat == Etat::Ferme {
        return;
    }
    // RST : accepté s'il tombe dans notre fenêtre.
    if s.drapeaux & RST != 0 {
        let d = s.seq.wrapping_sub(c.rcv) as usize;
        if d < c.place().max(1) {
            if c.parent.is_none() {
                c.erreur = Some(Erreur::Reinitialisee);
            }
            c.changer(Etat::Ferme, t);
            c.echeance = None;
            if c.parent.is_some() {
                c.orphelin = true;
            }
        }
        return;
    }
    if s.drapeaux & SYN != 0 {
        if c.etat == Etat::SynRecu && s.seq.wrapping_add(1) == c.rcv {
            c.echeance = None;
            c.emettre(p);
        } else {
            c.sortir(p, c.nxt, ACK, &[]);
        }
        return;
    }
    if s.drapeaux & ACK == 0 {
        return;
    }
    // Accusé de réception.
    if c.etat == Etat::SynRecu {
        if s.ack != c.iss.wrapping_add(1) {
            c.sortir(p, s.ack, RST, &[]);
            return;
        }
        c.una = s.ack;
        c.echeance = None;
        c.essais = 0;
        c.fenetre = s.fenetre;
        c.changer(Etat::Etabli, t);
        if let Some(e) = c.parent
            && let Some(ec) = p.tcp.ecouteurs.get_mut(&e)
        {
            ec.prets.push_back(id);
        }
    }
    if avant(c.una, s.ack) && avant_ou(s.ack, c.nxt) {
        c.avancer(s.ack, t);
        c.fenetre = s.fenetre;
    } else if avant(c.nxt, s.ack) {
        // Accuse ce qui n'est pas parti.
        c.sortir(p, c.nxt, ACK, &[]);
        return;
    } else if s.ack == c.una {
        if s.donnees.is_empty() && s.drapeaux & FIN == 0 && s.fenetre == c.fenetre && c.una != c.nxt {
            c.doublons += 1;
            if c.doublons == 3 {
                // Retransmission rapide : on repart du premier octet non reçu.
                retransmettre(c);
            }
        }
        c.fenetre = s.fenetre;
    }
    if c.fin_accusee() {
        match c.etat {
            Etat::FinAttente1 => c.changer(Etat::FinAttente2, t),
            Etat::Fermeture => c.changer(Etat::AttenteFin, t),
            Etat::DernierAck => {
                c.changer(Etat::Ferme, t);
                c.echeance = None;
            }
            _ => {}
        }
    }
    // Données et FIN.
    let accepte = matches!(c.etat, Etat::Etabli | Etat::FinAttente1 | Etat::FinAttente2);
    let fin = s.drapeaux & FIN != 0;
    if accepte && (!s.donnees.is_empty() || fin) {
        let d = s.seq.wrapping_sub(c.rcv) as i32;
        if d <= 0 {
            let saut = (-d) as usize;
            if saut <= s.donnees.len() {
                let neuf = &s.donnees[saut..];
                let n = neuf.len().min(c.place());
                if !c.orphelin {
                    c.recu.extend(&neuf[..n]);
                }
                c.rcv = c.rcv.wrapping_add(n as u32);
                if fin && n == neuf.len() {
                    c.fin_hors_ordre = Some(c.rcv);
                }
                // Ce qui était arrivé en avance suit peut-être.
                while let Some((&seq, _)) = c.hors_ordre.first_key_value() {
                    let morceau = c.hors_ordre.remove(&seq).unwrap();
                    let d = c.rcv.wrapping_sub(seq) as usize;
                    if avant(c.rcv, seq) {
                        c.hors_ordre.insert(seq, morceau);
                        break;
                    }
                    if d < morceau.len() {
                        let m = (morceau.len() - d).min(c.place());
                        if !c.orphelin {
                            c.recu.extend(&morceau[d..d + m]);
                        }
                        c.rcv = c.rcv.wrapping_add(m as u32);
                    }
                }
            }
        } else if (d as usize) < RECEPTION && !s.donnees.is_empty() {
            let garde: usize = c.hors_ordre.values().map(Vec::len).sum();
            if garde + s.donnees.len() <= RECEPTION {
                c.hors_ordre.entry(s.seq).or_insert_with(|| s.donnees.to_vec());
            }
            if fin {
                c.fin_hors_ordre = Some(s.seq.wrapping_add(s.donnees.len() as u32));
            }
        } else if d > 0 && fin && s.donnees.is_empty() {
            c.fin_hors_ordre = Some(s.seq);
        }
        if c.fin_hors_ordre == Some(c.rcv) && !c.fin_recue {
            c.fin_hors_ordre = None;
            c.fin_recue = true;
            c.rcv = c.rcv.wrapping_add(1);
            match c.etat {
                Etat::Etabli => c.changer(Etat::AttenteFermeture, t),
                Etat::FinAttente1 if c.fin_accusee() => c.changer(Etat::AttenteFin, t),
                Etat::FinAttente1 => c.changer(Etat::Fermeture, t),
                Etat::FinAttente2 => c.changer(Etat::AttenteFin, t),
                _ => {}
            }
        }
        c.sortir(p, c.nxt, ACK, &[]);
    } else if fin && c.etat == Etat::AttenteFin {
        c.sortir(p, c.nxt, ACK, &[]);
    }
    c.emettre(p);
}

/// Repart du premier octet non accusé (et renvoie le FIN s'il n'est pas accusé).
fn retransmettre(c: &mut Tcp) {
    c.nxt = c.una;
    if c.fin_envoyee {
        c.fin_envoyee = false;
    }
    c.mesure = None;
}

pub(crate) fn minuter(p: &mut Pile) {
    let t = p.maintenant;
    let ids: Vec<Id> = p.tcp.liste.keys().copied().collect();
    for id in ids {
        let mut c = p.tcp.liste.remove(&id).unwrap();
        if c.etat == Etat::AttenteFin && t - c.depuis >= ATTENTE_FIN {
            c.changer(Etat::Ferme, t);
        }
        if let Some(e) = c.echeance
            && t >= e
            && c.etat != Etat::Ferme
        {
            c.echeance = None;
            c.essais += 1;
            let max = if matches!(c.etat, Etat::SynEnvoye | Etat::SynRecu) { ESSAIS_SYN } else { ESSAIS };
            if c.essais > max {
                if c.etat != Etat::SynRecu {
                    c.sortir(p, c.nxt, RST | ACK, &[]);
                }
                c.erreur = Some(Erreur::Delai);
                c.changer(Etat::Ferme, t);
                if c.parent.is_some() {
                    c.orphelin = true;
                }
            } else {
                c.rto = (c.rto * 2).min(RTO_MAX);
                if c.synchronisee() {
                    if c.una == c.nxt && c.fenetre == 0 {
                        c.sonde = true;
                    }
                    retransmettre(&mut c);
                }
                c.emettre(p);
            }
        }
        let fini = c.orphelin && (c.etat == Etat::Ferme || t - c.depuis > ORPHELIN_MAX);
        if fini {
            if c.etat != Etat::Ferme {
                c.sortir(p, c.nxt, RST | ACK, &[]);
            }
        } else {
            p.tcp.liste.insert(id, c);
        }
    }
}

impl Pile {
    /// Ouvre une connexion vers `dst:port` ; [`Pile::tcp_etat`] dit quand elle est établie.
    pub fn tcp_connecter(&mut self, dst: Ip, port: u16) -> Result<Id, Erreur> {
        self.tcp_connecter_depuis(0, dst, port)
    }

    /// De même, depuis le port `local` (0 : un port libre).
    pub fn tcp_connecter_depuis(&mut self, local: u16, dst: Ip, port: u16) -> Result<Id, Erreur> {
        self.joignable(dst)?;
        let local = if local == 0 { self.port_ephemere() } else { local };
        if local == 0 || self.tcp.liste.values().any(|c| c.port == local && c.distant == dst && c.dport == port) {
            return Err(Erreur::PortPris);
        }
        let iss = self.hasard() as u32;
        let mut c = Tcp::new(local, dst, port, iss, self.maintenant);
        c.etat = Etat::SynEnvoye;
        c.emettre(self);
        let id = self.nouvel_id();
        self.tcp.liste.insert(id, c);
        Ok(id)
    }

    /// Écoute le port `port` ; les connexions arrivent par [`Pile::tcp_accepter`].
    pub fn tcp_ecouter(&mut self, port: u16) -> Result<Id, Erreur> {
        self.tcp_ecouter_sur(crate::TOUTES, port)
    }

    /// De même, pour les seules connexions vers `adresse`.
    pub fn tcp_ecouter_sur(&mut self, adresse: Ip, port: u16) -> Result<Id, Erreur> {
        if !self.tcp_port_libre(port) {
            return Err(Erreur::PortPris);
        }
        let id = self.nouvel_id();
        self.tcp.ecouteurs.insert(id, Ecouteur { adresse, port, prets: VecDeque::new() });
        Ok(id)
    }

    /// Personne n'écoute ce port.
    pub fn tcp_port_libre(&self, port: u16) -> bool {
        port != 0 && !self.tcp.ecouteurs.values().any(|e| e.port == port)
    }

    /// Un port libre, pour écouter.
    pub fn port_libre(&mut self) -> u16 {
        self.port_ephemere()
    }

    /// Une connexion établie sur un port écouté, s'il y en a une.
    pub fn tcp_accepter(&mut self, ecouteur: Id) -> Result<Option<Id>, Erreur> {
        let e = self.tcp.ecouteurs.get_mut(&ecouteur).ok_or(Erreur::Inconnue)?;
        while let Some(id) = e.prets.pop_front() {
            if let Some(c) = self.tcp.liste.get_mut(&id) {
                c.parent = None;
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub fn tcp_peut_accepter(&self, ecouteur: Id) -> bool {
        self.tcp.ecouteurs.get(&ecouteur).is_some_and(|e| e.prets.iter().any(|i| self.tcp.liste.contains_key(i)))
    }

    pub fn tcp_etat(&self, id: Id) -> Option<Etat> {
        self.tcp.liste.get(&id).map(|c| c.etat)
    }

    /// L'erreur qui a fermé la connexion.
    pub fn tcp_erreur(&self, id: Id) -> Option<Erreur> {
        self.tcp.liste.get(&id).and_then(|c| c.erreur)
    }

    /// L'autre bout : adresse et port.
    pub fn tcp_distant(&self, id: Id) -> Option<(Ip, u16)> {
        self.tcp.liste.get(&id).map(|c| (c.distant, c.dport))
    }

    /// Ce bout-ci : adresse et port.
    pub fn tcp_local(&self, id: Id) -> Option<(Ip, u16)> {
        self.tcp.liste.get(&id).map(|c| (self.source(c.distant), c.port))
    }

    /// Combien d'octets attendent d'être lus.
    pub fn tcp_recus(&self, id: Id) -> usize {
        self.tcp.liste.get(&id).map_or(0, |c| c.recu.len())
    }

    /// Copie ce qui est arrivé sans le retirer.
    pub fn tcp_regarder(&self, id: Id, tampon: &mut [u8]) -> usize {
        self.tcp.liste.get(&id).map_or(0, |c| c.recu.iter().zip(tampon.iter_mut()).map(|(o, t)| *t = *o).count())
    }

    /// Confie des octets à envoyer ; rend combien ont été pris (le tampon d'émission peut être plein).
    pub fn tcp_envoyer(&mut self, id: Id, d: &[u8]) -> Result<usize, Erreur> {
        let mut c = self.tcp.liste.remove(&id).ok_or(Erreur::Inconnue)?;
        let r = match c.etat {
            Etat::SynEnvoye | Etat::SynRecu | Etat::Etabli | Etat::AttenteFermeture if !c.fin_voulue => {
                let n = d.len().min(EMISSION - c.envoi.len());
                c.envoi.extend(&d[..n]);
                c.emettre(self);
                Ok(n)
            }
            _ => Err(c.erreur.unwrap_or(Erreur::Fermee)),
        };
        self.tcp.liste.insert(id, c);
        r
    }

    /// Lit ce qui est arrivé ; 0 : rien pour l'instant (voir [`Pile::tcp_fin`]).
    pub fn tcp_lire(&mut self, id: Id, tampon: &mut [u8]) -> Result<usize, Erreur> {
        let mut c = self.tcp.liste.remove(&id).ok_or(Erreur::Inconnue)?;
        let n = tampon.len().min(c.recu.len());
        for (k, o) in c.recu.drain(..n).enumerate() {
            tampon[k] = o;
        }
        let r = if n == 0 && c.recu.is_empty() && !c.fin_recue {
            c.erreur.map_or(Ok(0), Err)
        } else {
            Ok(n)
        };
        // La fenêtre se rouvre : on le dit.
        if n > 0 && c.synchronisee() && c.fenetre_annoncee < c.mss && c.place() >= c.mss.max(RECEPTION / 4) {
            c.sortir(self, c.nxt, ACK, &[]);
        }
        self.tcp.liste.insert(id, c);
        r
    }

    /// Des octets attendent d'être lus, ou la connexion est finie (rien ne viendra plus).
    pub fn tcp_lisible(&self, id: Id) -> bool {
        self.tcp.liste.get(&id).is_none_or(|c| !c.recu.is_empty() || c.fin_recue || c.etat == Etat::Ferme)
    }

    /// Tout est lu et l'autre a fermé (ou la connexion est finie).
    pub fn tcp_fin(&self, id: Id) -> bool {
        self.tcp.liste.get(&id).is_none_or(|c| c.recu.is_empty() && (c.fin_recue || c.etat == Etat::Ferme))
    }

    /// Place dans le tampon d'émission.
    pub fn tcp_place(&self, id: Id) -> usize {
        self.tcp.liste.get(&id).map_or(0, |c| EMISSION - c.envoi.len())
    }

    /// Tout ce qui a été confié est arrivé de l'autre côté.
    pub fn tcp_tout_recu(&self, id: Id) -> bool {
        self.tcp.liste.get(&id).is_none_or(|c| c.envoi.is_empty() && c.una == c.nxt)
    }

    /// Ferme notre côté (un FIN part après les données).
    pub fn tcp_fermer(&mut self, id: Id) {
        let Some(mut c) = self.tcp.liste.remove(&id) else {
            return;
        };
        let t = self.maintenant;
        match c.etat {
            Etat::SynEnvoye => c.changer(Etat::Ferme, t),
            Etat::SynRecu | Etat::Etabli => {
                c.fin_voulue = true;
                c.changer(Etat::FinAttente1, t);
            }
            Etat::AttenteFermeture => {
                c.fin_voulue = true;
                c.changer(Etat::DernierAck, t);
            }
            _ => {}
        }
        if c.etat == Etat::FinAttente1 && c.una == c.iss {
            // Pas encore établie (SYN reçu) : rien à fermer proprement.
            c.changer(Etat::Ferme, t);
        }
        c.emettre(self);
        self.tcp.liste.insert(id, c);
    }

    /// Le programme lâche la connexion (ou l'écouteur) : elle se ferme proprement puis disparaît.
    pub fn tcp_liberer(&mut self, id: Id) {
        if let Some(e) = self.tcp.ecouteurs.remove(&id) {
            // Les connexions pas encore acceptées sont coupées.
            let filles: Vec<Id> = self.tcp.liste.iter().filter(|(i, c)| c.parent == Some(id) || e.prets.contains(i)).map(|x| *x.0).collect();
            for f in filles {
                self.tcp_annuler(f);
            }
            return;
        }
        self.tcp_fermer(id);
        if let Some(c) = self.tcp.liste.get_mut(&id) {
            c.orphelin = true;
            c.depuis = c.depuis.min(self.maintenant);
            c.recu.clear();
            if c.etat == Etat::Ferme {
                self.tcp.liste.remove(&id);
            }
        }
    }

    /// Coupe net (RST) et oublie la connexion.
    pub fn tcp_annuler(&mut self, id: Id) {
        if let Some(mut c) = self.tcp.liste.remove(&id)
            && !matches!(c.etat, Etat::Ferme | Etat::SynEnvoye)
        {
            c.sortir(self, c.nxt, RST | ACK, &[]);
        }
    }
}
