//! Les programmes Linux, lancés tels quels (sans machine virtuelle) : un ELF x86-64 de Linux, statique (lié à
//! musl, par exemple), reçoit la pile de départ de Linux (arguments, environnement, vecteur auxiliaire) et ses
//! appels système (numéros de Linux) sont faits ici avec ce qu'a le noyau : ses descripteurs sont les objets du
//! processus (0 entrée, 1 et 2 la sortie du journal), `mmap` et `brk` des zones de son espace, `clone` un fil,
//! `futex` l'attente sur une adresse, les fichiers ceux des volumes (`/SYSTEME/…`, `NOM:/…`), avec les droits
//! du processus.
//!
//! Un programme est de Linux s'il a autre chose que des segments `PT_LOAD` (`PT_PHDR`, `PT_TLS`,
//! `PT_GNU_STACK`…) ou s'il est relogeable (`ET_DYN`, « static-pie ») : ceux du système n'ont que `PT_LOAD`.
//! Un programme lié dynamiquement (`PT_INTERP`) est chargé avec son interprète (`ld-musl`…), placé à
//! [`BASE_INTERPRETE`], qui reçoit la main et charge le reste comme sous Linux (`AT_BASE`, `AT_ENTRY`).
//!
//! La racine des chemins de Linux : `/SYSTEME`, `/RELEVE` et `NOM:/…` restent ceux du système ; tout autre
//! chemin absolu (`/lib/…`, `/etc/…`) est pris dans `/SYSTEME/LINUX` (fichiers d'Alpine qu'y met `make`).
//! Les liens symboliques n'existent pas en FAT32 : un lien est un petit fichier qui commence par [`LIEN`] et
//! contient sa cible (`tools/racine-linux.py` en fait pour les commandes de busybox) ; `open`, `stat`,
//! `execve`… le suivent, `lstat` et `readlink` le montrent.
//!
//! Processus : `fork` copie l'espace (pages recopiées, objets partagés comme sous Linux), `execve` charge un
//! autre programme dans le même processus (nouvel espace, fil neuf ; objets `O_CLOEXEC` fermés), `wait4`
//! attend un enfant ; `pipe` donne un tube (octets, fin de lecture quand plus personne n'écrit).
//! Signaux : `rt_sigaction`, masque par fil, `kill` (un processus, son groupe), donnés au retour vers le
//! programme (cadre de Linux sur sa pile, `rt_sigreturn` par le `sa_restorer` de musl) ; une attente du noyau
//! s'interrompt (`EINTR`) quand un signal à donner arrive. Groupes de processus (`setpgid`, hérités par
//! `fork`). Un canal reçu du système (entrée, sortie, erreurs) est un flot d'octets. Un terminal (voir
//! `terminal.rs`) est réglé par `ioctl` ; `/dev/tty` est celui de la session. Contrôle des tâches : SIGTSTP,
//! SIGTTIN et SIGSTOP arrêtent le processus (chaque fil attend avant de revenir au programme), SIGCONT le
//! reprend, `wait4` le dit (`WUNTRACED`, `WCONTINUED`) ; un appel interrompu est refait (`SA_RESTART`, ou pas
//! de gestionnaire).
//!
//! Réseau : les prises (`socket`…) sont dans `linux/prises.rs`, celles de la machine (`AF_UNIX`) dans
//! `linux/locales.rs`, les réveils (`alarm`) dans `linux/alarmes.rs`,
//! les verrous de fichiers (`flock`, `fcntl`) dans `linux/verrous.rs`, `epoll` et `eventfd` dans `linux/epoll.rs`.
//!
//! `/proc` et `/dev` sont faits par `proc.rs`, `/tmp` est en mémoire (`tmp.rs`), `/maison` est le dossier personnel
//! de l'habitant (`maison.rs`). L'historique de la coquille
//! (`/dev/histoire`) est gardé par son terminal, que le programme qui l'affiche range où il veut.

mod alarmes;
pub mod epoll;
pub mod locales;
pub mod prises;
pub mod verrous;

use alloc::collections::{BTreeSet, VecDeque};
use alloc::format;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

use appels::{DROIT_ECRIRE, DROIT_LIRE, FIN_UTILISATEUR, AJOUT, ECRITURE, LECTURE};

use super::{
    ARRETES, Exclusif, Fichier, Objet, Processus, Verrou, Vers, attendre_sur, ecrire_objet, erreur_fat, exiger, lire_objet, ouvrir_fichier,
    resoudre, resoudre_pour, FIN_DU_FIL, seau, u16_, u32_, u64_,
};
use super::proc::{self, Vu};
use super::terminal::{self, Terminal};
use super::tmp::Famille;
use crate::taches::Signal;
use crate::espace::Espace;
use crate::interruptions::Cadre;
use crate::memoire::{self, PAGE};
use crate::{coeurs, cpu, horloge, taches};

/// Ce que le noyau garde d'un processus Linux.
pub struct Linux {
    /// Le tas (`brk`) : son début et sa fin.
    tas: Verrou<(u64, u64)>,
    /// Le dossier courant (chemins relatifs).
    pub(super) dossier: Verrou<String>,
    /// Les appels inconnus déjà notés au journal.
    inconnus: Verrou<BTreeSet<u64>>,
    /// Les objets fermés par `execve` (`O_CLOEXEC`, `FD_CLOEXEC`).
    fermer_exec: Verrou<BTreeSet<usize>>,
    /// Ce que fait chaque signal (`rt_sigaction`), du signal 1 au signal 64.
    actions: Verrou<[Action; 64]>,
    /// Les signaux reçus pas encore donnés (bit `s - 1`).
    en_attente: AtomicU64,
    /// Son groupe de processus (0 : le sien, de son numéro).
    groupe: AtomicU64,
    /// Arrêté par ce signal de Linux (statut de `wait4`), 0 sinon.
    fin_signal: AtomicU32,
    /// Sa session (0 : la sienne, de son numéro) et le terminal de celle-ci.
    session: AtomicU64,
    terminal: Verrou<Option<Weak<Terminal>>>,
    /// Le signal qui l'a arrêté (contrôle des tâches), 0 s'il tourne ; `reprise` sonne à SIGCONT.
    arrete: AtomicU32,
    reprise: Signal,
    /// Arrêt ou reprise que `wait4` n'a pas encore dit au parent (un statut de Linux), 0 : rien.
    a_dire: AtomicU32,
    /// Ce qu'il partage avec les programmes nés du même lancement.
    pub(super) famille: Arc<Famille>,
    /// Ce qui a été lancé (`/proc/N/comm`, `cmdline`, `exe`).
    pub(super) ligne: Verrou<Ligne>,
}

/// Le programme en cours : son nom, son fichier (chemin de Linux), ses arguments.
#[derive(Clone, Default)]
pub struct Ligne {
    pub nom: String,
    pub exe: String,
    pub arguments: Vec<String>,
}

/// Ce que fait un signal : `struct k_sigaction` de Linux.
#[derive(Clone, Copy, Default)]
struct Action {
    gestionnaire: u64,
    drapeaux: u64,
    restaurateur: u64,
    masque: u64,
}

impl Linux {
    fn new(tas: u64) -> Linux {
        Linux {
            tas: Verrou::new((tas, tas)),
            dossier: Verrou::new(String::from("/SYSTEME")),
            inconnus: Verrou::new(BTreeSet::new()),
            fermer_exec: Verrou::new(BTreeSet::new()),
            actions: Verrou::new([Action::default(); 64]),
            en_attente: AtomicU64::new(0),
            groupe: AtomicU64::new(0),
            fin_signal: AtomicU32::new(0),
            session: AtomicU64::new(0),
            terminal: Verrou::new(None),
            arrete: AtomicU32::new(0),
            reprise: Signal::new(),
            a_dire: AtomicU32::new(0),
            famille: Arc::new(Famille::new()),
            ligne: Verrou::new(Ligne::default()),
        }
    }

    /// Arrêté par le contrôle des tâches ?
    pub fn suspendu(&self) -> bool {
        self.arrete.load(Ordering::Acquire) != 0
    }

    /// L'état d'un enfant (`fork`) : le même (gestionnaires, masque), sans signal en attente, dans ce groupe.
    fn dupliquer(&self, groupe: u64, session: u64) -> Linux {
        Linux {
            tas: Verrou::new(*self.tas.prendre()),
            dossier: Verrou::new(self.dossier.prendre().clone()),
            inconnus: Verrou::new(self.inconnus.prendre().clone()),
            fermer_exec: Verrou::new(self.fermer_exec.prendre().clone()),
            actions: Verrou::new(*self.actions.prendre()),
            en_attente: AtomicU64::new(0),
            groupe: AtomicU64::new(groupe),
            fin_signal: AtomicU32::new(0),
            session: AtomicU64::new(session),
            terminal: Verrou::new(self.terminal.prendre().clone()),
            arrete: AtomicU32::new(0),
            reprise: Signal::new(),
            a_dire: AtomicU32::new(0),
            famille: self.famille.clone(),
            ligne: Verrou::new(self.ligne.prendre().clone()),
        }
    }

    /// Le processus finit à cause du signal de Linux `s` (pour le statut de `wait4`), si rien d'autre avant.
    pub fn fin_par(&self, s: u32) {
        let _ = self.fin_signal.compare_exchange(0, s, Ordering::AcqRel, Ordering::Relaxed);
    }

    /// Cet objet sera-t-il fermé par `execve` ?
    fn marquer(&self, fd: i64, fermer: bool) {
        let mut f = self.fermer_exec.prendre();
        if fermer {
            f.insert(fd as usize);
        } else {
            f.remove(&(fd as usize));
        }
    }
}

/// Les fichiers spéciaux de `/dev`.
#[derive(Clone, Copy, PartialEq)]
pub enum Special {
    Nul,
    Zero,
    Hasard,
    /// Toujours plein (`/dev/full`).
    Plein,
}

impl Special {
    pub fn nom(self) -> &'static str {
        match self {
            Special::Nul => "null",
            Special::Zero => "zero",
            Special::Hasard => "urandom",
            Special::Plein => "full",
        }
    }
}

/// `/dev/tty` : le terminal de la session.
fn est_tty(c: &str) -> bool {
    c.strip_prefix(RACINE) == Some("/dev/tty")
}

/// Le fichier spécial de ce chemin (du système), s'il en est un.
fn special(c: &str) -> Option<Special> {
    match c.strip_prefix(RACINE)? {
        "/dev/null" => Some(Special::Nul),
        "/dev/zero" => Some(Special::Zero),
        "/dev/urandom" | "/dev/random" => Some(Special::Hasard),
        "/dev/full" => Some(Special::Plein),
        _ => None,
    }
}

/// L'objet déjà ouvert que nomme un chemin (`/dev/stdin`, `/dev/fd/N`, `/proc/self/fd/N`).
fn objet_nomme(p: &Processus, c: &str) -> Option<u64> {
    let c = c.strip_prefix(RACINE)?;
    match c {
        "/dev/stdin" => return Some(0),
        "/dev/stdout" => return Some(1),
        "/dev/stderr" => return Some(2),
        _ => {}
    }
    let moi = format!("/proc/{}/fd/", p.pid);
    c.strip_prefix("/dev/fd/").or_else(|| c.strip_prefix("/proc/self/fd/")).or_else(|| c.strip_prefix(&*moi))?.parse().ok()
}

/// Le fichier de l'historique de la coquille.
fn est_histoire(c: &str) -> bool {
    c.strip_prefix(RACINE) == Some("/dev/histoire")
}

/// Ce qui suit `/tmp` dans ce chemin (du système), s'il y mène.
pub fn sous_tmp(c: &str) -> Option<&str> {
    c.strip_prefix(RACINE)?.strip_prefix("/tmp").filter(|r| r.is_empty() || r.starts_with('/'))
}

/// De même après `/maison` (le dossier personnel).
pub fn sous_maison(c: &str) -> Option<&str> {
    c.strip_prefix(RACINE)?.strip_prefix(MAISON).filter(|r| r.is_empty() || r.starts_with('/'))
}

/// Un chemin du système en chemin de Linux (dans sa racine).
pub fn chemin_linux(c: &str) -> String {
    match c.strip_prefix(RACINE) {
        Some("") => String::from("/"),
        Some(r) if r.starts_with('/') => String::from(r),
        _ => String::from(c),
    }
}

/// Un tube : des octets en file, et combien de bouts de lecture et d'écriture sont encore ouverts.
pub struct Tube {
    octets: Verrou<VecDeque<u8>>,
    lecteurs: AtomicU32,
    ecrivains: AtomicU32,
    signal: Signal,
}

/// Un bout de tube ; il se ferme quand plus personne ne le tient (copies par `dup` et `fork` comprises).
pub struct BoutTube {
    tube: Arc<Tube>,
    ecriture: bool,
    /// `O_NONBLOCK`.
    non_bloquant: AtomicBool,
    butees: epoll::Butees,
}

impl BoutTube {
    fn new(tube: Arc<Tube>, ecriture: bool, non_bloquant: bool) -> BoutTube {
        BoutTube { tube, ecriture, non_bloquant: AtomicBool::new(non_bloquant), butees: epoll::Butees::default() }
    }
}

/// Le drapeau `O_NONBLOCK` d'un objet qui en a un.
fn non_bloquant(o: &Objet) -> Option<&AtomicBool> {
    match o {
        Objet::Tube(b) => Some(&b.non_bloquant),
        Objet::PriseLx(x) => Some(&x.non_bloquante),
        Objet::Evenement(x) => Some(&x.non_bloquant),
        _ => None,
    }
}

impl Drop for BoutTube {
    fn drop(&mut self) {
        if self.ecriture {
            self.tube.ecrivains.fetch_sub(1, Ordering::AcqRel);
        } else {
            self.tube.lecteurs.fetch_sub(1, Ordering::AcqRel);
        }
        self.tube.signal.signaler();
    }
}

/// `open`, `pipe2`, `dup3` : fermé par `execve`.
const O_CLOEXEC: u64 = 0x8_0000;
const O_TRUNC: u64 = 0x200;
const O_APPEND: u64 = 0x400;
/// `AT_FDCWD` : relatif au dossier courant.
const ICI: u64 = -100i64 as u64;
/// Au plus tant d'octets en attente dans un tube (comme Linux).
const TUBE_MAX: usize = 65536;

/// Le début d'un lien symbolique émulé (voir le début du module).
const LIEN: &[u8] = b"!<voxlien>";

/// Un dossier ouvert (`getdents64`) : ses entrées (nom, dossier ?) et la prochaine à rendre.
pub struct Dossier {
    /// Son chemin (du système).
    pub(super) chemin: String,
    entrees: Vec<(String, bool)>,
    suivante: usize,
}

const PT_LOAD: u64 = 1;
const PT_INTERP: u64 = 3;
const PT_PHDR: u64 = 6;
/// Rien sous cette adresse (comme `mmap_min_addr` de Linux) : les programmes Linux sont souvent liés à 2 Mio.
const ADRESSE_MIN: u64 = 0x1_0000;
/// Où est placé un programme relogeable (static-pie, ou PIE lié dynamiquement).
const BASE_RELOGEABLE: u64 = 0x40_0000;
/// Où est placé l'interprète d'un programme lié dynamiquement (au-dessus des zones de `mmap`).
const BASE_INTERPRETE: u64 = 0x7000_0000_0000;
/// La racine des fichiers de Linux (voir le début du module).
pub const RACINE: &str = "/SYSTEME/LINUX";
/// Le dossier personnel (voir `maison.rs`).
pub const MAISON: &str = "/maison";
/// La pile du fil principal : 1 Mio sous cette adresse.
const PILE_HAUT: u64 = 0x7FFF_FFF0_0000;
const PILE_PAGES: u64 = 256;
/// Au plus tant de tas (`brk`).
const TAS_MAX: u64 = 1 << 30;

// Erreurs de Linux.
const EPERM: i64 = 1;
const ENXIO: i64 = 6;
const EINTR: i64 = 4;
const ENOENT: i64 = 2;
const ESRCH: i64 = 3;
const EIO: i64 = 5;
const E2BIG: i64 = 7;
const EBADF: i64 = 9;
const ECHILD: i64 = 10;
const EAGAIN: i64 = 11;
const ENOMEM: i64 = 12;
const EACCES: i64 = 13;
const EFAULT: i64 = 14;
const EEXIST: i64 = 17;
const ENOTDIR: i64 = 20;
const EISDIR: i64 = 21;
const EINVAL: i64 = 22;
const ENOTTY: i64 = 25;
const ENOSPC: i64 = 28;
const ESPIPE: i64 = 29;
const ERANGE: i64 = 34;
const ENOSYS: i64 = 38;
const ENOTEMPTY: i64 = 39;
const ELOOP: i64 = 40;
const ENOEXEC: i64 = 8;
const EMFILE: i64 = 24;
const EPIPE: i64 = 32;
const ETIMEDOUT: i64 = 110;
const EBUSY: i64 = 16;
const EXDEV: i64 = 18;
const EROFS: i64 = 30;
const ENAMETOOLONG: i64 = 36;

