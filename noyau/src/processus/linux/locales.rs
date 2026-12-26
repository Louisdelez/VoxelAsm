//! Les prises locales des programmes Linux (`AF_UNIX`) : deux programmes de la machine se parlent, sans réseau ni
//! `DROIT_RESEAU`. Les trois genres de Linux (flot, datagrammes, paquets), par un nom ou par `socketpair` ; un message
//! peut confier des objets ouverts (`SCM_RIGHTS`) et dit qui parle (`SO_PEERCRED`, `SCM_CREDENTIALS`).
//!
//! Un nom est un fichier : FAT32 ne sait pas ce qu'est une prise, c'est donc un petit fichier qui commence par
//! [`MARQUE`] et contient un numéro tiré au hasard ; `stat` le montre comme une prise, `rm` l'efface, `mv` le déplace.
//! Il survit à sa prise (comme sous Linux) : s'y relier est alors refusé. Qui voit le fichier (`/tmp` d'un même
//! lancement, `/maison`…) et peut écrire peut s'y relier. Un nom « abstrait » (il commence par un octet nul) n'est
//! connu que des programmes du même lancement, comme `/tmp`.
//!
//! Chaque prise a une file de réception, la sienne ; celle qui lui parle y dépose. Une prise confiée à une autre ne
//! doit pas finir par se tenir elle-même (personne ne la fermerait plus) : ce qui pourrait y mener est refusé
//! (`ETOOMANYREFS`), voir [`File::deposer`].

use alloc::collections::{BTreeMap, VecDeque};
use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Deref;
use core::sync::atomic::{AtomicU32, Ordering};

use appels::DROIT_ECRIRE;

use super::prises::{
    AF_UNIX, EADDRINUSE, ECONNREFUSED, ECONNRESET, EISCONN, EMSGSIZE, ENOTCONN, EOPNOTSUPP, EPROTONOSUPPORT, ESOCKTNOSUPPORT, MSG_PEEK, MSG_WAITALL,
    O_NONBLOCK, PriseLx, Recu, donner, rendre_adresse,
};
use super::{
    EAGAIN, EFAULT, EINVAL, EPERM, EPIPE, Espace, Objet, Processus, Verrou, attendre_sur, chemin, ecrire, erreur_fat, exiger, ici, modifiable, nature,
    resoudre_pour, suivre,
};
use crate::fat::Volume;
use crate::processus::tmp::Famille;
use crate::reseau::CHANGE;

const EPROTOTYPE: i64 = 91;
const ETOOMANYREFS: i64 = 109;

/// Le début du fichier qui porte le nom d'une prise ; son numéro suit (16 chiffres hexadécimaux).
const MARQUE: &[u8] = b"!<voxprise>";
/// Une file est pleine à partir de tant d'octets (le `SO_SNDBUF` de Linux), ou de tant d'envois.
const FILE_MAX: usize = 212_992;
const ENVOIS_MAX: usize = 1024;
/// Au plus tant d'objets confiés en attente dans une file.
const OBJETS_EN_ROUTE_MAX: usize = 2048;

/// Le nom d'une prise, tel que dans `sun_path` (zéro final compris ; abstrait : il commence par zéro).
type Nom = Arc<[u8]>;

/// Les prises qui ont un fichier, par numéro.
static NOMMEES: Verrou<BTreeMap<u64, Weak<Locale>>> = Verrou::new(BTreeMap::new());
/// Tenu pendant qu'on confie des objets : ce qui est vérifié ne change pas avant le dépôt.
static CONFIER: Verrou<()> = Verrou::new(());

#[derive(Clone, Copy, PartialEq)]
pub enum Sorte {
    Flot,
    Datagrammes,
    Paquets,
}

impl Sorte {
    fn de(genre: u64) -> Result<Sorte, i64> {
        match genre & 0xF {
            1 => Ok(Sorte::Flot),
            // Comme sous Linux, une prise « brute » est à datagrammes.
            2 | 3 => Ok(Sorte::Datagrammes),
            5 => Ok(Sorte::Paquets),
            _ => Err(-ESOCKTNOSUPPORT),
        }
    }

