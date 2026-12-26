//! Les prises des programmes Linux (`socket`, `connect`, `sendto`…) sur la pile du système (`reseau`), pour les
//! processus qui ont `DROIT_RESEAU` : TCP, UDP et échos (`ping`, prise `SOCK_DGRAM` ICMP) en IPv4, boucle locale
//! comprise. Les prises locales (`AF_UNIX`), sans droit particulier, sont dans `locales.rs`. Pas d'IPv6
//! (`EAFNOSUPPORT`), pas de prises brutes (`EPERM`).
//!
//! Une prise de Linux existe avant d'être reliée : celle de la pile ([`Prise`]) n'est ouverte qu'à `connect`,
//! `listen`, `bind` (UDP) ou au premier envoi.
//!
//! Les programmes demandent leurs noms eux-mêmes au serveur de `/etc/resolv.conf` (fait par `proc.rs`), au port
//! 53 ; si le système est réglé sur un autre port (option `dns=`), leurs demandes y vont.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ::reseau::tcp::Etat as EtatTcp;
use ::reseau::{Id, Ip, LOCALE, Pile, TOUTES};
use appels::DROIT_RESEAU;

use super::locales::{self, Locale, Tenue};
use super::{
    EACCES, EAGAIN, EFAULT, EINVAL, EPERM, EPIPE, ETIMEDOUT, O_CLOEXEC, Objet, Processus, Verrou, ajouter_depuis, attendre_sur, ecrire, exiger, ici,
    lire_u64, objet, sigpipe,
};
use crate::espace::Espace;
use crate::reseau::{CHANGE, GenrePrise, Prise, avec};

const ENOTSOCK: i64 = 88;
const EDESTADDRREQ: i64 = 89;
pub(super) const EMSGSIZE: i64 = 90;
const ENOPROTOOPT: i64 = 92;
pub(super) const EPROTONOSUPPORT: i64 = 93;
pub(super) const ESOCKTNOSUPPORT: i64 = 94;
pub(super) const EOPNOTSUPP: i64 = 95;
const EAFNOSUPPORT: i64 = 97;
pub(super) const EADDRINUSE: i64 = 98;
const EADDRNOTAVAIL: i64 = 99;
const ENOBUFS: i64 = 105;
const ENETUNREACH: i64 = 101;
pub(super) const ECONNRESET: i64 = 104;
pub(super) const EISCONN: i64 = 106;
pub(super) const ENOTCONN: i64 = 107;
pub(super) const ECONNREFUSED: i64 = 111;
const EHOSTUNREACH: i64 = 113;
const EALREADY: i64 = 114;
const EINPROGRESS: i64 = 115;

pub(super) const AF_UNIX: u64 = 1;
const AF_INET: u64 = 2;
/// `O_NONBLOCK`, et `SOCK_NONBLOCK`.
pub const O_NONBLOCK: u64 = 0x800;

pub(super) const MSG_PEEK: u64 = 2;
const MSG_CTRUNC: u64 = 8;
const MSG_TRUNC: u64 = 0x20;
const MSG_DONTWAIT: u64 = 0x40;
pub(super) const MSG_WAITALL: u64 = 0x100;
const MSG_NOSIGNAL: u64 = 0x4000;
const MSG_FASTOPEN: u64 = 0x2000_0000;
const MSG_CMSG_CLOEXEC: u64 = 0x4000_0000;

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
    /// Voir `locales.rs`.
    Locale,
}

#[derive(Clone)]
enum Forme {
    /// Reliée à rien.
    Neuve,
    /// `en_cours` : `connect` n'a pas encore dit si elle est établie.
    Tcp { prise: Arc<Prise>, en_cours: bool },
    Ecoute(Arc<Prise>),
    Datagrammes(Arc<Prise>),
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
    /// La prise locale (`AF_UNIX`), fermée avec elle.
    pub(super) locale: Option<Tenue>,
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
            locale: None,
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

    pub(super) fn locale(l: Tenue, non_bloquante: bool) -> PriseLx {
        PriseLx { locale: Some(l), ..PriseLx::new(Genre::Locale, Forme::Neuve, non_bloquante) }
    }

