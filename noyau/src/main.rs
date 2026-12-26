//! Le noyau du système (phases B et C : le noyau et ses pilotes de base).
//!
//! Le chargeur UEFI l'a copié en haut de l'espace d'adressage et lui passe [`InfosDemarrage`]. Le noyau :
//! 1. installe ses tables du processeur (les exceptions affichent l'écran d'erreur) et son journal série ;
//! 2. prend la mémoire en main (cadres, ses propres tables des pages, tas) et passe sur une pile à lui ;
//! 3. lit les tables ACPI, étalonne le temps, allume les APIC et la minuterie, démarre tous les cœurs ;
//! 4. parcourt le bus PCI, lit l'horloge, prend le clavier et la souris (PS/2, USB), les disques (SATA, NVMe,
//!    USB), leurs partitions et leurs volumes FAT32, et retrouve son volume de démarrage ;
//! 5. lance des tâches de démonstration et montre l'état du système à l'écran ;
//! 6. éteint la machine au bouton d'alimentation.
//!
//! Options (`\VOXELASM\OPTIONS.TXT`) : `clavier-qwertz`, `clavier-qwerty` (AZERTY sinon) ; pour les essais :
//! `test-panne` (exception), `test-panique`, `test-ecriture` (écriture dans le code du noyau, interdite),
//! `test-pile` (débordement de pile d'une tâche), `test-redemarrage`, `test-extinction` (au bout d'une seconde),
//! `test-fichiers` (écritures et lectures sur chaque volume FAT32), `test-script=CHEMIN` (un script donné à la
//! coquille d'Alpine, avec tous les droits).
//!
//! Réseau : `dns=a.b.c.d[:port]` (serveur de noms, sinon celui du DHCP), `ntp=nom[:port]` (heure, sinon
//! pool.ntp.org), `ip=a.b.c.d/masque[/passerelle]` (adresse fixe, sinon DHCP) ; `test-reseau=a.b.c.d:port` lance
//! les programmes d'essai SONDE et RESEAUC vers ce serveur (`tools/reseau-essai.py`).

#![no_std]
#![no_main]

extern crate alloc;

/// Écrit sur le port série seulement.
#[macro_export]
macro_rules! journal {
    ($($a:tt)*) => { $crate::serie::ecrire(format_args!($($a)*)) };
}

/// Écrit sur le port série et, si l'écran est prêt, à l'écran.
macro_rules! afficher {
    ($($a:tt)*) => {{
        $crate::serie::ecrire(format_args!($($a)*));
        if !$crate::monde::actif() {
            if let Some(c) = $crate::ecran::CONSOLE.prendre().as_mut() {
                let _ = core::fmt::Write::write_fmt(c, format_args!($($a)*));
            }
        }
    }};
}

mod acpi;
mod ahci;
mod alimentation;
mod apic;
mod coeurs;
mod cpu;
mod disques;
mod entrees;
mod espace;
mod fat;
mod ecran;
mod horloge;
mod hyperviseur;
mod interruptions;
mod memoire;
mod magasin;
mod monde;
mod msc;
mod nvme;
mod panne;
mod partitions;
mod pci;
mod processus;
mod reseau;
mod police;
mod ps2;
mod rtc;
mod serie;
mod son;
mod virtio;
mod stockage;
mod systeme;
mod tas;
mod taches;
mod verrou;
mod xhci;

use alloc::vec::Vec;
use core::fmt::Write;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use demarrage::{FormatPixel, InfosDemarrage, MAGIE};
use ecran::{CONSOLE, Console, Rvb};

const CIEL_HAUT: Rvb = Rvb(96, 156, 230);
const CIEL_BAS: Rvb = Rvb(190, 222, 250);

#[unsafe(no_mangle)]
extern "sysv64" fn _start(infos: &'static InfosDemarrage) -> ! {
    serie::init();
    interruptions::init_demarrage();
    journal!("\nNoyau : demarre (VoxelAsm, Rust)\n");
    if infos.magie != MAGIE {
        // Chargeur d'une autre version : rien de ce qu'il transmet n'est sûr, pas même l'écran.
        journal!("Noyau : chargeur incompatible (marque {:#x})\n", infos.magie);
        cpu::arreter();
    }
    unsafe { memoire::basculer(infos, suite) }
}

