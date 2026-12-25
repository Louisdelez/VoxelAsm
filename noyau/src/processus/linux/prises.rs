//! Les prises des programmes Linux (`socket`, `connect`, `sendto`…) sur la pile du système (`reseau`), pour les
//! processus qui ont `DROIT_RESEAU` : TCP, UDP et échos (`ping`, prise `SOCK_DGRAM` ICMP) en IPv4, boucle locale
//! comprise ; `socketpair` (deux tubes) sans droit particulier. Pas d'IPv6 ni de prises `AF_UNIX` nommées
//! (`EAFNOSUPPORT`), pas de prises brutes (`EPERM`).
//!
//! Une prise de Linux existe avant d'être reliée : celle de la pile ([`Prise`]) n'est ouverte qu'à `connect`,
//! `listen`, `bind` (UDP) ou au premier envoi.
//!
//! Les programmes demandent leurs noms eux-mêmes au serveur de `/etc/resolv.conf` (fait par `proc.rs`), au port
//! 53 ; si le système est réglé sur un autre port (option `dns=`), leurs demandes y vont.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use ::reseau::tcp::Etat as EtatTcp;
use ::reseau::{Id, Ip, LOCALE, Pile, TOUTES};
use appels::DROIT_RESEAU;

use super::{
    BoutTube, EACCES, EAGAIN, EFAULT, EINVAL, EPERM, EPIPE, ETIMEDOUT, O_CLOEXEC, Objet, Processus, Signal, Tube, Verrou, ajouter_depuis,
    attendre_sur, ecrire, exiger, ici, lire_u64, objet, sigpipe, tube_ecrire, tube_prendre,
};
use crate::espace::Espace;
use crate::reseau::{CHANGE, GenrePrise, Prise, avec};

const ENOTSOCK: i64 = 88;
const EDESTADDRREQ: i64 = 89;
const EMSGSIZE: i64 = 90;
const ENOPROTOOPT: i64 = 92;
const EPROTONOSUPPORT: i64 = 93;
const ESOCKTNOSUPPORT: i64 = 94;
const EOPNOTSUPP: i64 = 95;
const EAFNOSUPPORT: i64 = 97;
const EADDRINUSE: i64 = 98;
const EADDRNOTAVAIL: i64 = 99;
const ENETUNREACH: i64 = 101;
const ECONNRESET: i64 = 104;
const EISCONN: i64 = 106;
const ENOTCONN: i64 = 107;
const ECONNREFUSED: i64 = 111;
const EHOSTUNREACH: i64 = 113;
const EALREADY: i64 = 114;
const EINPROGRESS: i64 = 115;

const AF_UNIX: u64 = 1;
const AF_INET: u64 = 2;
/// `O_NONBLOCK`, et `SOCK_NONBLOCK`.
pub const O_NONBLOCK: u64 = 0x800;

const MSG_PEEK: u64 = 2;
const MSG_TRUNC: u64 = 0x20;
const MSG_DONTWAIT: u64 = 0x40;
const MSG_WAITALL: u64 = 0x100;
const MSG_NOSIGNAL: u64 = 0x4000;
const MSG_FASTOPEN: u64 = 0x2000_0000;

/// Le plus gros datagramme (une trame Ethernet, sans fragments).
const DATAGRAMME_MAX: usize = 1472;
/// Le plus qu'un appel lit ou écrit.
const APPEL_MAX: usize = 1 << 20;

type Adresse = (Ip, u16);

#[derive(Clone, Copy, PartialEq)]
enum Genre {
    Tcp,
    Udp,
    Echos,
    Paire,
}

#[derive(Clone)]
enum Forme {
    /// Reliée à rien.
    Neuve,
    /// `en_cours` : `connect` n'a pas encore dit si elle est établie.
    Tcp { prise: Arc<Prise>, en_cours: bool },
    Ecoute(Arc<Prise>),
    Datagrammes(Arc<Prise>),
    /// Un bout de `socketpair` : le tube qu'il lit, celui où il écrit.
    Paire(Option<Arc<BoutTube>>, Option<Arc<BoutTube>>),
}

struct Etat {
    forme: Forme,
    /// Donnée par `bind` (port 0 : pas encore).
    locale: Adresse,
    /// Le correspondant choisi par `connect` (UDP, échos).
    distant: Option<Adresse>,
    /// `SO_RCVTIMEO`, `SO_SNDTIMEO`, en millisecondes.
    delais: [u64; 2],
    /// `shutdown` : ne lit plus, n'écrit plus.
    sourde: bool,
    muette: bool,
    /// Les réglages acceptés sans effet, pour `getsockopt`.
    reglages: BTreeMap<(u64, u64), u32>,
}

/// Une prise ouverte par un programme Linux.
pub struct PriseLx {
    genre: Genre,
    /// Son numéro (`socket:[N]`).
    pub numero: u64,
    /// `O_NONBLOCK`.
    pub non_bloquante: AtomicBool,
    pub(super) butees: super::epoll::Butees,
    etat: Verrou<Etat>,
}

