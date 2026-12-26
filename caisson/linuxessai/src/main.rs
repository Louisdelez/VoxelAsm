//! Un programme Linux ordinaire (bibliothèque standard de Rust, musl, statique), que VoxelAsm lance tel quel,
//! sans machine virtuelle (compatibilité Linux du noyau, `noyau/src/processus/linux.rs`). Il essaie ce dont
//! un programme a besoin : arguments et environnement, sortie, mémoire (petite et grosse), fils, verrou et
//! canal, temps, fichiers et dossiers ; chaque étape écrit une ligne, la dernière « fini ». Avec l'argument
//! `reseau`, il essaie seulement les prises (`reseau.rs`) et `epoll` (`epoll.rs`) ;
//! avec `verrous`, seulement les verrous de `fcntl` (`verrous.rs`) ; avec `locales`, seulement les prises `AF_UNIX`
//! (`locales.rs` ; `locales-serveur NOM` et `locales-client NOM TEXTE` : entre deux programmes).

mod epoll;
mod locales;
mod reseau;
mod verrous;

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn main() {
    let debut = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "reseau") {
        reseau::essai().unwrap();
        return epoll::essai().unwrap();
    }
    if args.get(1).is_some_and(|a| a == "verrous") {
        return verrous::essai().unwrap();
    }
    match args.get(1).map(String::as_str) {
        Some("locales") => return locales::essai().unwrap(),
        Some("locales-serveur") => return locales::serveur(&args[2]).unwrap(),
        Some("locales-client") => return locales::client(&args[2], &args[3]).unwrap(),
        _ => {}
    }
    println!("linuxessai : bonjour, je suis un programme Linux ; arguments {:?}", &args[1..]);
    println!("linuxessai : HOME={}", std::env::var("HOME").unwrap_or_default());

    // Mémoire : une table, puis 64 Mio d'un coup.
    let mut t: HashMap<u32, u32> = HashMap::new();
    for i in 0..10_000 {
        t.insert(i, i * i);
    }
    let gros = vec![3u8; 64 << 20];
    let somme: u64 = gros.iter().map(|&x| u64::from(x)).sum();
    println!("linuxessai : memoire : table de {} entrees, 64 Mio alloues (somme {})", t.len(), somme);
    drop(gros);

    // Fils : quatre calculs, un compteur sous verrou, un canal.
    let coeurs = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    let compteur = Arc::new(Mutex::new(0u64));
    let (envoi, reception) = mpsc::channel();
    let fils: Vec<_> = (0..4u64)
        .map(|k| {
            let compteur = compteur.clone();
            let envoi = envoi.clone();
            std::thread::spawn(move || {
                let mut s = 0u64;
                for i in 0..2_000_000u64 {
                    s = s.wrapping_add(i * k);
                    if i % 100_000 == 0 {
                        *compteur.lock().unwrap() += 1;
                    }
                }
                envoi.send(s).unwrap();
                s
            })
        })
        .collect();
    drop(envoi);
    let joints: u64 = fils.into_iter().map(|f| f.join().unwrap()).fold(0, u64::wrapping_add);
    let recus: u64 = reception.iter().fold(0, u64::wrapping_add);
    println!(
        "linuxessai : fils : 4 fils finis, somme {} (canal {}), compteur {}, {} coeurs",
        joints,
        if recus == joints { "d'accord" } else { "different" },
        *compteur.lock().unwrap(),
        coeurs
    );

    // Temps.
    let maintenant = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    std::thread::sleep(std::time::Duration::from_millis(50));
    println!("linuxessai : temps : {} s depuis 1970, {} ms depuis le debut", maintenant, debut.elapsed().as_millis());

    // Fichiers : écrire, relire, lister le dossier, effacer.
    let chemin = "/SYSTEME/LINUXESSAI.TXT";
    let texte = "ecrit par un programme Linux\n";
    let r = (|| -> std::io::Result<String> {
        fs::File::create(chemin)?.write_all(texte.as_bytes())?;
        let mut lu = String::new();
        fs::File::open(chemin)?.read_to_string(&mut lu)?;
        let taille = fs::metadata(chemin)?.len();
        let noms: Vec<String> = fs::read_dir("/SYSTEME/PROGRAMMES")?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        fs::remove_file(chemin)?;
        let efface = fs::metadata(chemin).is_err();
        Ok(format!(
            "relu {} ({} octets), {} programmes dont {}, efface : {}",
            if lu == texte { "pareil" } else { "different" },
            taille,
            noms.len(),
            noms.iter().find(|n| n.starts_with("LINUXESSAI")).map_or("?", |n| n.as_str()),
            efface
        ))
    })();
    match r {
        Ok(x) => println!("linuxessai : fichiers : {x}"),
        Err(e) => println!("linuxessai : fichiers : erreur {e}"),
    }
    std::io::stdout().flush().unwrap();
    println!("linuxessai : fini");
}
