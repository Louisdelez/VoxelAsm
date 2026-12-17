//! Maillage d'un tronçon (16 × 16 × 16 blocs) : les faces visibles, regroupées en rectangles (maillage
//! glouton), avec la lumière de leurs quatre coins. Deux listes : les faces pleines et la surface de l'eau ; et
//! à part les blocs qui ne sont pas des cubes (torches, portes). Repris de la version 1.

use alloc::vec::Vec;

use crate::blocs::{self, AIR, EAU};
use crate::carte::{Carte, TRONCONS};
use crate::lumiere::{PAS_X, PAS_Y, PAS_Z, Region};

/// Une face rectangulaire. `x, y, z` : bloc de départ dans le tronçon ; `dir` : 0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z,
/// 5 −Z ; `l`, `h` : étendue le long des axes a et b de la face ; `lum` : (ciel, torche) des coins
/// (a0 b0), (a1 b0), (a1 b1), (a0 b1).
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Quad {
    pub x: u8,
    pub y: u8,
    pub z: u8,
    pub dir: u8,
    pub tex: u8,
    pub l: u8,
    pub h: u8,
    pub lum: [u8; 8],
}

/// Un bloc qui n'est pas un cube (torche, porte) : sa place dans le tronçon, le bloc, et la lumière (ciel,
/// torches) à sa place (0 à 255).
#[derive(Clone, Copy, Debug, Default)]
pub struct Forme {
    pub x: u8,
    pub y: u8,
    pub z: u8,
    pub bloc: u8,
    pub ciel: u8,
    pub torche: u8,
}

#[derive(Default)]
pub struct Troncon {
    pub pleines: Vec<Quad>,
    pub eau: Vec<Quad>,
    pub formes: Vec<Forme>,
}

impl Troncon {
    pub fn vide(&self) -> bool {
        self.pleines.is_empty() && self.eau.is_empty() && self.formes.is_empty()
    }
}

/// Axes (normal, a, b) de chaque direction : 0 = x, 1 = y, 2 = z.
pub const AXES: [[usize; 3]; 6] = [[0, 2, 1], [0, 2, 1], [1, 0, 2], [1, 0, 2], [2, 0, 1], [2, 0, 1]];

const fn pas(axe: usize) -> isize {
    match axe {
        0 => PAS_X,
        1 => PAS_Y,
        _ => PAS_Z,
    }
}

/// Maille les quatre tronçons de la colonne (cx, cz) (elle et ses 8 voisines doivent être générées).
pub fn mailler(carte: &Carte, region: &mut Region, cx: i32, cz: i32) -> [Troncon; TRONCONS] {
    region.calculer(carte, cx, cz);
    let mut r: [Troncon; TRONCONS] = Default::default();
    let mut masque = [0u16; 256];
    let mut lumieres = [0u64; 256];
    for (cy, t) in r.iter_mut().enumerate() {
        let (ox, oy, oz) = (cx * 16, cy as i32 * 16, cz * 16);
        let base = region.index_monde(ox, oy, oz);
        let mut eau = false;
        // Torches et portes.
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let i = base + (y * PAS_Y + z * PAS_Z + x * PAS_X) as usize;
                    let b = region.bloc[i];
                    if b == EAU {
                        eau = true;
                    } else if blocs::forme(b) {
                        t.formes.push(Forme {
                            x: x as u8,
                            y: y as u8,
                            z: z as u8,
                            bloc: b,
                            ciel: crate::lumiere::COURBE_CIEL[region.ciel[i] as usize] as u8,
                            torche: crate::lumiere::COURBE_TORCHE[region.torche[i] as usize].min(255) as u8,
                        });
                    }
                }
            }
        }
        for dir in 0..6 {
            let [n, a, b] = AXES[dir];
            let signe: isize = if dir & 1 == 0 { 1 } else { -1 };
            let (pn, pa, pb) = (pas(n), pas(a), pas(b));
            for liste in 0..2 {
                if liste == 1 && !eau {
                    continue;
                }
                for k in 0..16isize {
                    let mut vide = true;
                    for jb in 0..16isize {
                        for ja in 0..16isize {
                            let i = (base as isize + k * pn + ja * pa + jb * pb) as usize;
                            let devant = (i as isize + signe * pn) as usize;
                            let (b0, b1) = (region.bloc[i], region.bloc[devant]);
                            let face = if liste == 0 {
                                b0 != AIR && b0 != EAU && !blocs::forme(b0) && !region.opaque[devant]
                            } else {
                                b0 == EAU && (b1 == AIR || blocs::forme(b1))
                            };
                            let m = (ja + jb * 16) as usize;
                            if !face {
                                masque[m] = 0;
                                continue;
                            }
                            vide = false;
                            let c00 = region.coin(devant, -pa, -pb);
                            let c10 = region.coin(devant, pa, -pb);
                            let c11 = region.coin(devant, pa, pb);
                            let c01 = region.coin(devant, -pa, pb);
                            let mut drapeaux = 0u16;
                            if c00 != c10 || c01 != c11 {
                                drapeaux |= 0x200;
                            }
                            if c00 != c01 || c10 != c11 {
                                drapeaux |= 0x100;
                            }
                            masque[m] = (u16::from(blocs::texture(b0, dir)) + 1) | drapeaux;
                            lumieres[m] = u64::from_le_bytes([c00.0, c00.1, c10.0, c10.1, c11.0, c11.1, c01.0, c01.1]);
                        }
                    }
                    if vide {
                        continue;
                    }
                    let sortie = if liste == 0 { &mut t.pleines } else { &mut t.eau };
                    glouton(&mut masque, &lumieres, |ja, jb, l, h, m, lum| {
                        let mut p = [0u8; 3];
                        p[n] = k as u8;
                        p[a] = ja as u8;
                        p[b] = jb as u8;
                        sortie.push(Quad {
                            x: p[0],
                            y: p[1],
                            z: p[2],
                            dir: dir as u8,
                            tex: ((m & 0xFF) - 1) as u8,
                            l: l as u8,
                            h: h as u8,
                            lum: lum.to_le_bytes(),
                        });
                    });
                }
            }
        }
    }
    r
}

