//! Lumière autour d'une colonne : calculée à chaque maillage sur les 3 × 3 colonnes qui l'entourent (rien n'est
//! gardé), comme dans la version 1. Deux valeurs par case, 0 à 15 : le ciel et les torches.
//!
//! La région a un bord opaque d'une case sur les côtés et en bas ; en haut, une couche d'air au-dessus du monde.

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use crate::blocs::{self, EAU};
use crate::carte::Carte;
use crate::generation::index;

pub const RX: usize = 50;
pub const RZ: usize = 50;
pub const RY: usize = 66;
/// Pas d'une case à la suivante dans chaque direction.
pub const PAS_X: isize = 1;
pub const PAS_Z: isize = RX as isize;
pub const PAS_Y: isize = (RX * RZ) as isize;

/// Courbes : valeur 0 à 15 → luminosité 0 à 255.
pub const COURBE_CIEL: [u16; 16] = [22, 26, 31, 36, 43, 50, 59, 69, 82, 96, 113, 133, 157, 184, 217, 255];
pub const COURBE_TORCHE: [u16; 16] = [0, 18, 36, 54, 72, 90, 108, 126, 144, 162, 180, 198, 216, 234, 252, 255];
const PAR_NOMBRE: [u32; 5] = [0, 256, 128, 85, 64];
const OCCULTATION: [u32; 4] = [140, 180, 218, 256];

pub struct Region {
    /// Coin de la région dans le monde (case 0, 0, 0 = bloc (x0, −1, z0)).
    pub x0: i32,
    pub z0: i32,
    pub bloc: Vec<u8>,
    pub opaque: Vec<bool>,
    pub ciel: Vec<u8>,
    pub torche: Vec<u8>,
    file: VecDeque<u32>,
}

#[inline]
pub fn ici(rx: usize, ry: usize, rz: usize) -> usize {
    (ry * RZ + rz) * RX + rx
}

impl Default for Region {
    fn default() -> Region {
        Region::new()
    }
}

impl Region {
    pub fn new() -> Region {
        let n = RX * RY * RZ;
        Region {
            x0: 0,
            z0: 0,
            bloc: vec![0; n],
            opaque: vec![true; n],
            ciel: vec![0; n],
            torche: vec![0; n],
            file: VecDeque::with_capacity(1 << 17),
        }
    }

    /// Remplit la région autour de la colonne (cx, cz) et y propage la lumière.
    pub fn calculer(&mut self, carte: &Carte, cx: i32, cz: i32) {
        self.x0 = cx * 16 - 17;
        self.z0 = cz * 16 - 17;
        self.file.clear();
        // Bord et blocs.
        let mut hauteur = [[0usize; RZ]; RX];
        for rz in 0..RZ {
            for rx in 0..RX {
                let bord = rx == 0 || rz == 0 || rx == RX - 1 || rz == RZ - 1;
                let (wx, wz) = (self.x0 + rx as i32, self.z0 + rz as i32);
                let colonne = if bord { None } else { carte.colonne(wx >> 4, wz >> 4) };
                let mut ciel = 15u8;
                let mut haut = 0;
                for ry in (0..RY).rev() {
                    let i = ici(rx, ry, rz);
                    let b = if bord || ry == 0 {
                        blocs::PIERRE
                    } else if ry == RY - 1 {
                        blocs::AIR
                    } else {
                        colonne.map_or(blocs::AIR, |c| c.blocs[index(wx & 15, ry as i32 - 1, wz & 15)])
                    };
                    let opaque = blocs::opaque(b);
                    if opaque {
                        if ciel > 0 && haut == 0 {
                            haut = ry + 1;
                        }
                        ciel = 0;
                    } else if b == EAU {
                        ciel = ciel.saturating_sub(1);
                    }
                    self.bloc[i] = b;
                    self.opaque[i] = opaque;
                    self.ciel[i] = ciel;
                    self.torche[i] = 0;
                    if blocs::lumiere(b) > 0 {
                        self.torche[i] = blocs::lumiere(b);
                        self.file.push_back(i as u32);
                    }
                }
                hauteur[rx][rz] = haut;
            }
        }
        // Germes : la lumière du ciel entre de côté sous les surplombs et dans les trous.
        for rz in 1..RZ - 1 {
            for rx in 1..RX - 1 {
                let h = hauteur[rx][rz];
                let voisins = hauteur[rx - 1][rz].max(hauteur[rx + 1][rz]).max(hauteur[rx][rz - 1]).max(hauteur[rx][rz + 1]);
                for ry in h..voisins.min(RY) {
                    let i = ici(rx, ry, rz);
                    if !self.opaque[i] && self.ciel[i] >= 2 {
                        self.file.push_back(i as u32);
                    }
                }
            }
        }
        self.propager();
    }

    fn propager(&mut self) {
        while let Some(i) = self.file.pop_front() {
            let i = i as usize;
            let (s, t) = (self.ciel[i], self.torche[i]);
            let ry = i / (RX * RZ);
            for (d, possible) in [
                (PAS_X, true),
                (-PAS_X, true),
                (PAS_Z, true),
                (-PAS_Z, true),
                (PAS_Y, ry + 1 < RY),
                (-PAS_Y, ry > 0),
            ] {
                if !possible {
                    continue;
                }
                let j = (i as isize + d) as usize;
                if self.opaque[j] {
                    continue;
                }
                let mut encore = false;
                if s > 1 && self.ciel[j] < s - 1 {
                    self.ciel[j] = s - 1;
                    encore = true;
                }
                if t > 1 && self.torche[j] < t - 1 {
                    self.torche[j] = t - 1;
                    encore = true;
                }
                if encore {
                    self.file.push_back(j as u32);
                }
            }
        }
    }

    /// Index dans la région du bloc (x, y, z) du monde.
    #[inline]
    pub fn index_monde(&self, x: i32, y: i32, z: i32) -> usize {
        ici((x - self.x0) as usize, (y + 1) as usize, (z - self.z0) as usize)
    }

    /// Lumière d'un coin de face (lissée, avec occultation) : `devant` est la case devant la face, `da` et `db`
    /// les pas vers les deux cases de côté qui touchent ce coin. Rend (ciel, torche), 0 à 255.
    #[inline]
    pub fn coin(&self, devant: usize, da: isize, db: isize) -> (u8, u8) {
        let a = (devant as isize + da) as usize;
        let b = (devant as isize + db) as usize;
        let diag = (devant as isize + da + db) as usize;
        let (oa, ob) = (self.opaque[a], self.opaque[b]);
        let (mut ciel, mut torche, mut n) = (0u32, 0u32, 0usize);
        let mut ajouter = |k: usize| {
            ciel += u32::from(COURBE_CIEL[self.ciel[k] as usize]);
            torche += u32::from(COURBE_TORCHE[self.torche[k] as usize]);
            n += 1;
        };
        let ao;
        ajouter(devant);
        if oa && ob {
            ao = 0;
        } else {
            let od = self.opaque[diag];
            ao = 3 - (oa as usize + ob as usize + od as usize);
            if !oa {
                ajouter(a);
            }
            if !ob {
                ajouter(b);
            }
            if !od {
                ajouter(diag);
            }
        }
        let k = PAR_NOMBRE[n] * OCCULTATION[ao];
        (((ciel * k) >> 16).min(255) as u8, ((torche * k) >> 16).min(255) as u8)
    }
}