/// Suite du démarrage, sur les tables des pages et la pile du noyau.
extern "sysv64" fn suite(infos: u64) -> ! {
    let infos: &'static InfosDemarrage = unsafe { &*(infos as *const InfosDemarrage) };
    let (libres, total) = memoire::bilan();
    journal!("Memoire : tables du noyau en place, {} Mio libres sur {} Mio\n", libres >> 8, total >> 8);

    // L'écran, avec un ciel de jour en fond : le monde viendra s'y dessiner.
    let surface = *ecran::init(&infos.ecran);
    surface.degrade(CIEL_HAUT, CIEL_BAS);
    let echelle = if surface.largeur >= 1600 { 3 } else { 2 };
    let marge = 16 * echelle;
    let mut console = Console::new(surface, marge, marge, echelle + 2);
    console.ombre = Some(Rvb(30, 50, 90));
    let _ = write!(console, "VoxelAsm");
    console.a_la_ligne();
    console.echelle = echelle;
    let _ = write!(console, "Le système démarre (noyau en Rust, phase N)\n\n");
    *CONSOLE.prendre() = Some(console);

    let mut tampon = [0u8; 48];
    afficher!("Processeur : {}\n", cpu::nom(&mut tampon));
    afficher!("Mémoire : {} Mio libres sur {} Mio\n", libres >> 8, total >> 8);
    let e = &infos.ecran;
    let format = match e.format {
        FormatPixel::Bvr => "BVR",
        FormatPixel::Rvb => "RVB",
        FormatPixel::Masques => "masques",
    };
    afficher!("Écran : {} × {}, {}, écritures combinées\n", e.largeur, e.hauteur, format);

    let a = acpi::init(infos.rsdp);
    match a {
        Some(a) => afficher!(
            "ACPI : révision {}, « {} », {} tables, {} cœurs, {} IOAPIC\n",
            a.revision,
            core::str::from_utf8(&a.oem).unwrap_or("?").trim(),
            a.tables.len(),
            a.cpus.iter().filter(|c| c.actif).count(),
            a.ioapics.len()
        ),
        None => afficher!("ACPI : absent\n"),
    }
    let reference = horloge::init(infos.tsc_hz);

    coeurs::init_premier();
    if let Some(a) = a {
        apic::preparer_ioapics(a);
    }
    apic::etalonner_minuterie();
    afficher!(
        "Horloge : TSC {}.{:03} GHz ({}), minuterie APIC {} MHz, {}\n",
        horloge::tsc_hz() / 1_000_000_000,
        horloge::tsc_hz() / 1_000_000 % 1000,
        reference,
        apic::minuterie_hz() / 1_000_000,
        if apic::x2() { "x2APIC" } else { "xAPIC" }
    );
    interruptions::enregistrer(interruptions::VECTEUR_HORLOGE, taches::tic);
    interruptions::enregistrer(interruptions::VECTEUR_INVALIDER, espace::invalider);
    interruptions::enregistrer(interruptions::VECTEUR_ERREUR_APIC, |_| {
        journal!("APIC : erreur\n");
        apic::fin();
    });
    apic::demarrer_minuterie(taches::FREQUENCE);
    cpu::permettre_interruptions();

    let n = match a {
        Some(a) => coeurs::demarrer_autres(a),
        None => 1,
    };
    afficher!("Cœurs : {} en marche\n", n);
    journal!("Coeurs : {} en marche\n", n);
    let alimentation = alimentation::init(a, infos.services_execution);
    afficher!("Alimentation : {}", alimentation);
    match a.and_then(|a| a.s5) {
        Some((x, y)) => afficher!(", extinction S5 ({}, {})\n", x, y),
        None => afficher!(", extinction par le firmware\n"),
    }
    journal!("Alimentation : {}\n", alimentation);

    let fonctions = pci::init(a);
    journal!("PCI : {} fonctions ({})\n", fonctions.len(), if pci::ecam() { "PCI Express" } else { "ports 0xCF8" });
    for f in fonctions {
        journal!(
            "PCI : {:02x}:{:02x}.{} {:04x}:{:04x} {:06x} {}\n",
            f.bus, f.appareil, f.fonction, f.fabricant, f.modele, f.classe, f.nom()
        );
    }
    afficher!("PCI : {} fonctions\n", fonctions.len());
    match rtc::init(a) {
        Some(d) => {
            afficher!("Date : {}\n", d);
            journal!("Date : {:04}-{:02}-{:02} {:02}:{:02}:{:02}\n", d.annee, d.mois, d.jour, d.heure, d.minute, d.seconde);
        }
        None => afficher!("Date : horloge illisible\n"),
    }
    if infos.option("clavier-qwertz") {
        entrees::regler_disposition(entrees::Disposition::Qwertz);
    } else if infos.option("clavier-qwerty") {
        entrees::regler_disposition(entrees::Disposition::Qwerty);
    }
    let ps2 = ps2::init(a);
    afficher!("PS/2 : {}\n", ps2);
    taches::lancer("entrées", echo_entrees, 0);

    // Disques.
    stockage::regler_demarrage(&infos.volume);
    for f in fonctions {
        match f.classe {
            0x010601 => {
                ahci::init(f);
            }
            0x010802 => {
                nvme::init(f);
            }
            0x0C0330 => {
                xhci::init(f);
            }
            0x040300 => {
                if let Some(d) = son::init(f) {
                    afficher!("Son : {}\n", d);
                    journal!("Son : {}\n", d);
                }
            }
            _ if f.fabricant == virtio::FABRICANT && f.modele == 0x1059 => {
                if let Some(d) = son::init_virtio(f) {
                    afficher!("Son : {}\n", d);
                    journal!("Son : {}\n", d);
                }
            }
            _ => {
                if let Some(d) = reseau::init(f, infos.options()) {
                    afficher!("Réseau : {}\n", d);
                }
            }
        }
    }
    for d in disques::liste() {
        let ligne = alloc::format!(
            "Disque {} : {}, {}, {} ({} octets par secteur)",
            d.numero,
            d.genre,
            d.modele,
            disques::taille_lisible(d.octets()),
            d.taille_secteur
        );
        afficher!("{}\n", ligne);
    }
    let demarrage = volumes(infos);
    systeme::init(infos);
    if demarrage.is_some() && !infos.option("sans-programmes") {
        taches::lancer("programmes", lancer_programmes, 0);
    }
    if let Some(script) = infos.options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-script=")) {
        taches::lancer("essai-script", essai_script, alloc::boxed::Box::into_raw(alloc::boxed::Box::new(alloc::string::String::from(script))) as usize);
    }
    if let Some(serveur) = infos.options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-reseau=")) {
        let serveur = alloc::boxed::Box::new(alloc::string::String::from(serveur));
        taches::lancer("essai-reseau", essai_reseau, alloc::boxed::Box::into_raw(serveur) as usize);
    }
    if infos.option("test-son") && son::present() {
        taches::lancer("essai-son", |_| {
            son::ton(440, 1000);
            taches::dormir_ms(200);
            let (j, m) = son::bilan();
            journal!("Son : ton d'essai 440 Hz joue ({} trames, {} manquees)\n", j, m);
        }, 0);
    }
    hyperviseur::init();
    if let Some(c) = infos.options().split_ascii_whitespace().find_map(|o| o.strip_prefix("caisson-coeur=")) {
        hyperviseur::COEUR_IMPOSE.store(c.parse().unwrap_or(u32::MAX), core::sync::atomic::Ordering::Relaxed);
    }
    if infos.option("test-caisson") {
        taches::lancer_flottant("caisson", hyperviseur::essai::essai, 0);
    }
    if infos.option("test-linux") {
        taches::lancer("essai-linux", |_| hyperviseur::linux::essai(), 0);
    }
    if infos.option("test-coupure") {
        taches::lancer("essai-coupure", |_| magasin::essai_coupure(), 0);
    }
    if infos.option("test-fichiers") {
        // Après l'arrivée des clés USB (énumérées en arrière-plan).
        taches::lancer("essai-fichiers", |_| {
            taches::dormir_ms(3000);
            for (v, _) in stockage::volumes() {
                essai_fichiers(&v);
            }
        }, 0);
    }

    essai_tas();
    essais(infos);

    // Tâches de démonstration : du calcul sur tous les cœurs (repris de force à chaque tranche), et une tâche
    // qui dort pour vérifier la précision du sommeil.
    let calculs = 2 * n;
    for i in 0..calculs {
        taches::lancer("calcul", calcul, i);
    }
    taches::lancer("sommeil", sommeil, 0);
    afficher!("Tâches : {} de calcul lancées\n\n", calculs);
    journal!("Taches : {} de calcul lancees\n", calculs);
    let y_etat = CONSOLE.prendre().as_ref().map_or(0, |c| c.y);

    // Le moteur du monde prend l'écran, le clavier et la souris.
    if !infos.option("sans-monde") && !monde::lancer(infos, demarrage.as_ref()) && systeme::en_essai() {
        systeme::echouer("le monde ne se lance pas");
    }

    // Cette tâche (le fil de démarrage) affiche l'état du système quatre fois par seconde.
    let mut bilan_ecrit = false;
    loop {
        if !monde::actif() {
            etat(&surface, marge, y_etat, echelle, calculs);
        }
        if !bilan_ecrit && horloge::ms() > 3000 {
            bilan_ecrit = true;
            bilan(calculs);
            if monde::actif() {
                // Le monde a besoin des cœurs : le calcul de démonstration s'arrête.
                ARRET_CALCUL.store(true, Ordering::Relaxed);
            }
        }
        taches::dormir_ms(250);
    }
}

