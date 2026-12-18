//! Le premier programme de Linux dans le caisson (`/init` du disque mémoire). Il monte `/dev`, `/proc`,
//! `/sys` et `/tmp`, se présente, puis :
//! - avec `voxel.essai` sur la ligne de commande du noyau : un essai sans clavier (processeur vu, mémoire,
//!   fichiers, deux fils de calcul), puis il éteint la machine virtuelle ;
//! - sinon, la **coquille** : quelques commandes sur la console (le port série, vu dans le monde), dont
//!   `coffre`, `prendre` et `deposer`, qui échangent des fichiers avec le coffre voisin du caisson par la boîte
//!   d'échange (ports d'E/S 0x5F0 à 0x5F7, voir `appels::caisson` dans VoxelAsm), et `reseau`, `web`,
//!   `telecharger` quand le caisson a le réseau (module `reseau`). Une seconde coquille tourne sur `tty1`, la
//!   console de l'écran graphique (F12 dans le monde), relancée si elle se termine.

mod disque;
mod reseau;

use std::fs;
use std::io::{self, BufRead, Write};
use std::time::Instant;

fn appel(n: u64, a: [u64; 5]) -> i64 {
    let r: i64;
    unsafe {
        core::arch::asm!("syscall", inlateout("rax") n as i64 => r, in("rdi") a[0], in("rsi") a[1], in("rdx") a[2],
            in("r10") a[3], in("r8") a[4], lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    r
}

fn monter(source: &str, cible: &str, genre: &str) {
    let _ = fs::create_dir_all(cible);
    let c = |s: &str| {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    };
    let (s, t, g) = (c(source), c(cible), c(genre));
    let r = appel(165, [s.as_ptr() as u64, t.as_ptr() as u64, g.as_ptr() as u64, 0, 0]);
    if r < 0 && r != -16 {
        println!("caisson : {cible} non monte ({r})");
    }
}

/// Éteint (ou redémarre) la machine virtuelle.
fn arreter(redemarrer: bool) -> ! {
    disque::fermer();
    let commande = if redemarrer { 0x0123_4567 } else { 0x4321_FEDC };
    appel(169, [0xFEE1_DEAD, 672_274_793, commande, 0, 0]);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// La boîte d'échange : une demande, puis sa réponse (0 et les données, ou 1 et un message).
mod boite {
    use std::time::{Duration, Instant};

    const BOITE: u16 = 0x5F0;

    fn sortie8(port: u16, v: u8) {
        unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") v, options(nostack)) };
    }
    fn sortie32(port: u16, v: u32) {
        unsafe { core::arch::asm!("out dx, eax", in("dx") port, in("eax") v, options(nostack)) };
    }
    fn entree8(port: u16) -> u8 {
        let v: u8;
        unsafe { core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nostack)) };
        v
    }
    fn entree32(port: u16) -> u32 {
        let v: u32;
        unsafe { core::arch::asm!("in eax, dx", in("dx") port, out("eax") v, options(nostack)) };
        v
    }

    /// Le droit d'utiliser les ports de la boîte (ioperm), une fois.
    fn ouvrir() -> Result<(), String> {
        static OUVERTE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *OUVERTE.get_or_init(|| super::appel(173, [u64::from(BOITE), 8, 1, 0, 0]) == 0) {
            Ok(())
        } else {
            Err(String::from("pas de boite d'echange"))
        }
    }

    pub fn demander(d: &[u8]) -> Result<Vec<u8>, String> {
        ouvrir()?;
        sortie8(BOITE + 1, 0);
        let mut morceaux = d.chunks_exact(4);
        for m in &mut morceaux {
            sortie32(BOITE + 4, u32::from_le_bytes(m.try_into().unwrap()));
        }
        for &b in morceaux.remainder() {
            sortie8(BOITE, b);
        }
        sortie8(BOITE + 1, 1);
        let debut = Instant::now();
        loop {
            match entree8(BOITE + 1) {
                1 => break,
                0 if debut.elapsed() < Duration::from_secs(30) => std::thread::sleep(Duration::from_millis(5)),
                0 => return Err(String::from("le caisson ne repond pas")),
                _ => return Err(String::from("pas de boite d'echange")),
            }
        }
        let n = entree32(BOITE + 2) as usize;
        let mut r = Vec::with_capacity(n);
        while r.len() + 4 <= n {
            r.extend_from_slice(&entree32(BOITE + 4).to_le_bytes());
        }
        while r.len() < n {
            r.push(entree8(BOITE));
        }
        match r.first() {
            Some(0) => Ok(r[1..].to_vec()),
            Some(_) => Err(String::from_utf8_lossy(&r[1..]).into_owned()),
            None => Err(String::from("reponse vide")),
        }
    }
}

/// Un nom de fichier sûr tiré d'un nom de document.
fn nom_sur(nom: &str) -> String {
    let n: String = nom.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    if n.is_empty() || n.starts_with('.') { format!("document{n}") } else { n }
}

fn coffre() {
    match boite::demander(b"L") {
        Ok(r) => {
            let texte = String::from_utf8_lossy(&r);
            if texte.is_empty() {
                println!("le coffre est vide");
            }
            for l in texte.lines() {
                let c: Vec<&str> = l.splitn(4, '\t').collect();
                if let [n, genre, taille, nom] = c[..] {
                    println!("{n:>3}  {genre:<9} {taille:>9} o  {nom}");
                }
            }
        }
        Err(e) => println!("coffre : {e}"),
    }
}

fn prendre(reste: &str) {
    let (n, destination) = reste.split_once(' ').unwrap_or((reste, ""));
    let Ok(n) = n.trim().parse::<u32>() else {
        println!("prendre N [fichier] : N est le numero donne par « coffre »");
        return;
    };
    let mut q = vec![b'R'];
    q.extend_from_slice(&n.to_le_bytes());
    match boite::demander(&q) {
        Ok(r) if r.len() >= 2 => {
            let l = usize::from(u16::from_le_bytes([r[0], r[1]]));
            let nom = String::from_utf8_lossy(r.get(2..2 + l).unwrap_or(&[])).into_owned();
            let contenu = r.get(2 + l..).unwrap_or(&[]);
            let chemin = if destination.trim().is_empty() { format!("/tmp/{}", nom_sur(&nom)) } else { destination.trim().to_string() };
            match fs::write(&chemin, contenu) {
                Ok(()) => println!("{nom} -> {chemin} ({} octets)", contenu.len()),
                Err(e) => println!("prendre : {chemin} : {e}"),
            }
        }
        Ok(_) => println!("prendre : reponse invalide"),
        Err(e) => println!("prendre : {e}"),
    }
}

/// Range `contenu` dans le coffre sous le nom `nom` ; rend le numéro du document.
fn ranger(nom: &str, contenu: &[u8]) -> Result<u32, String> {
    let mut q = vec![b'W'];
    q.extend_from_slice(&(nom.len().min(255) as u16).to_le_bytes());
    q.extend_from_slice(&nom.as_bytes()[..nom.len().min(255)]);
    q.extend_from_slice(contenu);
    match boite::demander(&q) {
        Ok(r) if r.len() >= 4 => Ok(u32::from_le_bytes(r[..4].try_into().unwrap())),
        Ok(_) => Err(String::from("reponse invalide")),
        Err(e) => Err(e),
    }
}

fn deposer(reste: &str) {
    let (chemin, nom) = reste.split_once(' ').unwrap_or((reste, ""));
    let contenu = match fs::read(chemin) {
        Ok(c) => c,
        Err(e) => {
            println!("deposer : {chemin} : {e}");
            return;
        }
    };
    let nom = if nom.trim().is_empty() { chemin.rsplit('/').next().unwrap_or(chemin) } else { nom.trim() };
    match ranger(nom, &contenu) {
        Ok(n) => println!("{chemin} depose dans le coffre : {nom} (document {n})"),
        Err(e) => println!("deposer : {e}"),
    }
}

/// `alpine [commande]` : Alpine Linux (déballé dans `/alpine` du disque mémoire, voir `tools/fetch-linux.sh`),
/// sa coquille (`exit` pour revenir) ou une commande. Avec un disque, Alpine y est copié la première fois et
/// tourne de là (ce qu'on y installe est gardé) ; sinon depuis la mémoire. On y entre par `chroot`, avec
/// `/proc`, `/sys`, `/dev`, `/tmp` et le serveur de noms de l'init ; la coquille prend la console (Ctrl-C).
fn alpine(reste: &str) {
    use std::os::unix::process::CommandExt;
    if fs::metadata("/alpine/bin/busybox").is_err() {
        println!("alpine : absent de ce disque memoire (make linux-deps)");
        return;
    }
    let racine = if disque::monte() {
        if fs::metadata("/disque/alpine/bin/busybox").is_err() {
            println!("alpine : installation sur le disque...");
            match disque::installer_alpine() {
                Ok(n) => println!("alpine : installe sur le disque ({n} entrees)"),
                Err(e) => println!("alpine : installation impossible ({e}) : il tourne en memoire"),
            }
        }
        if fs::metadata("/disque/alpine/bin/busybox").is_ok() { "/disque/alpine" } else { "/alpine" }
    } else {
        "/alpine"
    };
    if fs::metadata(format!("{racine}/proc/self")).is_err() {
        monter("proc", &format!("{racine}/proc"), "proc");
        monter("sysfs", &format!("{racine}/sys"), "sysfs");
        monter("devtmpfs", &format!("{racine}/dev"), "devtmpfs");
        monter("tmpfs", &format!("{racine}/tmp"), "tmpfs");
        let nom = b"caisson";
        appel(170, [nom.as_ptr() as u64, nom.len() as u64, 0, 0, 0]); // sethostname
        let _ = fs::write(format!("{racine}/etc/hostname"), "caisson\n");
    }
    if let Ok(r) = fs::read("/etc/resolv.conf") {
        let _ = fs::write(format!("{racine}/etc/resolv.conf"), r);
    }
    let mut c = std::process::Command::new("/bin/sh");
    if reste.trim().is_empty() {
        c.arg("-l");
    } else {
        c.args(["-c", reste]);
    }
    c.env_clear()
        .env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", "/root")
        .env("TERM", if ECRAN.load(std::sync::atomic::Ordering::Relaxed) { "linux" } else { "vt100" })
        .env("LANG", "C.UTF-8");
    let racine = format!("{racine}\0").into_bytes();
    let barre = b"/\0";
    // SAFETY: entre fork et exec, seulement des appels système directs (rien n'est alloué).
    unsafe {
        c.pre_exec(move || {
            if appel(161, [racine.as_ptr() as u64, 0, 0, 0, 0]) < 0 || appel(80, [barre.as_ptr() as u64, 0, 0, 0, 0]) < 0 {
                return Err(io::Error::other("chroot"));
            }
            // Une session à elle, la console pour terminal (Ctrl-C, contrôle des tâches).
            appel(112, [0; 5]); // setsid
            appel(16, [0, 0x540E, 1, 0, 0]); // ioctl(0, TIOCSCTTY, 1)
            Ok(())
        });
    }
    match c.status() {
        Ok(e) if !reste.trim().is_empty() && !e.success() => println!("alpine : {e}"),
        Ok(_) => {}
        Err(e) => println!("alpine : {e}"),
    }
}

/// `telecharger URL [nom]` : le fichier va droit dans le coffre.
fn telecharger(reste: &str) {
    let (url, nom) = reste.split_once(' ').unwrap_or((reste, ""));
    let nom = match nom.trim() {
        "" => url.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty() && !n.contains(':')).unwrap_or("page.html"),
        n => n,
    };
    match reseau::obtenir(url) {
        Ok(p) if p.statut.split_whitespace().nth(1) == Some("200") => match ranger(nom, &p.corps) {
            Ok(n) => println!("{url} -> coffre : {nom} ({} octets, document {n})", p.corps.len()),
            Err(e) => println!("telecharger : {e}"),
        },
        Ok(p) => println!("telecharger : {}", p.statut),
        Err(e) => println!("telecharger : {e}"),
    }
}

