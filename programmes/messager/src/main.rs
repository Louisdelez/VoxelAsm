//! Lance ECHO.ELF en lui donnant un bout de canal et une mémoire partagée, lui envoie des messages et lit ses
//! réponses.

#![no_std]
#![no_main]

use voxel::canal::{self, partage};
use voxel::contrat::{DROIT_LIRE, FIN_PAR_SIGNAL};
use voxel::{println, processus};

voxel::principal!(principal);

fn principal() -> i32 {
    let (moi, lui) = canal::canal().expect("canal");
    let memoire = partage(1).expect("partage");
    let m = memoire.projeter().expect("projeter");
    let texte = b"Bonjour par la memoire partagee";
    m[..texte.len()].copy_from_slice(texte);
    m[texte.len()] = 0;
    let pid = processus::lancer("/VOXELASM/PROGRAMMES/ECHO.ELF", "", DROIT_LIRE, &[lui.0, memoire.0]).expect("lancer echo");
    lui.fermer();
    println!("echo lancé (processus {})", pid);
    let mut t = [0u8; 256];
    for message in ["un", "deux", "trois"] {
        moi.envoyer(message.as_bytes()).expect("envoyer");
        let n = moi.recevoir(&mut t, 5000).expect("recevoir");
        println!("envoyé « {} », reçu « {} »", message, core::str::from_utf8(&t[..n]).unwrap_or("?"));
    }
    moi.envoyer(b"fin").expect("envoyer");
    let code = processus::attendre(pid).expect("attendre");
    // echo a écrit dans la mémoire partagée avant de partir.
    let fin = m.iter().position(|&c| c == 0).unwrap_or(0);
    println!("mémoire partagée : « {} »", core::str::from_utf8(&m[..fin]).unwrap_or("?"));
    println!("echo fini, code {}{}", code, if code >= FIN_PAR_SIGNAL { " (signal)" } else { "" });
    if code == 7 { 0 } else { 1 }
}