    /// Son délai (`SO_RCVTIMEO` : 0, `SO_SNDTIMEO` : 1), en millisecondes.
    pub(super) fn delai(&self, sens: usize) -> u64 {
        self.etat.prendre().delais[sens]
    }

    /// Ce qui a été dit d'elle à `epoll` ne vaut plus.
    pub(super) fn toucher(&self) {
        self.butees.lecture();
        self.butees.ecriture();
    }

    fn forme(&self) -> Forme {
        self.etat.prendre().forme.clone()
    }

    pub(super) fn sans_attendre(&self, drapeaux: u64) -> bool {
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
        if let Some(l) = &self.locale {
            return l.pret() & (voulu | 0x18);
        }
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
        };
        permis & (voulu | 0x18)
    }

    /// Combien d'octets la prochaine lecture peut donner (`FIONREAD`).
    pub fn a_lire(&self) -> usize {
        if let Some(l) = &self.locale {
            return l.a_lire();
        }
        match self.forme() {
            Forme::Tcp { prise, .. } => avec(|r| r.tcp_recus(prise.id)).unwrap_or(0),
            Forme::Datagrammes(x) if self.genre == Genre::Udp => avec(|r| r.udp_regarder(x.id).ok().flatten().map_or(0, |d| d.2.len())).unwrap_or(0),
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
pub(super) fn rendre_adresse(e: &Espace, a: u64, taille: u64, octets: &[u8]) -> Result<(), i64> {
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

/// Où envoyer, dit par le programme.
enum Cible {
    Reseau(Adresse),
    Locale(Arc<Locale>),
}

/// La `struct sockaddr` d'un envoi (`None` : au correspondant).
fn cible(p: &Processus, e: &Espace, x: &PriseLx, a: u64, n: u64) -> Result<Option<Cible>, i64> {
    if a == 0 || n == 0 {
        return Ok(None);
    }
    if x.locale.is_some() {
        return Ok(Some(Cible::Locale(locales::trouver(p, e, a, n)?.ok_or(-EINVAL)?)));
    }
    Ok(lire_adresse(e, a, n)?.map(Cible::Reseau))
}

/// Les appels de Linux 41 à 55 et 288.
pub fn appel(n: u64, a: [u64; 6], p: &Processus, e: &Espace) -> Result<i64, i64> {
    if matches!(n, 42 | 43 | 48..=52 | 288) {
        let x = prise(p, a[0])?;
        if let Some(l) = &x.locale {
            return locales::appel(n, a, p, e, &x, l);
        }
    }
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
            let vers = cible(p, e, &x, a[4], a[5])?;
            envoyer_signaler(p, &x, &d, vers, &[], a[3])
        }
        45 => {
            let x = prise(p, a[0])?;
            let r = recevoir(p, &x, (a[2] as usize).min(APPEL_MAX), a[3])?;
            ecrire(e, a[1], &r.octets)?;
            rendre_adresse(e, a[4], a[5], &r.de)?;
            Ok(if a[3] & MSG_TRUNC != 0 { r.longueur } else { r.octets.len() } as i64)
        }
        46 => {
            let x = prise(p, a[0])?;
            let m = Message::lire(e, a[1])?;
            let objets = if x.locale.is_some() { m.objets_confies(p, e)? } else { Vec::new() };
            let mut d = Vec::new();
            for (base, longueur) in &m.morceaux {
                let debut = d.len();
                d.resize(debut + (*longueur).min(APPEL_MAX - debut), 0);
                if !e.lire(*base, &mut d[debut..]) {
                    return Err(-EFAULT);
                }
            }
            let vers = cible(p, e, &x, m.nom, m.taille_nom)?;
            envoyer_signaler(p, &x, &d, vers, &objets, a[2])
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
            let nom = &r.de;
            if m.nom != 0 {
                ecrire(e, m.nom, &nom[..nom.len().min(m.taille_nom as usize)])?;
            }
            ecrire(e, a[1] + 8, &(nom.len() as u32).to_le_bytes())?;
            let (controle, coupe) = m.rendre_controle(p, e, &x, &r, a[2] & MSG_CMSG_CLOEXEC != 0)?;
            ecrire(e, a[1] + 40, &controle.to_le_bytes())?;
            ecrire(e, a[1] + 48, &((if r.longueur > fait { MSG_TRUNC } else { 0 } | if coupe { MSG_CTRUNC } else { 0 }) as u32).to_le_bytes())?;
            Ok(if a[2] & MSG_TRUNC != 0 { r.longueur } else { fait } as i64)
        }
        48 => fermer_sens(&*prise(p, a[0])?, a[1]),
        49 => lier(&*prise(p, a[0])?, lire_adresse(e, a[1], a[2])?.ok_or(-EAFNOSUPPORT)?),
        50 => ecouter(&*prise(p, a[0])?),
        51 => {
            let x = prise(p, a[0])?;
            rendre_adresse(e, a[1], a[2], &octets_adresse(adresse_locale(&x))).map(|_| 0)
        }
        52 => {
            let x = prise(p, a[0])?;
            let (forme, distant) = {
                let t = x.etat.prendre();
                (t.forme.clone(), t.distant)
            };
            let d = match forme {
                Forme::Tcp { prise, .. } => avec(|r| if en_route(r, prise.id) { None } else { r.tcp_distant(prise.id) }).flatten(),
                _ => distant,
            };
            rendre_adresse(e, a[1], a[2], &octets_adresse(d.ok_or(-ENOTCONN)?)).map(|_| 0)
        }
        53 if a[0] == AF_UNIX => locales::paire(p, e, a),
        53 => Err(if a[0] == AF_INET { -EOPNOTSUPP } else { -EAFNOSUPPORT }),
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
    /// Ce qui accompagne les octets : où, combien de place.
    controle: (u64, u64),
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
        Ok(Message { nom: v(0), taille_nom: v(8) & 0xFFFF_FFFF, morceaux, controle: (v(32), v(40)) })
    }

    /// Les objets que confie un envoi (`SCM_RIGHTS`).
    fn objets_confies(&self, p: &Processus, e: &Espace) -> Result<Vec<Objet>, i64> {
        let (a, n) = self.controle;
        if n > 1 << 16 {
            return Err(-ENOBUFS);
        }
        let mut b = vec![0u8; n as usize];
        if !e.lire(a, &mut b) {
            return Err(-EFAULT);
        }
        let mut objets = Vec::new();
        let mut i = 0;
        while i + 16 <= b.len() {
            let l = super::u64_(&b, i);
            if l < 16 || l > (b.len() - i) as u64 {
                return Err(-EINVAL);
            }
            let d = &b[i + 16..i + l as usize];
            match (super::u32_(&b, i + 8), super::u32_(&b, i + 12)) {
                (SOL_SOCKET, SCM_RIGHTS) => {
                    for fd in d.chunks_exact(4) {
                        objets.push(objet(p, super::u32_(fd, 0))?);
                    }
                }
                // Il dit qui il est : seulement la vérité.
                (SOL_SOCKET, SCM_CREDENTIALS) if d.len() == 12 => {
                    if super::u32_(d, 0) != p.pid {
                        return Err(-EPERM);
                    }
                }
                _ => return Err(-EINVAL),
            }
            i += (l as usize).next_multiple_of(8);
        }
        // Comme Linux.
        if objets.len() > 253 { Err(-EINVAL) } else { Ok(objets) }
    }

    /// Rend ce qui accompagne les octets reçus : qui parle (`SO_PASSCRED`), les objets confiés, qui deviennent ceux du
    /// processus. Rend la place prise, et si quelque chose n'a pas tenu (ces objets-là sont lâchés).
    fn rendre_controle(&self, p: &Processus, e: &Espace, x: &PriseLx, r: &Recu, fermer_exec: bool) -> Result<(u64, bool), i64> {
        let place = if self.controle.0 == 0 { 0 } else { self.controle.1.min(1 << 16) as usize };
        let mut b: Vec<u8> = Vec::new();
        let mut coupe = false;
        let entete = |b: &mut Vec<u8>, genre: u64, n: usize| {
            b.extend_from_slice(&(16 + n as u64).to_le_bytes());
            b.extend_from_slice(&(SOL_SOCKET as u32).to_le_bytes());
            b.extend_from_slice(&(genre as u32).to_le_bytes());
        };
        if r.pid != 0 && x.etat.prendre().reglages.get(&(SOL_SOCKET, SO_PASSCRED)).is_some_and(|&v| v != 0) {
            if place >= 28 {
                entete(&mut b, SCM_CREDENTIALS, 12);
                b.extend_from_slice(&qui(r.pid));
            } else {
                coupe = true;
            }
        }
        if !r.objets.is_empty() {
            let debut = b.len().next_multiple_of(8);
            let mut fds = Vec::new();
            for o in r.objets.iter().take(place.saturating_sub(debut + 16) / 4) {
                let Ok(fd) = ajouter_depuis(p, o.clone(), 0) else { break };
                p.linux.as_ref().unwrap().marquer(fd, fermer_exec);
                fds.extend_from_slice(&(fd as u32).to_le_bytes());
            }
            coupe |= fds.len() < 4 * r.objets.len();
            if !fds.is_empty() {
                b.resize(debut, 0);
                entete(&mut b, SCM_RIGHTS, fds.len());
                b.extend_from_slice(&fds);
            }
        }
        let n = b.len().next_multiple_of(8).min(place);
        b.resize(n, 0);
        ecrire(e, self.controle.0, &b)?;
        Ok((n as u64, coupe))
    }
}

/// `struct ucred` : le processus, et l'utilisateur (tous sont 0, voir `getuid`).
fn qui(pid: u64) -> [u8; 12] {
    let mut b = [0; 12];
    b[..4].copy_from_slice(&(pid as u32).to_le_bytes());
    b
}

pub(super) fn donner(p: &Processus, x: PriseLx, drapeaux: u64) -> Result<i64, i64> {
    let fd = ajouter_depuis(p, Objet::PriseLx(Arc::new(x)), 0)?;
    p.linux.as_ref().unwrap().marquer(fd, drapeaux & O_CLOEXEC != 0);
    Ok(fd)
}

fn ouvrir(p: &Processus, a: [u64; 6]) -> Result<i64, i64> {
    match a[0] {
        AF_INET => {}
        AF_UNIX => return locales::ouvrir(p, a[1], a[2]),
        _ => return Err(-EAFNOSUPPORT),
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

fn connecter(p: &Processus, x: &PriseLx, d: Option<Adresse>) -> Result<i64, i64> {
    // Ce qui a été dit d'une prise encore neuve ne vaut plus.
    x.toucher();
    // 0.0.0.0 : cette machine.
    let d = d.map(|d| if d.0 == TOUTES { (LOCALE, d.1) } else { d });
    match x.genre {
        Genre::Locale => return Err(-EINVAL),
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
        Forme::Datagrammes(_) if relie => {}
        _ => return Err(-ENOTCONN),
    }
    t.sourde |= lire;
    t.muette |= ecrire;
    drop(t);
    CHANGE.signaler();
    Ok(0)
}

fn envoyer_signaler(p: &Processus, x: &PriseLx, d: &[u8], vers: Option<Cible>, objets: &[Objet], drapeaux: u64) -> Result<i64, i64> {
    envoyer(p, x, d, vers, objets, drapeaux).inspect_err(|&x| {
        if drapeaux & MSG_NOSIGNAL == 0 {
            sigpipe(p, x);
        }
    })
}

/// `write` : au correspondant.
pub fn ecrire_prise(p: &Processus, x: &PriseLx, d: &[u8]) -> Result<i64, i64> {
    envoyer(p, x, d, None, &[], 0)
}

/// Envoie `d` (tout, sauf si l'on n'attend pas) ; à `vers` pour un datagramme, sinon au correspondant. `objets` :
/// confiés avec (prises locales).
fn envoyer(p: &Processus, x: &PriseLx, d: &[u8], vers: Option<Cible>, objets: &[Objet], drapeaux: u64) -> Result<i64, i64> {
    let r = match (&x.locale, vers) {
        (Some(l), Some(Cible::Locale(c))) => locales::envoyer(p, x, l, d, Some(c), objets, x.sans_attendre(drapeaux)),
        (Some(l), _) => locales::envoyer(p, x, l, d, None, objets, x.sans_attendre(drapeaux)),
        (None, Some(Cible::Reseau(a))) => envoyer_ce_qui_tient(p, x, d, Some(a), drapeaux),
        (None, _) => envoyer_ce_qui_tient(p, x, d, None, drapeaux),
    };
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
    pub(super) longueur: usize,
    /// Une `struct sockaddr`, vide si l'expéditeur n'a pas de nom.
    pub(super) de: Vec<u8>,
    /// Prises locales : les objets confiés, et le processus qui a parlé.
    pub(super) objets: Vec<Objet>,
    pub(super) pid: u64,
}

pub fn recevoir(p: &Processus, x: &PriseLx, n: usize, drapeaux: u64) -> Result<Recu, i64> {
    let r = match &x.locale {
        Some(l) => locales::recevoir(p, x, l, n, drapeaux, x.sans_attendre(drapeaux)),
        None => recevoir_ce_qui_vient(p, x, n, drapeaux),
    };
    x.butees.lecture();
    r
}

fn recevoir_ce_qui_vient(p: &Processus, x: &PriseLx, n: usize, drapeaux: u64) -> Result<Recu, i64> {
    let flot = |octets: Vec<u8>| Recu { longueur: octets.len(), octets, de: Vec::new(), objets: Vec::new(), pid: 0 };
    let sans_attendre = x.sans_attendre(drapeaux);
    let garder = drapeaux & MSG_PEEK != 0;
    let (forme, delai, sourde) = {
        let t = x.etat.prendre();
        (t.forme.clone(), t.delais[0], t.sourde)
    };
    let prise = match (x.genre, forme) {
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
            return Ok(Recu { octets, longueur, de: octets_adresse(de).to_vec(), objets: Vec::new(), pid: 0 });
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
const SO_PASSCRED: u64 = 16;
const SCM_RIGHTS: u64 = 1;
const SCM_CREDENTIALS: u64 = 2;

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
        (SOL_SOCKET, SO_PASSCRED) if x.genre == Genre::Locale => {}
        // TCP_NODELAY, CORK, KEEPIDLE, KEEPINTVL, KEEPCNT, SYNCNT, DEFER_ACCEPT, QUICKACK, USER_TIMEOUT.
        (TCP, 1 | 3..=7 | 9 | 12 | 18) if x.genre == Genre::Tcp => {}
        // IP_TOS, TTL, RETOPTS, MTU_DISCOVER, RECVERR, RECVTTL, MULTICAST_TTL, MULTICAST_LOOP.
        (0, 1 | 2 | 7 | 10..=12 | 33 | 34) if x.genre != Genre::Locale => {}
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
        (SOL_SOCKET, 3) => x.locale.as_ref().map_or(if x.genre == Genre::Tcp { 1 } else { 2 }, |l| l.sorte.numero()),
        (SOL_SOCKET, 38) => match x.genre {
            Genre::Tcp => 6,
            Genre::Udp => 17,
            Genre::Echos => 1,
            Genre::Locale => 0,
        },
        (SOL_SOCKET, 39) => (if x.genre == Genre::Locale { AF_UNIX } else { AF_INET }) as u32,
        (SOL_SOCKET, 30) => u32::from(matches!(t.forme, Forme::Ecoute(_)) || x.locale.as_ref().is_some_and(|l| l.ecoute())),
        // SO_PEERCRED : qui est au bout.
        (SOL_SOCKET, 17) if let Some(l) = &x.locale => {
            drop(t);
            let mut b = qui(l.correspondant().unwrap_or(0));
            if l.correspondant().is_none() {
                b[4..].fill(0xFF);
            }
            return rendre_adresse(e, a[3], a[4], &b).map(|_| 0);
        }
        (SOL_SOCKET, SO_PASSCRED) => t.reglages.get(&(niveau, nom)).copied().unwrap_or(0),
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