fn lire(chemin: &str) -> String {
    fs::read_to_string(chemin).unwrap_or_default()
}

fn champ<'a>(texte: &'a str, nom: &str) -> Option<&'a str> {
    texte.lines().find(|l| l.starts_with(nom)).and_then(|l| l.split_once(':')).map(|(_, v)| v.trim())
}

fn presenter() {
    let version = lire("/proc/sys/kernel/osrelease");
    println!();
    println!("Caisson VoxelAsm : Linux {} ({} Mio)", version.trim(), memoire_mio());
}

fn memoire_mio() -> u64 {
    champ(&lire("/proc/meminfo"), "MemTotal")
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(0, |k| k / 1024)
}

/// Les nombres premiers sous `n` (crible), pour faire travailler le processeur.
fn premiers(n: usize) -> usize {
    let mut c = vec![true; n];
    let mut compte = 0;
    for i in 2..n {
        if c[i] {
            compte += 1;
            let mut j = i * i;
            while j < n {
                c[j] = false;
                j += i;
            }
        }
    }
    compte
}

fn essai() {
    let cpu = lire("/proc/cpuinfo");
    let drapeaux = champ(&cpu, "flags").unwrap_or("");
    println!(
        "caisson : processeur {}, hyperviseur {}, sse2 {}, avx {}",
        champ(&cpu, "model name").unwrap_or("?"),
        if drapeaux.split(' ').any(|f| f == "hypervisor") { "vu" } else { "absent" },
        if drapeaux.split(' ').any(|f| f == "sse2") { "oui" } else { "non" },
        if drapeaux.split(' ').any(|f| f == "avx") { "oui" } else { "non" }
    );
    println!("caisson : memoire {} Mio", memoire_mio());
    // Un fichier écrit puis relu.
    let texte: String = (0..2000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
    let bon = fs::write("/tmp/essai.txt", &texte).is_ok() && lire("/tmp/essai.txt") == texte;
    println!("caisson : fichier ecrit et relu : {}", if bon { "identique" } else { "different" });
    // Deux fils de calcul (registres flottants compris).
    let t = Instant::now();
    let fils: Vec<_> = (0..2)
        .map(|k| {
            std::thread::spawn(move || {
                let mut s = 0f64;
                for i in 1..200_000u64 {
                    s += 1.0 / (i as f64 + k as f64);
                }
                (premiers(300_000), s)
            })
        })
        .collect();
    let r: Vec<_> = fils.into_iter().map(|f| f.join().unwrap()).collect();
    println!(
        "caisson : deux fils : {} et {} nombres premiers, sommes {:.6} et {:.6}, {} ms",
        r[0].0,
        r[1].0,
        r[0].1,
        r[1].1,
        t.elapsed().as_millis()
    );
    let processus = fs::read_dir("/proc").map_or(0, |d| d.filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().parse::<u32>().is_ok()).count());
    println!("caisson : {} processus, en marche depuis {} s", processus, lire("/proc/uptime").split('.').next().unwrap_or("?"));
    println!("caisson : essai fini");
}

