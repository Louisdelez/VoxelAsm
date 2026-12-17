//! Les objets : les blocs (même numéro, sous 256) et ce qui n'est pas un bloc (bâtons, éclats, nourriture,
//! outils). Ce qu'il faut pour casser chaque bloc, ce qu'il donne, et l'icône de chaque objet (calculée).

use crate::blocs::{self, *};

pub type Objet = u16;

pub const BATON: Objet = 256;
pub const ECLAT_SOMBRE: Objet = 257;
pub const LINGOT_FER: Objet = 258;
pub const ECLAT_CRISTAL: Objet = 259;
pub const VIANDE_CRUE: Objet = 260;
pub const VIANDE_GRILLEE: Objet = 261;
pub const FRUIT: Objet = 262;
pub const PORTE: Objet = 263;
// Documents (phase H) : un carnet sans numéro de document est vierge ; les autres en ont toujours un.
pub const CARNET: Objet = 264;
pub const TOILE: Objet = 265;
pub const CRISTAL_SONORE: Objet = 266;
pub const BOBINE: Objet = 267;
pub const BOITE: Objet = 268;
/// Relie un coffre à un autre (le coffre devient un dossier de l'autre).
pub const FICELLE: Objet = 269;
const DIVERS: usize = 14;
const NOMS_DIVERS: [&str; DIVERS] = [
    "Bâton",
    "Éclat sombre",
    "Lingot de fer",
    "Éclat de cristal",
    "Viande crue",
    "Viande grillée",
    "Fruit de cime",
    "Porte",
    "Carnet",
    "Toile",
    "Cristal sonore",
    "Bobine",
    "Boîte scellée",
    "Ficelle",
];

/// Un document (carnet, toile, cristal sonore, bobine, boîte scellée).
pub fn document(o: Objet) -> bool {
    (CARNET..=BOITE).contains(&o)
}

/// Outils : `OUTILS + genre × 4 + niveau`.
pub const OUTILS: Objet = 272;
pub const PIOCHE: u8 = 0;
pub const HACHE: u8 = 1;
pub const PELLE: u8 = 2;
pub const LAME: u8 = 3;
/// Niveaux : bois, pierre, fer, cristal.
pub const NIVEAUX: u8 = 4;
const NOMS_OUTILS: [&str; 16] = [
    "Pioche de bois",
    "Pioche de pierre",
    "Pioche de fer",
    "Pioche de cristal",
    "Hache de bois",
    "Hache de pierre",
    "Hache de fer",
    "Hache de cristal",
    "Pelle de bois",
    "Pelle de pierre",
    "Pelle de fer",
    "Pelle de cristal",
    "Lame de bois",
    "Lame de pierre",
    "Lame de fer",
    "Lame de cristal",
];

pub const fn outil(genre: u8, niveau: u8) -> Objet {
    OUTILS + genre as Objet * 4 + niveau as Objet
}

/// (genre, niveau) d'un outil.
pub fn est_outil(o: Objet) -> Option<(u8, u8)> {
    (OUTILS..OUTILS + 16).contains(&o).then(|| (((o - OUTILS) / 4) as u8, ((o - OUTILS) % 4) as u8))
}

/// L'objet existe (dans un inventaire relu, par exemple).
pub fn existe(o: Objet) -> bool {
    (o != 0 && o < blocs::NOMBRE as Objet && bloc_pose(o).is_some()) || (BATON..BATON + DIVERS as Objet).contains(&o) || est_outil(o).is_some()
}

pub fn nom(o: Objet) -> &'static str {
    if let Some((g, n)) = est_outil(o) {
        NOMS_OUTILS[usize::from(g * 4 + n)]
    } else if (BATON..BATON + DIVERS as Objet).contains(&o) {
        NOMS_DIVERS[usize::from(o - BATON)]
    } else if (o as usize) < blocs::NOMBRE {
        blocs::NOMS[o as usize]
    } else {
        "?"
    }
}