impl PriseLx {
    fn new(genre: Genre, forme: Forme, non_bloquante: bool) -> PriseLx {
        static NUMERO: AtomicU64 = AtomicU64::new(1);
        PriseLx {
            genre,
            numero: NUMERO.fetch_add(1, Ordering::Relaxed),
            non_bloquante: AtomicBool::new(non_bloquante),
            butees: super::epoll::Butees::default(),
            etat: Verrou::new(Etat {
                forme,
                locale: (TOUTES, 0),
                distant: None,
                delais: [u64::MAX; 2],
                sourde: false,
                muette: false,
                reglages: BTreeMap::new(),
            }),
        }
    }

    fn forme(&self) -> Forme {
        self.etat.prendre().forme.clone()
    }

    fn sans_attendre(&self, drapeaux: u64) -> bool {
        drapeaux & MSG_DONTWAIT != 0 || self.non_bloquante.load(Ordering::Relaxed)
    }

    /// La prise de la pile d'une prise à datagrammes, ouverte s'il le faut.
    fn datagrammes(&self) -> Result<Arc<Prise>, i64> {
        let mut t = self.etat.prendre();
        if let Forme::Datagrammes(x) = &t.forme {
            return Ok(x.clone());
        }
        let (id, genre) = if self.genre == Genre::Echos {
            // Comme sous Linux, l'identifiant de ses échos est son « port » (`ping` le demande par `getsockname`).
            let (id, ident) = faire(|r| {
                let id = r.icmp_ouvrir();
                Ok((id, r.icmp_ident(id).unwrap_or(0)))
            })?;
            t.locale.1 = ident;
            (id, GenrePrise::Echos)
        } else {
            let (ip, port) = t.locale;
            let (id, port) = faire(|r| r.udp_ouvrir_sur(ip, port).map(|id| (id, r.udp_port(id).unwrap_or(0))))?;
            t.locale.1 = port;
            (id, GenrePrise::Udp)
        };
        let x = Arc::new(Prise { id, genre });
        t.forme = Forme::Datagrammes(x.clone());
        Ok(x)
    }

    /// Ce que `poll` peut en dire (1 lire, 4 écrire, 8 erreur, 0x10 fermée, 0x2000 l'autre a fermé).
    pub fn pret(&self, voulu: i16) -> i16 {
        const LIRE: i16 = 0x41;
        const ECRIRE: i16 = 0x104;
        let (forme, muette, sourde) = {
            let t = self.etat.prendre();
            (t.forme.clone(), t.muette, t.sourde)
        };
        let permis = match forme {
            Forme::Neuve if self.genre == Genre::Tcp => ECRIRE | 0x10,
            Forme::Neuve => ECRIRE,
            Forme::Tcp { prise, .. } => avec(|r| {
                let id = prise.id;
                if en_route(r, id) {
                    return 0;
                }
                let lire = if sourde || r.tcp_lisible(id) { LIRE } else { 0 };
                let ecrire = if muette || r.tcp_place(id) > 0 { ECRIRE } else { 0 };
                let fin = r.tcp_fin(id) || sourde;
                let erreur = if r.tcp_erreur(id).is_some() { 0x18 } else { 0 };
                lire | ecrire | erreur | if fin { 0x2000 } else { 0 } | if fin && muette { 0x10 } else { 0 }
            })
            .unwrap_or(0x18),
            Forme::Ecoute(x) => avec(|r| if r.tcp_peut_accepter(x.id) { LIRE } else { 0 }).unwrap_or(0x18),
            Forme::Datagrammes(x) => {
                ECRIRE | avec(|r| if if self.genre == Genre::Echos { r.icmp_attend(x.id) } else { r.udp_attend(x.id) } { LIRE } else { 0 }).unwrap_or(0)
            }
            Forme::Paire(l, e) => {
                let fin = l.as_ref().is_none_or(|b| b.tube.ecrivains.load(Ordering::Acquire) == 0);
                let lire = if fin || l.is_some_and(|b| !b.tube.octets.prendre().is_empty()) { LIRE } else { 0 };
                let ecrire = match &e {
                    None => ECRIRE,
                    Some(b) if b.tube.lecteurs.load(Ordering::Acquire) == 0 => ECRIRE | 8,
                    Some(b) if b.tube.octets.prendre().len() < super::TUBE_MAX => ECRIRE,
                    _ => 0,
                };
                lire | ecrire | if fin { 0x2010 } else { 0 }
            }
        };
        permis & (voulu | 0x18)
    }

    /// Combien d'octets la prochaine lecture peut donner (`FIONREAD`).
    pub fn a_lire(&self) -> usize {
        match self.forme() {
            Forme::Tcp { prise, .. } => avec(|r| r.tcp_recus(prise.id)).unwrap_or(0),
            Forme::Datagrammes(x) if self.genre == Genre::Udp => avec(|r| r.udp_regarder(x.id).ok().flatten().map_or(0, |d| d.2.len())).unwrap_or(0),
            Forme::Paire(Some(b), _) => b.tube.octets.prendre().len(),
            _ => 0,
        }
    }
}

/// Une erreur de la pile, pour Linux (négative).
fn erreur(e: ::reseau::Erreur) -> i64 {
    use ::reseau::Erreur::*;
    -match e {
        PasDAdresse => ENETUNREACH,
        PortPris => EADDRINUSE,
        Inconnue => EINVAL,
        Refusee => ECONNREFUSED,
        Delai => ETIMEDOUT,
        Reinitialisee => ECONNRESET,
        Fermee => EPIPE,
        Introuvable => EHOSTUNREACH,
        Trop => EMSGSIZE,
    }
}