const AIDE: &str = "commandes : aide, ls [dossier], cat fichier, ecrire fichier texte, echo texte, uname, memoire, \
processus, date, eteindre, redemarrer ; le coffre voisin : coffre, prendre N [fichier], deposer fichier [nom] ; \
le reseau : reseau, web URL [fichier], telecharger URL [nom] (dans le coffre), confiance certificat (http et https) ; \
les logiciels : alpine [commande] (Alpine Linux : apk, busybox… ; exit pour revenir) ; disque (gardé dans \
le monde)";

fn coquille() {
    println!("Tapez « aide » pour la liste des commandes.");
    let entree = io::stdin();
    loop {
        print!("caisson$ ");
        let _ = io::stdout().flush();
        let mut ligne = String::new();
        if entree.lock().read_line(&mut ligne).unwrap_or(0) == 0 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            continue;
        }
        let ligne = ligne.trim();
        let (commande, reste) = ligne.split_once(' ').unwrap_or((ligne, ""));
        match commande {
            "" => {}
            "aide" => println!("{AIDE}"),
            "ls" => match fs::read_dir(if reste.is_empty() { "." } else { reste }) {
                Ok(d) => {
                    let mut noms: Vec<String> = d
                        .filter_map(|e| e.ok())
                        .map(|e| {
                            let n = e.file_name().to_string_lossy().into_owned();
                            if e.path().is_dir() { n + "/" } else { n }
                        })
                        .collect();
                    noms.sort();
                    println!("{}", noms.join("  "));
                }
                Err(e) => println!("ls : {e}"),
            },
            "cat" => match fs::read_to_string(reste) {
                Ok(t) if t.ends_with('\n') || t.is_empty() => print!("{t}"),
                Ok(t) => println!("{t}"),
                Err(e) => println!("cat : {e}"),
            },
            "ecrire" => {
                let (f, t) = reste.split_once(' ').unwrap_or((reste, ""));
                if let Err(e) = fs::write(f, format!("{t}\n")) {
                    println!("ecrire : {e}");
                }
            }
            "echo" => println!("{reste}"),
            "coffre" => coffre(),
            "prendre" => prendre(reste),
            "deposer" => deposer(reste),
            "telecharger" => telecharger(reste),
            "web" => reseau::web(reste),
            "reseau" => reseau::etat(),
            "confiance" => reseau::confiance(reste),
            "alpine" => alpine(reste),
            "disque" => disque::etat(),
            "uname" => println!("Linux {} {}", lire("/proc/sys/kernel/osrelease").trim(), lire("/proc/sys/kernel/version").trim()),
            "memoire" => {
                let m = lire("/proc/meminfo");
                for c in ["MemTotal", "MemFree", "MemAvailable"] {
                    println!("{c} : {}", champ(&m, c).unwrap_or("?"));
                }
            }
            "processus" => {
                if let Ok(d) = fs::read_dir("/proc") {
                    for e in d.filter_map(|e| e.ok()) {
                        let n = e.file_name().to_string_lossy().into_owned();
                        if n.parse::<u32>().is_ok() {
                            println!("{n:>6}  {}", lire(&format!("/proc/{n}/comm")).trim());
                        }
                    }
                }
            }
            "date" => println!("{}", lire("/proc/driver/rtc").lines().take(2).collect::<Vec<_>>().join(" ")),
            "eteindre" => arreter(false),
            "redemarrer" => arreter(true),
            _ => println!("{commande} : commande inconnue ({AIDE})"),
        }
    }
}

