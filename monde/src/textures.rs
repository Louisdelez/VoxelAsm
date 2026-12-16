//! Textures des blocs, calculées au démarrage (aucun fichier d'image) : 16 × 16 pixels 0x00RRVVBB.
//!
//! Chaque texture suit une recette : deux couleurs, un motif et un grain. Un hachage de (texture, x, y) donne
//! pour chaque pixel des nombres toujours les mêmes ; le motif choisit la couleur et une luminosité, puis le
//! grain assombrit un peu chaque pixel. Les motifs se raccordent d'un bord à l'autre. Repris de la version 1.

use alloc::boxed::Box;

use crate::blocs::TEXTURES;

pub const COTE: usize = 16;
/// Fond de la texture de torche (= fond des cases de la barre).
pub const FOND_TORCHE: u32 = 0x1A2230;

#[derive(Clone, Copy)]
enum Motif {
    Taches,
    HerbeCote,
    Ecorce,
    Cernes,
    Planches,
    Pierres,
    Vagues,
    Plaques,
    Minerai,
    Torche,
}
use Motif::*;

struct Recette {
    a: u32,
    b: u32,
    motif: Motif,
    grain: u32,
    reglage: u32,
    reglage2: u32,
}

const fn r(a: u32, b: u32, motif: Motif, grain: u32, reglage: u32, reglage2: u32) -> Recette {
    Recette { a, b, motif, grain, reglage, reglage2 }
}

const RECETTES: [Recette; TEXTURES] = [
    r(0x62AB47, 0x52973B, Taches, 44, 70, 0),    // herbe (dessus)
    r(0x8C613D, 0x62AB47, HerbeCote, 44, 40, 0), // herbe (côté)
    r(0x8C613D, 0x6E4A2D, Taches, 44, 45, 0),    // terre
    r(0x8E9298, 0x6C7076, Plaques, 30, 26, 0),   // pierre
    r(0xDDCC90, 0xC6B275, Taches, 26, 50, 0),    // sable
    r(0x6E4C30, 0, Ecorce, 30, 0, 0),            // tronc (côté)
    r(0xB78F5B, 0x6E4C30, Cernes, 20, 0, 0),     // tronc (coupe)
    r(0x438F35, 0x2C6A25, Taches, 64, 90, 0),    // feuillage
    r(0xB88A50, 0, Planches, 22, 40, 0),         // planches
    r(0x91959B, 0x55595F, Pierres, 30, 4, 63),   // pavés
    r(0xA9523E, 0xC9C1B5, Pierres, 24, 8, 31),   // briques
    r(0x3071C6, 0x5C97DF, Vagues, 16, 0, 0),     // eau
    r(0xF1F5FA, 0xD9E3EE, Taches, 18, 70, 0),    // neige (dessus)
    r(0x8C613D, 0xF1F5FA, HerbeCote, 44, 40, 0), // neige (côté)
    r(0x8D8782, 0x5E5853, Plaques, 70, 90, 0),   // gravier
    r(0x8E9298, 0x2B2B30, Minerai, 30, 70, 0),   // minerai sombre
    r(0x8E9298, 0xD09A6C, Minerai, 30, 60, 0),   // minerai de fer
    r(0x8E9298, 0x5FD6EC, Minerai, 24, 50, 0),   // cristal
    r(0x7A5432, 0xFFB43C, Torche, 0, 0, 0),      // torche
];

#[inline]
fn h(t: u32, x: u32, y: u32) -> u32 {
    let mut h = x.wrapping_mul(0x8DA6_B343).wrapping_add(y.wrapping_mul(0xD816_3841)).wrapping_add(t.wrapping_mul(0xCB1A_B31F));
    h ^= h >> 13;
    h = h.wrapping_mul(0x5BD1_E995);
    h ^= h >> 15;
    h
}