/// Fait `f` sur la pile (sans carte : `ENETUNREACH`).
fn faire<T>(f: impl FnOnce(&mut Pile) -> Result<T, ::reseau::Erreur>) -> Result<T, i64> {
    avec(f).ok_or(-ENETUNREACH)?.map_err(erreur)
}

/// Attend `condition` sur la pile ; `EAGAIN` si elle n'est pas vraie et qu'on n'attend pas, ou au bout du délai.
fn attendre(p: &Processus, sans_attendre: bool, delai_ms: u64, mut condition: impl FnMut(&mut Pile) -> bool) -> Result<(), i64> {
    let mut condition = || avec(&mut condition).unwrap_or(true);
    if condition() || (!sans_attendre && ici(attendre_sur(p, &CHANGE, delai_ms, condition))?) { Ok(()) } else { Err(-EAGAIN) }
}

fn en_route(r: &Pile, id: Id) -> bool {
    matches!(r.tcp_etat(id), Some(EtatTcp::SynEnvoye | EtatTcp::SynRecu))
}

/// Où envoyer ce qui va à `d` : le serveur de noms peut écouter ailleurs qu'au port 53 (option `dns=`).
fn vers(r: &Pile, d: Adresse) -> Adresse {
    match r.serveur_dns {
        Some(s) if d == (s.0, 53) => s,
        _ => d,
    }
}

/// L'inverse de [`vers`] : l'expéditeur, comme le programme l'attend.
fn depuis(r: &Pile, d: Adresse) -> Adresse {
    if r.serveur_dns == Some(d) { (d.0, 53) } else { d }
}

fn prise(p: &Processus, fd: u64) -> Result<Arc<PriseLx>, i64> {
    match objet(p, fd)? {
        Objet::PriseLx(x) => Ok(x),
        _ => Err(-ENOTSOCK),
    }
}

/// Lit une `struct sockaddr` ; `None` : `AF_UNSPEC`.
fn lire_adresse(e: &Espace, a: u64, n: u64) -> Result<Option<Adresse>, i64> {
    if !(2..=128).contains(&n) {
        return Err(-EINVAL);
    }
    let mut b = [0u8; 16];
    if !e.lire(a, &mut b[..(n as usize).min(16)]) {
        return Err(-EFAULT);
    }
    match u64::from(u16::from_le_bytes([b[0], b[1]])) {
        0 => Ok(None),
        AF_INET if n >= 16 => Ok(Some(([b[4], b[5], b[6], b[7]], u16::from_be_bytes([b[2], b[3]])))),
        AF_INET => Err(-EINVAL),
        _ => Err(-EAFNOSUPPORT),
    }
}

/// `struct sockaddr_in`.
fn octets_adresse(d: Adresse) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[0] = AF_INET as u8;
    b[2..4].copy_from_slice(&d.1.to_be_bytes());
    b[4..8].copy_from_slice(&d.0);
    b
}

/// Rend une adresse là où le programme la veut (rien si `a` est nul), coupée à la place qu'il a.
fn rendre_adresse(e: &Espace, a: u64, taille: u64, octets: &[u8]) -> Result<(), i64> {
    if a == 0 {
        return Ok(());
    }
    let mut n = [0u8; 4];
    if !e.lire(taille, &mut n) {
        return Err(-EFAULT);
    }
    let k = (u32::from_le_bytes(n) as usize).min(octets.len());
    ecrire(e, a, &octets[..k])?;
    ecrire(e, taille, &(octets.len() as u32).to_le_bytes())
}