/// Cette coquille est celle de l'écran graphique (`tty1`).
static ECRAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const ARGUMENT_ECRAN: &str = "--coquille-tty1";

/// La coquille de l'écran graphique : `/init` relancé sur `tty1` (sa propre session, `tty1` pour terminal), et
/// relancé encore s'il se termine.
fn coquille_ecran() {
    use std::os::unix::process::CommandExt;
    std::thread::spawn(|| {
        loop {
            let tty = || fs::OpenOptions::new().read(true).write(true).open("/dev/tty1");
            let (Ok(a), Ok(b), Ok(c)) = (tty(), tty(), tty()) else {
                println!("caisson : pas de console tty1");
                return;
            };
            let mut commande = std::process::Command::new("/init");
            commande.arg(ARGUMENT_ECRAN).stdin(a).stdout(b).stderr(c);
            // SAFETY: entre fork et exec, seulement des appels système directs (rien n'est alloué).
            unsafe {
                commande.pre_exec(|| {
                    appel(112, [0; 5]); // setsid
                    appel(16, [0, 0x540E, 1, 0, 0]); // ioctl(0, TIOCSCTTY, 1)
                    Ok(())
                });
            }
            if commande.status().is_err() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some(ARGUMENT_ECRAN) {
        ECRAN.store(true, std::sync::atomic::Ordering::Relaxed);
        println!("Caisson VoxelAsm : ecran graphique (F12 dans le monde : retour au terminal).");
        coquille();
        return;
    }
    monter("devtmpfs", "/dev", "devtmpfs");
    monter("proc", "/proc", "proc");
    monter("sysfs", "/sys", "sysfs");
    monter("tmpfs", "/tmp", "tmpfs");
    presenter();
    match reseau::demarrer() {
        Ok(a) => println!("caisson : reseau : adresse {}, passerelle {}, noms {}", a.ip, a.passerelle, a.dns),
        Err(e) => println!("caisson : reseau : {e}"),
    }
    match disque::demarrer() {
        Ok(x) => println!("caisson : disque : {x}"),
        Err(e) => println!("caisson : disque : {e}"),
    }
    if lire("/proc/cmdline").split_whitespace().any(|m| m == "voxel.essai") {
        essai();
        arreter(false);
    }
    coquille_ecran();
    coquille();
}
