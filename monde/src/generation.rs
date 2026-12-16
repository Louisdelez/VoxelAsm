//! Génération d'une colonne du monde à partir de la graine (reprise de la version 1) : relief, biomes, eau,
//! grottes, minerais, arbres.

use crate::blocs::*;
use crate::bruit::{bruit3, fbm3, hash};
use crate::math::arrondi;

pub const NIVEAU_MER: i32 = 26;

/// Ce qu'on sait d'une colonne (x, z) sans la générer : hauteur (nombre de blocs pleins), bloc du dessus et des
/// trois blocs dessous, collines (pour choisir sable ou gravier au fond de l'eau).
#[derive(Clone, Copy, Debug)]
pub struct Info {
    pub h: i32,
    pub dessus: u8,
    pub dessous: u8,
}

pub fn info(graine: u32, x: i32, z: i32) -> Info {
    let (fx, fz) = (x as f32, z as f32);
    let cont = fbm3(graine, 1, fx / 128.0, 0.0, fz / 128.0, 3);
    let collines = fbm3(graine, 2, fx * 0.025, 0.0, fz * 0.025, 4);
    let temp = fbm3(graine, 3, fx * 0.005_882_4, 0.0, fz * 0.005_882_4, 2);
    let h = arrondi(30.0 + cont * 30.0 + collines * (6.0 + 16.0 * cont.max(0.0))).clamp(4, 54);
    let froid = temp < -0.15;
    let chaud = temp > 0.18;
    let yt = h - 1;
    let (dessus, dessous) = if yt <= 23 {
        (if collines > 0.0 { GRAVIER } else { SABLE }, TERRE)
    } else if yt <= 27 {
        if froid { (GRAVIER, TERRE) } else { (SABLE, SABLE) }
    } else if yt >= 50 {
        (NEIGE, PIERRE)
    } else if yt >= 45 {
        (if froid { NEIGE } else { PIERRE }, PIERRE)
    } else if froid {
        (NEIGE, TERRE)
    } else if chaud {
        (SABLE, SABLE)
    } else {
        (HERBE, TERRE)
    };
    Info { h, dessus, dessous }
}

/// Le bloc (x, y, z) d'une colonne de hauteur `h` est creusé par une grotte.
pub fn grotte(graine: u32, x: i32, y: i32, z: i32, h: i32) -> bool {
    let limite = if h > 27 { h } else { h - 4 };
    if y < 1 || y >= limite {
        return false;
    }
    let (px, py, pz) = (x as f32 / 16.0, y as f32 / 11.0, z as f32 / 16.0);
    let a = bruit3(graine, 5, px, py, pz);
    let b = bruit3(graine, 6, px, py, pz);
    a * a + b * b < 0.012
}

#[inline]
pub fn index(x: i32, y: i32, z: i32) -> usize {
    (y * 256 + z * 16 + x) as usize
}

/// Remplit les 16 × 64 × 16 blocs de la colonne (cx, cz).
pub fn generer(graine: u32, cx: i32, cz: i32, blocs: &mut [u8; 16 * 16 * 64]) {
    let (ox, oz) = (cx * 16, cz * 16);
    for z in 0..16 {
        for x in 0..16 {
            let (wx, wz) = (ox + x, oz + z);
            let i = info(graine, wx, wz);
            for y in 0..64 {
                let b = if y < i.h - 4 {
                    PIERRE
                } else if y < i.h - 1 {
                    i.dessous
                } else if y == i.h - 1 {
                    i.dessus
                } else if y < NIVEAU_MER {
                    EAU
                } else {
                    AIR
                };
                let b = if b != EAU && b != AIR && grotte(graine, wx, y, wz, i.h) { AIR } else { b };
                let b = if b == PIERRE { minerai(graine, wx, y, wz) } else { b };
                blocs[index(x, y, z)] = b;
            }
        }
    }
    // Arbres : ceux dont les feuilles peuvent toucher cette colonne.
    for tz in oz - 2..oz + 18 {
        for tx in ox - 2..ox + 18 {
            let r = hash(tx, tz, 0, graine.wrapping_add(0x73EE)) % 1000;
            if r >= 45 {
                continue;
            }
            let i = info(graine, tx, tz);
            if !(i.dessus == HERBE || i.dessus == NEIGE) || i.h >= 56 || grotte(graine, tx, i.h - 1, tz, i.h) {
                continue;
            }
            let foret = fbm3(graine, 4, tx as f32 * 0.02, 0.0, tz as f32 * 0.02, 2) > 0.08;
            if r < if foret { 45 } else { 6 } {
                arbre(blocs, tx - ox, i.h, tz - oz);
            }
        }
    }
}