/// Les appels de Linux 41 à 55 et 288.
pub fn appel(n: u64, a: [u64; 6], p: &Processus, e: &Espace) -> Result<i64, i64> {
    match n {
        41 => ouvrir(p, a),
        42 => connecter(p, &*prise(p, a[0])?, lire_adresse(e, a[1], a[2])?),
        43 | 288 => accepter(p, e, a, if n == 43 { 0 } else { a[3] }),
        44 => {
            let x = prise(p, a[0])?;
            let mut d = vec![0u8; (a[2] as usize).min(APPEL_MAX)];
            if !e.lire(a[1], &mut d) {
                return Err(-EFAULT);
            }
            let vers = if a[4] != 0 { lire_adresse(e, a[4], a[5])? } else { None };
            envoyer_signaler(p, &x, &d, vers, a[3])
        }
        45 => {
            let x = prise(p, a[0])?;
            let r = recevoir(p, &x, (a[2] as usize).min(APPEL_MAX), a[3])?;
            ecrire(e, a[1], &r.octets)?;
            rendre_adresse(e, a[4], a[5], r.de.map(octets_adresse).as_ref().map_or(&[], |b| &b[..]))?;
            Ok(if a[3] & MSG_TRUNC != 0 { r.longueur } else { r.octets.len() } as i64)
        }
        46 => {
            let x = prise(p, a[0])?;
            let m = Message::lire(e, a[1])?;
            // Des objets confiés à l'autre bout (`SCM_RIGHTS`) seraient perdus.
            if m.controle != 0 && x.genre == Genre::Paire {
                return Err(-EOPNOTSUPP);
            }
            let mut d = Vec::new();
            for (base, longueur) in &m.morceaux {
                let debut = d.len();
                d.resize(debut + (*longueur).min(APPEL_MAX - debut), 0);
                if !e.lire(*base, &mut d[debut..]) {
                    return Err(-EFAULT);
                }
            }
            let vers = if m.nom != 0 && m.taille_nom != 0 { lire_adresse(e, m.nom, m.taille_nom)? } else { None };
            envoyer_signaler(p, &x, &d, vers, a[2])
        }
        47 => {
            let x = prise(p, a[0])?;
            let m = Message::lire(e, a[1])?;
            let place: usize = m.morceaux.iter().fold(0, |s, x| s.saturating_add(x.1));
            let r = recevoir(p, &x, place.min(APPEL_MAX), a[2])?;
            let mut fait = 0;
            for (base, longueur) in &m.morceaux {
                let k = (*longueur).min(r.octets.len() - fait);
                ecrire(e, *base, &r.octets[fait..fait + k])?;
                fait += k;
            }
            let nom = r.de.map(octets_adresse);
            let nom = nom.as_ref().map_or(&[][..], |b| &b[..]);
            if m.nom != 0 {
                ecrire(e, m.nom, &nom[..nom.len().min(m.taille_nom as usize)])?;
            }
            ecrire(e, a[1] + 8, &(nom.len() as u32).to_le_bytes())?;
            ecrire(e, a[1] + 40, &0u64.to_le_bytes())?;
            ecrire(e, a[1] + 48, &(if r.longueur > fait { MSG_TRUNC as u32 } else { 0 }).to_le_bytes())?;
            Ok(if a[2] & MSG_TRUNC != 0 { r.longueur } else { fait } as i64)
        }
        48 => fermer_sens(&*prise(p, a[0])?, a[1]),
        49 => lier(&*prise(p, a[0])?, lire_adresse(e, a[1], a[2])?.ok_or(-EAFNOSUPPORT)?),
        50 => ecouter(&*prise(p, a[0])?),
        51 => {
            let x = prise(p, a[0])?;
            if x.genre == Genre::Paire {
                return rendre_adresse(e, a[1], a[2], &(AF_UNIX as u16).to_le_bytes()).map(|_| 0);
            }
            rendre_adresse(e, a[1], a[2], &octets_adresse(adresse_locale(&x))).map(|_| 0)
        }
        52 => {
            let x = prise(p, a[0])?;
            let (forme, distant) = {
                let t = x.etat.prendre();
                (t.forme.clone(), t.distant)
            };
            let d = match forme {
                Forme::Paire(..) => return rendre_adresse(e, a[1], a[2], &(AF_UNIX as u16).to_le_bytes()).map(|_| 0),
                Forme::Tcp { prise, .. } => avec(|r| if en_route(r, prise.id) { None } else { r.tcp_distant(prise.id) }).flatten(),
                _ => distant,
            };
            rendre_adresse(e, a[1], a[2], &octets_adresse(d.ok_or(-ENOTCONN)?)).map(|_| 0)
        }
        53 => paire(p, e, a),
        54 => regler(&*prise(p, a[0])?, e, a),
        55 => reglage(&*prise(p, a[0])?, e, a),
        _ => Err(-EINVAL),
    }
}

/// `struct msghdr` (son nom, ses morceaux).
struct Message {
    nom: u64,
    taille_nom: u64,
    morceaux: Vec<(u64, usize)>,
    controle: u64,
}

impl Message {
    fn lire(e: &Espace, a: u64) -> Result<Message, i64> {
        let mut b = [0u8; 56];
        if !e.lire(a, &mut b) {
            return Err(-EFAULT);
        }
        let v = |i: usize| super::u64_(&b, i);
        if v(24) > 1024 {
            return Err(-EMSGSIZE);
        }
        let morceaux = (0..v(24))
            .map(|i| Ok((lire_u64(e, v(16) + 16 * i)?, usize::try_from(lire_u64(e, v(16) + 16 * i + 8)?).unwrap_or(usize::MAX))))
            .collect::<Result<Vec<_>, i64>>()?;
        Ok(Message { nom: v(0), taille_nom: v(8) & 0xFFFF_FFFF, morceaux, controle: v(40) })
    }
}

fn donner(p: &Processus, x: PriseLx, drapeaux: u64) -> Result<i64, i64> {
    let fd = ajouter_depuis(p, Objet::PriseLx(Arc::new(x)), 0)?;
    p.linux.as_ref().unwrap().marquer(fd, drapeaux & O_CLOEXEC != 0);
    Ok(fd)
}

fn ouvrir(p: &Processus, a: [u64; 6]) -> Result<i64, i64> {
    if a[0] != AF_INET {
        return Err(-EAFNOSUPPORT);
    }
    exiger(p, DROIT_RESEAU).map_err(|_| -EACCES)?;
    let genre = match (a[1] & 0xF, a[2]) {
        (1, 0 | 6) => Genre::Tcp,
        (2, 0 | 17) => Genre::Udp,
        (2, 1) => Genre::Echos,
        (1 | 2, _) => return Err(-EPROTONOSUPPORT),
        (3, _) => return Err(-EPERM),
        _ => return Err(-ESOCKTNOSUPPORT),
    };
    donner(p, PriseLx::new(genre, Forme::Neuve, a[1] & O_NONBLOCK != 0), a[1])
}