/// Regroupe les cases d'un masque 16 × 16 en rectangles (même texture, même lumière, lumière constante le long
/// des côtés agrandis) ; vide le masque.
fn glouton(masque: &mut [u16; 256], lumieres: &[u64; 256], mut sortie: impl FnMut(usize, usize, usize, usize, u16, u64)) {
    for jb in 0..16 {
        let mut ja = 0;
        while ja < 16 {
            let m = masque[ja + jb * 16];
            if m == 0 {
                ja += 1;
                continue;
            }
            let lum = lumieres[ja + jb * 16];
            let mut l = 1;
            if m & 0x200 == 0 {
                while ja + l < 16 && masque[ja + l + jb * 16] == m && lumieres[ja + l + jb * 16] == lum {
                    l += 1;
                }
            }
            let mut h = 1;
            if m & 0x100 == 0 {
                'haut: while jb + h < 16 {
                    for q in 0..l {
                        let c = ja + q + (jb + h) * 16;
                        if masque[c] != m || lumieres[c] != lum {
                            break 'haut;
                        }
                    }
                    h += 1;
                }
            }
            for y in 0..h {
                for x in 0..l {
                    masque[ja + x + (jb + y) * 16] = 0;
                }
            }
            sortie(ja, jb, l, h, m, lum);
            ja += l;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colonne_maillee() {
        let carte = Carte::new(4242);
        for cz in -1..=1 {
            for cx in -1..=1 {
                unsafe { carte.generer(cx, cz) };
            }
        }
        let mut region = Region::new();
        let t = mailler(&carte, &mut region, 0, 0);
        let faces: usize = t.iter().map(|t| t.pleines.len()).sum();
        assert!(faces > 50, "{faces} faces");
        // Le dessus de la surface est éclairé par le ciel.
        let dessus = t.iter().flat_map(|t| t.pleines.iter()).filter(|q| q.dir == 2).max_by_key(|q| q.lum[0]).unwrap();
        assert!(dessus.lum[0] > 150, "{:?}", dessus);
    }

    #[test]
    fn toutes_les_textures() {
        // Chaque bloc, posé en l'air, garde ses textures (même les dernières, au-delà de 63).
        let mut carte = Carte::new(4242);
        for cz in -1..=1 {
            for cx in -1..=1 {
                unsafe { carte.generer(cx, cz) };
            }
        }
        for b in 1..crate::blocs::NOMBRE as u8 {
            if b == crate::blocs::EAU || crate::blocs::forme(b) {
                continue;
            }
            carte.poser(8, 60, 8, b);
            let t = mailler(&carte, &mut Region::new(), 0, 0);
            let mut vues: Vec<u8> = t.iter().flat_map(|t| t.pleines.iter()).filter(|q| q.y == 60 % 16 && q.x == 8 && q.z == 8).map(|q| q.tex).collect();
            vues.sort();
            vues.dedup();
            for dir in 0..6 {
                let x = crate::blocs::texture(b, dir);
                assert!(vues.contains(&x), "bloc {} ({}) : texture {} absente de {:?}", b, crate::blocs::NOMS[b as usize], x, vues);
            }
        }
    }
}