fn minerai(graine: u32, x: i32, y: i32, z: i32) -> u8 {
    if hash(x, y, z, graine.wrapping_add(0x5A17)) & 3 == 0 {
        return PIERRE;
    }
    let r = hash(x >> 1, y >> 1, z >> 1, graine.wrapping_add(0x0BE5)) & 1023;
    if r < 3 && y < 14 {
        CRISTAL
    } else if r < 11 && y < 36 {
        MINERAI_FER
    } else if r < 26 {
        MINERAI_SOMBRE
    } else {
        PIERRE
    }
}

/// Un arbre dont le pied est en (x, y, z) (coordonnées dans la colonne, qui peuvent en sortir).
fn arbre(blocs: &mut [u8; 16 * 16 * 64], x: i32, y: i32, z: i32) {
    let mut poser = |dx: i32, dy: i32, dz: i32, b: u8, ecraser: bool| {
        let (px, py, pz) = (x + dx, y + dy, z + dz);
        if (0..16).contains(&px) && (0..16).contains(&pz) && (0..64).contains(&py) {
            let i = index(px, py, pz);
            if ecraser || blocs[i] == AIR {
                blocs[i] = b;
            }
        }
    };
    for dy in 3..=6 {
        for dz in -2..=2i32 {
            for dx in -2..=2i32 {
                let dedans = match dy {
                    3 | 4 => !(dx.abs() == 2 && dz.abs() == 2),
                    5 => dx.abs() <= 1 && dz.abs() <= 1,
                    _ => (dx == 0 && dz.abs() <= 1) || (dz == 0 && dx.abs() <= 1),
                };
                if dedans {
                    poser(dx, dy, dz, FEUILLAGE, false);
                }
            }
        }
    }
    for dy in 0..5 {
        poser(0, dy, 0, TRONC, true);
    }
}

/// Point d'apparition : la première terre ferme en tournant autour de (8, 8) ; rend (x, y, z) des yeux.
pub fn apparition(graine: u32) -> (f64, f64, f64) {
    for r in 0..=56i32 {
        for dz in -r..=r {
            for dx in -r..=r {
                if dx.abs() != r && dz.abs() != r {
                    continue;
                }
                let (x, z) = (8 + dx, 8 + dz);
                let i = info(graine, x, z);
                if i.h > 27 && !grotte(graine, x, i.h - 1, z, i.h) {
                    return (x as f64 + 0.5, i.h as f64 + 1.62, z as f64 + 0.5);
                }
            }
        }
    }
    (8.5, 64.0, 8.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::boxed::Box;

    #[test]
    fn colonne_plausible() {
        let mut b = Box::new([0u8; 16 * 16 * 64]);
        let mut compte = [0usize; NOMBRE];
        for (cx, cz) in [(0, 0), (5, -3), (-20, 17)] {
            generer(12345, cx, cz, &mut b);
            for &x in b.iter() {
                compte[x as usize] += 1;
            }
            // Le fond est plein.
            assert!(b[index(3, 0, 3)] != AIR);
        }
        assert!(compte[PIERRE as usize] > 10000);
        assert!(compte[AIR as usize] > 10000);
    }

    #[test]
    fn meme_graine_meme_monde() {
        let mut a = Box::new([0u8; 16 * 16 * 64]);
        let mut b = Box::new([0u8; 16 * 16 * 64]);
        generer(99, 3, 4, &mut a);
        generer(99, 3, 4, &mut b);
        assert!(a[..] == b[..]);
        generer(100, 3, 4, &mut b);
        assert!(a[..] != b[..]);
    }
}
