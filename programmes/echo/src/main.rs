//! Renvoie en majuscules ce qu'il reçoit sur son canal (objet 3), jusqu'à « fin » ; lit et écrit la mémoire
//! partagée (objet 4).

#![no_std]
#![no_main]

use voxel::canal::{Canal, Partage};
use voxel::println;

voxel::principal!(principal);

fn principal() -> i32 {
    if voxel::processus::objets_recus() < 2 {
        println!("il me faut un canal et une mémoire partagée");
        return 2;
    }
    let canal = Canal(3);
    let m = Partage(4).projeter().expect("projeter");
    let fin = m.iter().position(|&c| c == 0).unwrap_or(0);
    println!("lu dans la mémoire partagée : « {} »", core::str::from_utf8(&m[..fin]).unwrap_or("?"));
    let mut t = [0u8; 256];
    loop {
        let n = canal.recevoir(&mut t, u64::MAX).expect("recevoir");
        if &t[..n] == b"fin" {
            break;
        }
        t[..n].make_ascii_uppercase();
        canal.envoyer(&t[..n]).expect("envoyer");
    }
    let reponse = b"Reponse d'echo";
    m[..reponse.len()].copy_from_slice(reponse);
    m[reponse.len()] = 0;
    7
}
