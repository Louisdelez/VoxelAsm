//! Premier programme : arguments, mémoire, date, fichiers.

#![no_std]
#![no_main]

use voxel::{String, Vec, fichier, format, println, temps};

voxel::principal!(principal);

fn principal() -> i32 {
    println!("Bonjour ! Processus {}, arguments « {} »", voxel::numero(), voxel::arguments());
    let carres: Vec<u64> = (1..=10).map(|x| x * x).collect();
    println!("carrés : {:?}", carres);
    let mots: Vec<String> = voxel::arguments().split_whitespace().map(|m| m.to_uppercase()).collect();
    println!("en majuscules : {}", mots.join(" "));
    let s = temps::date();
    println!("date : {} jours et {} s depuis 1970, allumé depuis {} ms", s / 86400, s % 86400, temps::ns() / 1_000_000);
    match fichier::dossier("/VOXELASM") {
        Ok(l) => println!("/VOXELASM contient : {}", l.join(", ")),
        Err(e) => println!("/VOXELASM illisible : {}", e),
    }
    let texte = format!("Écrit par le processus {}.\n", voxel::numero());
    match fichier::ecrire("/VOXELASM/BONJOUR.TXT", texte.as_bytes()).and_then(|_| fichier::lire("/VOXELASM/BONJOUR.TXT")) {
        Ok(relu) if relu == texte.as_bytes() => println!("fichier écrit et relu : {} octets", relu.len()),
        Ok(_) => println!("fichier relu différent"),
        Err(e) => println!("fichier : {}", e),
    }
    0
}