/// Nombres premiers trouvés par chaque tâche de calcul, et les cœurs sur lesquels elle a tourné.
static PREMIERS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
static COEURS_VUS: [AtomicU64; 128] = [const { AtomicU64::new(0) }; 128];
static SOMMEIL_MESURE: AtomicUsize = AtomicUsize::new(0);
static ARRET_CALCUL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn calcul(i: usize) {
    let i = i % 128;
    let mut n: u64 = 3;
    while !ARRET_CALCUL.load(Ordering::Relaxed) {
        if (3..).step_by(2).take_while(|d| d * d <= n).all(|d| n % d != 0) {
            PREMIERS[i].fetch_add(1, Ordering::Relaxed);
        }
        n += 2;
        COEURS_VUS[i].fetch_or(1 << (taches::courante().coeur.load(Ordering::Relaxed) % 64), Ordering::Relaxed);
    }
}

/// Écrit dans le journal chaque touche et chaque clic reçus (pour les tests), et compte les mouvements.
static TEXTE: verrou::Verrou<alloc::string::String> = verrou::Verrou::new(alloc::string::String::new());
static SOURIS: [core::sync::atomic::AtomicI32; 3] = [const { core::sync::atomic::AtomicI32::new(0) }; 3];

fn echo_entrees(_: usize) {
    loop {
        entrees::SIGNAL.attendre_que(u64::MAX, entrees::en_attente);
        while let Some(e) = entrees::lire() {
            match e {
                entrees::Evenement::Touche { usage, appuyee: true, caractere, source } => {
                    let origine = if source == 0 { "PS/2" } else { "USB" };
                    {
                        let mut t = TEXTE.prendre();
                        match caractere {
                            Some('\u{8}') => {
                                t.pop();
                            }
                            Some('\n') => t.clear(),
                            Some(c) => {
                                if t.chars().count() >= 60 {
                                    t.remove(0);
                                }
                                t.push(c);
                            }
                            None => {}
                        }
                    }
                    match caractere {
                        Some('\n') => journal!("Touche {} : {:#04x} Entree\n", origine, usage),
                        Some(c) => journal!("Touche {} : {:#04x} '{}'\n", origine, usage, c),
                        None => journal!("Touche {} : {:#04x} {}\n", origine, usage, entrees::nom_touche(usage)),
                    }
                }
                entrees::Evenement::Souris { dx, dy, molette, boutons } => {
                    SOURIS[0].fetch_add(dx, Ordering::Relaxed);
                    SOURIS[1].fetch_add(dy, Ordering::Relaxed);
                    SOURIS[2].store(i32::from(boutons), Ordering::Relaxed);
                    journal!("Souris : {} {} {} {}\n", dx, dy, molette, boutons)
                }
                _ => {}
            }
        }
    }
}