/// Couleur et luminosité (256 = normale) d'un pixel.
fn motif(t: u32, x: u32, y: u32, hasard: u32, r: &Recette) -> (u32, u32) {
    let bas = hasard & 255;
    match r.motif {
        Taches => (if bas < r.reglage { r.b } else { r.a }, 256),
        HerbeCote => {
            let hauteur = (h(t, x, 99) & 3) + 2;
            if y < hauteur || (y == hauteur && hasard & 0x100 != 0) {
                (r.b, 256)
            } else if bas < r.reglage {
                (r.a, 190)
            } else {
                (r.a, 256)
            }
        }
        Ecorce => {
            let l = 256 - (h(t, x, 77) & 63);
            (r.a, if x & 3 == 0 { l - 60 } else { l })
        }
        Cernes => {
            let dx = (2 * x as i32 - 15).unsigned_abs();
            let dy = (2 * y as i32 - 15).unsigned_abs();
            let d = dx.max(dy) >> 1;
            if d >= 7 {
                (r.b, 256)
            } else {
                (r.a, if d & 1 == 0 { 212 } else { 256 })
            }
        }
        Planches => {
            let planche = y >> 2;
            if y & 3 == 3 || x == (planche * 7 + 3) & 15 {
                return (r.a, 165);
            }
            let l = 256 - (h(t, planche, 55) & 31);
            (r.a, if bas < r.reglage { l - 24 } else { l })
        }
        Pierres => {
            let largeur = r.reglage;
            let rangee = y >> 2;
            let mut cx = x;
            if rangee & 1 != 0 {
                cx += largeur >> 1;
            }
            cx &= COTE as u32 - 1;
            if cx & (largeur - 1) == largeur - 1 || y & 3 == 3 {
                return (r.b, 256);
            }
            let debut = cx & !(largeur - 1);
            (r.a, 256 - (h(t, debut, rangee + 200) & r.reglage2))
        }
        Vagues => {
            if y & 1 == 0 && ((y >> 1) * 3 + x) & 7 < 2 {
                (r.b, 256)
            } else {
                (r.a, 256)
            }
        }
        Plaques => {
            let px = ((x + ((hasard >> 8) & 1)) >> 2) & 3;
            let py = ((y + ((hasard >> 9) & 1)) >> 2) & 3;
            let l = 256 - (h(t, px, py) & 47);
            (if bas < r.reglage { r.b } else { r.a }, l)
        }
        Minerai => {
            let mx = ((x + ((y >> 1) & 1)) >> 1) & 7;
            let my = (y >> 1) + 300;
            if h(t, mx, my) & 255 < r.reglage {
                (r.b, 256 - ((hasard >> 16) & 63))
            } else {
                (r.a, 236 - ((hasard >> 8) & 31))
            }
        }
        Torche => {
            if !(7..=8).contains(&x) || y < 6 {
                (FOND_TORCHE, 256)
            } else if y == 6 {
                (0xFFF6C0, 256)
            } else if y <= 8 {
                (r.b, 256)
            } else {
                (r.a, if x == 8 { 190 } else { 256 })
            }
        }
    }
}

fn eclairer(c: u32, l: u32) -> u32 {
    let canal = |d: u32| (((c >> d) & 255) * l >> 8).min(255) << d;
    canal(16) | canal(8) | canal(0)
}

/// Toutes les textures, l'une après l'autre (16 × 16 pixels chacune, ligne par ligne).
pub fn creer() -> Box<[[u32; COTE * COTE]; TEXTURES]> {
    let mut tout = Box::new([[0u32; COTE * COTE]; TEXTURES]);
    for (t, tex) in tout.iter_mut().enumerate() {
        let r = &RECETTES[t];
        for y in 0..COTE as u32 {
            for x in 0..COTE as u32 {
                let hasard = h(t as u32, x, y);
                let (c, l) = motif(t as u32, x, y, hasard, r);
                let assombri = ((hasard >> 24) * r.grain) >> 8;
                tex[(y as usize) * COTE + x as usize] = eclairer(c, l * (256 - assombri) >> 8);
            }
        }
    }
    tout
}
