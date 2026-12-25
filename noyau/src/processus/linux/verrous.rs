//! Les verrous de fichiers des programmes Linux : `flock` (tenus par le fichier ouvert, copies par `dup` et `fork`
//! comprises) et ceux de `fcntl` (tenus par le processus, sur une partie du fichier). Comme sous Linux, les deux
//! sortes s'ignorent, et ils n'empêchent rien à qui ne les demande pas.

use alloc::vec::Vec;

use super::{EAGAIN, EFAULT, EINVAL, Espace, Fichier, Objet, Processus, Signal, Verrou, Vers, attendre_sur, ecrire, ici};

/// Verrous d'un même tenant, au plus (`ENOLCK` ensuite) : la mémoire du noyau n'est pas à lui.
const TENUS_MAX: usize = 1024;
const ENOLCK: i64 = 37;

/// Ce fichier : son volume (l'adresse de celui-ci) et une empreinte de son chemin.
type Lieu = (u64, u64);

#[derive(Clone, Copy, PartialEq)]
enum Tenant {
    /// Un fichier ouvert (`flock`) : son adresse.
    Ouverture(u64),
    /// Un processus (`fcntl`).
    Processus(u64),
}

#[derive(Clone)]
struct Tenu {
    lieu: Lieu,
    tenant: Tenant,
    debut: u64,
    /// Exclue ; `u64::MAX` : jusqu'au bout.
    fin: u64,
    seul: bool,
}

static TENUS: Verrou<Vec<Tenu>> = Verrou::new(Vec::new());
/// Sonne quand un verrou est lâché.
static LACHE: Signal = Signal::new();

fn lieu(f: &Fichier) -> Option<Lieu> {
    match &f.vers {
        Vers::Volume(v) => Some((alloc::sync::Arc::as_ptr(v) as *const u8 as u64, super::lieu(0, &f.chemin).1)),
        _ => None,
    }
}

/// Le verrou de quelqu'un d'autre qui empêche `x`.
fn genant<'a>(t: &'a [Tenu], x: &Tenu) -> Option<&'a Tenu> {
    let meme_sorte = |a: Tenant, b: Tenant| matches!((a, b), (Tenant::Ouverture(_), Tenant::Ouverture(_)) | (Tenant::Processus(_), Tenant::Processus(_)));
    t.iter().find(|y| {
        y.lieu == x.lieu && y.tenant != x.tenant && meme_sorte(y.tenant, x.tenant) && y.debut < x.fin && x.debut < y.fin && (x.seul || y.seul)
    })
}

/// Enlève à ce tenant la partie `debut..fin` de ses verrous sur ce fichier.
fn enlever(t: &mut Vec<Tenu>, lieu: Lieu, tenant: Tenant, debut: u64, fin: u64) -> bool {
    let mut restes = Vec::new();
    let avant = t.len();
    t.retain(|y| {
        if y.lieu != lieu || y.tenant != tenant || y.fin <= debut || fin <= y.debut {
            return true;
        }
        if y.debut < debut {
            restes.push(Tenu { fin: debut, ..y.clone() });
        }
        if y.fin > fin {
            restes.push(Tenu { debut: fin, ..y.clone() });
        }
        false
    });
    let change = t.len() != avant;
    t.append(&mut restes);
    change
}

/// Prend `x` (à la place de ce que ce tenant avait là), en attendant s'il le faut.
fn prendre(p: &Processus, x: &Tenu, attendre: bool) -> Result<i64, i64> {
    if TENUS.prendre().iter().filter(|y| y.tenant == x.tenant).count() >= TENUS_MAX {
        return Err(-ENOLCK);
    }
    let essayer = || {
        let mut t = TENUS.prendre();
        if genant(&t, x).is_some() {
            return false;
        }
        enlever(&mut t, x.lieu, x.tenant, x.debut, x.fin);
        t.push(x.clone());
        true
    };
    if !essayer() {
        if !attendre {
            return Err(-EAGAIN);
        }
        ici(attendre_sur(p, &LACHE, u64::MAX, essayer))?;
    }
    // Un verrou partagé pris à la place d'un exclusif laisse passer d'autres lecteurs.
    if !x.seul {
        LACHE.signaler();
    }
    Ok(0)
}

fn lacher(lieu: Lieu, tenant: Tenant, debut: u64, fin: u64) {
    if enlever(&mut TENUS.prendre(), lieu, tenant, debut, fin) {
        LACHE.signaler();
    }
}

