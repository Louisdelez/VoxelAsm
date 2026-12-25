//! `/proc` et `/dev` des programmes Linux : des fichiers et des dossiers qui n'existent nulle part, écrits au
//! moment où on les ouvre (processus, mémoire, processeurs, charge, volumes montés). De quoi faire marcher `ps`,
//! `top`, `free`, `uptime`, `pidof`, `mount`…
//!
//! Tous les processus y sont (leur nom, leur temps de calcul, leur mémoire, comme la console du système les
//! montre) ; les arguments, le dossier et les objets ouverts, seulement pour les processus de la même famille
//! (`tmp.rs`) : une machine du monde ne lit pas ce qu'on tape dans une autre.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::Ordering;

use super::linux::{self, RACINE};
use super::{Objet, PROCHAIN_PID, PROCESSUS, Processus, Vers};
use crate::memoire::{self, PAGE};
use crate::{coeurs, cpu, horloge, stockage, taches};

/// La version de Linux annoncée (`uname`, `/proc/version`).
pub const VERSION: &str = "6.1.0-voxelasm";

/// Ce qu'il y a à un chemin de `/proc` ou de `/dev`.
pub enum Vu {
    /// Ses entrées (nom, dossier ?).
    Dossier(Vec<(String, bool)>),
    Texte(Vec<u8>),
    Lien(String),
}

/// Les fichiers de `/dev` (ouverts par `linux.rs`).
pub const DEV: [&str; 9] = ["null", "zero", "full", "random", "urandom", "tty", "stdin", "stdout", "stderr"];

/// Ce qu'on voit au chemin `c` (du système) ; `None` : ce chemin n'est pas d'ici.
pub fn voir(p: &Processus, c: &str) -> Option<Result<Vu, i64>> {
    let c = c.strip_prefix(RACINE)?;
    let mut parties = c.split('/').filter(|x| !x.is_empty());
    let r = match (parties.next()?, parties.next()) {
        ("dev", None) => Some(Vu::Dossier(DEV.iter().map(|n| (String::from(*n), false)).chain([(String::from("fd"), true)]).collect())),
        ("dev", Some("stdin")) => Some(Vu::Lien(String::from("/proc/self/fd/0"))),
        ("dev", Some("stdout")) => Some(Vu::Lien(String::from("/proc/self/fd/1"))),
        ("dev", Some("stderr")) => Some(Vu::Lien(String::from("/proc/self/fd/2"))),
        ("dev", Some("fd")) => processus(p, p, &vec!["fd"].into_iter().chain(parties).collect::<Vec<_>>()),
        ("proc", None) => Some(racine()),
        ("proc", Some("self")) => {
            let reste: Vec<&str> = parties.collect();
            if reste.is_empty() { Some(Vu::Lien(format!("{}", p.pid))) } else { processus(p, p, &reste) }
        }
        ("proc", Some(x)) => {
            let reste: Vec<&str> = parties.collect();
            match x.parse::<u64>() {
                Ok(pid) => super::chercher(pid).and_then(|q| processus(p, &q, &reste)),
                Err(_) => general(p, x, &reste),
            }
        }
        ("etc", Some("resolv.conf")) if parties.next().is_none() => texte(noms()),
        _ => return None,
    };
    Some(r.ok_or(-appels::EINTROUVABLE))
}

/// `/etc/resolv.conf` : le serveur de noms du système (réglé, ou donné par le réseau).
fn noms() -> String {
    match crate::reseau::serveur_dns() {
        Some(ip) => format!("nameserver {}.{}.{}.{}\n", ip[0], ip[1], ip[2], ip[3]),
        None => String::from("# pas de reseau\n"),
    }
}

/// Les dossiers de la racine de Linux qui ne sont pas sur le disque.
pub const RACINE_EN_PLUS: [&str; 3] = ["dev", "proc", "tmp"];

const GENERAUX: [&str; 10] = ["cpuinfo", "filesystems", "loadavg", "meminfo", "mounts", "self", "stat", "sys", "uptime", "version"];

fn racine() -> Vu {
    let pids: Vec<u64> = PROCESSUS.prendre().keys().copied().collect();
    Vu::Dossier(pids.iter().map(|p| (format!("{p}"), true)).chain(GENERAUX.iter().map(|n| (String::from(*n), *n == "sys"))).collect())
}