fn sommeil(_: usize) {
    let debut = horloge::ns();
    taches::dormir_ms(500);
    let mesure = (horloge::ns() - debut) / 1_000_000;
    SOMMEIL_MESURE.store(mesure as usize, Ordering::Relaxed);
    journal!("Sommeil : 500 ms demandees, {} ms mesurees\n", mesure);
}

/// Le temps laissé à une clé USB de démarrage pour se faire connaître.
const ATTENTE_DEMARRAGE_MS: u64 = 15_000;

/// Partitions et volumes FAT32 des disques trouvés au démarrage ; rend le volume de démarrage s'il est retrouvé.
fn volumes(infos: &InfosDemarrage) -> Option<alloc::sync::Arc<fat::Volume>> {
    for d in disques::liste() {
        if d.partition.is_none() {
            stockage::brancher(&d);
        }
    }
    // Démarré depuis une clé USB : sans elle, ni monde enregistré, ni programmes, ni mises à jour.
    let debut = horloge::ms();
    if !stockage::attendre_demarrage(0) && xhci::nombre() > 0 {
        afficher!("En attente du disque de démarrage (USB)…\n");
        let venu = stockage::attendre_demarrage(ATTENTE_DEMARRAGE_MS);
        journal!("Disque de demarrage : {} apres {} ms\n", if venu { "arrive" } else { "absent" }, horloge::ms() - debut);
    }
    let demarrage = stockage::chercher_demarrage(&infos.volume);
    for (v, disque) in stockage::volumes() {
        let libre = v.libre().map_or(alloc::string::String::from("?"), disques::taille_lisible);
        let est = demarrage.as_ref().is_some_and(|d| alloc::sync::Arc::ptr_eq(d, &v));
        afficher!(
            "Volume « {} » : disque {}, {} libres sur {}{}\n",
            v.nom,
            disque,
            libre,
            disques::taille_lisible(v.taille()),
            if est { " (démarrage)" } else { "" }
        );
    }
    match &demarrage {
        Some(v) => journal!("Volume de demarrage : {}\n", v.nom),
        None => {
            afficher!("Volume de démarrage introuvable\n");
            journal!("Volume de demarrage introuvable\n");
        }
    }
    demarrage
}