/// `socketpair` : deux bouts reliés par deux tubes.
fn paire(p: &Processus, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    if a[0] != AF_UNIX {
        return Err(if a[0] == AF_INET { -EOPNOTSUPP } else { -EAFNOSUPPORT });
    }
    // Les limites des messages (`SOCK_DGRAM`, `SOCK_SEQPACKET`) seraient perdues.
    if a[1] & 0xF != 1 {
        return Err(-ESOCKTNOSUPPORT);
    }
    let tube = || {
        let t = Arc::new(Tube { octets: Verrou::new(VecDeque::new()), lecteurs: AtomicU32::new(1), ecrivains: AtomicU32::new(1), signal: Signal::new() });
        (Some(Arc::new(BoutTube::new(t.clone(), false, false))), Some(Arc::new(BoutTube::new(t, true, false))))
    };
    let ((l1, e1), (l2, e2)) = (tube(), tube());
    let bout = |l, e| PriseLx::new(Genre::Paire, Forme::Paire(l, e), a[1] & O_NONBLOCK != 0);
    let x = donner(p, bout(l1, e2), a[1])?;
    let y = donner(p, bout(l2, e1), a[1]).inspect_err(|_| p.objets.prendre()[x as usize] = None)?;
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&(x as u32).to_le_bytes());
    b[4..].copy_from_slice(&(y as u32).to_le_bytes());
    ecrire(e, a[3], &b).map(|_| 0)
}

fn connecter(p: &Processus, x: &PriseLx, d: Option<Adresse>) -> Result<i64, i64> {
    // Ce qui a été dit d'une prise encore neuve ne vaut plus.
    x.butees.lecture();
    x.butees.ecriture();
    // 0.0.0.0 : cette machine.
    let d = d.map(|d| if d.0 == TOUTES { (LOCALE, d.1) } else { d });
    match x.genre {
        Genre::Paire => return Err(-EISCONN),
        Genre::Udp | Genre::Echos => {
            let prise = x.datagrammes()?;
            faire(|r| {
                if d.is_some_and(|d| r.source(d.0) == TOUTES) {
                    return Err(::reseau::Erreur::PasDAdresse);
                }
                if x.genre == Genre::Udp {
                    let d = d.map(|d| vers(r, d));
                    r.udp_lier(prise.id, d);
                }
                Ok(())
            })?;
            x.etat.prendre().distant = d;
            return Ok(0);
        }
        Genre::Tcp => {}
    }
    let sans_attendre = x.sans_attendre(0);
    let (prise, delai) = {
        let mut t = x.etat.prendre();
        let prise = match &t.forme {
            Forme::Neuve => {
                let (ip, port) = d.ok_or(-EINVAL)?;
                let id = faire(|r| r.tcp_connecter_depuis(t.locale.1, ip, port))?;
                let prise = Arc::new(Prise { id, genre: GenrePrise::Tcp });
                t.forme = Forme::Tcp { prise: prise.clone(), en_cours: true };
                if sans_attendre && avec(|r| en_route(r, id)) == Some(true) {
                    return Err(-EINPROGRESS);
                }
                prise
            }
            Forme::Tcp { prise, en_cours: true } => {
                if sans_attendre && avec(|r| en_route(r, prise.id)) == Some(true) {
                    return Err(-EALREADY);
                }
                prise.clone()
            }
            _ => return Err(-EISCONN),
        };
        (prise, t.delais[1])
    };
    etablir(p, x, &prise, false, delai).map(|_| 0).map_err(|x| if x == -EAGAIN { -EINPROGRESS } else { x })
}

/// Attend qu'une connexion soit établie ; une fois refusée, la prise redevient neuve et l'erreur est dite.
fn etablir(p: &Processus, x: &PriseLx, prise: &Arc<Prise>, sans_attendre: bool, delai: u64) -> Result<(), i64> {
    attendre(p, sans_attendre, delai, |r| !en_route(r, prise.id))?;
    let mut t = x.etat.prendre();
    let Forme::Tcp { en_cours, .. } = &mut t.forme else { return Ok(()) };
    if !*en_cours {
        return Ok(());
    }
    match avec(|r| (r.tcp_etat(prise.id), r.tcp_erreur(prise.id))) {
        // Établie, même si l'autre l'a déjà fermée ou coupée : la lecture le dira.
        Some((Some(s), err)) if s != EtatTcp::Ferme || !matches!(err, None | Some(::reseau::Erreur::Refusee | ::reseau::Erreur::Delai)) => {
            *en_cours = false;
            Ok(())
        }
        r => {
            t.forme = Forme::Neuve;
            Err(r.and_then(|r| r.1).map_or(-ECONNREFUSED, erreur))
        }
    }
}

fn lier(x: &PriseLx, (ip, port): Adresse) -> Result<i64, i64> {
    if x.genre == Genre::Paire {
        return Err(-EINVAL);
    }
    {
        let mut t = x.etat.prendre();
        if !matches!(t.forme, Forme::Neuve) || t.locale.1 != 0 {
            return Err(-EINVAL);
        }
        let port = avec(|r| {
            if ip != TOUTES && !r.est_a_nous(ip) {
                return Err(-EADDRNOTAVAIL);
            }
            match x.genre {
                Genre::Tcp if port == 0 => Ok(r.port_libre()),
                Genre::Tcp if !r.tcp_port_libre(port) => Err(-EADDRINUSE),
                Genre::Echos => Ok(0),
                _ => Ok(port),
            }
        })
        .ok_or(-ENETUNREACH)??;
        t.locale = (ip, port);
    }
    if x.genre != Genre::Tcp {
        // Le port est pris dès maintenant ; s'il ne peut pas l'être, la prise reste neuve.
        x.datagrammes().inspect_err(|_| x.etat.prendre().locale = (TOUTES, 0))?;
    }
    Ok(0)
}