/// Une erreur du système (`-EXXX` de `appels`) en erreur de Linux (`-errno`).
fn errno(e: i64) -> i64 {
    use appels::*;
    -match -e {
        EINTROUVABLE => ENOENT,
        EDROIT | EREFUSE => EACCES,
        EINVALIDE => EINVAL,
        EOBJET => EBADF,
        EMEMOIRE => ENOMEM,
        EVIDE => EAGAIN,
        EPROCESSUS => ESRCH,
        EEXISTE => EEXIST,
        ETROP => E2BIG,
        ENONVIDE => ENOTEMPTY,
        EPLEIN => ENOSPC,
        EDELAI => ETIMEDOUT,
        EFERME => EPIPE,
        x if x == -EINTERROMPU => EINTR,
        _ => EIO,
    }
}

/// Une attente interrompue par un signal à donner (rendue par `attendre_sur`, `EINTR` pour le programme).
pub const EINTERROMPU: i64 = -1000;

/// Vrai si `d` est un programme Linux (voir le début du module).
pub fn est_linux(d: &[u8]) -> bool {
    if d.len() < 64 || &d[0..4] != b"\x7FELF" {
        return false;
    }
    if u16_(d, 16) == 3 {
        return true;
    }
    let (phoff, phentsize, phnum) = (u64_(d, 32) as usize, u16_(d, 54) as usize, u16_(d, 56) as usize);
    if phentsize < 56 || phoff.checked_add(phentsize * phnum).is_none_or(|f| f > d.len()) {
        return false;
    }
    (0..phnum).any(|i| !matches!(u32_(d, phoff + i * phentsize), 0 | PT_LOAD))
}

/// Un ELF chargé : ses entêtes de programme (adresse, taille, nombre), son entrée, sa fin, son interprète.
struct Charge {
    phdr: u64,
    phentsize: u64,
    phnum: u64,
    entree: u64,
    fin: u64,
    interprete: Option<String>,
}

/// Projette les segments d'un ELF x86-64 (`base` s'il est relogeable).
fn charger_elf(espace: &Espace, d: &[u8], base_relogeable: u64) -> Result<Charge, i64> {
    let invalide = -appels::EPROGRAMME;
    if d.len() < 64 || &d[0..4] != b"\x7FELF" {
        return Err(invalide);
    }
    let genre = u16_(d, 16);
    if d[4] != 2 || d[5] != 1 || u16_(d, 18) != 0x3E || !(genre == 2 || genre == 3) {
        return Err(invalide);
    }
    let (phoff, phentsize, phnum) = (u64_(d, 32) as usize, u16_(d, 54) as usize, u16_(d, 56) as usize);
    if phentsize < 56 || phoff.checked_add(phentsize * phnum).is_none_or(|f| f > d.len()) {
        return Err(invalide);
    }
    let base = if genre == 3 { base_relogeable } else { 0 };
    let mut phdr = 0;
    let mut fin = 0;
    let mut interprete = None;
    for i in 0..phnum {
        let h = &d[phoff + i * phentsize..];
        let (offset, vaddr, filesz, memsz) = (u64_(h, 8), u64_(h, 16), u64_(h, 32), u64_(h, 40));
        match u32_(h, 0) {
            PT_INTERP => {
                let c = d.get(offset as usize..offset.saturating_add(filesz) as usize).ok_or(invalide)?;
                let c = c.split(|&b| b == 0).next().unwrap_or(&[]);
                interprete = Some(String::from(core::str::from_utf8(c).map_err(|_| invalide)?));
            }
            PT_PHDR => phdr = base + vaddr,
            PT_LOAD if memsz > 0 => {
                let v = base.checked_add(vaddr).ok_or(invalide)?;
                if filesz > memsz
                    || offset.checked_add(filesz).is_none_or(|f| f > d.len() as u64)
                    || v < ADRESSE_MIN
                    || v.checked_add(memsz).is_none_or(|f| f > PILE_HAUT - PILE_PAGES * PAGE)
                {
                    return Err(invalide);
                }
                let debut = v & !(PAGE - 1);
                let pages = (v + memsz - debut).div_ceil(PAGE);
                let drapeaux = u32_(h, 4);
                espace.projeter_fixe(debut, pages, drapeaux & 2 != 0, drapeaux & 1 != 0).ok_or(-appels::EMEMOIRE)?;
                if !espace.ecrire_charge(v, &d[offset as usize..(offset + filesz) as usize]) {
                    return Err(invalide);
                }
                if phdr == 0 && offset <= phoff as u64 && (phoff as u64) < offset + filesz {
                    phdr = v + (phoff as u64 - offset);
                }
                fin = fin.max(v + memsz);
            }
            _ => {}
        }
    }
    if fin == 0 {
        return Err(invalide);
    }
    Ok(Charge { phdr, phentsize: phentsize as u64, phnum: phnum as u64, entree: base + u64_(d, 24), fin, interprete })
}

/// L'environnement de départ d'un programme Linux lancé par le système.
const ENVIRONNEMENT: [&str; 2] = ["PATH=/usr/sbin:/usr/bin:/sbin:/bin", "LANG=C.UTF-8"];
/// Sur un terminal : sa sorte, et l'historique de la coquille, qu'il garde. Sinon, pas d'historique.
const SUR_TERMINAL: [&str; 2] = ["TERM=xterm", "HISTFILE=/dev/histoire"];
const SANS_TERMINAL: [&str; 2] = ["TERM=dumb", "HISTFILE=/dev/null"];

/// Les arguments d'un programme lancé par le système : séparés par des espaces, sauf entre '…' ou "…".
fn decouper(s: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut courant = String::new();
    let mut dans = false;
    let mut guillemet = None;
    for c in s.chars() {
        match guillemet {
            Some(g) if c == g => guillemet = None,
            Some(_) => courant.push(c),
            None if c == '\'' || c == '"' => {
                guillemet = Some(c);
                dans = true;
            }
            None if c.is_whitespace() => {
                if dans {
                    v.push(core::mem::take(&mut courant));
                    dans = false;
                }
            }
            None => {
                courant.push(c);
                dans = true;
            }
        }
    }
    if dans {
        v.push(courant);
    }
    v
}

/// Charge un programme Linux lancé par le système (`nom` et ses arguments, l'environnement de départ).
pub fn charger(
    p_droits: u32,
    espace: &Espace,
    d: &[u8],
    chemin: &str,
    nom: &str,
    arguments: &str,
    sur_terminal: bool,
    maison: bool,
) -> Result<(u64, u64, Linux), i64> {
    let mut argv = alloc::vec![String::from(nom)];
    argv.extend(decouper(arguments));
    let plus = if sur_terminal { &SUR_TERMINAL } else { &SANS_TERMINAL };
    let mut envp: Vec<String> = ENVIRONNEMENT.iter().chain(plus).map(|e| String::from(*e)).collect();
    // Sans maison (pas d'habitant, machine partagée), ce qu'il écrit chez lui ne dure pas.
    let chez_lui = if maison { MAISON } else { "/tmp" };
    envp.push(format!("HOME={chez_lui}"));
    let (entree, pile, l) = charger_avec(p_droits, espace, d, &argv, &envp, nom)?;
    if maison || sur_terminal {
        *l.dossier.prendre() = format!("{RACINE}{chez_lui}");
    }
    *l.ligne.prendre() = Ligne { nom: String::from(nom), exe: chemin_linux(chemin), arguments: argv };
    Ok((entree, pile, l))
}

/// Charge un programme Linux (et son interprète s'il est lié dynamiquement) et prépare sa pile de départ ;
/// rend (entrée, pile, état).
fn charger_avec(p_droits: u32, espace: &Espace, d: &[u8], arguments: &[String], environnement: &[String], nom: &str) -> Result<(u64, u64, Linux), i64> {
    let volume_args: usize = arguments.iter().chain(environnement).map(|s| s.len() + 1).sum();
    if volume_args > 256 * 1024 || arguments.len() + environnement.len() > 8192 {
        return Err(-appels::ETROP);
    }
    let c = charger_elf(espace, d, BASE_RELOGEABLE)?;
    let tas = c.fin.next_multiple_of(PAGE);
    // L'interprète (`ld-musl-x86_64.so.1`…) : c'est lui qui démarre, et il saute ensuite à `AT_ENTRY`.
    let (depart, base_interprete) = match &c.interprete {
        None => (c.entree, 0),
        Some(i) => {
            if p_droits & DROIT_LIRE == 0 {
                return Err(-appels::EDROIT);
            }
            let chemin_i = chemin_racine(i);
            let (volume, f) = resoudre(&chemin_i)?;
            let di = volume.lire(&f).map_err(|x| {
                crate::journal!("Linux : {} : interprète {} introuvable ({})\n", nom, i, chemin_i);
                erreur_fat(x)
            })?;
            let ci = charger_elf(espace, &di, BASE_INTERPRETE)?;
            if ci.interprete.is_some() {
                return Err(-appels::EPROGRAMME);
            }
            (ci.entree, BASE_INTERPRETE)
        }
    };
    let (phdr, phentsize, phnum, entree) = (c.phdr, c.phentsize, c.phnum, c.entree);

    // La pile de départ : chaînes en haut, puis (vers le bas) le vecteur auxiliaire, l'environnement, les
    // arguments et leur nombre ; rsp aligné sur 16 pointe sur le nombre.
    espace.projeter_fixe(PILE_HAUT - PILE_PAGES * PAGE, PILE_PAGES, true, false).ok_or(-appels::EMEMOIRE)?;
    let mut haut = PILE_HAUT;
    let mut poser = |octets: &[u8]| -> u64 {
        haut -= octets.len() as u64;
        espace.ecrire(haut, octets);
        haut
    };
    let z = |s: &str| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    };
    let execfn = poser(&z(nom));
    let argv: Vec<u64> = arguments.iter().map(|a| poser(&z(a))).collect();
    let envp: Vec<u64> = environnement.iter().map(|e| poser(&z(e))).collect();
    let plateforme = poser(b"x86_64\0");
    let hasard: Vec<u8> = (0..2).flat_map(|_| cpu::aleatoire().to_le_bytes()).collect();
    let aleatoire = poser(&hasard);
    let auxv: [(u64, u64); 17] = [
        (3, phdr),
        (4, phentsize),
        (5, phnum),
        (6, PAGE),
        (7, base_interprete),
        (8, 0),
        (9, entree),
        (11, 0),
        (12, 0),
        (13, 0),
        (14, 0),
        (15, plateforme),
        (16, 0),
        (17, 100),
        (23, 0),
        (25, aleatoire),
        (31, execfn),
    ];
    let mut mots: Vec<u64> = Vec::new();
    mots.push(argv.len() as u64);
    mots.extend(&argv);
    mots.push(0);
    mots.extend(&envp);
    mots.push(0);
    for (t, v) in auxv {
        mots.extend([t, v]);
    }
    mots.extend([0, 0]);
    let pile = (haut - 8 * mots.len() as u64) & !15;
    let octets: Vec<u8> = mots.iter().flat_map(|m| m.to_le_bytes()).collect();
    if haut - pile > PILE_PAGES * PAGE / 2 || !espace.ecrire(pile, &octets) {
        return Err(-appels::ETROP);
    }
    Ok((depart, pile, Linux::new(tas)))
}

// --- Aides ---------------------------------------------------------------------------------------------------

/// Une chaîne terminée par un zéro, chez le programme.
fn chaine(e: &Espace, adresse: u64) -> Result<String, i64> {
    let mut v = Vec::new();
    let mut b = [0u8; 1];
    for i in 0..4096 {
        if !e.lire(adresse + i, &mut b) {
            return Err(-EFAULT);
        }
        if b[0] == 0 {
            return String::from_utf8(v).map_err(|_| -EINVAL);
        }
        v.push(b[0]);
    }
    Err(-ERANGE)
}

fn ecrire(e: &Espace, adresse: u64, octets: &[u8]) -> Result<(), i64> {
    if e.ecrire(adresse, octets) { Ok(()) } else { Err(-EFAULT) }
}

fn lire_u64(e: &Espace, adresse: u64) -> Result<u64, i64> {
    let mut b = [0u8; 8];
    if e.lire(adresse, &mut b) { Ok(u64::from_le_bytes(b)) } else { Err(-EFAULT) }
}

/// Un chemin absolu de Linux dans la racine de Linux, sauf `/SYSTEME/…`, `/RELEVE/…` et `NOM:/…`.
fn chemin_racine(c: &str) -> String {
    if c.contains(":/") || !c.starts_with('/') {
        return String::from(c);
    }
    let premier = c.trim_start_matches('/').split('/').next().unwrap_or("");
    if premier.eq_ignore_ascii_case("SYSTEME") || premier.eq_ignore_ascii_case("RELEVE") {
        String::from(c)
    } else {
        format!("{}{}", RACINE, c)
    }
}

/// Un chemin de Linux en chemin du système : relatif au dossier courant, dans la racine de Linux, `.` et `..`
/// résolus.
fn chemin(l: &Linux, c: &str) -> String {
    let complet = if c.starts_with('/') || c.contains(":/") { chemin_racine(c) } else { format!("{}/{}", &*l.dossier.prendre(), c) };
    normaliser(&complet)
}

/// La cible d'un lien (émulé, ou de `/proc`), si `c` (chemin du système) en est un.
fn lien(p: &Processus, c: &str) -> Option<String> {
    match proc::voir(p, c) {
        Some(Ok(Vu::Lien(x))) => return Some(x),
        Some(_) => return None,
        None => {}
    }
    let (volume, f) = resoudre_pour(p, c).ok()?;
    let x = volume.decrire(&f).ok()?;
    if x.dossier || (x.taille as usize) <= LIEN.len() || x.taille > 1024 {
        return None;
    }
    let d = volume.lire(&f).ok()?;
    let cible = d.strip_prefix(LIEN)?;
    String::from_utf8(cible.to_vec()).ok()
}

/// Où mène la cible `cible` d'un lien placé en `c` (relative à son dossier, ou absolue dans la racine).
fn cible_de(c: &str, cible: &str) -> String {
    if cible.starts_with('/') {
        normaliser(&chemin_racine(cible))
    } else {
        normaliser(&format!("{}/{}", &c[..c.rfind('/').unwrap_or(0)], cible))
    }
}

/// Le chemin, liens suivis (au plus huit de suite).
fn suivre(p: &Processus, mut c: String) -> Result<String, i64> {
    for _ in 0..8 {
        match lien(p, &c) {
            Some(x) => c = cible_de(&c, &x),
            None => return Ok(c),
        }
    }
    Err(-ELOOP)
}

/// `.` et `..` résolus, `/` en double retirés (le préfixe `NOM:` gardé).
fn normaliser(complet: &str) -> String {
    let (prefixe, reste) = match complet.find(":/") {
        Some(i) => (&complet[..i + 1], &complet[i + 1..]),
        None => ("", &complet[..]),
    };
    let mut parties: Vec<&str> = Vec::new();
    for p in reste.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parties.pop();
            }
            p => parties.push(p),
        }
    }
    format!("{}/{}", prefixe, parties.join("/"))
}

/// Ce qu'est un chemin : de quoi remplir `stat`.
struct Fiche {
    mode: u32,
    taille: u64,
    /// `st_dev` et `st_ino` : différents pour deux fichiers différents.
    lieu: (u64, u64),
    /// Dernière écriture (secondes depuis 1970).
    date: i64,
}

impl Fiche {
    fn dossier(&self) -> bool {
        self.mode & 0o170_000 == 0o040_000
    }
}

/// `st_dev` et `st_ino` d'un fichier d'un volume : son disque, une empreinte de son chemin (sans la casse, FAT).
fn lieu(volume: u64, c: &str) -> (u64, u64) {
    let h = c.chars().flat_map(char::to_lowercase).fold(0xCBF2_9CE4_8422_2325u64, |h, c| (h ^ c as u64).wrapping_mul(0x100_0000_01B3));
    (volume + 1, (h >> 8) | 1)
}

/// `st_dev` des fichiers qui ne sont sur aucun disque.
const SANS_DISQUE: u64 = 0xFFF0;

fn fiche_dev(nom: &str) -> Fiche {
    Fiche { mode: S_IFCHR, taille: 0, lieu: lieu(SANS_DISQUE, nom), date: 0 }
}

/// Une date FAT en secondes depuis 1970.
fn date_fat((date, heure): (u16, u16)) -> i64 {
    let (d, h) = (u32::from(date), u32::from(heure));
    if d == 0 {
        return 0;
    }
    super::secondes_unix(1980 + (d >> 9), (d >> 5 & 15).max(1), (d & 31).max(1)) + i64::from((h >> 11) * 3600 + (h >> 5 & 63) * 60 + (h & 31) * 2)
}