/// Programmes d'essai (dans `/SYSTEME/PROGRAMMES`), lancés en même temps : calcul dans plusieurs fils,
/// fautes de toutes sortes (seul le fautif s'arrête), fichiers, canaux et mémoire partagée, signaux et droits,
/// programme en C, programme Linux.
fn lancer_programmes(_: usize) {
    use appels::{DROIT_LANCER, DROIT_LIRE, DROITS_TOUS};
    let liste: [(&str, &str, u32); 16] = [
        ("FILS", "", DROITS_TOUS),
        ("PLANTE", "noyau", 0),
        ("PLANTE", "privilege", 0),
        ("PLANTE", "pile", 0),
        ("PLANTE", "division", 0),
        ("BONJOUR", "un deux trois", DROITS_TOUS),
        ("MESSAGER", "", DROIT_LIRE | DROIT_LANCER),
        ("GARDIEN", "", DROIT_LIRE),
        ("BONJOURC", "alpha beta", DROITS_TOUS),
        // Un programme Linux (Rust std, musl), sans machine virtuelle.
        ("LINUXESSAI", "un deux", DROITS_TOUS),
        // busybox d'Alpine, lié dynamiquement à musl (son interprète est chargé avec lui).
        ("/SYSTEME/LINUX/bin/busybox", "echo \"bonjour depuis busybox d'Alpine\"", DROITS_TOUS),
        ("/SYSTEME/LINUX/bin/busybox", "cat /etc/alpine-release", DROITS_TOUS),
        ("/SYSTEME/LINUX/bin/busybox", "ls -l /lib", DROITS_TOUS),
        ("/SYSTEME/LINUX/bin/busybox", "sha256sum /lib/ld-musl-x86_64.so.1", DROITS_TOUS),
        // Sa coquille : fork, execve (commandes trouvées par des liens), tubes, wait4.
        (
            "/SYSTEME/LINUX/bin/busybox",
            "sh -c 'echo \"mots : $(echo un deux trois | wc -w)\"; echo \"dans /bin : $(ls /bin | wc -l)\"; grep PRETTY /etc/os-release | tr a-z A-Z; echo \"coquille finie : $(uname -m)\"; exit 3'",
            DROITS_TOUS,
        ),
        // Le terminal : la coquille de busybox tapée par lui-même (canal, Ctrl-C, signaux de Linux).
        ("TERMINAL", "essai", DROITS_TOUS),
    ];
    let libres_avant = memoire::bilan().0;
    let mut lances = Vec::new();
    for (nom, arguments, droits) in liste {
        let chemin = if nom.contains('/') { alloc::string::String::from(nom) } else { alloc::format!("/SYSTEME/PROGRAMMES/{}.ELF", nom) };
        match processus::lancer_programme(&chemin, arguments, droits, "") {
            Ok(pid) => lances.push((pid, nom)),
            Err(e) => journal!("Programme {} : {}\n", nom, appels::nom_erreur(e)),
        }
    }
    for (pid, nom) in lances {
        let code = processus::attendre(pid).unwrap_or(-1);
        journal!("Programme {} (processus {}) : code {}\n", nom, pid, code);
    }
    let (_, lances, arretes) = processus::bilan();
    journal!("Programmes : {} lances, {} arretes par une faute ou un signal, le systeme continue\n", lances, arretes);
    // Tout ce que les programmes ont pris est rendu (espaces, piles, tables) : à quelques pages près (tas du noyau).
    let libres_apres = memoire::bilan().0;
    let (crees, rendus) = espace::bilan();
    let ecart = libres_avant.saturating_sub(libres_apres) * 4;
    if crees == rendus {
        journal!("Programmes : espaces memoire tous rendus ({}), memoire rendue a {} Kio pres\n", crees, ecart);
    } else {
        journal!("Programmes : {} espaces memoire sur {} pas rendus, memoire rendue a {} Kio pres\n", crees - rendus, crees, ecart);
    }

}