fn ecouter(x: &PriseLx) -> Result<i64, i64> {
    if x.genre != Genre::Tcp {
        return Err(-EOPNOTSUPP);
    }
    let mut t = x.etat.prendre();
    match t.forme {
        Forme::Neuve => {
            let (ip, port) = t.locale;
            let (id, port) = faire(|r| {
                let port = if port == 0 { r.port_libre() } else { port };
                r.tcp_ecouter_sur(ip, port).map(|id| (id, port))
            })?;
            t.locale.1 = port;
            t.forme = Forme::Ecoute(Arc::new(Prise { id, genre: GenrePrise::Ecouteur }));
            Ok(0)
        }
        Forme::Ecoute(_) => Ok(0),
        _ => Err(-EINVAL),
    }
}

fn accepter(p: &Processus, e: &Espace, a: [u64; 6], drapeaux: u64) -> Result<i64, i64> {
    let x = prise(p, a[0])?;
    let (ecouteur, delai) = {
        let t = x.etat.prendre();
        let Forme::Ecoute(y) = &t.forme else { return Err(if x.genre == Genre::Tcp { -EINVAL } else { -EOPNOTSUPP }) };
        (y.clone(), t.delais[0])
    };
    let id = loop {
        attendre(p, x.sans_attendre(0), delai, |r| r.tcp_peut_accepter(ecouteur.id)).inspect_err(|_| x.butees.lecture())?;
        // Un autre fil a pu la prendre.
        if let Some(id) = faire(|r| r.tcp_accepter(ecouteur.id))? {
            x.butees.lecture();
            break id;
        }
    };
    let prise = Arc::new(Prise { id, genre: GenrePrise::Tcp });
    let (de, locale) = avec(|r| (r.tcp_distant(id), r.tcp_local(id))).unwrap_or_default();
    let nouvelle = PriseLx::new(Genre::Tcp, Forme::Tcp { prise, en_cours: false }, drapeaux & O_NONBLOCK != 0);
    nouvelle.etat.prendre().locale = locale.unwrap_or((TOUTES, 0));
    rendre_adresse(e, a[1], a[2], &octets_adresse(de.unwrap_or((TOUTES, 0))))?;
    donner(p, nouvelle, drapeaux)
}

fn adresse_locale(x: &PriseLx) -> Adresse {
    let t = x.etat.prendre();
    match (&t.forme, t.distant) {
        (Forme::Tcp { prise, .. }, _) => avec(|r| r.tcp_local(prise.id)).flatten().unwrap_or(t.locale),
        (Forme::Datagrammes(_), Some(d)) if t.locale.0 == TOUTES => (avec(|r| r.source(d.0)).unwrap_or(TOUTES), t.locale.1),
        _ => t.locale,
    }
}

/// `shutdown` : 0 ne lit plus, 1 n'écrit plus, 2 les deux.
fn fermer_sens(x: &PriseLx, sens: u64) -> Result<i64, i64> {
    let (lire, ecrire) = match sens {
        0 => (true, false),
        1 => (false, true),
        2 => (true, true),
        _ => return Err(-EINVAL),
    };
    let mut t = x.etat.prendre();
    let relie = t.distant.is_some();
    match &mut t.forme {
        Forme::Tcp { prise, .. } => {
            if avec(|r| en_route(r, prise.id)) != Some(false) {
                return Err(-ENOTCONN);
            }
            if ecrire {
                avec(|r| r.tcp_fermer(prise.id));
            }
        }
        Forme::Ecoute(_) => {
            if lire {
                t.forme = Forme::Neuve;
            }
            return Ok(0);
        }
        Forme::Paire(l, e) => {
            if lire {
                *l = None;
            }
            if ecrire {
                *e = None;
            }
        }
        Forme::Datagrammes(_) if relie => {}
        _ => return Err(-ENOTCONN),
    }
    t.sourde |= lire;
    t.muette |= ecrire;
    drop(t);
    CHANGE.signaler();
    Ok(0)
}

fn envoyer_signaler(p: &Processus, x: &PriseLx, d: &[u8], vers: Option<Adresse>, drapeaux: u64) -> Result<i64, i64> {
    envoyer(p, x, d, vers, drapeaux).inspect_err(|&x| {
        if drapeaux & MSG_NOSIGNAL == 0 {
            sigpipe(p, x);
        }
    })
}

/// Envoie `d` (tout, sauf si l'on n'attend pas) ; à `destination` pour un datagramme, sinon au correspondant.
pub fn envoyer(p: &Processus, x: &PriseLx, d: &[u8], destination: Option<Adresse>, drapeaux: u64) -> Result<i64, i64> {
    let r = envoyer_ce_qui_tient(p, x, d, destination, drapeaux);
    if r == Err(-EAGAIN) || r.is_ok_and(|k| (k as usize) < d.len()) {
        x.butees.ecriture();
    }
    r
}