/// Des secondes depuis 1970 en date FAT (1980 au plus tôt).
fn vers_date_fat(s: i64) -> (u16, u16) {
    let s = s.clamp(315_532_800, 4_354_819_198);
    let (jours, reste) = (s.div_euclid(86400), s.rem_euclid(86400));
    // Jours en (année, mois, jour), calendrier grégorien.
    let z = jours + 719_468;
    let ere = z.div_euclid(146_097);
    let jde = z - ere * 146_097;
    let ade = (jde - jde / 1460 + jde / 36524 - jde / 146_096) / 365;
    let jda = jde - (365 * ade + ade / 4 - ade / 100);
    let mp = (5 * jda + 2) / 153;
    let (jour, mois) = (jda - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let annee = ade + ere * 400 + i64::from(mois <= 2);
    (((annee - 1980) << 9 | mois << 5 | jour) as u16, (reste / 3600 << 11 | reste / 60 % 60 << 5 | reste % 60 / 2) as u16)
}

/// Ce qu'est un chemin (du système, liens non suivis).
fn decrire(p: &Processus, c: &str) -> Result<Fiche, i64> {
    if special(c).is_some() || est_tty(c) || est_histoire(c) {
        return Ok(fiche_dev(&chemin_linux(c)));
    }
    exiger(p, DROIT_LIRE)?;
    if let Some(v) = proc::voir(p, c) {
        let mode = match v? {
            Vu::Dossier(_) => 0o040_555,
            Vu::Texte(_) => 0o100_444,
            Vu::Lien(_) => S_IFLNK,
        };
        return Ok(Fiche { mode, taille: 0, lieu: lieu(SANS_DISQUE, c), date: ns_reel() / 1_000_000_000 });
    }
    let (volume, c) = resoudre_pour(p, c)?;
    let lieu = lieu(u64::from(volume.disque.numero), &c);
    if c == "/" || c.is_empty() {
        return Ok(Fiche { mode: S_IFDIR, taille: 4096, lieu, date: 0 });
    }
    let x = volume.decrire(&c).map_err(erreur_fat)?;
    let prise = !x.dossier && locales::numero(&volume, &c, u64::from(x.taille)).is_some();
    let date = date_fat(x.modifie);
    Ok(if prise {
        Fiche { mode: S_IFSOCK, taille: 0, lieu, date }
    } else if x.dossier { Fiche { mode: S_IFDIR, taille: 4096, lieu, date } } else { Fiche { mode: S_IFREG, taille: u64::from(x.taille), lieu, date } })
}

/// `Some(taille)` un fichier, `None` un dossier.
fn nature(p: &Processus, c: &str) -> Result<Option<u64>, i64> {
    decrire(p, c).map(|f| (!f.dossier()).then_some(f.taille))
}

/// La structure `stat` d'un chemin du système ; `suivre_liens` : celle de la cible d'un lien, sinon celle du lien.
fn stat_chemin(p: &Processus, c: String, suivre_liens: bool) -> Result<[u8; 144], i64> {
    if suivre_liens {
        if let Some(fd) = objet_nomme(p, &c) {
            return Ok(stat_objet(&objet(p, fd).map_err(|_| -ENOENT)?));
        }
        let c = suivre(p, c)?;
        return ici(decrire(p, &c)).map(|f| stat(&f));
    }
    let mut f = ici(decrire(p, &c))?;
    if !f.dossier()
        && let Some(cible) = lien(p, &c)
    {
        (f.mode, f.taille) = (S_IFLNK, cible.len() as u64);
    }
    Ok(stat(&f))
}

/// La structure `stat` de Linux (144 octets).
fn stat(f: &Fiche) -> [u8; 144] {
    let mut s = [0u8; 144];
    s[0..8].copy_from_slice(&f.lieu.0.to_le_bytes());
    s[8..16].copy_from_slice(&f.lieu.1.to_le_bytes());
    s[16..24].copy_from_slice(&1u64.to_le_bytes()); // st_nlink
    s[24..28].copy_from_slice(&f.mode.to_le_bytes());
    s[48..56].copy_from_slice(&f.taille.to_le_bytes());
    s[56..64].copy_from_slice(&4096u64.to_le_bytes());
    s[64..72].copy_from_slice(&f.taille.div_ceil(512).to_le_bytes());
    for i in [72, 88, 104] {
        s[i..i + 8].copy_from_slice(&f.date.to_le_bytes());
    }
    s
}

const S_IFDIR: u32 = 0o040_755;
/// Comme Linux pour une partition FAT (`fmask=0022`) : tout fichier est exécutable.
const S_IFREG: u32 = 0o100_755;
const S_IFCHR: u32 = 0o020_666;
const S_IFIFO: u32 = 0o010_600;
const S_IFSOCK: u32 = 0o140_777;
const S_IFLNK: u32 = 0o120_777;

fn stat_objet(o: &Objet) -> [u8; 144] {
    stat(&match o {
        Objet::Fichier(f) => {
            let f = f.prendre();
            let (mode, lieu, date) = match &f.vers {
                Vers::Volume(v) => {
                    let date = v.decrire(&f.chemin).map_or(0, |x| date_fat(x.modifie));
                    (S_IFREG, lieu(u64::from(v.disque.numero), &f.chemin), date)
                }
                _ => (0o100_444, lieu(SANS_DISQUE, &f.chemin), 0),
            };
            Fiche { mode, taille: f.donnees.len() as u64, lieu, date }
        }
        Objet::Dossier(d) => Fiche { mode: S_IFDIR, taille: 4096, lieu: lieu(SANS_DISQUE, &d.prendre().chemin), date: 0 },
        Objet::Terminal(_) => fiche_dev("/dev/tty"),
        Objet::Special(x) => fiche_dev(&format!("/dev/{}", x.nom())),
        Objet::Entree | Objet::Sortie => fiche_dev("/dev/console"),
        Objet::PriseLx(x) => Fiche { mode: S_IFSOCK, taille: 0, lieu: (SANS_DISQUE, x.numero), date: 0 },
        _ => Fiche { mode: S_IFIFO, taille: 0, lieu: (SANS_DISQUE, 1), date: 0 },
    })
}

/// Le chemin (du système) que donne un programme : relatif au dossier `fd` (`openat`…), ou au dossier courant.
fn chemin_a(p: &Processus, fd: u64, c: &str) -> Result<String, i64> {
    let l = p.linux.as_ref().unwrap();
    if fd as i32 == -100 || c.starts_with('/') || c.contains(":/") {
        return Ok(chemin(l, c));
    }
    let Objet::Dossier(d) = objet(p, fd)? else { return Err(-ENOTDIR) };
    let base = d.prendre().chemin.clone();
    Ok(normaliser(&format!("{base}/{c}")))
}

/// Ce chemin peut-il être créé, supprimé, renommé ? `/proc`, `/dev` et `/tmp` (lui-même) non.
fn modifiable(c: &str) -> Result<(), i64> {
    let Some(r) = c.strip_prefix(RACINE) else { return Ok(()) };
    let mut parties = r.split('/').filter(|x| !x.is_empty());
    match (parties.next(), parties.next()) {
        (None, _) | (Some("tmp" | "maison"), None) => Err(-EBUSY),
        (Some("proc" | "dev"), _) | (Some("etc"), Some("resolv.conf")) => Err(-EROFS),
        _ => Ok(()),
    }
}

/// Sa place dans le contrôle des tâches : groupe, session, terminal (`tty_nr`), groupe au premier plan.
pub fn place(p: &Processus) -> (u64, u64, u64, i64) {
    let t = p.linux.as_ref().and_then(|l| l.terminal.prendre().as_ref().and_then(Weak::upgrade));
    (groupe(p), session(p), if t.is_some() { 0x500 } else { 0 }, t.map_or(-1, |t| t.premier() as i64))
}

/// `statfs` (120 octets) du volume où mène ce chemin.
fn statfs(p: &Processus, c: &str) -> Result<[u8; 120], i64> {
    let (genre, taille, libre) = if proc::voir(p, c).is_some() || special(c).is_some() {
        (0x9FA0, 0, 0)
    } else if sous_tmp(c).is_some() {
        let (taille, libre) = ici(p.linux.as_ref().unwrap().famille.place())?;
        (0x0102_1994, taille, libre)
    } else if sous_maison(c).is_some() {
        ici(resoudre_pour(p, c))?;
        let (taille, libre) = p.maison.as_ref().map_or((0, 0), |m| m.place());
        (0x4D44, taille, libre)
    } else {
        let (v, _) = ici(resoudre_pour(p, c))?;
        (0x4D44, v.taille(), v.libre().unwrap_or(0))
    };
    let mut s = [0u8; 120];
    for (i, v) in [genre, 4096, taille / 4096, libre / 4096, libre / 4096, 0, 0].into_iter().enumerate() {
        s[8 * i..8 * i + 8].copy_from_slice(&u64::to_le_bytes(v));
    }
    s[64..72].copy_from_slice(&255u64.to_le_bytes());
    s[72..80].copy_from_slice(&4096u64.to_le_bytes());
    Ok(s)
}

/// `struct rusage` : le temps de calcul (ns), le reste à zéro.
fn rusage(ns: u64) -> [u8; 144] {
    let mut r = [0u8; 144];
    r[..8].copy_from_slice(&(ns / 1_000_000_000).to_le_bytes());
    r[8..16].copy_from_slice(&(ns / 1000 % 1_000_000).to_le_bytes());
    r
}

/// La date « réelle » : la date de l'horloge de la machine au premier appel, suivie par l'horloge du noyau.
fn ns_reel() -> i64 {
    static ORIGINE: AtomicI64 = AtomicI64::new(i64::MIN);
    let mut o = ORIGINE.load(Ordering::Relaxed);
    if o == i64::MIN {
        o = super::date_unix().unwrap_or(0) * 1_000_000_000 - horloge::ns() as i64;
        ORIGINE.store(o, Ordering::Relaxed);
    }
    o + horloge::ns() as i64
}

fn temps(ns: i64) -> [u8; 16] {
    let mut t = [0u8; 16];
    t[..8].copy_from_slice(&ns.div_euclid(1_000_000_000).to_le_bytes());
    t[8..].copy_from_slice(&ns.rem_euclid(1_000_000_000).to_le_bytes());
    t
}

fn lire_temps(e: &Espace, adresse: u64) -> Result<i64, i64> {
    let s = lire_u64(e, adresse)? as i64;
    let ns = lire_u64(e, adresse + 8)? as i64;
    Ok(s.saturating_mul(1_000_000_000).saturating_add(ns))
}

/// Dort `ns` nanosecondes (s'arrête si le processus doit finir) ; `EINTR` si un signal arrive
/// (un arrêt puis SIGCONT reprend le même sommeil) et le temps qui restait est écrit à `reste` (si non nul).
fn dormir(p: &Processus, e: &Espace, ns: i64, reste: u64) -> Result<i64, i64> {
    let t = taches::courante();
    let fin = match t.sommeil.swap(0, Ordering::Relaxed) {
        0 => horloge::ns().saturating_add(ns.max(0) as u64),
        fin => fin,
    };
    let l = p.linux.as_ref().unwrap();
    while horloge::ns() < fin && !p.mourant() {
        if interrompu(l) {
            t.sommeil.store(fin, Ordering::Relaxed);
            if reste != 0 {
                ecrire(e, reste, &temps(fin.saturating_sub(horloge::ns()) as i64))?;
            }
            return Err(-EINTR);
        }
        taches::dormir_ms(((fin - horloge::ns()) / 1_000_000).clamp(1, 20));
    }
    Ok(0)
}

// --- futex -----------------------------------------------------------------------------------------------------

/// Un réveil sur une adresse change la génération de son seau : un `futex` qui attend repart (au pire pour
/// rien, ce que Linux permet aussi), même si la valeur n'a pas changé.
static GENERATIONS: [AtomicU64; 64] = [const { AtomicU64::new(0) }; 64];

fn reveiller(phys: u64) {
    GENERATIONS[super::index_seau(phys)].fetch_add(1, Ordering::AcqRel);
    seau(phys).signaler();
}

fn futex(p: &Processus, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    let op = a[1] & 0x7F;
    let phys = e.mot(a[0]).ok_or(-EFAULT)?;
    match op {
        // FUTEX_WAIT (délai relatif), FUTEX_WAIT_BITSET (délai absolu).
        0 | 9 => {
            let delai = if a[3] == 0 {
                u64::MAX
            } else {
                let t = lire_temps(e, a[3])?;
                let reste = if op == 0 {
                    t
                } else if a[1] & 256 != 0 {
                    t - ns_reel()
                } else {
                    t - horloge::ns() as i64
                };
                (reste.max(0) as u64).div_ceil(1_000_000)
            };
            let i = super::index_seau(phys);
            let g = GENERATIONS[i].load(Ordering::Acquire);
            let mot = unsafe { &*memoire::ptr::<AtomicU32>(phys) };
            let valeur = a[2] as u32;
            if mot.load(Ordering::Acquire) != valeur {
                return Err(-EAGAIN);
            }
            match attendre_sur(p, seau(phys), delai, || GENERATIONS[i].load(Ordering::Acquire) != g || mot.load(Ordering::Acquire) != valeur) {
                Ok(true) => Ok(0),
                Ok(false) => Err(-ETIMEDOUT),
                Err(x) => Err(errno(x)),
            }
        }
        // FUTEX_WAKE, FUTEX_WAKE_BITSET.
        1 | 10 => {
            reveiller(phys);
            Ok(a[2].min(1) as i64)
        }
        _ => Err(-ENOSYS),
    }
}

/// Fin d'un fil : son adresse de fin (`set_tid_address`) est mise à zéro et réveillée.
fn fin_fil(e: &Espace) {
    let a = taches::courante().fin_tid.load(Ordering::Relaxed);
    if a != 0 && e.ecrire(a, &0u32.to_le_bytes()) {
        if let Some(phys) = e.mot(a) {
            reveiller(phys);
        }
    }
}

// --- Appels -----------------------------------------------------------------------------------------------------


/// Un appel système d'un programme Linux (numéro dans `rax`, résultat ou `-errno` rendu dans `rax`) ; vrai si
/// le fil doit finir (à l'appelant de le terminer, une fois sorti d'ici).
pub fn appel(cadre: &mut Cadre, p: &Arc<Processus>) -> bool {
    let a = [cadre.rdi, cadre.rsi, cadre.rdx, cadre.r10, cadre.r8, cadre.r9];
    let n = cadre.rax;
    taches::courante().relance.store(0, Ordering::Relaxed);
    if n == 15 {
        // rt_sigreturn : les registres d'avant le gestionnaire (rax compris) ; rien à rendre.
        return !retour_signal(cadre, p);
    }
    let r = if n == 59 {
        // Le nouveau programme tourne dans un fil neuf : celui-ci s'arrête.
        execve(p, a).map(|_| FIN_DU_FIL)
    } else {
        executer(n, a, cadre, p)
    };
    match r {
        Err(FIN_DU_FIL) | Ok(FIN_DU_FIL) => true,
        Ok(v) | Err(v) => {
            cadre.rax = v as u64;
            if r == Err(-EINTR) {
                taches::courante().relance.store(n + 1, Ordering::Relaxed);
            }
            false
        }
    }
}


/// Une erreur du système traduite pour Linux.
fn ici<T>(r: Result<T, i64>) -> Result<T, i64> {
    r.map_err(errno)
}

fn objet(p: &Processus, fd: u64) -> Result<Objet, i64> {
    p.objet(fd).map_err(|_| -EBADF)
}

fn executer(n: u64, a: [u64; 6], cadre: &Cadre, p: &Arc<Processus>) -> Result<i64, i64> {
    let t = taches::courante();
    let e = t.espace.clone().unwrap();
    let l = p.linux.as_ref().unwrap();
    match n {
        // read, write, readv, writev, pread64
        0 => lire_lx(p, &e, objet(p, a[0])?, a[1], a[2].min(1 << 20) as usize),
        1 => {
            let mut b = vec![0; a[2].min(1 << 20) as usize];
            if !e.lire(a[1], &mut b) {
                return Err(-EFAULT);
            }
            ecrire_lx(p, objet(p, a[0])?, b)
        }
        19 | 20 => {
            let o = objet(p, a[0])?;
            // Une prise envoie tout d'un coup : un datagramme n'est pas coupé.
            if n == 20 && matches!(o, Objet::PriseLx(_)) {
                let mut b = Vec::new();
                for i in 0..a[2].min(1024) {
                    let base = lire_u64(&e, a[1] + 16 * i)?;
                    let longueur = lire_u64(&e, a[1] + 16 * i + 8)?.min((1 << 20) - b.len() as u64) as usize;
                    let debut = b.len();
                    b.resize(debut + longueur, 0);
                    if !e.lire(base, &mut b[debut..]) {
                        return Err(-EFAULT);
                    }
                }
                return ecrire_lx(p, o, b);
            }
            let mut total = 0i64;
            for i in 0..a[2].min(1024) {
                let base = lire_u64(&e, a[1] + 16 * i)?;
                let longueur = lire_u64(&e, a[1] + 16 * i + 8)?.min(1 << 20) as usize;
                let k = if n == 19 {
                    lire_lx(p, &e, o.clone(), base, longueur)?
                } else {
                    let mut b = vec![0; longueur];
                    if !e.lire(base, &mut b) {
                        return Err(-EFAULT);
                    }
                    ecrire_lx(p, o.clone(), b)?
                };
                total += k;
                // Une fois quelque chose lu, ne pas attendre la suite.
                if (k as usize) < longueur || (n == 19 && k > 0 && !matches!(o, Objet::Fichier(_))) {
                    break;
                }
            }
            Ok(total)
        }
        213 | 232 | 233 | 281 | 284 | 290 | 291 => epoll::appel(n, a, p, &e),
        41..=55 | 288 => prises::appel(n, a, p, &e),
        17 => match objet(p, a[0])? {
            Objet::Fichier(f) => {
                let f = f.prendre();
                let debut = (a[3] as usize).min(f.donnees.len());
                let k = (a[2] as usize).min(f.donnees.len() - debut).min(1 << 20);
                ecrire(&e, a[1], &f.donnees[debut..debut + k])?;
                Ok(k as i64)
            }
            _ => Err(-ESPIPE),
        },
        // open, openat, close
        2 | 257 => {
            let (dossier, adresse, drapeaux) = if n == 2 { (ICI, a[0], a[1]) } else { (a[0], a[1], a[2]) };
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            if let Some(fd) = objet_nomme(p, &c) {
                let o = objet(p, fd).map_err(|_| -ENOENT)?;
                let fd = ajouter_depuis(p, o, 0)?;
                l.marquer(fd, drapeaux & O_CLOEXEC != 0);
                return Ok(fd);
            }
            let c = suivre(p, c)?;
            let fd = match special(&c) {
                Some(x) => ici(p.ajouter(Objet::Special(x)))?,
                None if est_histoire(&c) => {
                    let t = l.terminal.prendre().as_ref().and_then(Weak::upgrade).ok_or(-ENXIO)?;
                    let donnees = if drapeaux & O_TRUNC != 0 { Vec::new() } else { t.histoire().1 };
                    let position = if drapeaux & O_APPEND != 0 { donnees.len() } else { 0 };
                    let f = Fichier { vers: Vers::Histoire(t), chemin: c, donnees, position, ecriture: drapeaux & 3 != 0, modifie: drapeaux & O_TRUNC != 0 };
                    ici(p.ajouter(Objet::Fichier(Arc::new(Exclusif::new(f)))))?
                }
                None if est_tty(&c) => {
                    let tty = l.terminal.prendre().as_ref().and_then(Weak::upgrade).ok_or(-ENXIO)?;
                    ici(p.ajouter(Objet::Terminal(Arc::new(tty.rouvrir()))))?
                }
                None => ouvrir(p, &c, drapeaux)?,
            };
            l.marquer(fd, drapeaux & O_CLOEXEC != 0);
            Ok(fd)
        }
        3 => {
            let o = p.objets.prendre().get_mut(a[0] as usize).and_then(|o| o.take());
            l.marquer(a[0] as i64, false);
            let o = o.ok_or(-EBADF)?;
            verrous::ferme(p, &o);
            ici(super::fermer_objet(o)).map(|_| 0)
        }
        // lseek
        // sendfile(sortie, entrée, *position, n) : d'un fichier vers un objet, sans passer par le programme.
        40 => {
            let Objet::Fichier(f) = objet(p, a[1])? else { return Err(-EINVAL) };
            let octets = {
                let mut f = f.prendre();
                let depuis = if a[2] != 0 { lire_u64(&e, a[2])? as usize } else { f.position };
                let debut = depuis.min(f.donnees.len());
                let k = (a[3].min(1 << 20) as usize).min(f.donnees.len() - debut);
                if a[2] != 0 {
                    ecrire(&e, a[2], &((debut + k) as u64).to_le_bytes())?;
                } else {
                    f.position = debut + k;
                }
                f.donnees[debut..debut + k].to_vec()
            };
            if octets.is_empty() {
                return Ok(0);
            }
            ecrire_lx(p, objet(p, a[0])?, octets)
        }
        8 => match objet(p, a[0])? {
            Objet::Fichier(f) => {
                let mut f = f.prendre();
                let depuis = match a[2] {
                    0 => 0,
                    1 => f.position as i64,
                    2 => f.donnees.len() as i64,
                    _ => return Err(-EINVAL),
                };
                let pos = depuis.checked_add(a[1] as i64).filter(|&x| (0..=1 << 32).contains(&x)).ok_or(-EINVAL)?;
                f.position = pos as usize;
                Ok(pos)
            }
            _ => Err(-ESPIPE),
        },
        // stat, lstat, fstat, newfstatat
        4 | 6 => {
            let s = stat_chemin(p, chemin(l, &chaine(&e, a[0])?), n == 4)?;
            ecrire(&e, a[1], &s).map(|_| 0)
        }
        5 => {
            let s = stat_objet(&objet(p, a[0])?);
            ecrire(&e, a[1], &s).map(|_| 0)
        }
        262 => {
            let c = chaine(&e, a[1])?;
            let s = if c.is_empty() && a[3] & 0x1000 != 0 {
                stat_objet(&objet(p, a[0])?)
            } else {
                stat_chemin(p, chemin_a(p, a[0], &c)?, a[3] & 0x100 == 0)?
            };
            ecrire(&e, a[2], &s).map(|_| 0)
        }
        // access, faccessat
        21 | 269 => {
            let (dossier, adresse) = if n == 21 { (ICI, a[0]) } else { (a[0], a[1]) };
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            if let Some(fd) = objet_nomme(p, &c) {
                return objet(p, fd).map(|_| 0).map_err(|_| -ENOENT);
            }
            let c = suivre(p, c)?;
            ici(nature(p, &c)).map(|_| 0)
        }
        // getdents64
        217 => {
            let Objet::Dossier(d) = objet(p, a[0])? else { return Err(-ENOTDIR) };
            let mut d = d.prendre();
            let mut sortie = Vec::new();
            while d.suivante < d.entrees.len() {
                let (nom, dossier) = &d.entrees[d.suivante];
                let longueur = (19 + nom.len() + 1).next_multiple_of(8);
                if sortie.len() + longueur > a[2] as usize {
                    break;
                }
                let debut = sortie.len();
                sortie.extend_from_slice(&(d.suivante as u64 + 1).to_le_bytes());
                sortie.extend_from_slice(&(d.suivante as u64 + 1).to_le_bytes());
                sortie.extend_from_slice(&(longueur as u16).to_le_bytes());
                sortie.push(if *dossier { 4 } else { 8 });
                sortie.extend_from_slice(nom.as_bytes());
                sortie.resize(debut + longueur, 0);
                d.suivante += 1;
            }
            if sortie.is_empty() && d.suivante < d.entrees.len() {
                return Err(-EINVAL);
            }
            ecrire(&e, a[1], &sortie)?;
            Ok(sortie.len() as i64)
        }
        // getcwd, chdir
        79 => {
            let mut d = chemin_linux(&l.dossier.prendre()).into_bytes();
            d.push(0);
            if d.len() > a[1] as usize {
                return Err(-ERANGE);
            }
            ecrire(&e, a[0], &d)?;
            Ok(d.len() as i64)
        }
        80 => {
            let c = suivre(p, chemin(l, &chaine(&e, a[0])?))?;
            match ici(nature(p, &c))? {
                None => {
                    *l.dossier.prendre() = c;
                    Ok(0)
                }
                Some(_) => Err(-ENOTDIR),
            }
        }
        // mkdir, mkdirat, unlink, unlinkat, rmdir
        83 | 258 | 87 | 263 | 84 => {
            exiger(p, DROIT_ECRIRE).map_err(errno)?;
            let (dossier, adresse) = if matches!(n, 258 | 263) { (a[0], a[1]) } else { (ICI, a[0]) };
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            let creer = matches!(n, 83 | 258);
            if let Err(x) = modifiable(&c) {
                return Err(if creer && nature(p, &c).is_ok() { -EEXIST } else { x });
            }
            if !creer {
                // `unlink` ne supprime que des fichiers, `rmdir` que des dossiers.
                let voulu = n == 84 || (n == 263 && a[2] & 0x200 != 0);
                match ici(decrire(p, &c))?.dossier() {
                    true if !voulu => return Err(-EISDIR),
                    false if voulu => return Err(-ENOTDIR),
                    _ => {}
                }
            }
            let (volume, c) = ici(resoudre_pour(p, &c))?;
            let r = if creer { volume.creer_dossier(&c) } else { volume.supprimer(&c) };
            r.map(|_| 0).map_err(|x| errno(erreur_fat(x)))
        }
        // fchdir
        81 => {
            let Objet::Dossier(d) = objet(p, a[0])? else { return Err(-ENOTDIR) };
            *l.dossier.prendre() = d.prendre().chemin.clone();
            Ok(0)
        }
        // rename, renameat, renameat2 (1 : ne remplace rien)
        82 | 264 | 316 => {
            exiger(p, DROIT_ECRIRE).map_err(errno)?;
            let (d1, c1, d2, c2) = if n == 82 { (ICI, a[0], ICI, a[1]) } else { (a[0], a[1], a[2], a[3]) };
            let (c1, c2) = (chemin_a(p, d1, &chaine(&e, c1)?)?, chemin_a(p, d2, &chaine(&e, c2)?)?);
            modifiable(&c1)?;
            modifiable(&c2)?;
            if n == 316 {
                match a[4] {
                    0 => {}
                    1 if nature(p, &c2).is_ok() => return Err(-EEXIST),
                    1 => {}
                    _ => return Err(-EINVAL),
                }
            }
            let ((v1, c1), (v2, c2)) = (ici(resoudre_pour(p, &c1))?, ici(resoudre_pour(p, &c2))?);
            if !Arc::ptr_eq(&v1, &v2) {
                return Err(-EXDEV);
            }
            v1.renommer(&c1, &c2).map(|_| 0).map_err(|x| errno(erreur_fat(x)))
        }
        // symlink, symlinkat : un lien émulé (voir le début du module) ; link : FAT32 n'en a pas.
        88 | 266 => {
            exiger(p, DROIT_ECRIRE).map_err(errno)?;
            let cible = chaine(&e, a[0])?;
            let (dossier, adresse) = if n == 88 { (ICI, a[1]) } else { (a[1], a[2]) };
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            modifiable(&c)?;
            if nature(p, &c).is_ok() {
                return Err(-EEXIST);
            }
            if cible.is_empty() || cible.len() > 1000 {
                return Err(if cible.is_empty() { -ENOENT } else { -ENAMETOOLONG });
            }
            let (volume, c) = ici(resoudre_pour(p, &c))?;
            volume.ecrire(&c, &[LIEN, cible.as_bytes()].concat()).map(|_| 0).map_err(|x| errno(erreur_fat(x)))
        }
        86 | 265 => Err(-EPERM),
        // chmod, fchmod, fchmodat, chown… : FAT32 ne garde ni droits ni propriétaire (accepté, sans effet).
        90 | 92 | 94 | 260 | 268 => {
            let (dossier, adresse) = if n >= 260 { (a[0], a[1]) } else { (ICI, a[0]) };
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            ici(decrire(p, &c)).map(|_| 0)
        }
        91 | 93 => objet(p, a[0]).map(|_| 0),
        // utime, utimes, futimesat, utimensat : la date de dernière écriture.
        132 | 235 | 261 | 280 => {
            exiger(p, DROIT_ECRIRE).map_err(errno)?;
            let (dossier, adresse, dates) = if n >= 261 { (a[0], a[1], a[2]) } else { (ICI, a[0], a[1]) };
            if adresse == 0 {
                return objet(p, dossier).map(|_| 0);
            }
            let c = chemin_a(p, dossier, &chaine(&e, adresse)?)?;
            let c = if n == 280 && a[3] & 0x100 != 0 { c } else { suivre(p, c)? };
            ici(decrire(p, &c))?;
            if special(&c).is_some() || est_tty(&c) || modifiable(&c).is_err() {
                return Ok(0);
            }
            // Maintenant (pas de dates, UTIME_NOW), inchangée (UTIME_OMIT), ou la seconde date donnée.
            let date = if dates == 0 {
                Some(crate::fat::maintenant_fat())
            } else if n == 132 {
                Some(vers_date_fat(lire_u64(&e, dates + 8)? as i64))
            } else {
                match lire_u64(&e, dates + 24)? {
                    0x3FFF_FFFF if n == 280 => Some(crate::fat::maintenant_fat()),
                    0x3FFF_FFFE if n == 280 => None,
                    _ => Some(vers_date_fat(lire_u64(&e, dates + 16)? as i64)),
                }
            };
            let (volume, c) = ici(resoudre_pour(p, &c))?;
            match date {
                Some(d) if c != "/" => volume.dater(&c, d).map(|_| 0).map_err(|x| errno(erreur_fat(x))),
                _ => Ok(0),
            }
        }
        // fsync, fdatasync ; sync, syncfs
        74 | 75 => {
            if let Objet::Fichier(f) = objet(p, a[0])? {
                let dans_maison = {
                    let mut f = f.prendre();
                    ici(f.enregistrer())?;
                    matches!((&f.vers, &p.maison), (Vers::Volume(v), Some(m)) if m.est(v))
                };
                if dans_maison {
                    ici(p.maison.as_ref().unwrap().attendre_rangee(p))?;
                }
            }
            Ok(0)
        }
        162 | 306 => {
            if let Some(m) = &p.maison {
                ici(m.attendre_rangee(p))?;
            }
            Ok(0)
        }
        // statfs, fstatfs
        137 | 138 => {
            let c = if n == 137 {
                suivre(p, chemin(l, &chaine(&e, a[0])?))?
            } else {
                match objet(p, a[0])? {
                    Objet::Dossier(d) => d.prendre().chemin.clone(),
                    Objet::Fichier(_) => String::from("/SYSTEME"),
                    _ => return Err(-ENOSYS),
                }
            };
            ici(decrire(p, &c))?;
            ecrire(&e, a[1], &statfs(p, &c)?).map(|_| 0)
        }
        // ftruncate
        77 => {
            let Objet::Fichier(f) = objet(p, a[0])? else { return Err(-EINVAL) };
            let mut f = f.prendre();
            if !f.ecriture || a[1] > u64::from(u32::MAX) {
                return Err(-EINVAL);
            }
            let n = a[1] as usize;
            let avant = f.donnees.len();
            if n != avant {
                if f.donnees.try_reserve(n.saturating_sub(avant)).is_err() {
                    return Err(-ENOMEM);
                }
                f.donnees.resize(n, 0);
                f.modifie = true;
            }
            Ok(0)
        }
        // ioctl : FIONCLEX, FIOCLEX, FIONBIO, FIONREAD ; les terminaux.
        16 => {
            let o = objet(p, a[0])?;
            let op = a[1] & 0xFFFF_FFFF;
            match (op, &o) {
                (0x5450 | 0x5451, _) => {
                    l.marquer(a[0] as i64, op == 0x5451);
                    return Ok(0);
                }
                (0x5421, _) if let Some(x) = non_bloquant(&o) => {
                    let mut v = [0u8; 4];
                    if !e.lire(a[2], &mut v) {
                        return Err(-EFAULT);
                    }
                    x.store(v != [0; 4], Ordering::Relaxed);
                    return Ok(0);
                }
                (0x541B, Objet::PriseLx(_) | Objet::Tube(_)) => {
                    let v = match &o {
                        Objet::PriseLx(x) => x.a_lire(),
                        Objet::Tube(b) => b.tube.octets.prendre().len(),
                        _ => 0,
                    };
                    return ecrire(&e, a[2], &(v as u32).to_le_bytes()).map(|_| 0);
                }
                _ => {}
            }
            let Objet::Terminal(b) = o else { return Err(-ENOTTY) };
            let mut d = vec![0u8; terminal::octets_lus(op)];
            if !d.is_empty() && !e.lire(a[2], &mut d) {
                return Err(-EFAULT);
            }
            match terminal::ioctl(p, &b.t, op, a[2], &d) {
                Some(terminal::Reponse::Rien) => Ok(0),
                Some(terminal::Reponse::Octets(v)) => ecrire(&e, a[2], &v).map(|_| 0),
                None => Err(-ENOTTY),
            }
        }
        // poll, ppoll
        7 | 271 => {
            let nombre = a[1].min(1024) as usize;
            let mut d = vec![0u8; 8 * nombre];
            if !e.lire(a[0], &mut d) {
                return Err(-EFAULT);
            }
            let delai = if n == 7 {
                u64::try_from(a[2] as i32).unwrap_or(u64::MAX)
            } else if a[2] == 0 {
                u64::MAX
            } else {
                (lire_temps(&e, a[2])?.max(0) as u64).div_ceil(1_000_000)
            };
            let demandes: Vec<(i32, i16)> =
                d.chunks_exact(8).map(|x| (i32::from_le_bytes(x[..4].try_into().unwrap()), i16::from_le_bytes([x[4], x[5]]))).collect();
            let rendus = attendre_prets(p, &demandes, delai)?;
            for (i, r) in rendus.iter().enumerate() {
                ecrire(&e, a[0] + 8 * i as u64 + 6, &r.to_le_bytes())?;
            }
            Ok(rendus.iter().filter(|r| **r != 0).count() as i64)
        }
        // select, pselect6 : les mêmes attentes, demandées par trois ensembles de bits.
        23 | 270 => {
            let nombre = a[0].min(1024) as usize;
            let octets = nombre.div_ceil(64) * 8;
            let delai = if a[4] == 0 {
                u64::MAX
            } else {
                let (s, reste) = (lire_u64(&e, a[4])?, lire_u64(&e, a[4] + 8)?);
                s.saturating_mul(1000).saturating_add(reste.div_ceil(if n == 23 { 1000 } else { 1_000_000 }))
            };
            let mut ensembles = [vec![0u8; octets], vec![0u8; octets], vec![0u8; octets]];
            for (i, x) in ensembles.iter_mut().enumerate() {
                if a[1 + i] != 0 && !e.lire(a[1 + i], x) {
                    return Err(-EFAULT);
                }
            }
            const SENS: [i16; 3] = [1, 4, 2];
            let voulu = |fd: usize| (0..3).filter(|&k| ensembles[k][fd / 8] & (1 << (fd % 8)) != 0).fold(0, |v, k| v | SENS[k]);
            let demandes: Vec<(i32, i16)> = (0..nombre).filter(|&fd| voulu(fd) != 0).map(|fd| (fd as i32, voulu(fd))).collect();
            let rendus = attendre_prets(p, &demandes, delai)?;
            if rendus.iter().any(|r| r & 0x20 != 0) {
                return Err(-EBADF);
            }
            let mut sortie = [vec![0u8; octets], vec![0u8; octets], vec![0u8; octets]];
            let mut total = 0;
            for (&(fd, voulu), &r) in demandes.iter().zip(&rendus) {
                // Un bout fermé se lit (fin) et s'écrit (erreur) sans attendre.
                let r = if r & 0x18 != 0 { r | 5 } else { r };
                for k in 0..3 {
                    if voulu & r & SENS[k] != 0 {
                        sortie[k][fd as usize / 8] |= 1 << (fd % 8);
                        total += 1;
                    }
                }
            }
            for (i, x) in sortie.iter().enumerate() {
                if a[1 + i] != 0 {
                    ecrire(&e, a[1 + i], x)?;
                }
            }
            Ok(total)
        }
        // fcntl, dup, dup2, dup3
        72 => match a[1] {
            // F_DUPFD, F_DUPFD_CLOEXEC : le plus petit numéro libre à partir de a[2].
            0 | 1030 => {
                let o = objet(p, a[0])?;
                let fd = ajouter_depuis(p, o, a[2] as usize)?;
                l.marquer(fd, a[1] == 1030);
                Ok(fd)
            }
            1 => {
                objet(p, a[0])?;
                Ok(i64::from(l.fermer_exec.prendre().contains(&(a[0] as usize))))
            }
            2 => {
                objet(p, a[0])?;
                l.marquer(a[0] as i64, a[2] & 1 != 0);
                Ok(0)
            }
            // F_GETFL, F_SETFL : O_NONBLOCK, pour les prises et les tubes.
            3 => {
                let o = objet(p, a[0])?;
                Ok(2 | non_bloquant(&o).map_or(0, |x| i64::from(x.load(Ordering::Relaxed)) * prises::O_NONBLOCK as i64))
            }
            4 => {
                if let Some(x) = non_bloquant(&objet(p, a[0])?) {
                    x.store(a[2] & prises::O_NONBLOCK != 0, Ordering::Relaxed);
                }
                Ok(0)
            }
            5..=7 => verrous::fcntl(p, &e, &objet(p, a[0])?, a[1], a[2]),
            _ => Err(-EINVAL),
        },
        // setxattr… fremovexattr : FAT32 n'a pas d'attributs étendus (`EOPNOTSUPP`).
        188..=199 => Err(-95),
        73 => verrous::flock(p, &objet(p, a[0])?, a[1]),
        32 => {
            let o = objet(p, a[0])?;
            let fd = ajouter_depuis(p, o, 0)?;
            l.marquer(fd, false);
            Ok(fd)
        }
        33 | 292 => {
            let o = objet(p, a[0])?;
            let n2 = a[1] as usize;
            if n2 >= super::OBJETS_MAX {
                return Err(-EBADF);
            }
            if a[0] == a[1] {
                return if n == 33 { Ok(n2 as i64) } else { Err(-EINVAL) };
            }
            let ancien = {
                let mut t = p.objets.prendre();
                if t.len() <= n2 {
                    t.resize(n2 + 1, None);
                }
                t[n2].replace(o)
            };
            if let Some(o) = &ancien {
                verrous::ferme(p, o);
            }
            drop(ancien);
            l.marquer(n2 as i64, n == 292 && a[2] & O_CLOEXEC != 0);
            Ok(n2 as i64)
        }
        // pipe, pipe2
        22 | 293 => {
            let tube = Arc::new(Tube { octets: Verrou::new(VecDeque::new()), lecteurs: AtomicU32::new(1), ecrivains: AtomicU32::new(1), signal: Signal::new() });
            let sans_attendre = n == 293 && a[1] & prises::O_NONBLOCK != 0;
            let lecture = ici(p.ajouter(Objet::Tube(Arc::new(BoutTube::new(tube.clone(), false, sans_attendre)))))?;
            let ecriture = match p.ajouter(Objet::Tube(Arc::new(BoutTube::new(tube, true, sans_attendre)))) {
                Ok(x) => x,
                Err(x) => {
                    p.objets.prendre()[lecture as usize] = None;
                    return Err(errno(x));
                }
            };
            let fermer = n == 293 && a[1] & O_CLOEXEC != 0;
            l.marquer(lecture, fermer);
            l.marquer(ecriture, fermer);
            let mut b = [0u8; 8];
            b[..4].copy_from_slice(&(lecture as u32).to_le_bytes());
            b[4..].copy_from_slice(&(ecriture as u32).to_le_bytes());
            ecrire(&e, a[0], &b).map(|_| 0)
        }
        // fork, vfork (une copie), wait4
        57 | 58 => fork(p, &e, cadre),
        61 => wait4(p, &e, a),
        // setpgid(pid, groupe), getpgrp, setsid, getpgid(pid), getsid
        109 => {
            let c = if a[0] == 0 || a[0] == p.pid {
                p.clone()
            } else {
                super::chercher(a[0]).filter(|c| c.parent.load(Ordering::Relaxed) == p.pid && c.linux.is_some()).ok_or(-ESRCH)?
            };
            let g = if a[1] == 0 { c.pid } else { a[1] };
            c.linux.as_ref().unwrap().groupe.store(g, Ordering::Relaxed);
            Ok(0)
        }
        112 => {
            l.groupe.store(p.pid, Ordering::Relaxed);
            l.session.store(p.pid, Ordering::Relaxed);
            *l.terminal.prendre() = None;
            Ok(p.pid as i64)
        }
        111 => Ok(groupe(p) as i64),
        121 | 124 => {
            let de = if n == 121 { groupe } else { session };
            if a[0] == 0 || a[0] == p.pid {
                return Ok(de(p) as i64);
            }
            let c = super::chercher(a[0]).filter(|c| c.linux.is_some()).ok_or(-ESRCH)?;
            Ok(de(&c) as i64)
        }
        95 => Ok(0o022),
        // mmap, mprotect, munmap, mremap, madvise, brk
        9 => mmap(p, &e, a),
        10 | 28 => Ok(0),
        11 => {
            let pages = a[1].div_ceil(PAGE);
            if e.retirer(a[0], pages) {
                p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
            }
            Ok(0)
        }
        25 => Err(if e.zone(a[0]).is_some() { -ENOMEM } else { -EFAULT }),
        12 => {
            let mut tas = l.tas.prendre();
            let (debut, fin) = *tas;
            if a[0] <= fin || a[0] > debut + TAS_MAX {
                if a[0] >= debut && a[0] <= fin {
                    tas.1 = a[0];
                }
                return Ok(tas.1 as i64);
            }
            let deja = fin.next_multiple_of(PAGE);
            let voulu = a[0].next_multiple_of(PAGE);
            if voulu > deja && e.projeter_fixe(deja, (voulu - deja) / PAGE, true, false).is_none() {
                return Ok(fin as i64);
            }
            p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
            tas.1 = a[0];
            Ok(a[0] as i64)
        }
        // rt_sigaction(signal, nouvelle, ancienne, 8)
        13 => {
            let s = a[0];
            if !(1..=64).contains(&s) || ((s == SIGKILL || s == SIGSTOP) && a[1] != 0) {
                return Err(-EINVAL);
            }
            let nouvelle = if a[1] != 0 {
                let mut b = [0u8; 32];
                if !e.lire(a[1], &mut b) {
                    return Err(-EFAULT);
                }
                Some(Action { gestionnaire: u64_(&b, 0), drapeaux: u64_(&b, 8), restaurateur: u64_(&b, 16), masque: u64_(&b, 24) })
            } else {
                None
            };
            let ancienne = {
                let mut t = l.actions.prendre();
                let ancienne = t[s as usize - 1];
                if let Some(x) = nouvelle {
                    t[s as usize - 1] = x;
                }
                ancienne
            };
            if a[2] != 0 {
                let mut b = [0u8; 32];
                for (i, v) in [ancienne.gestionnaire, ancienne.drapeaux, ancienne.restaurateur, ancienne.masque].iter().enumerate() {
                    b[8 * i..8 * i + 8].copy_from_slice(&v.to_le_bytes());
                }
                ecrire(&e, a[2], &b)?;
            }
            Ok(0)
        }
        // rt_sigprocmask(comment, nouveau, ancien) : bloquer, débloquer, remplacer.
        14 => {
            let ancien = t.masque_linux.load(Ordering::Relaxed);
            if a[1] != 0 {
                let m = lire_u64(&e, a[1])?;
                let nouveau = match a[0] {
                    0 => ancien | m,
                    1 => ancien & !m,
                    2 => m,
                    _ => return Err(-EINVAL),
                };
                t.masque_linux.store(nouveau & !IMBLOCABLES, Ordering::Relaxed);
            }
            if a[2] != 0 {
                ecrire(&e, a[2], &ancien.to_le_bytes())?;
            }
            Ok(0)
        }
        // rt_sigpending
        127 => {
            let m = l.en_attente.load(Ordering::Acquire) & t.masque_linux.load(Ordering::Relaxed);
            ecrire(&e, a[0], &m.to_le_bytes()).map(|_| 0)
        }
        // rt_sigsuspend(masque) : ce masque le temps d'attendre un signal ; l'ancien revient après son
        // gestionnaire (il est gardé dans son cadre).
        130 => {
            let m = lire_u64(&e, a[0])?;
            let ancien = t.masque_linux.swap(m & !IMBLOCABLES, Ordering::Relaxed);
            let rien = Signal::new();
            let r = attendre_sur(p, &rien, u64::MAX, || false);
            if prochain(l, t.masque_linux.load(Ordering::Relaxed)).is_some() {
                t.masque_rendu.store(ancien, Ordering::Relaxed);
            } else {
                t.masque_linux.store(ancien, Ordering::Relaxed);
            }
            ici(r)?;
            Err(-EINTR)
        }
        // pause : jusqu'à un signal.
        34 => {
            let rien = Signal::new();
            ici(attendre_sur(p, &rien, u64::MAX, || false))?;
            Err(-EINTR)
        }
        // getitimer, alarm, setitimer (temps réel seulement)
        36 | 38 if a[0] != 0 => Err(-EINVAL),
        36 | 37 | 38 => {
            let (reste, pas) = match n {
                36 => alarmes::lire(p),
                37 => alarmes::poser(p, (a[0] & 0xFFFF_FFFF) * 1_000_000_000, 0),
                _ => {
                    // `struct itimerval` : l'intervalle puis l'échéance, en secondes et microsecondes.
                    let duree = |i: u64| Ok::<_, i64>(lire_u64(&e, a[1] + i)?.saturating_mul(1_000_000).saturating_add(lire_u64(&e, a[1] + i + 8)?).saturating_mul(1000));
                    let (pas, dans) = if a[1] != 0 { (duree(0)?, duree(16)?) } else { (0, 0) };
                    alarmes::poser(p, dans, pas)
                }
            };
            if n == 37 {
                return Ok(reste.div_ceil(1_000_000_000) as i64);
            }
            let sortie = if n == 36 { a[1] } else { a[2] };
            if sortie != 0 {
                let mut b = [0u8; 32];
                for (i, v) in [pas, reste].into_iter().enumerate() {
                    let us = v.div_ceil(1000);
                    b[16 * i..16 * i + 8].copy_from_slice(&(us / 1_000_000).to_le_bytes());
                    b[16 * i + 8..16 * i + 16].copy_from_slice(&(us % 1_000_000).to_le_bytes());
                }
                ecrire(&e, sortie, &b)?;
            }
            Ok(0)
        }
        131 => {
            if a[1] != 0 {
                let mut s = [0u8; 24];
                s[8..12].copy_from_slice(&2u32.to_le_bytes());
                ecrire(&e, a[1], &s)?;
            }
            Ok(0)
        }
        // kill(pid, signal) : un processus (pid > 0), son groupe (0 : le sien, -g : le groupe g).
        62 => {
            let (cible, s) = (a[0] as i64, a[1]);
            if s > 64 {
                return Err(-EINVAL);
            }
            let cibles: Vec<Arc<Processus>> = if cible > 0 {
                super::chercher(cible as u64).filter(|c| !c.fini.load(Ordering::Acquire)).into_iter().collect()
            } else if cible == 0 {
                membres(groupe(p))
            } else if cible == -1 {
                return Err(-EPERM);
            } else {
                membres(cible.unsigned_abs())
            };
            if cibles.is_empty() {
                return Err(-ESRCH);
            }
            for c in &cibles {
                envoyer(c, s as u32);
            }
            Ok(0)
        }
        // tkill, tgkill : un fil de ce processus (le processus le reçoit).
        200 | 234 => {
            let s = if n == 234 { a[2] } else { a[1] };
            if s > 64 {
                return Err(-EINVAL);
            }
            envoyer(p, s as u32);
            Ok(0)
        }
        // Fils : clone, exit, exit_group, set_tid_address, futex, gettid, set_robust_list
        56 => clone(p, &e, a, cadre),
        60 => {
            fin_fil(&e);
            if p.fils.load(Ordering::Acquire) == 1 {
                p.mourir(a[0] as i64 & 0xFF);
            }
            Err(FIN_DU_FIL)
        }
        231 => {
            p.mourir(a[0] as i64 & 0xFF);
            Err(FIN_DU_FIL)
        }
        218 => {
            t.fin_tid.store(a[0], Ordering::Relaxed);
            Ok(t.id as i64)
        }
        202 => futex(p, &e, a),
        186 => Ok(t.id as i64),
        273 => Ok(0),
        // arch_prctl
        158 => match a[0] {
            0x1002 => {
                if a[1] >= FIN_UTILISATEUR {
                    return Err(-EPERM);
                }
                t.fs.store(a[1], Ordering::Relaxed);
                unsafe { cpu::ecrire_msr(cpu::MSR_FS_BASE, a[1]) };
                Ok(0)
            }
            0x1003 => ecrire(&e, a[1], &t.fs.load(Ordering::Relaxed).to_le_bytes()).map(|_| 0),
            _ => Err(-EINVAL),
        },
        // Le processus et la machine.
        39 => Ok(p.pid as i64),
        110 => Ok(p.parent.load(Ordering::Relaxed) as i64),
        102 | 104 | 107 | 108 => Ok(0),
        // setuid, setgid… : il n'y a qu'un utilisateur, aucun droit n'en dépend.
        105 | 106 | 113 | 114 | 115 | 116 | 117 | 119 | 122 | 123 => Ok(0),
        118 | 120 => {
            for x in &a[..3] {
                ecrire(&e, *x, &[0; 4])?;
            }
            Ok(0)
        }
        // getpriority (20 moins la priorité), setpriority
        140 => Ok(20),
        141 => Ok(0),
        // prctl : PR_SET_NAME, PR_GET_NAME
        157 => match a[0] {
            15 => {
                let mut b = [0u8; 16];
                if !e.lire(a[1], &mut b) {
                    return Err(-EFAULT);
                }
                let nom = b.split(|&x| x == 0).next().unwrap_or(&[]);
                l.ligne.prendre().nom = String::from_utf8_lossy(nom).into_owned();
                Ok(0)
            }
            16 => {
                let mut b = [0u8; 16];
                let nom = l.ligne.prendre().nom.clone();
                let k = nom.len().min(15);
                b[..k].copy_from_slice(&nom.as_bytes()[..k]);
                ecrire(&e, a[1], &b).map(|_| 0)
            }
            _ => Err(-EINVAL),
        },
        // getrusage, times : temps de calcul (le sien, celui de ses enfants attendus).
        98 => {
            let ns = if a[0] as i32 == -1 { &p.temps_enfants } else { &p.temps };
            ecrire(&e, a[1], &rusage(ns.load(Ordering::Relaxed))).map(|_| 0)
        }
        100 => {
            if a[0] != 0 {
                let mut b = [0u8; 32];
                b[..8].copy_from_slice(&proc::centiemes(p.temps.load(Ordering::Relaxed)).to_le_bytes());
                b[16..24].copy_from_slice(&proc::centiemes(p.temps_enfants.load(Ordering::Relaxed)).to_le_bytes());
                ecrire(&e, a[0], &b)?;
            }
            Ok(proc::centiemes(horloge::ns()) as i64)
        }
        // sysinfo
        99 => {
            let mut b = [0u8; 112];
            let (libres, total) = memoire::bilan();
            let mut mettre = |i: usize, v: u64| b[i..i + 8].copy_from_slice(&v.to_le_bytes());
            mettre(0, horloge::ns() / 1_000_000_000);
            for (i, x) in taches::CHARGE.iter().enumerate() {
                mettre(8 + 8 * i, x.load(Ordering::Relaxed) << 5);
            }
            mettre(32, total * PAGE);
            mettre(40, libres * PAGE);
            mettre(80, super::PROCESSUS.prendre().len() as u64);
            mettre(104, 1);
            ecrire(&e, a[0], &b).map(|_| 0)
        }
        24 => {
            taches::ceder();
            Ok(0)
        }
        63 => {
            let mut u = [0u8; 390];
            for (i, champ) in ["Linux", "voxelasm", proc::VERSION, "#1 VoxelAsm (compatibilite Linux)", "x86_64", "(none)"].iter().enumerate() {
                u[65 * i..65 * i + champ.len()].copy_from_slice(champ.as_bytes());
            }
            ecrire(&e, a[0], &u).map(|_| 0)
        }
        204 => {
            if a[1] < 8 {
                return Err(-EINVAL);
            }
            let n = coeurs::nombre().min(64);
            let masque = if n == 64 { u64::MAX } else { (1u64 << n) - 1 };
            ecrire(&e, a[2], &masque.to_le_bytes())?;
            Ok(8)
        }
        97 | 302 => {
            let (ressource, ancienne) = if n == 97 { (a[0], a[1]) } else { (a[1], a[3]) };
            if ancienne != 0 {
                let v = match ressource {
                    3 => PILE_PAGES * PAGE,
                    7 => super::OBJETS_MAX as u64,
                    _ => u64::MAX,
                };
                let mut b = [0u8; 16];
                b[..8].copy_from_slice(&v.to_le_bytes());
                b[8..].copy_from_slice(&v.to_le_bytes());
                ecrire(&e, ancienne, &b)?;
            }
            Ok(0)
        }
        318 => {
            let n = a[1].min(1 << 20) as usize;
            let d: Vec<u8> = (0..n.div_ceil(8)).flat_map(|_| cpu::aleatoire().to_le_bytes()).take(n).collect();
            ecrire(&e, a[0], &d)?;
            Ok(n as i64)
        }
        // Le temps : clock_gettime, clock_getres, gettimeofday, time, nanosleep, clock_nanosleep
        228 => {
            let ns = if matches!(a[0], 0 | 5 | 8 | 11) { ns_reel() } else { horloge::ns() as i64 };
            ecrire(&e, a[1], &temps(ns)).map(|_| 0)
        }
        229 => {
            if a[1] != 0 {
                ecrire(&e, a[1], &temps(1))?;
            }
            Ok(0)
        }
        96 => {
            let ns = ns_reel();
            let mut b = [0u8; 16];
            b[..8].copy_from_slice(&(ns / 1_000_000_000).to_le_bytes());
            b[8..].copy_from_slice(&((ns % 1_000_000_000) / 1000).to_le_bytes());
            ecrire(&e, a[0], &b).map(|_| 0)
        }
        201 => {
            let s = ns_reel() / 1_000_000_000;
            if a[0] != 0 {
                ecrire(&e, a[0], &s.to_le_bytes())?;
            }
            Ok(s)
        }
        35 => dormir(p, &e, lire_temps(&e, a[0])?, a[1]),
        230 => {
            let t = lire_temps(&e, a[2])?;
            let reste = if a[1] & 1 == 0 {
                t
            } else if matches!(a[0], 0 | 5 | 8 | 11) {
                t - ns_reel()
            } else {
                t - horloge::ns() as i64
            };
            dormir(p, &e, reste, if a[1] & 1 == 0 { a[3] } else { 0 })
        }
        // readlink, readlinkat
        89 | 267 => {
            let (dossier, c, tampon, taille) = if n == 89 { (ICI, a[0], a[1], a[2]) } else { (a[0], a[1], a[2], a[3]) };
            let c = chemin_a(p, dossier, &chaine(&e, c)?)?;
            // L'entrée standard… : le nom de ce qui est ouvert.
            let c = match objet_nomme(p, &c) {
                Some(fd) => format!("{RACINE}/proc/self/fd/{fd}"),
                None => c,
            };
            match lien(p, &c) {
                Some(cible) => {
                    let k = cible.len().min(taille as usize);
                    ecrire(&e, tampon, &cible.as_bytes()[..k])?;
                    Ok(k as i64)
                }
                None => {
                    ici(nature(p, &c))?;
                    Err(-EINVAL)
                }
            }
        }
        _ => {
            if l.inconnus.prendre().insert(n) {
                crate::journal!("Linux : processus {} ({}) : appel système {} pas pris en charge\n", p.pid, p.nom, n);
            }
            Err(-ENOSYS)
        }
    }
}

/// Ce qu'un objet permet sans attendre, parmi `voulu` (bits de `poll` : 1 lire, 4 écrire), avec 8 (erreur) et
/// 0x10 (bout fermé).
fn pret(o: &Objet, voulu: i16) -> i16 {
    let (lire, ecrire, ferme) = match o {
        Objet::PriseLx(x) => return x.pret(voulu),
        Objet::Epoll(x) => (x.pret(), false, false),
        Objet::Evenement(x) => {
            let (lire, ecrire) = x.pret();
            (lire, ecrire, false)
        }
        Objet::Terminal(b) if !b.maitre => b.t.pret(),
        Objet::Tube(b) => {
            let n = b.tube.octets.prendre().len();
            if b.ecriture {
                let ferme = b.tube.lecteurs.load(Ordering::Acquire) == 0;
                return if ferme { voulu & 4 | 8 } else if n < TUBE_MAX { voulu & 4 } else { 0 };
            }
            (n > 0, false, b.tube.ecrivains.load(Ordering::Acquire) == 0)
        }
        Objet::Canal(b) => {
            let ferme = !b.canal.ouverts[1 - b.cote].load(Ordering::Acquire);
            (ferme || !b.reste.prendre().is_empty() || !b.canal.files[b.cote].prendre().is_empty(), true, ferme)
        }
        _ => (true, true, false),
    };
    (voulu & (i16::from(lire) | i16::from(ecrire) << 2)) | i16::from(ferme) << 4
}

/// Attend (au plus `delai_ms`) qu'un de ces objets soit prêt ; rend ce que chacun permet (0x20 : pas ouvert).
fn attendre_prets(p: &Processus, demandes: &[(i32, i16)], delai_ms: u64) -> Result<Vec<i16>, i64> {
    let objets: Vec<Option<Result<Objet, i64>>> = demandes.iter().map(|d| (d.0 >= 0).then(|| p.objet(d.0 as u64))).collect();
    let etat = || -> Vec<i16> {
        objets
            .iter()
            .zip(demandes)
            .map(|(o, d)| match o {
                None => 0,
                Some(Err(_)) => 0x20,
                Some(Ok(o)) => pret(o, d.1),
            })
            .collect()
    };
    let quelque = || etat().iter().any(|r| *r != 0);
    // Un seul objet à attendre : son signal réveille aussitôt. Plusieurs : regardés toutes les 5 ms (et à chaque
    // trame reçue s'il y a une prise du réseau).
    let rien = Signal::new();
    let prise = objets.iter().flatten().flatten().any(|o| matches!(o, Objet::PriseLx(_) | Objet::Epoll(_) | Objet::Evenement(_)));
    let mut ouverts = objets.iter().flatten().flatten();
    let (signal, pas) = match (ouverts.next(), ouverts.next()) {
        (Some(Objet::Terminal(b)), None) => (b.t.signal(), u64::MAX),
        (Some(Objet::Tube(b)), None) => (&b.tube.signal, u64::MAX),
        (Some(Objet::Canal(b)), None) => (&b.canal.signal, u64::MAX),
        (None, _) => (&rien, u64::MAX),
        _ if prise => (&crate::reseau::CHANGE, 5),
        _ => (&rien, 5),
    };
    let fin = horloge::ns().saturating_add(delai_ms.saturating_mul(1_000_000));
    loop {
        let reste = fin.saturating_sub(horloge::ns()).div_ceil(1_000_000);
        if ici(attendre_sur(p, signal, reste.min(pas), quelque))? || reste <= pas {
            return Ok(etat());
        }
    }
}

/// `open` : lecture, écriture (vide le fichier avec `O_TRUNC`, ou s'il n'existait pas avec `O_CREAT`), ajout
/// (`O_APPEND`) ; un dossier s'ouvre pour `getdents64`.
fn ouvrir(p: &Processus, c: &str, drapeaux: u64) -> Result<i64, i64> {
    const O_CREAT: u64 = 0x40;
    const O_EXCL: u64 = 0x80;
    const O_DIRECTORY: u64 = 0x1_0000;
    let acces = drapeaux & 3;
    let existe = match decrire(p, c) {
        // On se relie à une prise, on ne l'ouvre pas.
        Ok(f) if f.mode == S_IFSOCK => return Err(if drapeaux & O_EXCL != 0 { -EEXIST } else { -ENXIO }),
        Ok(f) => Some((!f.dossier()).then_some(f.taille)),
        Err(x) if x == -appels::EINTROUVABLE => None,
        Err(x) => return Err(errno(x)),
    };
    if existe.is_some() && drapeaux & O_CREAT != 0 && drapeaux & O_EXCL != 0 {
        return Err(-EEXIST);
    }
    let o = match existe {
        Some(None) => {
            if acces != 0 {
                return Err(-EISDIR);
            }
            let mut entrees = vec![(String::from("."), true), (String::from(".."), true)];
            if let Some(v) = proc::voir(p, c) {
                let Vu::Dossier(v) = ici(v)? else { return Err(-ENOTDIR) };
                entrees.extend(v);
            } else {
                let (volume, c2) = resoudre_pour(p, c).map_err(errno)?;
                for x in volume.lister(&c2).map_err(|x| errno(erreur_fat(x)))?.iter().filter(|x| !x.cache()) {
                    entrees.push((x.nom.clone(), x.dossier));
                }
                if c.strip_prefix(RACINE) == Some("/etc") {
                    entrees.push((String::from("resolv.conf"), false));
                }
                if c == RACINE {
                    for n in proc::RACINE_EN_PLUS.into_iter().chain(p.maison.is_some().then_some(&MAISON[1..])) {
                        if !entrees.iter().any(|x| x.0 == n) {
                            entrees.push((String::from(n), true));
                        }
                    }
                }
            }
            Objet::Dossier(Arc::new(Exclusif::new(Dossier { chemin: String::from(c), entrees, suivante: 0 })))
        }
        _ if drapeaux & O_DIRECTORY != 0 => return Err(if existe.is_none() { -ENOENT } else { -ENOTDIR }),
        None if drapeaux & O_CREAT == 0 => return Err(-ENOENT),
        Some(Some(_)) if let Some(v) = proc::voir(p, c) => {
            let Vu::Texte(donnees) = ici(v)? else { return Err(-ELOOP) };
            if acces != 0 {
                return Err(-EACCES);
            }
            Objet::Fichier(Arc::new(Exclusif::new(Fichier { vers: Vers::Rien, chemin: String::from(c), donnees, position: 0, ecriture: false, modifie: false })))
        }
        _ if acces == 0 && existe.is_some() => ouvrir_fichier(p, c, LECTURE).map_err(errno)?,
        // Un nouveau fichier existe dès son ouverture, pas seulement à sa fermeture.
        None => {
            modifiable(c)?;
            ici(exiger(p, DROIT_ECRIRE))?;
            let (volume, c2) = ici(resoudre_pour(p, c))?;
            volume.ecrire(&c2, &[]).map_err(|x| errno(erreur_fat(x)))?;
            let o = ouvrir_fichier(p, c, ECRITURE).map_err(errno)?;
            if let Objet::Fichier(f) = &o {
                let mut f = f.prendre();
                (f.modifie, f.ecriture) = (false, acces != 0);
            }
            o
        }
        Some(Some(_)) if drapeaux & O_TRUNC != 0 => ouvrir_fichier(p, c, ECRITURE).map_err(errno)?,
        Some(Some(_)) => {
            let o = ouvrir_fichier(p, c, AJOUT).map_err(errno)?;
            if drapeaux & O_APPEND == 0
                && let Objet::Fichier(f) = &o
            {
                f.prendre().position = 0;
            }
            o
        }
    };
    p.ajouter(o).map_err(errno)
}

/// `mmap` : mémoire anonyme (à une place choisie, ou fixée) ou copie d'un fichier.
fn mmap(p: &Processus, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    const MAP_FIXED: u64 = 0x10;
    const MAP_ANONYMOUS: u64 = 0x20;
    const MAP_FIXED_NOREPLACE: u64 = 0x10_0000;
    let (adresse, longueur, protection, drapeaux) = (a[0], a[1], a[2], a[3]);
    if longueur == 0 || longueur > 1 << 36 {
        return Err(-EINVAL);
    }
    let pages = longueur.div_ceil(PAGE);
    let v = if drapeaux & (MAP_FIXED | MAP_FIXED_NOREPLACE) != 0 {
        if adresse % PAGE != 0 || adresse < PAGE {
            return Err(-EINVAL);
        }
        e.projeter_fixe(adresse, pages, true, protection & 4 != 0).ok_or(-ENOMEM)?;
        // Ce qui était là est remplacé : à zéro.
        ecrire(e, adresse, &vec![0u8; (pages * PAGE) as usize])?;
        adresse
    } else {
        e.reserver(pages, None).ok_or(-ENOMEM)?
    };
    p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
    if drapeaux & MAP_ANONYMOUS == 0 {
        let Objet::Fichier(f) = objet(p, a[4])? else { return Err(-EBADF) };
        let f = f.prendre();
        let debut = (a[5] as usize).min(f.donnees.len());
        let k = (longueur as usize).min(f.donnees.len() - debut);
        ecrire(e, v, &f.donnees[debut..debut + k])?;
    }
    Ok(v as i64)
}

/// `clone` : un fil du processus (`CLONE_VM | CLONE_THREAD`, comme `pthread_create`), qui repart après l'appel
/// avec 0 dans `rax`, sur sa pile et avec sa base FS (`CLONE_SETTLS`). Pas de nouveau processus.
fn clone(p: &Arc<Processus>, e: &Arc<Espace>, a: [u64; 6], cadre: &Cadre) -> Result<i64, i64> {
    const CLONE_VM: u64 = 0x100;
    const CLONE_THREAD: u64 = 0x1_0000;
    const CLONE_SETTLS: u64 = 0x8_0000;
    const CLONE_PARENT_SETTID: u64 = 0x10_0000;
    const CLONE_CHILD_CLEARTID: u64 = 0x20_0000;
    const CLONE_CHILD_SETTID: u64 = 0x100_0000;
    let drapeaux = a[0];
    if drapeaux & CLONE_VM == 0 {
        return fork(p, e, cadre);
    }
    if drapeaux & CLONE_THREAD == 0 {
        return Err(-ENOSYS);
    }
    let t = taches::courante();
    let mut c = *cadre;
    c.rax = 0;
    if a[1] != 0 {
        c.rsp = a[1];
    }
    let fs = if drapeaux & CLONE_SETTLS != 0 { a[4] } else { t.fs.load(Ordering::Relaxed) };
    let fin = if drapeaux & CLONE_CHILD_CLEARTID != 0 { a[3] } else { 0 };
    let mut tids = Vec::new();
    if drapeaux & CLONE_PARENT_SETTID != 0 {
        tids.push(a[2]);
    }
    if drapeaux & CLONE_CHILD_SETTID != 0 {
        tids.push(a[3]);
    }
    p.fils.fetch_add(1, Ordering::AcqRel);
    let masque = t.masque_linux.load(Ordering::Relaxed);
    Ok(taches::lancer_fil_cadre(p.clone(), e.clone(), c, fs, fin, &tids, masque) as i64)
}

// --- Tubes ------------------------------------------------------------------------------------------------------

/// `read` d'un objet (tubes et canaux ici : des flots d'octets ; le reste par le système).
fn lire_lx(p: &Processus, e: &Espace, o: Objet, adresse: u64, n: usize) -> Result<i64, i64> {
    match o {
        Objet::Tube(b) => {
            let v = tube_prendre(p, &b, n, b.non_bloquant.load(Ordering::Relaxed), false)?;
            ecrire(e, adresse, &v)?;
            Ok(v.len() as i64)
        }
        Objet::Evenement(x) => {
            if n < 8 {
                return Err(-EINVAL);
            }
            ecrire(e, adresse, &x.lire(p)?.to_le_bytes()).map(|_| 8)
        }
        Objet::PriseLx(x) => {
            let v = prises::recevoir(p, &x, n, 0)?.octets;
            ecrire(e, adresse, &v)?;
            Ok(v.len() as i64)
        }
        Objet::Canal(b) => canal_lire(p, e, &b, adresse, n),
        Objet::Terminal(b) if !b.maitre => {
            let v = terminal::lire(p, &b, n).map_err(|x| if x == -appels::EFERME { -EIO } else { errno(x) })?;
            ecrire(e, adresse, &v)?;
            Ok(v.len() as i64)
        }
        Objet::Special(Special::Nul) => Ok(0),
        Objet::Special(x) => {
            let n = n.min(1 << 16);
            let d: Vec<u8> = if matches!(x, Special::Zero | Special::Plein) {
                vec![0; n]
            } else {
                (0..n.div_ceil(8)).flat_map(|_| cpu::aleatoire().to_le_bytes()).take(n).collect()
            };
            ecrire(e, adresse, &d)?;
            Ok(n as i64)
        }
        o => ici(lire_objet(p, e, o, adresse, n)),
    }
}

/// `write` vers un objet (tubes et canaux ici ; le reste par le système). Plus personne pour lire : SIGPIPE.
fn ecrire_lx(p: &Processus, o: Objet, octets: Vec<u8>) -> Result<i64, i64> {
    let r = match o {
        Objet::Tube(b) => tube_ecrire(p, &b, &octets, b.non_bloquant.load(Ordering::Relaxed)),
        Objet::PriseLx(x) => prises::ecrire_prise(p, &x, &octets),
        Objet::Evenement(x) => match octets.first_chunk::<8>() {
            Some(v) => x.ecrire(p, u64::from_le_bytes(*v)).map(|_| 8),
            None => Err(-EINVAL),
        },
        Objet::Special(Special::Plein) => Err(-ENOSPC),
        Objet::Special(_) => Ok(octets.len() as i64),
        // Un terminal disparu : EIO, pas SIGPIPE (SIGHUP est déjà parti).
        Objet::Terminal(b) if !b.maitre => {
            terminal::ecrire(p, &b, &octets).map_err(|x| if x == -appels::EFERME { -EIO } else { errno(x) })?;
            Ok(octets.len() as i64)
        }
        Objet::Canal(b) => {
            let mut fait = 0;
            for morceau in octets.chunks(super::MESSAGE_MAX) {
                if let Err(x) = super::envoyer(p, &b, morceau.to_vec()) {
                    return if fait > 0 { Ok(fait as i64) } else { Err(errno(x)) }.inspect_err(|&x| sigpipe(p, x));
                }
                fait += morceau.len();
            }
            Ok(fait as i64)
        }
        o => ici(ecrire_objet(p, o, octets)),
    };
    r.inspect_err(|&x| sigpipe(p, x))
}

fn sigpipe(p: &Processus, x: i64) {
    if x == -EPIPE {
        envoyer(p, SIGPIPE);
    }
}

/// Lit un canal comme un flot d'octets : la fin d'un message trop long est gardée pour la lecture suivante ;
/// 0 quand l'autre bout est fermé, ou pour un message vide.
fn canal_lire(p: &Processus, e: &Espace, b: &super::Bout, adresse: u64, n: usize) -> Result<i64, i64> {
    let c = &b.canal;
    loop {
        let pris: Option<Vec<u8>> = {
            let mut r = b.reste.prendre();
            (!r.is_empty() || n == 0).then(|| {
                let k = n.min(r.len());
                r.drain(..k).collect()
            })
        };
        if let Some(v) = pris {
            ecrire(e, adresse, &v)?;
            return Ok(v.len() as i64);
        }
        if let Some(m) = c.files[b.cote].prendre().pop_front() {
            c.signal.signaler();
            // Un message vide : la fin du flot pour cette lecture (Ctrl-D d'un terminal).
            if m.is_empty() {
                return Ok(0);
            }
            b.reste.prendre().extend(m);
            continue;
        }
        if !c.ouverts[1 - b.cote].load(Ordering::Acquire) {
            return Ok(0);
        }
        let pret = || !c.files[b.cote].prendre().is_empty() || !c.ouverts[1 - b.cote].load(Ordering::Acquire);
        ici(attendre_sur(p, &c.signal, u64::MAX, pret))?;
    }
}

/// Prend ce qui attend dans le tube (au moins un octet : on attend qu'il en vienne, sauf `sans_attendre`) ; rien
/// quand plus personne n'écrit. `garder` : le laisse dans le tube.
fn tube_prendre(p: &Processus, b: &BoutTube, n: usize, sans_attendre: bool, garder: bool) -> Result<Vec<u8>, i64> {
    if b.ecriture {
        return Err(-EBADF);
    }
    let t = &b.tube;
    loop {
        let pris: Option<Vec<u8>> = {
            let mut o = t.octets.prendre();
            (!o.is_empty() || n == 0).then(|| {
                let k = n.min(o.len());
                if garder { o.iter().take(k).copied().collect() } else { o.drain(..k).collect() }
            })
        };
        if let Some(v) = pris {
            b.butees.lecture();
            t.signal.signaler();
            return Ok(v);
        }
        if t.ecrivains.load(Ordering::Acquire) == 0 {
            return Ok(Vec::new());
        }
        if sans_attendre {
            b.butees.lecture();
            // Arrivé entre-temps : la butée d'avant ne compterait pas.
            if t.octets.prendre().is_empty() {
                return Err(-EAGAIN);
            }
            continue;
        }
        attendre_sur(p, &t.signal, u64::MAX, || !t.octets.prendre().is_empty() || t.ecrivains.load(Ordering::Acquire) == 0).map_err(errno)?;
    }
}

/// Écrit tout dans le tube (en attendant de la place ; `sans_attendre` : ce qui tient) ; `EPIPE` si plus
/// personne ne lit.
fn tube_ecrire(p: &Processus, b: &BoutTube, octets: &[u8], sans_attendre: bool) -> Result<i64, i64> {
    if !b.ecriture {
        return Err(-EBADF);
    }
    let t = &b.tube;
    let mut fait = 0;
    while fait < octets.len() {
        if t.lecteurs.load(Ordering::Acquire) == 0 {
            return if fait > 0 { Ok(fait as i64) } else { Err(-EPIPE) };
        }
        let k = {
            let mut o = t.octets.prendre();
            let k = TUBE_MAX.saturating_sub(o.len()).min(octets.len() - fait);
            o.extend(&octets[fait..fait + k]);
            k
        };
        if k > 0 {
            fait += k;
            t.signal.signaler();
            continue;
        }
        if sans_attendre {
            b.butees.ecriture();
            return if fait > 0 { Ok(fait as i64) } else { Err(-EAGAIN) };
        }
        attendre_sur(p, &t.signal, u64::MAX, || t.octets.prendre().len() < TUBE_MAX || t.lecteurs.load(Ordering::Acquire) == 0)
            .map_err(errno)?;
    }
    Ok(fait as i64)
}

/// Place un objet au plus petit numéro libre à partir de `min`.
fn ajouter_depuis(p: &Processus, o: Objet, min: usize) -> Result<i64, i64> {
    if min >= super::OBJETS_MAX {
        return Err(-EINVAL);
    }
    let mut t = p.objets.prendre();
    if t.len() < min {
        t.resize(min, None);
    }
    if let Some(i) = (min..t.len()).find(|&i| t[i].is_none()) {
        t[i] = Some(o);
        return Ok(i as i64);
    }
    if t.len() >= super::OBJETS_MAX {
        return Err(-EMFILE);
    }
    t.push(Some(o));
    Ok(t.len() as i64 - 1)
}

// --- Processus ----------------------------------------------------------------------------------------------------

/// `fork` : un processus enfant, copie de celui-ci (espace recopié, mêmes objets), qui repart après l'appel avec
/// 0 dans `rax` ; rend son numéro.
fn fork(p: &Arc<Processus>, e: &Espace, cadre: &Cadre) -> Result<i64, i64> {
    let l = p.linux.as_ref().unwrap();
    let espace = e.copier().ok_or(-ENOMEM)?;
    let table = p.objets.prendre().clone();
    let enfant = super::creer(p.nom.clone(), p.pid, p.droits, &espace, table, Some(l.dupliquer(groupe(p), session(p))), p.maison.clone());
    let mut c = *cadre;
    c.rax = 0;
    let fs = taches::courante().fs.load(Ordering::Relaxed);
    let masque = taches::courante().masque_linux.load(Ordering::Relaxed);
    taches::lancer_fil_cadre(enfant.clone(), espace, c, fs, 0, &[], masque);
    Ok(enfant.pid as i64)
}

/// Le signal de Linux qui correspond à un signal du système (statut de `wait4`).
pub fn signal_linux(s: u32) -> u32 {
    match s {
        appels::SIGNAL_TUER => 9,
        appels::SIGNAL_MEMOIRE => 11,
        appels::SIGNAL_INSTRUCTION => 4,
        appels::SIGNAL_CALCUL => 8,
        _ => 15,
    }
}

/// `wait4(pid, *statut, options)` : attend la fin d'un enfant (ou son arrêt, sa reprise s'ils sont demandés) ;
/// `pid` > 0 : celui-là, -1 : n'importe lequel, 0 : de son groupe, -g : du groupe g.
fn wait4(p: &Arc<Processus>, e: &Espace, a: [u64; 6]) -> Result<i64, i64> {
    const WNOHANG: u64 = 1;
    const WUNTRACED: u64 = 2;
    const WCONTINUED: u64 = 8;
    let voulu = i64::from(a[0] as i32);
    let choisi = |c: &Processus| match voulu {
        -1 => true,
        0 => groupe(c) == groupe(p),
        v if v > 0 => c.pid == v as u64,
        v => groupe(c) == v.unsigned_abs(),
    };
    // Un arrêt ou une reprise à dire, si on le demande.
    let nouvelle = |c: &Processus| {
        let s = c.linux.as_ref().map_or(0, |x| x.a_dire.load(Ordering::Acquire));
        s != 0 && a[2] & (if s == REPRIS { WCONTINUED } else { WUNTRACED }) != 0
    };
    loop {
        let enfants: Vec<Arc<Processus>> = super::PROCESSUS
            .prendre()
            .values()
            .filter(|c| c.parent.load(Ordering::Relaxed) == p.pid && choisi(c))
            .cloned()
            .collect();
        if enfants.is_empty() {
            return Err(-ECHILD);
        }
        let dire = |c: &Processus, statut: u32| {
            if a[1] != 0 {
                ecrire(e, a[1], &statut.to_le_bytes())?;
            }
            Ok(c.pid as i64)
        };
        if let Some(c) = enfants.iter().find(|c| c.fini.load(Ordering::Acquire)) {
            super::PROCESSUS.prendre().remove(&c.pid);
            let temps = c.temps.load(Ordering::Relaxed) + c.temps_enfants.load(Ordering::Relaxed);
            p.temps_enfants.fetch_add(temps, Ordering::Relaxed);
            if a[3] != 0 {
                ecrire(e, a[3], &rusage(temps))?;
            }
            let code = c.code.load(Ordering::Acquire);
            let par_signal = c.linux.as_ref().map_or(0, |x| x.fin_signal.load(Ordering::Acquire));
            return dire(c, if par_signal != 0 { par_signal & 0x7F } else { ((code & 0xFF) << 8) as u32 });
        }
        if let Some(c) = enfants.iter().find(|c| nouvelle(c)) {
            let statut = c.linux.as_ref().unwrap().a_dire.swap(0, Ordering::AcqRel);
            return dire(c, statut);
        }
        if a[2] & WNOHANG != 0 {
            return Ok(0);
        }
        attendre_sur(p, &p.signal_enfants, u64::MAX, || enfants.iter().any(|c| c.fini.load(Ordering::Acquire) || nouvelle(c))).map_err(errno)?;
    }
}

/// Une liste de chaînes terminée par un pointeur nul (`argv`, `envp`).
fn liste(e: &Espace, adresse: u64) -> Result<Vec<String>, i64> {
    let mut v = Vec::new();
    if adresse == 0 {
        return Ok(v);
    }
    for i in 0..8192 {
        let x = lire_u64(e, adresse + 8 * i)?;
        if x == 0 {
            return Ok(v);
        }
        v.push(chaine(e, x)?);
    }
    Err(-E2BIG)
}

/// `execve(chemin, argv, envp)` : un autre programme Linux dans ce processus (nouvel espace, fil neuf, objets
/// `O_CLOEXEC` fermés). Un script (`#!interprète`) est lancé par son interprète. Rien ne change s'il échoue.
fn execve(p: &Arc<Processus>, a: [u64; 6]) -> Result<(), i64> {
    let e = taches::courante().espace.clone().unwrap();
    let l = p.linux.as_ref().unwrap();
    let demande = chaine(&e, a[0])?;
    let mut argv = liste(&e, a[1])?;
    let envp = liste(&e, a[2])?;
    drop(e);
    ici(exiger(p, DROIT_LIRE))?;
    let lire = |c: &str| -> Result<Vec<u8>, i64> {
        let (volume, f) = ici(resoudre_pour(p, c))?;
        volume.lire(&f).map_err(|x| errno(erreur_fat(x)))
    };
    let mut c = suivre(p, chemin(l, &demande))?;
    let mut d = lire(&c)?;
    if d.starts_with(b"#!") {
        let ligne = d[2..].split(|&b| b == b'\n').next().unwrap_or(&[]);
        let ligne = core::str::from_utf8(ligne).map_err(|_| -ENOEXEC)?.trim();
        let (interprete, option) = match ligne.split_once(char::is_whitespace) {
            Some((i, o)) => (i, Some(o.trim())),
            None => (ligne, None),
        };
        let mut nouveaux = alloc::vec![String::from(interprete)];
        nouveaux.extend(option.map(String::from));
        nouveaux.push(demande.clone());
        nouveaux.extend(argv.into_iter().skip(1));
        argv = nouveaux;
        c = suivre(p, chemin(l, interprete))?;
        d = lire(&c)?;
    }
    if !est_linux(&d) {
        return Err(-ENOEXEC);
    }
    let espace = Espace::new().ok_or(-ENOMEM)?;
    let (entree, pile, neuf) = charger_avec(p.droits, &espace, &d, &argv, &envp, &demande).map_err(errno)?;
    drop(d);
    // Plus de retour en arrière : le nouveau programme remplace l'ancien. Ses gestionnaires de signaux
    // n'existent plus (les signaux ignorés le restent).
    *l.tas.prendre() = *neuf.tas.prendre();
    let nom = String::from(demande.rsplit('/').next().unwrap_or(&demande));
    *l.ligne.prendre() = Ligne { nom, exe: chemin_linux(&c), arguments: argv };
    for x in l.actions.prendre().iter_mut() {
        if x.gestionnaire != SIG_IGN {
            *x = Action::default();
        }
    }
    let fermer: Vec<usize> = core::mem::take(&mut *l.fermer_exec.prendre()).into_iter().collect();
    let fermes: Vec<Objet> = {
        let mut t = p.objets.prendre();
        fermer.iter().filter_map(|&i| t.get_mut(i).and_then(|o| o.take())).collect()
    };
    drop(fermes);
    *p.espace.prendre() = Some(espace.clone());
    p.pages.store(espace.pages.load(Ordering::Relaxed), Ordering::Relaxed);
    crate::journal!("Processus {} : execve {}\n", p.pid, c);
    p.fils.fetch_add(1, Ordering::AcqRel);
    taches::lancer_fil(p.clone(), espace, entree, pile, [0; 3]);
    Ok(())
}

// --- Signaux --------------------------------------------------------------------------------------------------------

pub const SIGCHLD: u32 = 17;
pub const SIGCONT: u32 = 18;
pub const SIGTSTP: u32 = 20;
const SIGTTIN: u32 = 21;
const SA_RESTART: u64 = 0x1000_0000;
/// Les signaux qui arrêtent : SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU (bits).
const ARRETS: u64 = 0b1111 << 18;
/// Statut de `wait4` d'un processus repris par SIGCONT.
const REPRIS: u32 = 0xFFFF;
const SIGKILL: u64 = 9;
const SIGSTOP: u64 = 19;
const SIGPIPE: u32 = 13;
const SIG_DFL: u64 = 0;
const SIG_IGN: u64 = 1;
const SA_RESTORER: u64 = 0x0400_0000;
const SA_NODEFER: u64 = 0x4000_0000;
const SA_RESETHAND: u64 = 0x8000_0000;
/// SIGKILL et SIGSTOP ne se bloquent pas.
const IMBLOCABLES: u64 = (1 << (SIGKILL - 1)) | (1 << (SIGSTOP - 1));

/// Le groupe de processus d'un programme Linux.
pub fn groupe(p: &Processus) -> u64 {
    match p.linux.as_ref().map(|l| l.groupe.load(Ordering::Relaxed)) {
        Some(g) if g != 0 => g,
        _ => p.pid,
    }
}

/// Sa session.
pub fn session(p: &Processus) -> u64 {
    match p.linux.as_ref().map(|l| l.session.load(Ordering::Relaxed)) {
        Some(s) if s != 0 => s,
        _ => p.pid,
    }
}

/// Le terminal de sa session (`/dev/tty`).
pub fn poser_terminal(p: &Processus, t: Option<&Arc<Terminal>>) {
    if let Some(l) = &p.linux {
        *l.terminal.prendre() = t.map(Arc::downgrade);
    }
}

/// Un programme Linux a fini : s'il menait sa session, son terminal se ferme ; ses tâches suspendues, que plus
/// personne ne reprendrait, reçoivent SIGHUP et repartent.
pub fn fin(p: &Processus, enfants: &[Arc<Processus>]) {
    let Some(l) = &p.linux else { return };
    verrous::fin(p.pid);
    for c in enfants {
        if c.linux.as_ref().is_some_and(|x| x.arrete.load(Ordering::Acquire) != 0) {
            envoyer(c, 1);
            envoyer(c, SIGCONT);
        }
    }
    let t = l.terminal.prendre().as_ref().and_then(Weak::upgrade);
    if session(p) == p.pid
        && let Some(t) = t
    {
        t.raccrocher();
    }
}

/// Vrai si ce programme Linux, de la session du terminal, n'est pas du groupe au premier plan.
pub fn en_arriere_plan(p: &Processus, session_terminal: u64, premier: u64) -> bool {
    p.linux.is_some() && session(p) == session_terminal && groupe(p) != premier
}

/// Un programme en arrière-plan lit son terminal : SIGTTIN à son groupe (la lecture sera refaite), ou une
/// erreur (`EIO`) s'il l'ignore ou si personne ne pourrait le reprendre.
pub fn refuser_lecture(p: &Processus) -> i64 {
    let l = p.linux.as_ref().unwrap();
    let ignore = l.actions.prendre()[SIGTTIN as usize - 1].gestionnaire == SIG_IGN;
    let bloque = taches::courante().masque_linux.load(Ordering::Relaxed) & (1 << (SIGTTIN - 1)) != 0;
    if ignore || bloque || !reprenable(p) {
        return -appels::EFERME;
    }
    envoyer_groupe(groupe(p), SIGTTIN);
    EINTERROMPU
}

/// Son parent est un programme Linux (une coquille) : arrêté, il peut être repris.
fn reprenable(p: &Processus) -> bool {
    super::chercher(p.parent.load(Ordering::Relaxed)).is_some_and(|x| x.linux.is_some())
}

/// Envoie un signal à tout un groupe (0 : aucun).
pub fn envoyer_groupe(g: u64, s: u32) {
    if g != 0 {
        for c in membres(g) {
            envoyer(&c, s);
        }
    }
}

/// Les programmes Linux en vie de ce groupe.
fn membres(g: u64) -> Vec<Arc<Processus>> {
    super::PROCESSUS
        .prendre()
        .values()
        .filter(|c| c.linux.is_some() && !c.fini.load(Ordering::Acquire) && groupe(c) == g)
        .cloned()
        .collect()
}

/// Ignoré sans gestionnaire : SIGCHLD, SIGCONT, SIGURG, SIGWINCH.
fn ignore_par_defaut(s: u32) -> bool {
    matches!(s, 17 | 18 | 23 | 28)
}

/// Envoie le signal de Linux `s` à un processus (Linux, ou du système : traduit).
pub fn envoyer(c: &Processus, s: u32) {
    if s == 0 || s > 64 {
        return;
    }
    let Some(l) = &c.linux else {
        let natif = match s {
            9 => appels::SIGNAL_TUER,
            2 => appels::SIGNAL_INTERRUPTION,
            10 => appels::SIGNAL_UTILISATEUR_1,
            12 => appels::SIGNAL_UTILISATEUR_2,
            _ => appels::SIGNAL_ARRET,
        };
        super::envoyer_signal(c, natif);
        return;
    };
    if u64::from(s) == SIGKILL {
        l.fin_par(9);
        ARRETES.fetch_add(1, Ordering::Relaxed);
        c.mourir(128 + 9);
        l.reprise.signaler();
        return;
    }
    let bit = 1u64 << (s - 1);
    if s == SIGCONT {
        l.en_attente.fetch_and(!ARRETS, Ordering::AcqRel);
        if l.arrete.swap(0, Ordering::AcqRel) != 0 {
            l.a_dire.store(REPRIS, Ordering::Release);
            l.reprise.signaler();
            prevenir_parent(c);
        }
    } else if bit & ARRETS != 0 {
        // Sans coquille pour le reprendre, un arrêt demandé au clavier est oublié (comme Linux).
        let defaut = l.actions.prendre()[s as usize - 1].gestionnaire == SIG_DFL;
        if u64::from(s) != SIGSTOP && defaut && !reprenable(c) {
            return;
        }
        l.en_attente.fetch_and(!(1 << (SIGCONT - 1)), Ordering::AcqRel);
    }
    l.en_attente.fetch_or(bit, Ordering::AcqRel);
}

/// Un enfant s'est arrêté ou a repris : son parent Linux le sait (SIGCHLD, `wait4`).
fn prevenir_parent(c: &Processus) {
    if let Some(x) = super::chercher(c.parent.load(Ordering::Relaxed)).filter(|x| x.linux.is_some()) {
        envoyer(&x, SIGCHLD);
        x.signal_enfants.signaler();
    }
}

/// Un signal du système envoyé à un programme Linux : l'interruption (Ctrl-C) est son SIGINT, pour tout son
/// groupe ; arrêt : SIGTERM ; tuer : SIGKILL.
pub fn depuis_systeme(c: &Processus, s: u32) {
    match s {
        appels::SIGNAL_INTERRUPTION => {
            for x in membres(groupe(c)) {
                envoyer(&x, 2);
            }
        }
        appels::SIGNAL_TUER => envoyer(c, 9),
        appels::SIGNAL_UTILISATEUR_1 => envoyer(c, 10),
        appels::SIGNAL_UTILISATEUR_2 => envoyer(c, 12),
        _ => envoyer(c, 15),
    }
}

/// Le prochain signal à donner au fil qui tourne (ceux qui seraient ignorés sont oubliés en passant).
fn prochain(l: &Linux, masque: u64) -> Option<u32> {
    loop {
        let prets = l.en_attente.load(Ordering::Acquire) & !(masque & !IMBLOCABLES);
        if prets == 0 {
            return None;
        }
        let s = prets.trailing_zeros() + 1;
        let x = l.actions.prendre()[s as usize - 1];
        if x.gestionnaire == SIG_IGN || (x.gestionnaire == SIG_DFL && ignore_par_defaut(s)) {
            l.en_attente.fetch_and(!(1 << (s - 1)), Ordering::AcqRel);
            continue;
        }
        return Some(s);
    }
}

/// Un signal attend d'être donné à ce fil : une attente du noyau s'arrête (`EINTR`).
pub fn interrompu(l: &Linux) -> bool {
    prochain(l, taches::courante().masque_linux.load(Ordering::Relaxed)).is_some()
}

/// Taille du cadre de signal : adresse de retour, `ucontext` (304 octets), `siginfo` (128).
const CADRE_SIGNAL: u64 = 8 + 304 + 128;

/// Juste avant de revenir dans le programme : donne un signal en attente (son gestionnaire, sur la pile du fil,
/// avec le cadre de Linux) ; vrai si le processus doit finir (action par défaut).
///
/// Arrêté (SIGTSTP…), chaque fil du processus attend ici SIGCONT. Un appel interrompu est refait si aucun
/// gestionnaire n'est appelé, ou si le sien le demande (`SA_RESTART`).
pub fn livrer(cadre: &mut Cadre, p: &Processus) -> bool {
    let l = p.linux.as_ref().unwrap();
    let t = taches::courante();
    let relance = t.relance.swap(0, Ordering::Relaxed);
    let s = loop {
        while l.arrete.load(Ordering::Acquire) != 0 {
            if p.mourant() {
                return true;
            }
            l.reprise.attendre_que(100, || l.arrete.load(Ordering::Acquire) == 0 || p.mourant());
        }
        if p.mourant() {
            return true;
        }
        let Some(s) = prochain(l, t.masque_linux.load(Ordering::Relaxed)) else {
            if relance != 0 {
                // L'appel interrompu pour rien est refait : `syscall` fait deux octets.
                let masque = t.masque_rendu.swap(u64::MAX, Ordering::Relaxed);
                if masque != u64::MAX {
                    t.masque_linux.store(masque, Ordering::Relaxed);
                }
                cadre.rax = relance - 1;
                cadre.rip -= 2;
            }
            return false;
        };
        if (1 << (s - 1)) & ARRETS == 0 || l.actions.prendre()[s as usize - 1].gestionnaire != SIG_DFL {
            break s;
        }
        l.en_attente.fetch_and(!(1 << (s - 1)), Ordering::AcqRel);
        l.arrete.store(s, Ordering::Release);
        l.a_dire.store(s << 8 | 0x7F, Ordering::Release);
        crate::journal!("Linux : processus {} ({}) : signal {}, suspendu\n", p.pid, p.nom, s);
        prevenir_parent(p);
    };
    t.sommeil.store(0, Ordering::Relaxed);
    // Le masque à rétablir après le gestionnaire : celui d'avant `rt_sigsuspend`, ou celui du fil.
    let masque = match t.masque_rendu.swap(u64::MAX, Ordering::Relaxed) {
        u64::MAX => t.masque_linux.load(Ordering::Relaxed),
        m => m,
    };
    l.en_attente.fetch_and(!(1 << (s - 1)), Ordering::AcqRel);
    let x = l.actions.prendre()[s as usize - 1];
    let mourir = |raison: &str| {
        crate::journal!("Linux : processus {} ({}) : signal {}{}, arrêté\n", p.pid, p.nom, s, raison);
        l.fin_par(s);
        ARRETES.fetch_add(1, Ordering::Relaxed);
        p.mourir(128 + i64::from(s));
        true
    };
    if x.gestionnaire == SIG_DFL {
        return mourir("");
    }
    if x.drapeaux & SA_RESTORER == 0 {
        return mourir(" (gestionnaire sans retour)");
    }
    // read, write, readv, writev, ioctl, wait4, futex : refaits après le gestionnaire s'il le demande.
    if x.drapeaux & SA_RESTART != 0 && matches!(relance.wrapping_sub(1), 0 | 1 | 16 | 19 | 20 | 61 | 202) {
        cadre.rax = relance - 1;
        cadre.rip -= 2;
    }
    // Sous la zone rouge : l'état flottant (aligné sur 64), puis le cadre ; rsp + 8 aligné sur 16 à l'entrée
    // du gestionnaire, comme après un `call`.
    let haut = cadre.rsp.wrapping_sub(128);
    let flottants = haut.wrapping_sub(512) & !63;
    let base = (flottants.wrapping_sub(CADRE_SIGNAL) & !15).wrapping_sub(8);
    let mut fx = appels::Flottants::default();
    unsafe { core::arch::asm!("fxsave64 [{}]", in(reg) &raw mut fx, options(nostack)) };
    let mut c = vec![0u8; CADRE_SIGNAL as usize];
    let mut mot = |o: usize, v: u64| c[o..o + 8].copy_from_slice(&v.to_le_bytes());
    mot(0, x.restaurateur);
    // ucontext : uc_flags, uc_link, uc_stack (24 octets), uc_mcontext à 48, uc_sigmask à 304.
    let registres = [
        cadre.r8, cadre.r9, cadre.r10, cadre.r11, cadre.r12, cadre.r13, cadre.r14, cadre.r15, cadre.rdi, cadre.rsi, cadre.rbp,
        cadre.rbx, cadre.rdx, cadre.rax, cadre.rcx, cadre.rsp, cadre.rip, cadre.rflags,
    ];
    for (i, v) in registres.iter().enumerate() {
        mot(48 + 8 * i, *v);
    }
    mot(48 + 8 * 18, 0x2B_0000_0000_0033); // cs, gs, fs, ss
    mot(48 + 8 * 21, masque); // oldmask
    mot(48 + 8 * 23, flottants); // fpstate
    mot(304, masque);
    // siginfo : signo, errno, code (SI_USER), pid.
    c[312..316].copy_from_slice(&(s as i32).to_le_bytes());
    let e = t.espace.clone().unwrap();
    let fx_octets = unsafe { core::slice::from_raw_parts((&raw const fx).cast::<u8>(), 512) };
    if !e.ecrire(flottants, fx_octets) || !e.ecrire(base, &c) {
        return mourir(" (pile inutilisable)");
    }
    let mut nouveau = masque | x.masque;
    if x.drapeaux & SA_NODEFER == 0 {
        nouveau |= 1 << (s - 1);
    }
    t.masque_linux.store(nouveau & !IMBLOCABLES, Ordering::Relaxed);
    if x.drapeaux & SA_RESETHAND != 0 {
        l.actions.prendre()[s as usize - 1] = Action::default();
    }
    cadre.rip = x.gestionnaire;
    cadre.rsp = base;
    cadre.rdi = u64::from(s);
    cadre.rsi = base + 312;
    cadre.rdx = base + 8;
    cadre.rax = 0;
    cadre.rflags &= !0x500; // ni pas à pas, ni direction
    false
}

/// `rt_sigreturn` : reprend les registres, l'état flottant et le masque gardés dans le cadre ; vrai si c'est
/// fait (faux : cadre illisible, le processus doit finir).
fn retour_signal(cadre: &mut Cadre, p: &Processus) -> bool {
    let t = taches::courante();
    let e = t.espace.clone().unwrap();
    let base = cadre.rsp.wrapping_sub(8);
    let mut c = vec![0u8; CADRE_SIGNAL as usize];
    let mot = |c: &[u8], i: usize| u64_(c, 48 + 8 * i);
    if !e.lire(base, &mut c) || mot(&c, 16) >= FIN_UTILISATEUR {
        let l = p.linux.as_ref().unwrap();
        l.fin_par(11);
        ARRETES.fetch_add(1, Ordering::Relaxed);
        p.mourir(128 + 11);
        return false;
    }
    let flottants = mot(&c, 23);
    if flottants != 0 {
        let mut fx = appels::Flottants::default();
        let octets = unsafe { core::slice::from_raw_parts_mut((&raw mut fx).cast::<u8>(), 512) };
        if e.lire(flottants, octets) {
            // MXCSR sans les bits réservés (sinon `fxrstor` ferait une faute dans le noyau).
            let mxcsr = u32::from_le_bytes(octets[24..28].try_into().unwrap()) & super::masque_mxcsr();
            octets[24..28].copy_from_slice(&mxcsr.to_le_bytes());
            unsafe { core::arch::asm!("fxrstor64 [{}]", in(reg) &raw const fx, options(nostack, readonly)) };
        }
    }
    cadre.r8 = mot(&c, 0);
    cadre.r9 = mot(&c, 1);
    cadre.r10 = mot(&c, 2);
    cadre.r11 = mot(&c, 3);
    cadre.r12 = mot(&c, 4);
    cadre.r13 = mot(&c, 5);
    cadre.r14 = mot(&c, 6);
    cadre.r15 = mot(&c, 7);
    cadre.rdi = mot(&c, 8);
    cadre.rsi = mot(&c, 9);
    cadre.rbp = mot(&c, 10);
    cadre.rbx = mot(&c, 11);
    cadre.rdx = mot(&c, 12);
    cadre.rax = mot(&c, 13);
    cadre.rcx = mot(&c, 14);
    cadre.rsp = mot(&c, 15);
    cadre.rip = mot(&c, 16);
    // Drapeaux du calcul et direction seulement ; interruptions toujours permises.
    cadre.rflags = (mot(&c, 17) & 0xCD5) | 0x202;
    t.masque_linux.store(u64_(&c, 304) & !IMBLOCABLES, Ordering::Relaxed);
    true
}