/// Un script donné à la coquille d'Alpine, avec tous les droits (option `test-script=CHEMIN`).
fn essai_script(arg: usize) {
    let script = *unsafe { alloc::boxed::Box::from_raw(arg as *mut alloc::string::String) };
    match processus::lancer_programme("/SYSTEME/LINUX/bin/busybox", &alloc::format!("sh {script}"), appels::DROITS_TOUS, "") {
        Ok(pid) => {
            let code = processus::attendre(pid).unwrap_or(-1);
            journal!("Programme Linux d'essai {} : code {}\n", script, code);
        }
        Err(e) => journal!("Programme Linux d'essai {} : code {}\n", script, appels::nom_erreur(e)),
    }
}

/// Le réseau des programmes Linux, lancés sans machine virtuelle : les commandes d'Alpine contre le serveur
/// d'essai (`tools/reseau-essai.py` ; `$B` est la base de ses ports), et entre elles par la boucle locale.
const ESSAI_RESEAU_LINUX: &str = r#"
echo "noms : $(cat /etc/resolv.conf)"
echo "page : $(wget -qO- http://monde.essai:$((B + 80))/bonjour)"
echo "gros : $(wget -qO- http://$S:$((B + 80))/essai/3000000 | md5sum)"
nslookup monde.essai | grep -A1 ^Name | tr "\n" " "; echo
nslookup rien.essai 2>&1 | grep -o NXDOMAIN | head -n 1
echo "refus : $(wget -qO- http://$S:$((B + 81))/ 2>&1)"
echo "inconnu : $(wget -qO- http://rien.essai/ 2>&1)"
echo "udp : $(echo salut | nc -u -w 1 $S $((B + 7)))"
nc -l -p 7100 > /tmp/recu & sleep 0.3
head -c 500000 /dev/zero | tr "\0" x | nc 127.0.0.1 7100; wait
echo "boucle : $(wc -c < /tmp/recu) $(md5sum < /tmp/recu)"
ping -c 2 -W 2 $S | grep -o "2 packets.*loss"
ping -c 1 -W 2 localhost | grep -o "1 packets.*loss"
wget -qO /tmp/racine.pem http://$S:$((B + 80))/fichier/racine.pem
echo "https : $(SSL_CERT_FILE=/tmp/racine.pem wget -qO- https://$S:$((B + 443))/gros.bin | md5sum)"
echo "https refuse : $(wget -qO- https://$S:$((B + 443))/gros.bin 2>&1 | grep -o "certificate verify failed" | head -n 1)"
echo reseau de Linux fini
"#;

/// Les programmes d'essai du réseau, l'un après l'autre (le second ne s'en sert que pour son écoute).
fn essai_reseau(arg: usize) {
    let serveur = *unsafe { alloc::boxed::Box::from_raw(arg as *mut alloc::string::String) };
    for (nom, arguments) in [("SONDE", alloc::format!("{} 7000", serveur)), ("RESEAUC", serveur.clone())] {
        let chemin = alloc::format!("/SYSTEME/PROGRAMMES/{}.ELF", nom);
        match processus::lancer_programme(&chemin, &arguments, appels::DROIT_RESEAU | appels::DROIT_LIRE, "") {
            Ok(pid) => {
                let code = processus::attendre(pid).unwrap_or(-1);
                journal!("Programme {} (processus {}) : code {}\n", nom, pid, code);
            }
            Err(e) => journal!("Programme {} : {}\n", nom, appels::nom_erreur(e)),
        }
    }
    let (ip, base) = serveur.split_once(':').unwrap_or((&serveur, "0"));
    let essai = alloc::format!("sh -c 'S={ip}; B={base}; {ESSAI_RESEAU_LINUX}'");
    let sans_droit = alloc::string::String::from("wget -qO- http://127.0.0.1/");
    let std = alloc::string::String::from("reseau");
    const BUSYBOX: &str = "/SYSTEME/LINUX/bin/busybox";
    for (chemin, arguments, droits) in [
        (BUSYBOX, essai, appels::DROITS_TOUS),
        ("/SYSTEME/PROGRAMMES/LINUXESSAI.ELF", std, appels::DROIT_LIRE | appels::DROIT_RESEAU),
        (BUSYBOX, sans_droit, appels::DROIT_LIRE),
    ] {
        match processus::lancer_programme(chemin, &arguments, droits, "") {
            Ok(pid) => {
                let code = processus::attendre(pid).unwrap_or(-1);
                journal!("Reseau de Linux (processus {}) : code {}\n", pid, code);
            }
            Err(e) => journal!("Reseau de Linux : {}\n", appels::nom_erreur(e)),
        }
    }
    journal!("Reseau de Linux : essai fini\n");
}