/// Combien en tient une case.
pub fn pile_max(o: Objet) -> u8 {
    if est_outil(o).is_some() || (TOILE..=BOITE).contains(&o) {
        1
    } else if nourriture(o).is_some() || o == PORTE || o == CARNET {
        16
    } else {
        64
    }
}

/// Nombre d'usages d'un outil.
pub fn usure_max(o: Objet) -> u16 {
    match est_outil(o) {
        Some((_, n)) => [60, 130, 250, 800][usize::from(n)],
        None => 0,
    }
}

/// Satiété rendue.
pub fn nourriture(o: Objet) -> Option<f32> {
    match o {
        FRUIT => Some(3.0),
        VIANDE_CRUE => Some(2.0),
        VIANDE_GRILLEE => Some(7.0),
        _ => None,
    }
}

/// Coups donnés avec l'objet en main.
pub fn degats(o: Option<Objet>) -> f32 {
    match o.and_then(est_outil) {
        Some((LAME, n)) => 4.0 + 1.5 * f32::from(n),
        Some((_, n)) => 2.0 + 0.5 * f32::from(n),
        None => 1.0,
    }
}

/// Le bloc que pose l'objet (les portes se posent à part).
pub fn bloc_pose(o: Objet) -> Option<u8> {
    let b = u8::try_from(o).ok()?;
    // Un bloc de circuit se pose au repos (tourné à la pose) ; sa tige ne se pose pas.
    ((b as usize) < blocs::NOMBRE && b != AIR && b != EAU && !blocs::porte(b) && b != SACOCHE && b != blocs::TIGE && blocs::base(b) == b)
        .then_some(b)
}

/// Dureté : secondes pour casser le bloc à la main.
pub fn durete(b: u8) -> f32 {
    match b {
        TORCHE | COUCHETTE => 0.05,
        INDEX => 2.0,
        ECRAN | QUAI | INCINERATEUR => 3.0,
        blocs::CABLE | blocs::CABLE_ACTIF => 0.3,
        blocs::TIGE => f32::INFINITY,
        _ if blocs::circuit(b) => 1.0,
        _ if blocs::programme(b).is_some() => 3.0,
        FEUILLAGE | NEIGE => 0.3,
        SACOCHE => 0.4,
        TERRE | SABLE => 0.6,
        HERBE => 0.7,
        GRAVIER => 0.8,
        TRONC | ETABLI | COFFRE => 2.5,
        PLANCHES => 2.2,
        PIERRE => 4.0,
        PAVES | BRIQUES => 5.0,
        MINERAI_SOMBRE | MINERAI_FER | FOURNEAU => 6.0,
        CRISTAL => 8.0,
        _ if blocs::porte(b) => 2.5,
        _ => f32::INFINITY,
    }
}

/// L'outil qui va vite, et le niveau sans lequel le bloc ne donne rien (`None` : la main suffit).
pub fn outil_du_bloc(b: u8) -> (Option<u8>, Option<u8>) {
    match b {
        PIERRE | PAVES | BRIQUES | MINERAI_SOMBRE | FOURNEAU => (Some(PIOCHE), Some(0)),
        ECRAN | QUAI | INCINERATEUR => (Some(PIOCHE), None),
        _ if blocs::programme(b).is_some() => (Some(PIOCHE), None),
        INDEX => (Some(HACHE), None),
        MINERAI_FER => (Some(PIOCHE), Some(1)),
        CRISTAL => (Some(PIOCHE), Some(2)),
        TERRE | HERBE | SABLE | GRAVIER | NEIGE => (Some(PELLE), None),
        TRONC | PLANCHES | ETABLI | COFFRE => (Some(HACHE), None),
        _ if blocs::porte(b) => (Some(HACHE), None),
        _ => (None, None),
    }
}