/// `flock(fd, operation)`.
pub fn flock(p: &Processus, o: &Objet, operation: u64) -> Result<i64, i64> {
    let Objet::Fichier(f) = o else { return Ok(0) };
    let (lieu, tenant) = {
        let f = f.prendre();
        let Some(l) = lieu(&f) else { return Ok(0) };
        (l, Tenant::Ouverture(&raw const *f as u64))
    };
    match operation & !4 {
        8 => {
            lacher(lieu, tenant, 0, u64::MAX);
            Ok(0)
        }
        s @ (1 | 2) => prendre(p, &Tenu { lieu, tenant, debut: 0, fin: u64::MAX, seul: s == 2 }, operation & 4 == 0),
        _ => Err(-EINVAL),
    }
}

/// `fcntl` : `F_GETLK` (5), `F_SETLK` (6), `F_SETLKW` (7), avec une `struct flock`.
pub fn fcntl(p: &Processus, e: &Espace, o: &Objet, op: u64, a: u64) -> Result<i64, i64> {
    let mut b = [0u8; 32];
    if !e.lire(a, &mut b) {
        return Err(-EFAULT);
    }
    let court = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]);
    let long = |i: usize| super::u64_(&b, i) as i64;
    let (genre, depuis) = (court(0), court(2));
    let Objet::Fichier(f) = o else { return Err(-EINVAL) };
    let (lieu, base) = {
        let f = f.prendre();
        let base = match depuis {
            0 => 0,
            1 => f.position as i64,
            2 => f.donnees.len() as i64,
            _ => return Err(-EINVAL),
        };
        (lieu(&f), base)
    };
    // Une longueur négative va en arrière ; nulle, jusqu'au bout.
    let x = base.checked_add(long(8)).ok_or(-EINVAL)?;
    let y = x.checked_add(long(16)).ok_or(-EINVAL)?;
    let (debut, fin) = if long(16) < 0 { (y, x as u64) } else { (x, if y == x { u64::MAX } else { y as u64 }) };
    if debut < 0 || !(0..=2).contains(&genre) {
        return Err(-EINVAL);
    }
    let Some(lieu) = lieu else { return Ok(0) };
    let x = Tenu { lieu, tenant: Tenant::Processus(p.pid), debut: debut as u64, fin, seul: genre == 1 };
    if op == 5 {
        let gene = genant(&TENUS.prendre(), &x).cloned();
        match gene {
            Some(y) => {
                b[..2].copy_from_slice(&i16::from(y.seul).to_le_bytes());
                b[2..4].copy_from_slice(&0i16.to_le_bytes());
                b[8..16].copy_from_slice(&y.debut.to_le_bytes());
                b[16..24].copy_from_slice(&(if y.fin == u64::MAX { 0 } else { y.fin - y.debut }).to_le_bytes());
                let Tenant::Processus(pid) = y.tenant else { return Err(-EINVAL) };
                b[24..28].copy_from_slice(&(pid as u32).to_le_bytes());
            }
            None => b[..2].copy_from_slice(&2i16.to_le_bytes()),
        }
        return ecrire(e, a, &b).map(|_| 0);
    }
    if genre == 2 {
        lacher(lieu, x.tenant, x.debut, x.fin);
        return Ok(0);
    }
    prendre(p, &x, op == 7)
}

/// Un processus ferme un fichier : ses verrous de `fcntl` dessus tombent.
pub fn ferme(p: &Processus, o: &Objet) {
    if TENUS.prendre().is_empty() {
        return;
    }
    if let Objet::Fichier(f) = o
        && let Some(l) = lieu(&f.prendre())
    {
        lacher(l, Tenant::Processus(p.pid), 0, u64::MAX);
    }
}

/// Un processus finit.
pub fn fin(pid: u64) {
    oublier(Tenant::Processus(pid));
}

/// Un fichier ouvert n'est plus tenu par personne.
pub fn fin_ouverture(f: &Fichier) {
    oublier(Tenant::Ouverture(&raw const *f as u64));
}

fn oublier(tenant: Tenant) {
    let mut t = TENUS.prendre();
    let avant = t.len();
    t.retain(|x| x.tenant != tenant);
    let change = t.len() != avant;
    drop(t);
    if change {
        LACHE.signaler();
    }
}