/// Essai des fichiers sur le volume de démarrage : compteur de démarrages, dossier et nom long, suppression.
fn essai_fichiers(v: &fat::Volume) {
    let _ = v.creer_dossier("/VOXELASM");
    let n = v
        .lire("/VOXELASM/DEMARRAGES.TXT")
        .ok()
        .and_then(|t| core::str::from_utf8(&t).ok().and_then(|s| s.trim().parse::<u32>().ok()))
        .unwrap_or(0)
        + 1;
    let ecrit = v.ecrire("/VOXELASM/DEMARRAGES.TXT", alloc::format!("{}\n", n).as_bytes());
    journal!("Fichiers : {} : demarrage numero {} ({:?})\n", v.nom, n, ecrit);
    let gros: Vec<u8> = (0..200_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    let _ = v.creer_dossier("/Essais de VoxelAsm");
    let ecrit = v.ecrire("/Essais de VoxelAsm/Un fichier au nom très long.bin", &gros);
    let relu = v.lire("/essais de voxelasm/UN FICHIER AU NOM TRÈS LONG.BIN");
    journal!(
        "Fichiers : {} : nom long et 200000 octets : {:?}, relu {}\n",
        v.nom,
        ecrit,
        if relu.as_deref() == Ok(&gros[..]) { "identique" } else { "DIFFERENT" }
    );
    let _ = v.ecrire("/Essais de VoxelAsm/court.txt", b"court");
    let liste: Vec<_> = v.lister("/Essais de VoxelAsm").map(|l| l.into_iter().map(|e| e.nom).collect()).unwrap_or_default();
    journal!("Fichiers : {} : dossier {}\n", v.nom, liste.join(", "));
    let s1 = v.supprimer("/Essais de VoxelAsm/court.txt");
    let s2 = v.supprimer("/Essais de VoxelAsm");
    journal!("Fichiers : {} : suppression {:?} {:?} (dossier non vide refuse)\n", v.nom, s1, s2);
}

fn essai_tas() {
    let mut v: Vec<u64> = Vec::new();
    for i in 0..100_000u64 {
        v.push(i * i);
    }
    let mut boites: Vec<alloc::boxed::Box<[u8; 1000]>> = (0..500).map(|_| alloc::boxed::Box::new([7u8; 1000])).collect();
    boites.truncate(10);
    let somme: u64 = v.iter().sum::<u64>() + boites.iter().map(|b| u64::from(b[999])).sum::<u64>();
    let attendu: u64 = (0..100_000u64).map(|i| i * i).sum::<u64>() + 70;
    drop(v);
    drop(boites);
    let (utilise, taille) = tas::bilan();
    journal!(
        "Tas : {} (utilise {} octets, tas de {} Kio)\n",
        if somme == attendu { "ok" } else { "ERREUR" },
        utilise,
        taille / 1024
    );
}

fn essais(infos: &InfosDemarrage) {
    if infos.option("test-panne") {
        afficher!("Essai de l'écran d'erreur : instruction invalide\n");
        unsafe { core::arch::asm!("ud2") };
    }
    if infos.option("test-panique") {
        // Le verrou du journal pris : ni l'écran d'erreur ni le redémarrage ne doivent l'attendre.
        serie::en_ecrivant(|| panic!("essai de l'écran d'erreur"));
    }
    if infos.option("test-ecriture") {
        afficher!("Essai : écriture dans le code du noyau\n");
        unsafe { (essais as *const () as *mut u8).write_volatile(0xC3) };
    }
    if infos.option("test-pile") {
        // Un autre cœur écrit dans le journal au même moment : le message d'erreur doit rester entier.
        taches::lancer("bavarde", |_| loop { journal!("Essai : une ligne pendant la panne\n") }, 0);
        taches::lancer("débordement", |_| {
            taches::dormir_ms(20);
            deborder(0);
        }, 0);
    }
    if infos.option("test-redemarrage") {
        taches::lancer("redémarrage", |_| {
            taches::dormir_ms(1000);
            alimentation::redemarrer();
        }, 0);
    }
    if infos.option("test-extinction") {
        taches::lancer("extinction", |_| {
            taches::dormir_ms(1000);
            alimentation::eteindre();
        }, 0);
    }
}

#[allow(unconditional_recursion)]
fn deborder(n: u64) -> u64 {
    let tampon = core::hint::black_box([n; 64]);
    deborder(tampon[3] + 1) + tampon[5]
}

/// Bilan écrit une fois sur le port série (lu par les tests).
fn bilan(calculs: usize) {
    for i in 0..coeurs::nombre() {
        if let Some(c) = coeurs::coeur(i) {
            journal!(
                "Bilan : coeur {} (APIC {}) : {} tics, {} changements\n",
                i,
                c.apic,
                c.tics.load(Ordering::Relaxed),
                c.changements.load(Ordering::Relaxed)
            );
        }
    }
    let mut vus = 0u64;
    let mut premiers = 0u64;
    for i in 0..calculs.min(128) {
        vus |= COEURS_VUS[i].load(Ordering::Relaxed);
        premiers += PREMIERS[i].load(Ordering::Relaxed);
    }
    journal!(
        "Bilan : calcul sur {} coeur(s), {} nombres premiers, {} taches\n",
        vus.count_ones(),
        premiers,
        taches::nombre()
    );
}

/// L'état des cœurs et des tâches, redessiné en place.
fn etat(s: &ecran::Surface, marge: u32, y: u32, echelle: u32, calculs: usize) {
    let n = coeurs::nombre();
    let recentes = processus::recentes();
    let lignes = n as u32 + 8 + recentes.len() as u32;
    s.degrade_lignes(y, lignes * 10 * echelle, CIEL_HAUT, CIEL_BAS);
    let mut c = Console::new(*s, marge, y, echelle);
    c.ombre = Some(Rvb(30, 50, 90));
    let t = horloge::ms();
    let premiers: u64 = (0..calculs.min(128)).map(|i| PREMIERS[i].load(Ordering::Relaxed)).sum();
    let (libres, _) = memoire::bilan();
    let _ = writeln!(
        c,
        "Allumé depuis {}.{} s ; {} tâches ; {} nombres premiers trouvés ; {} Mio libres",
        t / 1000,
        t / 100 % 10,
        taches::nombre(),
        premiers,
        libres >> 8
    );
    for i in 0..n {
        if let Some(k) = coeurs::coeur(i) {
            let tache = unsafe { k.tache.load(Ordering::Relaxed).as_ref() }.map_or("?", |t| t.nom_affiche());
            let _ = writeln!(
                c,
                "Cœur {:2} (APIC {:2}) : {:7} tics, {:6} changements, tâche : {}",
                i,
                k.apic,
                k.tics.load(Ordering::Relaxed),
                k.changements.load(Ordering::Relaxed),
                tache
            );
        }
    }
    let sommeil = SOMMEIL_MESURE.load(Ordering::Relaxed);
    if sommeil > 0 {
        let _ = writeln!(c, "Sommeil de 500 ms mesuré : {} ms", sommeil);
    }
    let volumes: Vec<_> = stockage::volumes().into_iter().map(|(v, _)| v.nom.clone()).collect();
    let _ = writeln!(c, "Volumes : {}", if volumes.is_empty() { alloc::string::String::from("aucun") } else { volumes.join(", ") });
    let (vivants, lances, arretes) = processus::bilan();
    let noms: Vec<_> = processus::liste().into_iter().map(|(pid, nom, fils, pages)| alloc::format!("{} {} ({} fils, {} Kio)", pid, nom, fils, pages * 4)).collect();
    let _ = writeln!(
        c,
        "Programmes : {} lancés, {} arrêtés par une faute ; en marche : {}",
        lances,
        arretes,
        if vivants == 0 { alloc::string::String::from("aucun") } else { noms.join(", ") }
    );
    for l in &recentes {
        let l: alloc::string::String = l.chars().take(90).collect();
        let _ = writeln!(c, "  {}", l);
    }
    let _ = writeln!(
        c,
        "Clavier {} : « {} »",
        entrees::disposition().nom(),
        TEXTE.prendre().as_str()
    );
    let _ = writeln!(
        c,
        "Souris : {}, {} ; boutons {:03b}",
        SOURIS[0].load(Ordering::Relaxed),
        SOURIS[1].load(Ordering::Relaxed),
        SOURIS[2].load(Ordering::Relaxed)
    );
    let _ = write!(c, "Le bouton d'alimentation éteint la machine.");
}
