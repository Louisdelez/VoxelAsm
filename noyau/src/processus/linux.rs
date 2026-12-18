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
//! Pas encore : `fork` et `execve`, les tubes, les signaux (`kill` sur soi-même arrête le processus ; les
//! gestionnaires sont acceptés et jamais appelés).

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, Ordering};

use appels::{DROIT_ECRIRE, DROIT_LIRE, FIN_UTILISATEUR, AJOUT, ECRITURE, LECTURE};

use super::{
    ARRETES, Exclusif, Objet, Processus, Verrou, attendre_sur, ecrire_objet, erreur_fat, exiger, lire_objet, ouvrir_fichier, resoudre,
    seau, terminer_fil, u16_, u32_, u64_,
};
use crate::espace::Espace;
use crate::interruptions::Cadre;
use crate::memoire::{self, PAGE};
use crate::{coeurs, cpu, horloge, taches};

/// Ce que le noyau garde d'un processus Linux.
pub struct Linux {
    /// Le tas (`brk`) : son début et sa fin.
    tas: Verrou<(u64, u64)>,
    /// Le dossier courant (chemins relatifs).
    dossier: Verrou<String>,
    /// Les appels inconnus déjà notés au journal.
    inconnus: Verrou<BTreeSet<u64>>,
}

/// Un dossier ouvert (`getdents64`) : ses entrées (nom, dossier ?) et la prochaine à rendre.
pub struct Dossier {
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
const RACINE: &str = "/SYSTEME/LINUX";
/// La pile du fil principal : 1 Mio sous cette adresse.
const PILE_HAUT: u64 = 0x7FFF_FFF0_0000;
const PILE_PAGES: u64 = 256;
/// Au plus tant de tas (`brk`).
const TAS_MAX: u64 = 1 << 30;

// Erreurs de Linux.
const EPERM: i64 = 1;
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
const ETIMEDOUT: i64 = 110;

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
        _ => EIO,
    }
}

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