fn envoyer_ce_qui_tient(p: &Processus, x: &PriseLx, d: &[u8], destination: Option<Adresse>, drapeaux: u64) -> Result<i64, i64> {
    if drapeaux & MSG_FASTOPEN != 0 {
        return Err(-EOPNOTSUPP);
    }
    let sans_attendre = x.sans_attendre(drapeaux);
    let (forme, distant, delai, muette) = {
        let t = x.etat.prendre();
        (t.forme.clone(), t.distant, t.delais[1], t.muette)
    };
    if muette {
        return Err(-EPIPE);
    }
    let prise = match (x.genre, forme) {
        (Genre::Paire, Forme::Paire(_, Some(b))) => return tube_ecrire(p, &b, d, sans_attendre),
        (Genre::Udp | Genre::Echos, _) => {
            let (ip, port) = destination.or(distant).ok_or(-EDESTADDRREQ)?;
            let ip = if ip == TOUTES { LOCALE } else { ip };
            if d.len() > DATAGRAMME_MAX {
                return Err(-EMSGSIZE);
            }
            let prise = x.datagrammes()?;
            return faire(|r| {
                if x.genre == Genre::Echos {
                    return r.icmp_envoyer(prise.id, ip, d);
                }
                let (ip, port) = vers(r, (ip, port));
                r.udp_envoyer(prise.id, ip, port, d)
            })
            .map(|_| d.len() as i64);
        }
        (_, Forme::Tcp { prise, en_cours }) => {
            if en_cours {
                etablir(p, x, &prise, sans_attendre, delai)?;
            }
            prise
        }
        _ => return Err(-EPIPE),
    };
    let id = prise.id;
    let mut fait = 0;
    while fait < d.len() {
        let r = faire(|r| r.tcp_envoyer(id, &d[fait..])).and_then(|k| {
            if k == 0 {
                attendre(p, sans_attendre, delai, |r| r.tcp_place(id) > 0 || r.tcp_etat(id).is_none_or(|s| s == EtatTcp::Ferme))?;
            }
            Ok(k)
        });
        match r {
            Ok(k) => fait += k,
            // Ce qui est déjà parti est dit ; l'erreur le sera à l'appel suivant.
            Err(_) if fait > 0 => break,
            Err(x) => return Err(x),
        }
    }
    Ok(fait as i64)
}

/// Ce que [`recevoir`] rend : les octets (coupés à la place demandée), la longueur du datagramme entier,
/// l'expéditeur (datagrammes).
pub struct Recu {
    pub octets: Vec<u8>,
    longueur: usize,
    de: Option<Adresse>,
}

pub fn recevoir(p: &Processus, x: &PriseLx, n: usize, drapeaux: u64) -> Result<Recu, i64> {
    let r = recevoir_ce_qui_vient(p, x, n, drapeaux);
    x.butees.lecture();
    r
}

fn recevoir_ce_qui_vient(p: &Processus, x: &PriseLx, n: usize, drapeaux: u64) -> Result<Recu, i64> {
    let flot = |octets: Vec<u8>| Recu { longueur: octets.len(), octets, de: None };
    let sans_attendre = x.sans_attendre(drapeaux);
    let garder = drapeaux & MSG_PEEK != 0;
    let (forme, delai, sourde) = {
        let t = x.etat.prendre();
        (t.forme.clone(), t.delais[0], t.sourde)
    };
    let prise = match (x.genre, forme) {
        (Genre::Paire, Forme::Paire(Some(b), _)) => return tube_prendre(p, &b, n, sans_attendre, garder).map(flot),
        (Genre::Paire, _) => return Ok(flot(Vec::new())),
        (Genre::Udp | Genre::Echos, _) => {
            let prise = x.datagrammes()?;
            let id = prise.id;
            let echos = x.genre == Genre::Echos;
            let (de, mut octets) = loop {
                attendre(p, sans_attendre, delai, |r| if echos { r.icmp_attend(id) } else { r.udp_attend(id) })?;
                let recu = faire(|r| {
                    if echos {
                        return Ok(r.icmp_recevoir(id)?.map(|(ip, d)| ((ip, 0), d)));
                    }
                    let d = if garder { r.udp_regarder(id)? } else { r.udp_recevoir(id)? };
                    Ok(d.map(|(ip, port, d)| (depuis(r, (ip, port)), d)))
                })?;
                if let Some(x) = recu {
                    break x;
                }
            };
            let longueur = octets.len();
            octets.truncate(n);
            return Ok(Recu { octets, longueur, de: Some(de) });
        }
        (_, Forme::Tcp { prise, en_cours }) => {
            if en_cours {
                etablir(p, x, &prise, sans_attendre, delai)?;
            }
            prise
        }
        _ => return Err(-ENOTCONN),
    };
    if n == 0 || sourde {
        return Ok(flot(Vec::new()));
    }
    let id = prise.id;
    let mut octets = Vec::new();
    let mut b = vec![0u8; n.min(1 << 16)];
    loop {
        let place = (n - octets.len()).min(b.len());
        let r = faire(|r| {
            if garder && r.tcp_recus(id) > 0 {
                return Ok((r.tcp_regarder(id, &mut b[..place]), false));
            }
            let k = r.tcp_lire(id, &mut b[..place])?;
            Ok((k, r.tcp_fin(id)))
        });
        let (k, fin) = match r {
            Ok(x) => x,
            Err(_) if !octets.is_empty() => break,
            Err(x) => return Err(x),
        };
        octets.extend_from_slice(&b[..k]);
        let assez = !octets.is_empty() && (drapeaux & MSG_WAITALL == 0 || garder);
        // Encore des octets déjà arrivés : autant les prendre.
        if fin || octets.len() == n || (assez && (garder || k < place)) {
            break;
        }
        match attendre(p, sans_attendre || assez, delai, |r| r.tcp_lisible(id)) {
            Ok(()) => {}
            Err(_) if !octets.is_empty() => break,
            Err(x) => return Err(x),
        }
    }
    Ok(flot(octets))
}