/// Temps pour casser le bloc avec l'objet en main (secondes).
pub fn temps_casser(b: u8, main: Option<Objet>) -> f32 {
    let (bon, _) = outil_du_bloc(b);
    let mut t = durete(b);
    if let Some((g, n)) = main.and_then(est_outil)
        && Some(g) == bon
    {
        t /= 1.0 + 1.5 * f32::from(n + 1);
    }
    t
}

/// Le bloc donne-t-il quelque chose, cassé avec cet objet ?
pub fn recolte(b: u8, main: Option<Objet>) -> bool {
    match outil_du_bloc(b) {
        (Some(g), Some(n)) => main.and_then(est_outil).is_some_and(|(mg, mn)| mg == g && mn >= n),
        _ => true,
    }
}

/// Ce que donne le bloc cassé (hasard : un nombre au hasard).
pub fn butin(b: u8, hasard: u32) -> Option<(Objet, u8)> {
    match b {
        HERBE => Some((TERRE as Objet, 1)),
        PIERRE => Some((PAVES as Objet, 1)),
        FEUILLAGE => (hasard % 8 == 0).then_some((FRUIT, 1)),
        NEIGE => None,
        MINERAI_SOMBRE => Some((ECLAT_SOMBRE, 1 + (hasard % 3 == 0) as u8)),
        CRISTAL => Some((ECLAT_CRISTAL, 1)),
        _ if blocs::porte(b) => Some((PORTE, 1)),
        AIR | EAU | SACOCHE | blocs::TIGE => None,
        _ => Some((Objet::from(blocs::base(b)), 1)),
    }
}

// --- Icônes -------------------------------------------------------------------------------------------------------

/// Couleur des matières de chaque niveau d'outil.
const MATIERES: [u32; 4] = [0xB88A50, 0x8E9298, 0xD8DDE3, 0x5FD6EC];
const BOIS: u32 = 0x7A5432;

fn tracer(p: &mut [u32; 256], points: &[(i32, i32)], c: u32) {
    for &(x, y) in points {
        if (0..16).contains(&x) && (0..16).contains(&y) {
            p[(y * 16 + x) as usize] = c;
        }
    }
}

/// Manche en diagonale, du bas à gauche vers le haut à droite, de `de` à `a` (indices sur la diagonale).
fn manche(p: &mut [u32; 256], de: i32, a: i32) {
    for k in de..=a {
        tracer(p, &[(k, 15 - k), (k + 1, 15 - k)], BOIS);
    }
}

