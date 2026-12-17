//! Le son du programme : des trames (gauche, droite) de 16 bits à 48 kHz. Le monde les fait entendre depuis
//! l'écran où tourne le programme, plus fort quand on s'en approche.
//!
//! ```ignore
//! voxel::son::jouer(&voxel::son::ton(880, 120, 8000))?;
//! ```

use alloc::vec::Vec;

use appels::SON;

use crate::Resultat;
use crate::appel::{appel3, resultat};

pub use appels::{SON_FREQUENCE as FREQUENCE, SON_TRAMES_MAX as TRAMES_MAX};

/// Donne des trames ; attend au plus `delai_ms` qu'il y ait de la place. Rend le nombre prises.
pub fn donner(trames: &[[i16; 2]], delai_ms: u64) -> Resultat<usize> {
    if trames.is_empty() {
        return Ok(0);
    }
    resultat(appel3(SON, trames.as_ptr() as u64, trames.len() as u64, delai_ms)).map(|n| n as usize)
}

/// Donne toutes les trames, en attendant la place qu'il faut.
pub fn jouer(mut trames: &[[i16; 2]]) -> Resultat<()> {
    while !trames.is_empty() {
        let n = donner(trames, u64::MAX)?;
        trames = &trames[n..];
    }
    Ok(())
}

/// Un ton de `hz` pendant `ms` millisecondes, d'amplitude `volume` (au plus 32767), adouci au début et à la
/// fin (sinus calculé en entiers : les programmes n'ont pas forcément de calcul flottant).
pub fn ton(hz: u32, ms: u32, volume: i32) -> Vec<[i16; 2]> {
    let n = (FREQUENCE as u64 * u64::from(ms) / 1000) as usize;
    let pas = ((u64::from(hz) << 32) / u64::from(FREQUENCE)) as u32;
    let bord = (n / 8).max(1);
    let mut phase = 0u32;
    (0..n)
        .map(|i| {
            let e = i.min(n - 1 - i).min(bord) as i64;
            let v = (i64::from(sinus(phase)) * i64::from(volume.clamp(0, 32767)) / 32767) * e / bord as i64;
            phase = phase.wrapping_add(pas);
            [v as i16, v as i16]
        })
        .collect()
}

/// Sinus d'une phase (un tour = 2^32), de −32767 à 32767 (formule de Bhaskara).
pub fn sinus(phase: u32) -> i16 {
    let x = i64::from((phase << 1) >> 16);
    let p = (x * (65536 - x)) >> 16;
    let v = ((16 * p * 32767) / (5 * 65536 - 4 * p)).clamp(0, 32767) as i16;
    if phase >> 31 == 0 { v } else { -v }
}