const SOL_SOCKET: u64 = 1;
const TCP: u64 = 6;

/// `setsockopt` : les délais comptent ; les autres réglages connus sont acceptés, sans effet.
fn regler(x: &PriseLx, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    let (niveau, nom, taille) = (a[1], a[2], a[4]);
    if niveau == SOL_SOCKET && matches!(nom, 20 | 21 | 66 | 67) {
        if taille < 16 {
            return Err(-EINVAL);
        }
        let (s, us) = (lire_u64(e, a[3])?, lire_u64(e, a[3] + 8)?);
        let ms = s.saturating_mul(1000).saturating_add(us.div_ceil(1000));
        x.etat.prendre().delais[usize::from(matches!(nom, 21 | 67))] = if ms == 0 { u64::MAX } else { ms };
        return Ok(0);
    }
    match (niveau, nom) {
        // SO_REUSEADDR, DONTROUTE, BROADCAST, SNDBUF, RCVBUF, KEEPALIVE, PRIORITY, LINGER, REUSEPORT.
        (SOL_SOCKET, 2 | 5..=9 | 12 | 13 | 15) => {}
        // TCP_NODELAY, CORK, KEEPIDLE, KEEPINTVL, KEEPCNT, SYNCNT, DEFER_ACCEPT, QUICKACK, USER_TIMEOUT.
        (TCP, 1 | 3..=7 | 9 | 12 | 18) if x.genre == Genre::Tcp => {}
        // IP_TOS, TTL, RETOPTS, MTU_DISCOVER, RECVERR, RECVTTL, MULTICAST_TTL, MULTICAST_LOOP.
        (0, 1 | 2 | 7 | 10..=12 | 33 | 34) if x.genre != Genre::Paire => {}
        _ => return Err(-ENOPROTOOPT),
    }
    let mut b = [0u8; 4];
    if !e.lire(a[3], &mut b[..(taille as usize).min(4)]) {
        return Err(-EFAULT);
    }
    x.etat.prendre().reglages.insert((niveau, nom), u32::from_le_bytes(b));
    Ok(0)
}

fn reglage(x: &PriseLx, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    let (niveau, nom) = (a[1], a[2]);
    let mut t = x.etat.prendre();
    let v: u32 = match (niveau, nom) {
        // SO_TYPE, PROTOCOL, DOMAIN, ACCEPTCONN
        (SOL_SOCKET, 3) => if matches!(x.genre, Genre::Tcp | Genre::Paire) { 1 } else { 2 },
        (SOL_SOCKET, 38) => match x.genre {
            Genre::Tcp => 6,
            Genre::Udp => 17,
            Genre::Echos => 1,
            Genre::Paire => 0,
        },
        (SOL_SOCKET, 39) => (if x.genre == Genre::Paire { AF_UNIX } else { AF_INET }) as u32,
        (SOL_SOCKET, 30) => u32::from(matches!(t.forme, Forme::Ecoute(_))),
        // SO_ERROR : comment a fini `connect` ; dite une fois, la prise redevient neuve.
        (SOL_SOCKET, 4) => {
            let err = match &t.forme {
                Forme::Tcp { prise, en_cours: true } => avec(|r| r.tcp_erreur(prise.id)).flatten(),
                _ => None,
            };
            if err.is_some() {
                t.forme = Forme::Neuve;
            }
            err.map_or(0, |x| -erreur(x) as u32)
        }
        (SOL_SOCKET, 20 | 21 | 66 | 67) => {
            let ms = t.delais[usize::from(matches!(nom, 21 | 67))];
            drop(t);
            let ms = if ms == u64::MAX { 0 } else { ms };
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&(ms / 1000).to_le_bytes());
            b[8..].copy_from_slice(&(ms % 1000 * 1000).to_le_bytes());
            return rendre_adresse(e, a[3], a[4], &b).map(|_| 0);
        }
        (SOL_SOCKET, 7 | 8) => t.reglages.get(&(niveau, nom)).copied().unwrap_or(65536),
        (SOL_SOCKET, 2 | 5 | 6 | 9 | 12 | 13 | 15) | (TCP, 1 | 3..=7 | 9 | 12 | 18) | (0, 1 | 2 | 7 | 10..=12 | 33 | 34) => {
            t.reglages.get(&(niveau, nom)).copied().unwrap_or(0)
        }
        (TCP, 2) => 1460,
        _ => return Err(-ENOPROTOOPT),
    };
    drop(t);
    rendre_adresse(e, a[3], a[4], &v.to_le_bytes()).map(|_| 0)
}