fn texte(s: String) -> Option<Vu> {
    Some(Vu::Texte(s.into_bytes()))
}

fn dossier(noms: &[&str], dossiers: bool) -> Option<Vu> {
    Some(Vu::Dossier(noms.iter().map(|n| (String::from(*n), dossiers)).collect()))
}

/// Des nanosecondes en centièmes de seconde (l'unité de `/proc/…/stat`).
pub fn centiemes(ns: u64) -> u64 {
    ns / 10_000_000
}

fn general(p: &Processus, nom: &str, reste: &[&str]) -> Option<Vu> {
    if nom == "sys" {
        return match reste {
            [] => dossier(&["kernel"], true),
            ["kernel"] => dossier(&["hostname", "osrelease", "ostype", "pid_max"], false),
            ["kernel", "hostname"] => texte(String::from("voxelasm\n")),
            ["kernel", "osrelease"] => texte(format!("{VERSION}\n")),
            ["kernel", "ostype"] => texte(String::from("Linux\n")),
            ["kernel", "pid_max"] => texte(String::from("4194304\n")),
            _ => None,
        };
    }
    if !reste.is_empty() {
        return None;
    }
    let mut s = String::new();
    match nom {
        "version" => s = format!("Linux version {VERSION} (VoxelAsm) #1\n"),
        "uptime" => {
            let repos: u64 = (0..coeurs::nombre()).filter_map(coeurs::coeur).map(|c| c.repos.load(Ordering::Relaxed)).sum();
            let (t, r) = (centiemes(horloge::ns()), centiemes(repos));
            s = format!("{}.{:02} {}.{:02}\n", t / 100, t % 100, r / 100, r % 100);
        }
        "loadavg" => {
            for x in &taches::CHARGE {
                let v = x.load(Ordering::Relaxed) + 10;
                let _ = write!(s, "{}.{:02} ", v >> 11, ((v & 2047) * 100) >> 11);
            }
            let (courent, tous) = (courants(), PROCESSUS.prendre().len());
            let _ = writeln!(s, "{}/{} {}", courent, tous, PROCHAIN_PID.load(Ordering::Relaxed) - 1);
        }
        "meminfo" => {
            let (libres, total) = memoire::bilan();
            let kio = |pages: u64| pages * PAGE / 1024;
            for (n, v) in [
                ("MemTotal", kio(total)),
                ("MemFree", kio(libres)),
                ("MemAvailable", kio(libres)),
                ("Buffers", 0),
                ("Cached", 0),
                ("Shmem", 0),
                ("SReclaimable", 0),
                ("SwapTotal", 0),
                ("SwapFree", 0),
            ] {
                let _ = writeln!(s, "{:<15} {:>8} kB", format!("{n}:"), v);
            }
        }
        "stat" => {
            let temps = |c: &coeurs::Coeur| [&c.temps_programmes, &c.temps_systeme, &c.repos].map(|x| centiemes(x.load(Ordering::Relaxed)));
            let coeurs: Vec<[u64; 3]> = (0..coeurs::nombre()).filter_map(coeurs::coeur).map(temps).collect();
            let somme = coeurs.iter().fold([0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
            let _ = writeln!(s, "cpu  {} 0 {} {} 0 0 0 0 0 0", somme[0], somme[1], somme[2]);
            for (i, c) in coeurs.iter().enumerate() {
                let _ = writeln!(s, "cpu{} {} 0 {} {} 0 0 0 0 0 0", i, c[0], c[1], c[2]);
            }
            let changements: u64 = (0..coeurs::nombre()).filter_map(coeurs::coeur).map(|c| c.changements.load(Ordering::Relaxed)).sum();
            let depart = super::date_unix().unwrap_or(0) - (horloge::ns() / 1_000_000_000) as i64;
            let courent = courants();
            let _ = write!(
                s,
                "intr 0\nctxt {}\nbtime {}\nprocesses {}\nprocs_running {}\nprocs_blocked 0\n",
                changements,
                depart,
                PROCHAIN_PID.load(Ordering::Relaxed) - 1,
                courent
            );
        }
        "cpuinfo" => {
            let mut t = [0u8; 48];
            let nom = cpu::nom(&mut t).trim();
            let mhz = horloge::tsc_hz() / 1000;
            let r = cpu::cpuid(1)[0];
            let famille = (r >> 8 & 15) + if r >> 8 & 15 == 15 { r >> 20 & 0xFF } else { 0 };
            let modele = (r >> 4 & 15) | if matches!(r >> 8 & 15, 6 | 15) { r >> 12 & 0xF0 } else { 0 };
            for i in 0..coeurs::nombre() {
                let _ = write!(
                    s,
                    "processor\t: {i}\ncpu family\t: {famille}\nmodel\t\t: {modele}\nmodel name\t: {nom}\nstepping\t: {}\ncpu MHz\t\t: {}.{:03}\ncpu cores\t: {}\nflags\t\t: fpu tsc cx8 cmov mmx fxsr sse sse2 syscall nx lm\n\n",
                    r & 15,
                    mhz / 1000,
                    mhz % 1000,
                    coeurs::nombre()
                );
            }
        }
        "filesystems" => s = String::from("nodev\tproc\n\tvfat\n"),
        "mounts" => s = montages(p),
        _ => return None,
    }
    texte(s)
}

/// Les volumes, comme `/proc/mounts`.
fn montages(p: &Processus) -> String {
    let mut s = String::from("systeme / vfat rw 0 0\nproc /proc proc rw 0 0\ntmp /tmp vfat rw 0 0\n");
    if p.maison.is_some() {
        s.push_str("maison /maison vfat rw 0 0\n");
    }
    for (v, _) in stockage::volumes() {
        let nom: String = v.nom.chars().map(|c| if c.is_whitespace() { String::from("\\040") } else { String::from(c) }).collect();
        let _ = writeln!(s, "disque{} {}:/ vfat rw 0 0", v.disque.numero, nom);
    }
    s
}

/// Combien de processus calculent en ce moment.
fn courants() -> usize {
    let mut attendent: BTreeMap<u64, u32> = BTreeMap::new();
    for pid in taches::en_attente() {
        *attendent.entry(pid).or_default() += 1;
    }
    let liste: Vec<Arc<Processus>> = PROCESSUS.prendre().values().cloned().collect();
    liste.iter().filter(|p| etat(p, attendent.get(&p.pid).copied().unwrap_or(0)) == 'R').count()
}

fn etat(p: &Processus, attendent: u32) -> char {
    if p.fini.load(Ordering::Acquire) {
        'Z'
    } else if p.linux.as_ref().is_some_and(linux::Linux::suspendu) {
        'T'
    } else if attendent >= p.fils.load(Ordering::Relaxed) {
        'S'
    } else {
        'R'
    }
}

/// `/proc/N/…` : le processus `q`, vu par `p`.
fn processus(p: &Processus, q: &Processus, reste: &[&str]) -> Option<Vu> {
    let proche = p.pid == q.pid || p.linux.as_ref().zip(q.linux.as_ref()).is_some_and(|(a, b)| Arc::ptr_eq(&a.famille, &b.famille));
    let ligne = q.linux.as_ref().map(|l| l.ligne.prendre().clone()).unwrap_or_default();
    // Son nom : celui du fichier lancé (`sh`, `sleep`…, des liens vers busybox), sinon celui du programme.
    let nom = if ligne.nom.is_empty() { &q.nom } else { &ligne.nom };
    let nom: String = nom.chars().take(15).collect();
    let pages = match &*q.espace.prendre() {
        Some(e) => e.pages.load(Ordering::Relaxed),
        None => 0,
    };
    let parent = match q.parent.load(Ordering::Relaxed) {
        super::ORPHELIN => 0,
        x => x,
    };
    match reste {
        [] => Some(Vu::Dossier(
            ["cmdline", "comm", "cwd", "exe", "stat", "statm", "status"].iter().map(|n| (String::from(*n), false)).chain([(String::from("fd"), true)]).collect(),
        )),
        ["comm"] => texte(format!("{nom}\n")),
        ["cmdline"] => {
            let mut v = Vec::new();
            let arguments: &[String] = if proche { &ligne.arguments } else { &[] };
            if !q.fini.load(Ordering::Acquire) {
                for a in arguments {
                    v.extend_from_slice(a.as_bytes());
                    v.push(0);
                }
                if v.is_empty() {
                    v.extend_from_slice(nom.as_bytes());
                    v.push(0);
                }
            }
            Some(Vu::Texte(v))
        }
        ["stat"] => {
            let attendent = taches::en_attente().iter().filter(|x| **x == q.pid).count() as u32;
            let (groupe, session, tty, premier) = if q.linux.is_some() { linux::place(q) } else { (q.pid, q.pid, 0, -1) };
            // Les 52 champs de Linux ; ceux que le système ne compte pas sont à zéro.
            texte(format!(
                "{} ({}) {} {} {} {} {} {} 0 0 0 0 0 {} 0 {} 0 20 0 {} 0 {} {} {} 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0 0 0 0 0 0 0 0 {}\n",
                q.pid,
                nom,
                etat(q, attendent),
                parent,
                groupe,
                session,
                tty,
                premier,
                centiemes(q.temps.load(Ordering::Relaxed)),
                centiemes(q.temps_enfants.load(Ordering::Relaxed)),
                q.fils.load(Ordering::Relaxed),
                centiemes(q.debut),
                pages * PAGE,
                pages,
                q.code.load(Ordering::Relaxed) & 0xFFFF,
            ))
        }
        ["statm"] => texte(format!("{pages} {pages} 0 0 0 {pages} 0\n")),
        ["status"] => {
            let attendent = taches::en_attente().iter().filter(|x| **x == q.pid).count() as u32;
            let e = match etat(q, attendent) {
                'R' => "R (running)",
                'S' => "S (sleeping)",
                'T' => "T (stopped)",
                _ => "Z (zombie)",
            };
            let kio = pages * PAGE / 1024;
            texte(format!(
                "Name:\t{}\nUmask:\t0022\nState:\t{}\nTgid:\t{}\nPid:\t{}\nPPid:\t{}\nTracerPid:\t0\nUid:\t0\t0\t0\t0\nGid:\t0\t0\t0\t0\nFDSize:\t256\nVmSize:\t{:>8} kB\nVmRSS:\t{:>8} kB\nThreads:\t{}\n",
                nom,
                e,
                q.pid,
                q.pid,
                parent,
                kio,
                kio,
                q.fils.load(Ordering::Relaxed)
            ))
        }
        ["exe"] if proche && q.linux.is_some() => Some(Vu::Lien(ligne.exe)),
        ["cwd"] if proche => q.linux.as_ref().map(|l| Vu::Lien(linux::chemin_linux(&l.dossier.prendre()))),
        ["fd"] if proche => {
            let t = q.objets.prendre();
            Some(Vu::Dossier(t.iter().enumerate().filter(|(_, o)| o.is_some()).map(|(i, _)| (format!("{i}"), false)).collect()))
        }
        ["fd", n] if proche => q.objet(n.parse().ok()?).ok().map(|o| Vu::Lien(nom_objet(&o))),
        _ => None,
    }
}

/// Le nom d'un objet ouvert (`readlink /proc/self/fd/N`).
fn nom_objet(o: &Objet) -> String {
    match o {
        Objet::Terminal(_) => String::from("/dev/tty"),
        Objet::Fichier(f) => {
            let f = f.prendre();
            match &f.vers {
                Vers::Volume(v) => format!("{}:{}", v.nom, f.chemin),
                _ => f.chemin.clone(),
            }
        }
        Objet::Dossier(d) => linux::chemin_linux(&d.prendre().chemin),
        Objet::Tube(_) => String::from("pipe:[1]"),
        Objet::Special(x) => format!("/dev/{}", x.nom()),
        Objet::Prise(_) => String::from("socket:[0]"),
        Objet::PriseLx(x) => format!("socket:[{}]", x.numero),
        Objet::Epoll(_) => String::from("anon_inode:[eventpoll]"),
        Objet::Evenement(_) => String::from("anon_inode:[eventfd]"),
        Objet::Entree | Objet::Sortie => String::from("/dev/console"),
        _ => String::from("anon_inode:[voxelasm]"),
    }
}
