//! Les maisons des habitants (leur dossier personnel, `monde::maison`) : une tâche à part remplit celles que le
//! noyau demande (un programme y entre) et range dans le magasin celles qui ont changé.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec;

use monde::maison::{self, Index, MORCEAU};
use monde::sauvegarde::{self, Transaction};
use services::maison as m;

use crate::journal;
use crate::surete;
use crate::systeme::s;

/// Regarde s'il y a à faire toutes les tant de microsecondes ; après un rangement manqué, attend plus.
const REPOS_US: u64 = 250_000;
const REPOS_ECHEC_US: u64 = 5_000_000;
/// Une transaction est écrite dès qu'elle fait tant d'octets.
const TRANSACTION: usize = 1 << 20;

fn service(op: u32, nom: &str, k: u64, tampon: &mut [u8]) -> i64 {
    (s().maison)(op, nom.as_ptr(), nom.len(), k, tampon.as_mut_ptr(), tampon.len())
}

pub fn lancer() {
    (s().lancer)(tache, 0);
}

extern "sysv64" fn tache(_: usize) {
    let mut index: BTreeMap<String, Index> = BTreeMap::new();
    let mut manques = 0u32;
    loop {
        let mut t = [0u8; 64];
        let r = service(m::SUIVANTE, "", 0, &mut t);
        if r <= 0 {
            (s().dormir)(REPOS_US);
            continue;
        }
        let Ok(nom) = core::str::from_utf8(&t[..(r as usize & 0xFFFF_FFFF).min(64)]) else { continue };
        if (r as u64) >> 32 == m::REMPLIR {
            match remplir(nom) {
                Ok(i) => {
                    let neuve = i.0.is_empty();
                    let r = service(m::PRETE, nom, u64::from(neuve), &mut []);
                    journal!("Monde : maison de {} {} ({} morceaux){}\n", nom, if neuve { "neuve" } else { "ouverte" }, i.0.len(), if r < 0 { " : illisible" } else { "" });
                    index.insert(String::from(nom), i);
                }
                Err(x) => {
                    service(m::REFUSER, nom, 0, &mut []);
                    journal!("Monde : maison de {} fermee : {}\n", nom, x);
                    crate::habitants::alerte(format!("dossier personnel de {nom} fermé : {x}"));
                }
            }
            continue;
        }
        let Some(i) = index.get_mut(nom) else { continue };
        match ranger(nom, i) {
            Ok(n) => {
                service(m::RANGEE, nom, 1, &mut []);
                if manques > 0 {
                    journal!("Monde : maison de {} enfin rangee ({} morceaux)\n", nom, n);
                }
                manques = 0;
                (s().dormir)(REPOS_US);
            }
            Err(x) => {
                service(m::RANGEE, nom, 0, &mut []);
                if manques == 0 {
                    journal!("Monde : maison de {} pas rangee : {}\n", nom, x);
                    crate::habitants::alerte(format!("dossier personnel de {nom} pas enregistré : {x}"));
                }
                manques += 1;
                (s().dormir)(REPOS_ECHEC_US);
            }
        }
    }
}

fn ecrire(t: &mut Transaction) -> Result<(), String> {
    if t.vide() {
        return Ok(());
    }
    let r = surete::ecrire(&core::mem::take(t).octets);
    match r {
        services::PLEIN => Err(String::from("plus de place dans le monde")),
        r if r < 0 => Err(String::from("magasin illisible")),
        _ => Ok(()),
    }
}

/// Donne au noyau tous les morceaux de la maison ; efface les restes d'un rangement coupé.
fn remplir(nom: &str) -> Result<Index, &'static str> {
    let cle = maison::cle_index(nom);
    let present = surete::lire_brut(cle.as_bytes()).map_err(|_| "magasin illisible")?.is_some();
    let i = match surete::lire(cle.as_bytes()).map_err(|_| "magasin illisible")? {
        Some(d) => Index::lire(&d).ok_or("index abîmé")?,
        // Là, mais refusé : surtout pas une maison neuve à la place.
        None if present => return Err("index refusé"),
        None => Index::default(),
    };
    for (&k, &v) in &i.0 {
        let mut d = match surete::lire(maison::cle(nom, k, v).as_bytes()) {
            Ok(Some(d)) if d.len() <= MORCEAU => d,
            _ => return Err("morceau illisible"),
        };
        if service(m::MORCEAU_POSER, nom, u64::from(k), &mut d) < 0 {
            return Err("pas assez de mémoire");
        }
    }
    let mut t = Transaction::default();
    if let Ok(l) = surete::cles(maison::prefixe(nom).as_bytes()) {
        for c in sauvegarde::lire_cles(&l).into_iter().filter(|c| !i.nomme(nom, c)) {
            t.supprimer(c);
        }
    }
    let _ = ecrire(&mut t);
    Ok(i)
}

/// Range ce qui a changé ; rend le nombre de morceaux. L'index ne change (ici aussi) que si tout est écrit.
fn ranger(nom: &str, index: &mut Index) -> Result<usize, String> {
    let n = service(m::FIGER, nom, 0, &mut []);
    if n < 0 {
        return Err(String::from("image refusée"));
    }
    let mut nouvel = index.clone();
    let (mut t, mut anciens) = (Transaction::default(), Transaction::default());
    let mut d = vec![0u8; MORCEAU];
    for rang in 0..n as u64 {
        let r = service(m::MORCEAU_PRENDRE, nom, rang, &mut d);
        if r < 0 {
            return Err(String::from("image perdue"));
        }
        let (k, taille) = ((r as u64 >> 32) as u32, r as usize & 0xFFFF_FFFF);
        if let Some(&v) = index.0.get(&k) {
            anciens.supprimer(maison::cle(nom, k, v).as_bytes());
        }
        if taille == 0 {
            nouvel.0.remove(&k);
            continue;
        }
        let v = index.prochaine(k);
        t.poser(maison::cle(nom, k, v).as_bytes(), &d[..taille]);
        nouvel.0.insert(k, v);
        if t.octets.len() >= TRANSACTION {
            ecrire(&mut t)?;
        }
    }
    ecrire(&mut t)?;
    anciens.poser(maison::cle_index(nom).as_bytes(), &nouvel.coder());
    ecrire(&mut anciens)?;
    *index = nouvel;
    Ok(n as usize)
}