    /// `SO_TYPE`.
    pub fn numero(self) -> u32 {
        match self {
            Sorte::Flot => 1,
            Sorte::Datagrammes => 2,
            Sorte::Paquets => 5,
        }
    }
}

/// Un objet confié, tant que personne ne l'a reçu.
struct EnRoute(Objet);

fn locale(o: &Objet) -> Option<&Arc<Locale>> {
    match o {
        Objet::PriseLx(x) => x.locale.as_ref().map(|t| &t.0),
        _ => None,
    }
}

impl EnRoute {
    fn new(o: &Objet) -> EnRoute {
        if let Some(l) = locale(o) {
            l.file.en_route.fetch_add(1, Ordering::AcqRel);
        }
        EnRoute(o.clone())
    }
}

impl Drop for EnRoute {
    fn drop(&mut self) {
        if let Some(l) = locale(&self.0) {
            l.file.en_route.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

struct Envoi {
    octets: Vec<u8>,
    /// Déjà lus (flot).
    lus: usize,
    objets: Vec<EnRoute>,
    de: Option<Nom>,
    pid: u64,
}

#[derive(Default)]
struct Contenu {
    envois: VecDeque<Envoi>,
    octets: usize,
    objets: usize,
    /// Plus personne ne lira.
    sourde: bool,
    /// Plus rien ne viendra (l'autre a fermé, flot et paquets).
    fin: bool,
    /// L'autre est parti sans lire tout ce qu'on lui avait envoyé : dit une fois (`ECONNRESET`).
    coupee: bool,
}

impl Contenu {
    fn pleine(&self) -> bool {
        self.octets >= FILE_MAX || self.envois.len() >= ENVOIS_MAX
    }
}

/// La file de réception d'une prise.
struct File {
    contenu: Verrou<Contenu>,
    /// Combien de fois sa prise est confiée dans une autre file.
    en_route: AtomicU32,
}

enum Refus {
    Pleine,
    Sourde,
    Erreur(i64),
}

impl File {
    fn new() -> Arc<File> {
        Arc::new(File { contenu: Verrou::new(Contenu::default()), en_route: AtomicU32::new(0) })
    }

    /// Dépose ce qui tient (flot), ou tout (message) ; rend le nombre d'octets pris.
    ///
    /// Une prise locale n'est confiée que si rien ne lui est confié à elle-même, qu'aucune connexion ne l'attend, et
    /// que la prise qui la reçoit n'est pas elle-même en route : pas de boucle, ni de longue chaîne à défaire.
    fn deposer(self: &Arc<File>, sorte: Sorte, d: &[u8], objets: &[Objet], de: &Option<Nom>, pid: u64) -> Result<usize, Refus> {
        let _confier = (!objets.is_empty()).then(|| CONFIER.prendre());
        for l in objets.iter().filter_map(locale) {
            if self.en_route.load(Ordering::Acquire) > 0 || Arc::ptr_eq(&l.file, self) || !l.sans_rien_confie() {
                return Err(Refus::Erreur(-ETOOMANYREFS));
            }
        }
        let mut c = self.contenu.prendre();
        if c.sourde {
            return Err(Refus::Sourde);
        }
        if c.pleine() {
            return Err(Refus::Pleine);
        }
        if c.objets + objets.len() > OBJETS_EN_ROUTE_MAX {
            return Err(Refus::Erreur(-ETOOMANYREFS));
        }
        let k = if sorte == Sorte::Flot { d.len().min(FILE_MAX - c.octets) } else { d.len() };
        c.octets += k;
        c.objets += objets.len();
        match c.envois.back_mut() {
            Some(x) if sorte == Sorte::Flot && objets.is_empty() && x.objets.is_empty() && x.pid == pid && x.octets.len() < 1 << 16 => {
                x.octets.extend_from_slice(&d[..k]);
            }
            _ => c.envois.push_back(Envoi {
                octets: d[..k].to_vec(),
                lus: 0,
                objets: objets.iter().map(EnRoute::new).collect(),
                de: de.clone(),
                pid,
            }),
        }
        Ok(k)
    }
}

/// À qui une prise parle.
#[derive(Clone)]
struct Relie {
    file: Arc<File>,
    nom: Option<Nom>,
    pid: u64,
}

/// Les connexions qu'`accept` n'a pas encore prises.
struct Attente {
    prises: VecDeque<Tenue>,
    max: usize,
    /// Qui a appelé `listen`.
    pid: u64,
}

/// Où son nom est inscrit.
#[derive(Default)]
enum Inscrite {
    #[default]
    Non,
    Fichier(u64),
    Abstraite(Weak<Famille>),
}

#[derive(Default)]
struct Etat {
    nom: Option<Nom>,
    inscrite: Inscrite,
    relie: Option<Relie>,
    attente: Option<Attente>,
    /// `shutdown` : n'écrit plus.
    muette: bool,
    fermee: bool,
}

/// Une prise locale.
pub struct Locale {
    pub sorte: Sorte,
    file: Arc<File>,
    etat: Verrou<Etat>,
}

/// Ce que tient la prise du programme (ou la file d'attente d'`accept`) : lâchée, la prise locale est fermée, même si
/// quelqu'un la regarde encore.
pub struct Tenue(Arc<Locale>);

impl Deref for Tenue {
    type Target = Arc<Locale>;
    fn deref(&self) -> &Arc<Locale> {
        &self.0
    }
}

impl Drop for Tenue {
    fn drop(&mut self) {
        self.0.fermer();
    }
}

impl Locale {
    fn new(sorte: Sorte) -> Tenue {
        Tenue(Arc::new(Locale { sorte, file: File::new(), etat: Verrou::new(Etat::default()) }))
    }

    fn sans_rien_confie(&self) -> bool {
        self.file.contenu.prendre().objets == 0 && self.etat.prendre().attente.as_ref().is_none_or(|a| a.prises.is_empty())
    }

    pub fn ecoute(&self) -> bool {
        self.etat.prendre().attente.is_some()
    }

    /// Le processus au bout (`SO_PEERCRED`).
    pub fn correspondant(&self) -> Option<u64> {
        self.etat.prendre().relie.as_ref().map(|r| r.pid)
    }

    fn fermer(&self) {
        let (nom, inscrite, relie, attente) = {
            let mut t = self.etat.prendre();
            t.fermee = true;
            (t.nom.clone(), core::mem::take(&mut t.inscrite), t.relie.take(), t.attente.take())
        };
        match inscrite {
            Inscrite::Non => {}
            Inscrite::Fichier(n) => {
                NOMMEES.prendre().remove(&n);
            }
            Inscrite::Abstraite(f) => {
                if let (Some(f), Some(nom)) = (f.upgrade(), nom) {
                    f.abstraites.prendre().remove(&nom[..]);
                }
            }
        }
        // Ce qui n'a pas été lu est lâché hors du verrou : des objets confiés peuvent se fermer là.
        let (reste, envois) = {
            let mut c = self.file.contenu.prendre();
            (c.sourde, c.fin) = (true, true);
            let reste = c.octets > 0;
            (c.octets, c.objets) = (0, 0);
            (reste, core::mem::take(&mut c.envois))
        };
        if let Some(r) = relie.filter(|_| self.sorte != Sorte::Datagrammes) {
            let mut c = r.file.contenu.prendre();
            c.fin = true;
            c.coupee |= reste;
        }
        drop(envois);
        drop(attente);
        CHANGE.signaler();
    }

    /// Ce que `poll` peut en dire (voir `PriseLx::pret`).
    pub fn pret(&self) -> i16 {
        const LIRE: i16 = 0x41;
        const ECRIRE: i16 = 0x104;
        let (relie, muette) = {
            let t = self.etat.prendre();
            if let Some(a) = &t.attente {
                return if a.prises.is_empty() { 0 } else { LIRE };
            }
            (t.relie.clone(), t.muette)
        };
        let (attend, fin) = {
            let c = self.file.contenu.prendre();
            (!c.envois.is_empty(), c.fin || c.sourde)
        };
        let (place, parti) = relie.as_ref().map_or((true, false), |r| {
            let c = r.file.contenu.prendre();
            (!c.pleine(), c.sourde)
        });
        if self.sorte != Sorte::Datagrammes && relie.is_none() {
            return ECRIRE | 0x10;
        }
        let ferme = self.sorte != Sorte::Datagrammes && fin && (parti || muette);
        (if attend || fin { LIRE } else { 0 })
            | (if place || parti || muette { ECRIRE } else { 0 })
            | (if fin { 0x2000 } else { 0 })
            | (if ferme { 0x10 } else { 0 })
    }

    /// `FIONREAD`.
    pub fn a_lire(&self) -> usize {
        let c = self.file.contenu.prendre();
        if self.sorte == Sorte::Flot { c.octets } else { c.envois.front().map_or(0, |x| x.octets.len()) }
    }
}

// --- Noms ---------------------------------------------------------------------------------------------------------

/// Le numéro de la prise dont ce fichier est le nom, s'il en est un.
pub fn numero(volume: &Volume, chemin: &str, taille: u64) -> Option<u64> {
    if taille != MARQUE.len() as u64 + 16 {
        return None;
    }
    let d = volume.lire(chemin).ok()?;
    u64::from_str_radix(core::str::from_utf8(d.strip_prefix(MARQUE)?).ok()?, 16).ok()
}

/// Lit une `struct sockaddr_un` ; `None` : `AF_UNSPEC`. Un nom vide : la prise en prendra un abstrait (`bind`).
fn lire_nom(e: &Espace, a: u64, n: u64) -> Result<Option<Vec<u8>>, i64> {
    if !(2..=110).contains(&n) {
        return Err(-EINVAL);
    }
    let mut b = vec![0u8; n as usize];
    if !e.lire(a, &mut b) {
        return Err(-EFAULT);
    }
    match u64::from(u16::from_le_bytes([b[0], b[1]])) {
        0 => return Ok(None),
        AF_UNIX => {}
        _ => return Err(-EINVAL),
    }
    let mut nom = b.split_off(2);
    if nom.first().is_some_and(|&x| x != 0) {
        nom.truncate(nom.iter().position(|&x| x == 0).unwrap_or(nom.len()));
        nom.push(0);
    }
    Ok(Some(nom))
}

/// Le chemin (du système) que dit un nom.
fn chemin_du_nom(p: &Processus, nom: &[u8]) -> Result<String, i64> {
    let c = core::str::from_utf8(&nom[..nom.len() - 1]).map_err(|_| -EINVAL)?;
    Ok(chemin(p.linux.as_ref().unwrap(), c))
}

/// La prise qui porte le nom lu en `a` (`None` : `AF_UNSPEC`).
pub fn trouver(p: &Processus, e: &Espace, a: u64, n: u64) -> Result<Option<Arc<Locale>>, i64> {
    let Some(nom) = lire_nom(e, a, n)? else { return Ok(None) };
    let x = match nom.first() {
        None => return Err(-EINVAL),
        Some(0) => p.linux.as_ref().unwrap().famille.abstraites.prendre().get(&nom[..]).and_then(Weak::upgrade),
        _ => {
            let c = suivre(p, chemin_du_nom(p, &nom)?)?;
            ici(nature(p, &c))?;
            ici(exiger(p, DROIT_ECRIRE))?;
            let (volume, c) = ici(resoudre_pour(p, &c))?;
            let taille = volume.decrire(&c).map_err(|x| super::errno(erreur_fat(x)))?.taille;
            numero(&volume, &c, u64::from(taille)).and_then(|n| NOMMEES.prendre().get(&n).and_then(Weak::upgrade))
        }
    };
    x.map(Some).ok_or(-ECONNREFUSED)
}

fn lier(p: &Processus, l: &Arc<Locale>, e: &Espace, a: u64, n: u64) -> Result<i64, i64> {
    static SUIVANTE: AtomicU32 = AtomicU32::new(1);
    let mut nom = lire_nom(e, a, n)?.ok_or(-EINVAL)?;
    if l.etat.prendre().nom.is_some() {
        return Err(-EINVAL);
    }
    let inscrite = if nom.first().is_none_or(|&x| x == 0) {
        let famille = &p.linux.as_ref().unwrap().famille;
        let mut t = famille.abstraites.prendre();
        if nom.is_empty() {
            // Linux choisit un nom abstrait libre de cinq chiffres.
            while nom.is_empty() || t.contains_key(&nom) {
                nom = format!("\0{:05x}", SUIVANTE.fetch_add(1, Ordering::Relaxed) & 0xF_FFFF).into_bytes();
            }
        } else if t.contains_key(&nom) {
            return Err(-EADDRINUSE);
        }
        t.insert(nom.clone(), Arc::downgrade(l));
        Inscrite::Abstraite(Arc::downgrade(famille))
    } else {
        let c = chemin_du_nom(p, &nom)?;
        // Comme sous Linux, un fichier déjà là (même le nom d'une prise fermée) prend la place : à effacer d'abord.
        if nature(p, &c).is_ok() {
            return Err(-EADDRINUSE);
        }
        modifiable(&c)?;
        ici(exiger(p, DROIT_ECRIRE))?;
        let (volume, c) = ici(resoudre_pour(p, &c))?;
        let numero = {
            let mut t = NOMMEES.prendre();
            let numero = core::iter::repeat_with(crate::cpu::aleatoire).find(|n| !t.contains_key(n)).unwrap();
            t.insert(numero, Arc::downgrade(l));
            numero
        };
        if let Err(x) = volume.ecrire(&c, &[MARQUE, format!("{numero:016x}").as_bytes()].concat()) {
            NOMMEES.prendre().remove(&numero);
            return Err(super::errno(erreur_fat(x)));
        }
        Inscrite::Fichier(numero)
    };
    let mut t = l.etat.prendre();
    (t.nom, t.inscrite) = (Some(nom.into()), inscrite);
    Ok(0)
}

/// Une `struct sockaddr_un`.
fn octets_nom(nom: Option<&Nom>) -> Vec<u8> {
    [&(AF_UNIX as u16).to_le_bytes()[..], nom.map_or(&[], |n| &n[..])].concat()
}

// --- Appels -------------------------------------------------------------------------------------------------------

pub fn ouvrir(p: &Processus, genre: u64, protocole: u64) -> Result<i64, i64> {
    let sorte = Sorte::de(genre)?;
    if protocole > 1 {
        return Err(-EPROTONOSUPPORT);
    }
    donner(p, PriseLx::locale(Locale::new(sorte), genre & O_NONBLOCK != 0), genre)
}

/// `socketpair`.
pub fn paire(p: &Processus, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    let sorte = Sorte::de(a[1])?;
    if a[2] > 1 {
        return Err(-EPROTONOSUPPORT);
    }
    let (x, y) = (Locale::new(sorte), Locale::new(sorte));
    for (x, y) in [(&x, &y), (&y, &x)] {
        x.etat.prendre().relie = Some(Relie { file: y.file.clone(), nom: None, pid: p.pid });
    }
    let bout = |x| PriseLx::locale(x, a[1] & O_NONBLOCK != 0);
    let x = donner(p, bout(x), a[1])?;
    let oublier = |fd: i64| {
        let o = p.objets.prendre()[fd as usize].take();
        drop(o);
    };
    let y = donner(p, bout(y), a[1]).inspect_err(|_| oublier(x))?;
    let mut b = [0u8; 8];
    b[..4].copy_from_slice(&(x as u32).to_le_bytes());
    b[4..].copy_from_slice(&(y as u32).to_le_bytes());
    ecrire(e, a[3], &b).map(|_| 0)
}

/// Les appels de Linux qui ne sont pas les mêmes que pour une prise du réseau : 42, 43, 48 à 52 et 288.
pub fn appel(n: u64, a: [u64; 6], p: &Processus, e: &Espace, x: &PriseLx, l: &Arc<Locale>) -> Result<i64, i64> {
    match n {
        42 => connecter(p, x, l, trouver(p, e, a[1], a[2])?),
        43 | 288 => accepter(p, e, x, l, a, if n == 43 { 0 } else { a[3] }),
        48 => fermer_sens(l, a[1]),
        49 => lier(p, l, e, a[1], a[2]),
        50 => {
            let mut t = l.etat.prendre();
            if l.sorte == Sorte::Datagrammes {
                return Err(-EOPNOTSUPP);
            }
            if t.nom.is_none() || t.relie.is_some() {
                return Err(-EINVAL);
            }
            let max = (a[1] as u32 as usize).min(128);
            match &mut t.attente {
                Some(y) => y.max = max,
                y => *y = Some(Attente { prises: VecDeque::new(), max, pid: p.pid }),
            }
            drop(t);
            x.toucher();
            CHANGE.signaler();
            Ok(0)
        }
        51 => {
            let nom = l.etat.prendre().nom.clone();
            rendre_adresse(e, a[1], a[2], &octets_nom(nom.as_ref())).map(|_| 0)
        }
        _ => {
            let r = l.etat.prendre().relie.clone().ok_or(-ENOTCONN)?;
            rendre_adresse(e, a[1], a[2], &octets_nom(r.nom.as_ref())).map(|_| 0)
        }
    }
}

/// `l` peut-elle parler à `c` ? Une prise à datagrammes reliée n'écoute que celle à qui elle est reliée.
fn joignable(l: &Locale, c: &Locale) -> Result<(), i64> {
    if l.sorte != c.sorte {
        return Err(-EPROTOTYPE);
    }
    let a_une_autre = c.sorte == Sorte::Datagrammes && c.etat.prendre().relie.as_ref().is_some_and(|r| !Arc::ptr_eq(&r.file, &l.file));
    if a_une_autre { Err(-EPERM) } else { Ok(()) }
}

fn connecter(p: &Processus, x: &PriseLx, l: &Arc<Locale>, cible: Option<Arc<Locale>>) -> Result<i64, i64> {
    // Ce qui a été dit d'une prise encore neuve ne vaut plus.
    x.toucher();
    if l.sorte == Sorte::Datagrammes {
        let relie = match cible {
            None => None,
            Some(c) => {
                joignable(l, &c)?;
                let nom = c.etat.prendre().nom.clone();
                Some(Relie { file: c.file.clone(), nom, pid: 0 })
            }
        };
        l.etat.prendre().relie = relie;
        return Ok(0);
    }
    let c = cible.ok_or(-EINVAL)?;
    joignable(l, &c)?;
    let nom = {
        let t = l.etat.prendre();
        if t.relie.is_some() {
            return Err(-EISCONN);
        }
        if t.attente.is_some() {
            return Err(-EINVAL);
        }
        t.nom.clone()
    };
    let bout = Locale::new(l.sorte);
    let file = bout.file.clone();
    let mut bout = Some(bout);
    loop {
        let fait = {
            let mut t = c.etat.prendre();
            let nom_c = t.nom.clone();
            let Some(y) = &mut t.attente else { return Err(-ECONNREFUSED) };
            if y.prises.len() > y.max {
                None
            } else {
                let bout = bout.take().unwrap();
                {
                    let mut b = bout.etat.prendre();
                    b.nom = nom_c.clone();
                    b.relie = Some(Relie { file: l.file.clone(), nom: nom.clone(), pid: p.pid });
                }
                y.prises.push_back(bout);
                Some(Relie { file: file.clone(), nom: nom_c, pid: y.pid })
            }
        };
        if let Some(r) = fait {
            let fermee = {
                let mut t = l.etat.prendre();
                t.relie = Some(r.clone());
                t.fermee
            };
            if fermee {
                // Un autre fil l'a fermée entre-temps : l'autre bout doit le savoir.
                l.fermer();
            }
            x.toucher();
            CHANGE.signaler();
            return Ok(0);
        }
        let place = || c.etat.prendre().attente.as_ref().is_none_or(|y| y.prises.len() <= y.max);
        if x.sans_attendre(0) || !ici(attendre_sur(p, &CHANGE, x.delai(1), place))? {
            return Err(-EAGAIN);
        }
    }
}

fn accepter(p: &Processus, e: &Espace, x: &PriseLx, l: &Arc<Locale>, a: [u64; 6], drapeaux: u64) -> Result<i64, i64> {
    let bout = loop {
        let pris = match &mut l.etat.prendre().attente {
            Some(y) => y.prises.pop_front(),
            None => return Err(if l.sorte == Sorte::Datagrammes { -EOPNOTSUPP } else { -EINVAL }),
        };
        x.butees.lecture();
        if let Some(bout) = pris {
            break bout;
        }
        // Arrivée entre-temps : la butée d'avant ne compterait pas.
        let une = || l.etat.prendre().attente.as_ref().is_none_or(|y| !y.prises.is_empty());
        if !une() && (x.sans_attendre(0) || !ici(attendre_sur(p, &CHANGE, x.delai(0), une))?) {
            return Err(-EAGAIN);
        }
    };
    CHANGE.signaler();
    let nom = bout.etat.prendre().relie.as_ref().and_then(|r| r.nom.clone());
    rendre_adresse(e, a[1], a[2], &octets_nom(nom.as_ref()))?;
    donner(p, PriseLx::locale(bout, drapeaux & O_NONBLOCK != 0), drapeaux)
}

/// `shutdown` : 0 ne lit plus, 1 n'écrit plus, 2 les deux.
fn fermer_sens(l: &Arc<Locale>, sens: u64) -> Result<i64, i64> {
    if sens > 2 {
        return Err(-EINVAL);
    }
    let relie = {
        let mut t = l.etat.prendre();
        if t.relie.is_none() {
            return Err(-ENOTCONN);
        }
        t.muette |= sens != 0;
        t.relie.clone().filter(|_| l.sorte != Sorte::Datagrammes)
    };
    if sens != 1 {
        l.file.contenu.prendre().sourde = true;
    }
    if let Some(r) = relie.filter(|_| sens != 0) {
        r.file.contenu.prendre().fin = true;
    }
    CHANGE.signaler();
    Ok(0)
}

/// Envoie `d` (tout, sauf si l'on n'attend pas) et confie `objets`, avec les premiers octets.
pub fn envoyer(p: &Processus, x: &PriseLx, l: &Arc<Locale>, d: &[u8], cible: Option<Arc<Locale>>, objets: &[Objet], sans_attendre: bool) -> Result<i64, i64> {
    let (relie, muette, nom) = {
        let t = l.etat.prendre();
        (t.relie.as_ref().map(|r| r.file.clone()), t.muette, t.nom.clone())
    };
    let file = match cible {
        Some(_) if l.sorte == Sorte::Flot => return Err(if relie.is_some() { -EISCONN } else { -EOPNOTSUPP }),
        Some(c) if l.sorte == Sorte::Datagrammes => {
            joignable(l, &c)?;
            c.file.clone()
        }
        _ => relie.ok_or(-ENOTCONN)?,
    };
    if muette {
        return Err(-EPIPE);
    }
    if l.sorte == Sorte::Flot && d.is_empty() {
        return Ok(0);
    }
    if l.sorte != Sorte::Flot && d.len() > FILE_MAX {
        return Err(-EMSGSIZE);
    }
    let mut fait = 0;
    loop {
        let err = match file.deposer(l.sorte, &d[fait..], if fait == 0 { objets } else { &[] }, &nom, p.pid) {
            Ok(k) => {
                fait += k;
                CHANGE.signaler();
                if fait == d.len() {
                    return Ok(fait as i64);
                }
                continue;
            }
            Err(Refus::Erreur(x)) => x,
            Err(Refus::Sourde) => if l.sorte == Sorte::Datagrammes { -ECONNREFUSED } else { -EPIPE },
            Err(Refus::Pleine) => {
                let place = || {
                    let c = file.contenu.prendre();
                    c.sourde || !c.pleine()
                };
                match if sans_attendre { Ok(false) } else { ici(attendre_sur(p, &CHANGE, x.delai(1), place)) } {
                    Ok(true) => continue,
                    Ok(false) => -EAGAIN,
                    Err(x) => x,
                }
            }
        };
        // Ce qui est déjà parti est dit ; l'erreur le sera à l'appel suivant.
        return if fait > 0 { Ok(fait as i64) } else { Err(err) };
    }
}

/// Reçoit au plus `n` octets (un flot), ou un message, avec les objets confiés.
pub fn recevoir(p: &Processus, x: &PriseLx, l: &Arc<Locale>, n: usize, drapeaux: u64, sans_attendre: bool) -> Result<Recu, i64> {
    let garder = drapeaux & MSG_PEEK != 0;
    if l.sorte != Sorte::Datagrammes && l.etat.prendre().relie.is_none() {
        return Err(if l.sorte == Sorte::Flot { -EINVAL } else { -ENOTCONN });
    }
    let mut r = Recu { octets: Vec::new(), longueur: 0, de: Vec::new(), objets: Vec::new(), pid: 0 };
    let mut recu = false;
    loop {
        // Ce qui a été lu est lâché hors du verrou.
        let mut lus: Vec<Envoi> = Vec::new();
        let mut confies: Vec<EnRoute> = Vec::new();
        let (fini, coupee) = {
            let mut c = l.file.contenu.prendre();
            let mut i = 0;
            let mut assez = false;
            while !assez && (r.octets.len() < n || l.sorte != Sorte::Flot) {
                let k = if garder { i } else { 0 };
                let Some(m) = c.envois.get_mut(k) else { break };
                // Des objets confiés commencent une autre lecture.
                if recu && !m.objets.is_empty() {
                    assez = true;
                    break;
                }
                if !recu {
                    r.de = m.de.as_ref().map_or(Vec::new(), |n| octets_nom(Some(n)));
                    r.pid = m.pid;
                }
                recu = true;
                let pris = (m.octets.len() - m.lus).min(n - r.octets.len());
                r.octets.extend_from_slice(&m.octets[m.lus..m.lus + pris]);
                assez = l.sorte != Sorte::Flot || !m.objets.is_empty();
                r.longueur = if l.sorte == Sorte::Flot { r.octets.len() } else { m.octets.len() };
                if garder {
                    r.objets.extend(m.objets.iter().map(|o| o.0.clone()));
                    i += 1;
                    continue;
                }
                confies.append(&mut m.objets);
                m.lus += pris;
                let fini = l.sorte != Sorte::Flot || m.lus == m.octets.len();
                let rendus = if l.sorte == Sorte::Flot { pris } else { m.octets.len() };
                c.octets -= rendus;
                c.objets -= confies.len();
                if fini {
                    lus.extend(c.envois.pop_front());
                }
            }
            let fin = c.sourde || c.fin;
            let complet = assez || garder || drapeaux & MSG_WAITALL == 0 || r.octets.len() == n;
            let fini = (recu && complet) || (l.sorte == Sorte::Flot && n == 0) || (fin && !(c.coupee && !recu));
            (fini, !recu && core::mem::take(&mut c.coupee))
        };
        r.objets.extend(confies.iter().map(|o| o.0.clone()));
        if !lus.is_empty() {
            CHANGE.signaler();
        }
        drop((lus, confies));
        if fini {
            return Ok(r);
        }
        if coupee {
            return Err(-ECONNRESET);
        }
        x.butees.lecture();
        let quelque = || {
            let c = l.file.contenu.prendre();
            !c.envois.is_empty() || c.sourde || c.fin
        };
        let venu = quelque() || (!sans_attendre && ici(attendre_sur(p, &CHANGE, x.delai(0), quelque)).or_else(|x| if recu { Ok(false) } else { Err(x) })?);
        if !venu {
            return if recu { Ok(r) } else { Err(-EAGAIN) };
        }
    }
}