/// L'icône d'un objet qui n'est pas un bloc : 16 × 16, 0 = transparent. `None` pour un bloc (sa texture sert).
pub fn icone(o: Objet) -> Option<[u32; 256]> {
    let mut p = [0u32; 256];
    if let Some((g, n)) = est_outil(o) {
        let m = MATIERES[usize::from(n)];
        match g {
            PIOCHE => {
                manche(&mut p, 1, 10);
                tracer(&mut p, &[(5, 2), (6, 2), (7, 1), (8, 1), (9, 1), (10, 1), (11, 2), (12, 3), (13, 4), (13, 5), (14, 6), (14, 7), (14, 8)], m);
                tracer(&mut p, &[(6, 3), (7, 2), (12, 4), (13, 6), (13, 7)], m);
            }
            HACHE => {
                manche(&mut p, 1, 11);
                for (x, y) in [(8, 2), (9, 1), (10, 1), (11, 1), (8, 3), (9, 2), (10, 2), (8, 4), (9, 3), (9, 4), (8, 5), (7, 3), (7, 4)] {
                    tracer(&mut p, &[(x, y)], m);
                }
            }
            PELLE => {
                manche(&mut p, 1, 9);
                tracer(&mut p, &[(10, 3), (11, 2), (12, 2), (13, 3), (11, 3), (12, 3), (11, 4), (12, 4), (10, 4), (13, 2), (12, 1)], m);
            }
            _ => {
                manche(&mut p, 1, 3);
                tracer(&mut p, &[(1, 11), (2, 12), (3, 13), (4, 14), (5, 11), (2, 8)], 0x5A3F24);
                for k in 4..14 {
                    tracer(&mut p, &[(k, 15 - k), (k + 1, 15 - k), (k + 1, 14 - k)], m);
                }
            }
        }
        return Some(p);
    }
    let disque = |p: &mut [u32; 256], cx: i32, cy: i32, r: i32, c: u32| {
        for y in 0..16 {
            for x in 0..16 {
                if (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r {
                    p[(y * 16 + x) as usize] = c;
                }
            }
        }
    };
    match o {
        BATON => manche(&mut p, 2, 12),
        ECLAT_SOMBRE | ECLAT_CRISTAL => {
            let (c, clair) = if o == ECLAT_SOMBRE { (0x2B2B30, 0x55555E) } else { (0x3FB6CC, 0xB8F4FF) };
            for y in 3..13 {
                let l = 5 - (y - 8i32).abs() / 2;
                for x in 8 - l..8 + l {
                    tracer(&mut p, &[(x, y)], c);
                }
            }
            tracer(&mut p, &[(6, 6), (7, 5), (6, 7)], clair);
        }
        LINGOT_FER => {
            for y in 6..11 {
                for x in 2 + (10 - y)..14 - (y - 6) / 2 {
                    tracer(&mut p, &[(x, y)], if y == 6 { 0xF0F3F6 } else { 0xC4CAD2 });
                }
            }
        }
        VIANDE_CRUE | VIANDE_GRILLEE => {
            let c = if o == VIANDE_CRUE { 0xD8616A } else { 0x8A4A28 };
            disque(&mut p, 9, 7, 5, c);
            disque(&mut p, 8, 6, 2, if o == VIANDE_CRUE { 0xF29AA0 } else { 0xB06A3A });
            tracer(&mut p, &[(3, 12), (4, 11), (5, 10), (2, 13), (2, 12), (3, 13)], 0xF2EEE2);
        }
        FRUIT => {
            disque(&mut p, 8, 9, 5, 0xE0662E);
            disque(&mut p, 6, 7, 1, 0xF7A45A);
            tracer(&mut p, &[(8, 3), (8, 4), (9, 2), (10, 2), (11, 3)], 0x438F35);
        }
        CARNET => {
            for y in 2..14 {
                for x in 3..13 {
                    let c = if x == 3 || x == 4 { 0x6A4226 } else if y == 2 || y == 13 || x == 12 { 0xD8CDB0 } else { 0xEFE6CC };
                    tracer(&mut p, &[(x, y)], c);
                }
            }
            for y in [5, 7, 9, 11] {
                for x in 6..11 {
                    tracer(&mut p, &[(x, y)], 0x8C8678);
                }
            }
        }
        TOILE => {
            for y in 2..14 {
                for x in 2..14 {
                    let bord = x == 2 || x == 13 || y == 2 || y == 13;
                    let c = if bord {
                        0x9E7344
                    } else if y > 9 - (x as i32 - 7).abs() / 2 {
                        0x4C8F40
                    } else {
                        0x8EC8EE
                    };
                    tracer(&mut p, &[(x, y)], c);
                }
            }
            disque(&mut p, 10, 5, 1, 0xF6E27A);
        }
        CRISTAL_SONORE => {
            for y in 3..14 {
                let l = 4 - (y - 8i32).abs() / 2;
                for x in 7 - l..7 + l {
                    tracer(&mut p, &[(x, y)], 0xB07AE8);
                }
            }
            tracer(&mut p, &[(5, 6), (5, 7), (6, 5)], 0xE6D0FF);
            tracer(&mut p, &[(12, 3), (12, 4), (12, 5), (12, 6), (12, 7), (11, 8), (10, 8), (11, 7), (13, 3), (14, 4)], 0xF2F2EA);
        }
        BOBINE => {
            disque(&mut p, 8, 8, 6, 0x3A3F48);
            disque(&mut p, 8, 8, 1, 0xB8BEC6);
            for (cx, cy) in [(8, 4), (12, 8), (8, 12), (4, 8)] {
                disque(&mut p, cx, cy, 1, 0x161A20);
            }
            tracer(&mut p, &[(13, 13), (14, 13), (14, 14), (15, 14)], 0x3A3F48);
        }
        BOITE => {
            for y in 4..14 {
                for x in 2..14 {
                    let c = if y == 4 || y == 13 || x == 2 || x == 13 { 0x6A4226 } else { 0xB88A50 };
                    tracer(&mut p, &[(x, y)], c);
                }
            }
            for x in 2..14 {
                tracer(&mut p, &[(x, 7)], 0x5A3F24);
            }
            disque(&mut p, 8, 8, 1, 0xC8303A);
        }
        FICELLE => {
            for k in 0..3 {
                let r = 5 - k;
                for a in 0..24 {
                    let (s, c) = (crate::math::sin(a as f32 * 0.2618), crate::math::cos(a as f32 * 0.2618));
                    tracer(&mut p, &[(8 + (c * r as f32) as i32, 8 + (s * r as f32) as i32)], if k == 1 { 0xC9B27A } else { 0xE6D4A0 });
                }
            }
            tracer(&mut p, &[(13, 9), (14, 10), (14, 11), (15, 12)], 0xE6D4A0);
        }
        PORTE => {
            for y in 1..15 {
                for x in 4..12 {
                    let bord = x == 4 || x == 11 || y == 1 || y == 14 || y == 7;
                    tracer(&mut p, &[(x, y)], if bord { 0x5A3F24 } else { 0x9E7344 });
                }
            }
            tracer(&mut p, &[(10, 9)], 0xC9B062);
        }
        _ => return None,
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objets_et_blocs() {
        assert_eq!(nom(outil(PIOCHE, 2)), "Pioche de fer");
        assert_eq!(nom(PAVES as Objet), "Pavés");
        assert_eq!(nom(VIANDE_GRILLEE), "Viande grillée");
        assert!(existe(TRONC as Objet) && existe(outil(LAME, 3)) && !existe(0) && !existe(EAU as Objet) && !existe(300));
        // La pierre : rien à la main, des pavés à la pioche ; plus vite avec une meilleure pioche.
        assert!(!recolte(PIERRE, None));
        assert!(recolte(PIERRE, Some(outil(PIOCHE, 0))));
        assert!(!recolte(MINERAI_FER, Some(outil(PIOCHE, 0))));
        assert!(recolte(MINERAI_FER, Some(outil(PIOCHE, 1))));
        assert!(temps_casser(PIERRE, Some(outil(PIOCHE, 3))) < temps_casser(PIERRE, Some(outil(PIOCHE, 0))));
        assert!(temps_casser(PIERRE, Some(outil(PIOCHE, 0))) < temps_casser(PIERRE, None));
        assert_eq!(temps_casser(TERRE, Some(outil(PIOCHE, 3))), temps_casser(TERRE, None));
        assert_eq!(butin(PIERRE, 0), Some((PAVES as Objet, 1)));
        assert_eq!(butin(PORTE_X_HAUT, 0), Some((PORTE, 1)));
        assert!(durete(EAU).is_infinite());
        // Chaque objet a un nom et, s'il n'est pas un bloc, une icône.
        for o in (1..blocs::NOMBRE as Objet).chain(BATON..BATON + DIVERS as Objet).chain(OUTILS..OUTILS + 16) {
            if !existe(o) {
                continue;
            }
            assert_ne!(nom(o), "?");
            if o >= 256 {
                assert!(icone(o).is_some_and(|i| i.iter().any(|&c| c != 0)), "{}", nom(o));
            }
        }
    }
}