/// Charge un programme Linux (et son interprète s'il est lié dynamiquement) et prépare sa pile de départ ;
/// rend (entrée, pile, état).
pub fn charger(p_droits: u32, espace: &Espace, d: &[u8], nom: &str, arguments: &str) -> Result<(u64, u64, Linux), i64> {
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
    let mut argv: Vec<u64> = Vec::new();
    argv.push(poser(&z(nom)));
    for a in arguments.split_whitespace() {
        argv.push(poser(&z(a)));
    }
    let envp: Vec<u64> = ["PATH=/SYSTEME/PROGRAMMES", "HOME=/SYSTEME", "TERM=dumb", "LANG=C.UTF-8"].iter().map(|e| poser(&z(e))).collect();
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
        (31, argv[0]),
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
    let linux = Linux { tas: Verrou::new((tas, tas)), dossier: Verrou::new(String::from("/SYSTEME")), inconnus: Verrou::new(BTreeSet::new()) };
    Ok((depart, pile, linux))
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

/// Ce qu'est un chemin : `Some(Some(taille))` un fichier, `Some(None)` un dossier, `None` rien.
fn nature(p: &Processus, c: &str) -> Result<Option<u64>, i64> {
    exiger(p, DROIT_LIRE)?;
    let (volume, c) = resoudre(c)?;
    if c == "/" || c.is_empty() || volume.lister(&c).is_ok() {
        return Ok(None);
    }
    match volume.lire(&c) {
        Ok(d) => Ok(Some(d.len() as u64)),
        Err(x) => Err(erreur_fat(x)),
    }
}

/// La structure `stat` de Linux (144 octets).
fn stat(mode: u32, taille: u64) -> [u8; 144] {
    let mut s = [0u8; 144];
    s[16..24].copy_from_slice(&1u64.to_le_bytes()); // st_nlink
    s[24..28].copy_from_slice(&mode.to_le_bytes());
    s[48..56].copy_from_slice(&taille.to_le_bytes());
    s[56..64].copy_from_slice(&4096u64.to_le_bytes());
    s[64..72].copy_from_slice(&taille.div_ceil(512).to_le_bytes());
    s
}

const S_IFDIR: u32 = 0o040_755;
const S_IFREG: u32 = 0o100_644;
const S_IFCHR: u32 = 0o020_666;
const S_IFIFO: u32 = 0o010_600;

fn stat_objet(o: &Objet) -> [u8; 144] {
    match o {
        Objet::Fichier(f) => stat(S_IFREG, f.prendre().donnees.len() as u64),
        Objet::Dossier(_) => stat(S_IFDIR, 4096),
        Objet::Entree | Objet::Sortie => stat(S_IFCHR, 0),
        _ => stat(S_IFIFO, 0),
    }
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

/// Dort `ns` nanosecondes (s'arrête si le processus doit finir).
fn dormir(p: &Processus, ns: i64) {
    let fin = horloge::ns().saturating_add(ns.max(0) as u64);
    while horloge::ns() < fin && !p.mourant() {
        taches::dormir_ms(((fin - horloge::ns()) / 1_000_000).clamp(1, 100));
    }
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

/// Un signal envoyé à soi-même (`abort`…) : le processus s'arrête (code 128 + signal, comme un shell le dirait).
fn finir_processus_signal(p: &Arc<Processus>, s: u32) -> ! {
    crate::journal!("Linux : processus {} ({}) : signal {}, arrêté\n", p.pid, p.nom, s);
    ARRETES.fetch_add(1, Ordering::Relaxed);
    p.mourir(128 + i64::from(s));
    terminer_fil(p)
}

/// Un appel système d'un programme Linux (numéro dans `rax`, résultat ou `-errno` rendu dans `rax`).
pub fn appel(cadre: &mut Cadre, p: &Arc<Processus>) {
    let a = [cadre.rdi, cadre.rsi, cadre.rdx, cadre.r10, cadre.r8, cadre.r9];
    let n = cadre.rax;
    let r = match executer(n, a, cadre, p) {
        Ok(v) => v,
        Err(e) => e,
    };
    cadre.rax = r as u64;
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
        0 => ici(lire_objet(p, &e, objet(p, a[0])?, a[1], a[2].min(1 << 20) as usize)),
        1 => {
            let mut b = vec![0; a[2].min(1 << 20) as usize];
            if !e.lire(a[1], &mut b) {
                return Err(-EFAULT);
            }
            ici(ecrire_objet(p, objet(p, a[0])?, b))
        }
        19 | 20 => {
            let o = objet(p, a[0])?;
            let mut total = 0i64;
            for i in 0..a[2].min(1024) {
                let base = lire_u64(&e, a[1] + 16 * i)?;
                let longueur = lire_u64(&e, a[1] + 16 * i + 8)?.min(1 << 20) as usize;
                let k = if n == 19 {
                    ici(lire_objet(p, &e, o.clone(), base, longueur))?
                } else {
                    let mut b = vec![0; longueur];
                    if !e.lire(base, &mut b) {
                        return Err(-EFAULT);
                    }
                    ici(ecrire_objet(p, o.clone(), b))?
                };
                total += k;
                if (k as usize) < longueur {
                    break;
                }
            }
            Ok(total)
        }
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
            let (adresse, drapeaux) = if n == 2 { (a[0], a[1]) } else { (a[1], a[2]) };
            let c = chemin(l, &chaine(&e, adresse)?);
            ouvrir(p, &c, drapeaux)
        }
        3 => {
            let o = p.objets.prendre().get_mut(a[0] as usize).and_then(|o| o.take());
            if o.is_some() { Ok(0) } else { Err(-EBADF) }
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
            ici(ecrire_objet(p, objet(p, a[0])?, octets))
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
            let c = chemin(l, &chaine(&e, a[0])?);
            let s = match ici(nature(p, &c))? {
                Some(taille) => stat(S_IFREG, taille),
                None => stat(S_IFDIR, 4096),
            };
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
                match ici(nature(p, &chemin(l, &c)))? {
                    Some(taille) => stat(S_IFREG, taille),
                    None => stat(S_IFDIR, 4096),
                }
            };
            ecrire(&e, a[2], &s).map(|_| 0)
        }
        // access, faccessat
        21 | 269 => {
            let c = chaine(&e, if n == 21 { a[0] } else { a[1] })?;
            ici(nature(p, &chemin(l, &c))).map(|_| 0)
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
            let mut d = l.dossier.prendre().clone().into_bytes();
            d.push(0);
            if d.len() > a[1] as usize {
                return Err(-ERANGE);
            }
            ecrire(&e, a[0], &d)?;
            Ok(d.len() as i64)
        }
        80 => {
            let c = chemin(l, &chaine(&e, a[0])?);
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
            let c = chaine(&e, if matches!(n, 258 | 263) { a[1] } else { a[0] })?;
            let (volume, c) = ici(resoudre(&chemin(l, &c)))?;
            let r = if matches!(n, 83 | 258) { volume.creer_dossier(&c) } else { volume.supprimer(&c) };
            r.map(|_| 0).map_err(|x| errno(erreur_fat(x)))
        }
        // ioctl : pas de terminal.
        16 => Err(-ENOTTY),
        // poll, ppoll
        7 | 271 => {
            let mut prets = 0;
            for i in 0..a[1].min(1024) {
                let adresse = a[0] + 8 * i;
                let mut b = [0u8; 8];
                if !e.lire(adresse, &mut b) {
                    return Err(-EFAULT);
                }
                let fd = i32::from_le_bytes(b[0..4].try_into().unwrap());
                let voulu = i16::from_le_bytes(b[4..6].try_into().unwrap());
                let rendu: i16 = if fd < 0 {
                    0
                } else if p.objet(fd as u64).is_ok() {
                    voulu & (1 | 4)
                } else {
                    0x20
                };
                if rendu != 0 {
                    prets += 1;
                }
                ecrire(&e, adresse + 6, &rendu.to_le_bytes())?;
            }
            Ok(prets)
        }
        // fcntl, dup, dup2, dup3
        72 => match a[1] {
            0 | 1030 => {
                let o = objet(p, a[0])?;
                ici(p.ajouter(o))
            }
            1 | 2 | 4 => {
                objet(p, a[0])?;
                Ok(0)
            }
            3 => {
                objet(p, a[0])?;
                Ok(2)
            }
            _ => Err(-EINVAL),
        },
        32 => {
            let o = objet(p, a[0])?;
            ici(p.ajouter(o))
        }
        33 | 292 => {
            let o = objet(p, a[0])?;
            let n = a[1] as usize;
            if n >= super::OBJETS_MAX {
                return Err(-EBADF);
            }
            let mut t = p.objets.prendre();
            if t.len() <= n {
                t.resize(n + 1, None);
            }
            t[n] = Some(o);
            Ok(n as i64)
        }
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
        // Signaux : acceptés, jamais donnés.
        13 => {
            if a[2] != 0 {
                ecrire(&e, a[2], &[0u8; 32])?;
            }
            Ok(0)
        }
        14 => {
            if a[2] != 0 {
                ecrire(&e, a[2], &[0u8; 8])?;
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
        // kill, tkill, tgkill : sur soi, le processus s'arrête.
        62 | 200 | 234 => {
            let s = if n == 234 { a[2] } else { a[1] };
            if s == 0 {
                return Ok(0);
            }
            finir_processus_signal(p, s as u32)
        }
        // Fils : clone, exit, exit_group, set_tid_address, futex, gettid, set_robust_list
        56 => clone(p, &e, a, cadre),
        60 => {
            fin_fil(&e);
            if p.fils.load(Ordering::Acquire) == 1 {
                p.mourir(a[0] as i64 & 0xFF);
            }
            terminer_fil(p)
        }
        231 => {
            p.mourir(a[0] as i64 & 0xFF);
            terminer_fil(p)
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
        24 => {
            taches::ceder();
            Ok(0)
        }
        63 => {
            let mut u = [0u8; 390];
            for (i, champ) in ["Linux", "voxelasm", "6.1.0-voxelasm", "#1 VoxelAsm (compatibilite Linux)", "x86_64", "(none)"].iter().enumerate() {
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
        35 => {
            dormir(p, lire_temps(&e, a[0])?);
            Ok(0)
        }
        230 => {
            let t = lire_temps(&e, a[2])?;
            let reste = if a[1] & 1 == 0 {
                t
            } else if matches!(a[0], 0 | 5 | 8 | 11) {
                t - ns_reel()
            } else {
                t - horloge::ns() as i64
            };
            dormir(p, reste);
            Ok(0)
        }
        // Ce qui n'existe pas ici : processus enfants, programmes, liens.
        61 => Err(-ECHILD),
        89 | 267 => Err(-ENOENT),
        _ => {
            if l.inconnus.prendre().insert(n) {
                crate::journal!("Linux : processus {} ({}) : appel système {} pas pris en charge\n", p.pid, p.nom, n);
            }
            Err(-ENOSYS)
        }
    }
}

/// `open` : lecture, écriture (vide le fichier avec `O_TRUNC`, ou s'il n'existait pas avec `O_CREAT`), ajout
/// (`O_APPEND`) ; un dossier s'ouvre pour `getdents64`.
fn ouvrir(p: &Processus, c: &str, drapeaux: u64) -> Result<i64, i64> {
    const O_CREAT: u64 = 0x40;
    const O_EXCL: u64 = 0x80;
    const O_TRUNC: u64 = 0x200;
    const O_APPEND: u64 = 0x400;
    const O_DIRECTORY: u64 = 0x1_0000;
    let acces = drapeaux & 3;
    let existe = match nature(p, c) {
        Ok(x) => Some(x),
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
            let (volume, c2) = resoudre(c).map_err(errno)?;
            let mut entrees = vec![(String::from("."), true), (String::from(".."), true)];
            for x in volume.lister(&c2).map_err(|x| errno(erreur_fat(x)))?.iter().filter(|x| !x.cache()) {
                entrees.push((x.nom.clone(), x.dossier));
            }
            Objet::Dossier(Arc::new(Exclusif::new(Dossier { entrees, suivante: 0 })))
        }
        _ if drapeaux & O_DIRECTORY != 0 => return Err(if existe.is_none() { -ENOENT } else { -ENOTDIR }),
        None if drapeaux & O_CREAT == 0 => return Err(-ENOENT),
        _ if acces == 0 => ouvrir_fichier(p, c, LECTURE).map_err(errno)?,
        None => ouvrir_fichier(p, c, ECRITURE).map_err(errno)?,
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
    if drapeaux & CLONE_VM == 0 || drapeaux & CLONE_THREAD == 0 {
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
    Ok(taches::lancer_fil_cadre(p.clone(), e.clone(), c, fs, fin, &tids) as i64)
}
