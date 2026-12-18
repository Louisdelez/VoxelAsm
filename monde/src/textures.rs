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
    /// Dessus d'établi : planches bordées, outils gravés.
    Etabli,
    /// Pierres avec une bouche de feu au milieu.
    Foyer,
    /// Planches sombres cerclées de fer, fermoir au milieu.
    Coffre,
    /// Couverture tissée (b) avec un oreiller clair en haut.
    Couverture,
    /// Planches debout, cadre et poignée.
    Porte,
    /// Taches, avec deux yeux (couleur b) ; `reglage2` : yeux qui luisent.
    Visage,
    /// Panneau de métal riveté ; `reglage` : 0 vitre d'écran, 1 lentille d'index, 2 grille de feu, 3 fente du
    /// quai, 4 côté simple. Couleur b : la lumière.
    Machine,
    /// Circuits ; `reglage` : 0 panneau à emblème (`reglage2`), 1 câble (`reglage2` 1 : sous tension), 2 lampe,
    /// 3 socle (`reglage2` : 0 nu, 1 entrée, 2 sortie), 4 côté de vérin, 5 tête, 6 tête sortie, 7 tige.
    Circuit,
}
use Motif::*;

#[derive(Clone, Copy)]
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
    r(0xB88A50, 0x5A3F24, Etabli, 22, 40, 0),    // établi (dessus)
    r(0xB88A50, 0x5A3F24, Planches, 22, 60, 0),  // établi (côtés)
    r(0x6C7076, 0x3E4146, Pierres, 30, 8, 31),   // fourneau
    r(0x6C7076, 0x3E4146, Foyer, 30, 8, 31),     // fourneau (bouche)
    r(0x7D5532, 0x9AA0A8, Coffre, 22, 40, 0),    // coffre
    r(0xEDE6D6, 0x3F6FA8, Couverture, 16, 0, 0), // couchette (dessus)
    r(0xB88A50, 0x3F6FA8, Couverture, 16, 1, 0), // couchette (côtés)
    r(0x9E7344, 0x5A3F24, Porte, 20, 0, 0),      // porte
    r(0x8A5A34, 0x6A4226, Taches, 40, 90, 0),    // sacoche (cuir)
    r(0xD8C39A, 0x9C7A4E, Taches, 30, 80, 0),    // pelage du trotteur
    r(0xD8C39A, 0x1C1C22, Visage, 30, 80, 0),    // tête du trotteur
    r(0x2E2440, 0x40345A, Taches, 50, 110, 0),   // ombre du rôdeur
    r(0x2E2440, 0x8CF5E0, Visage, 50, 110, 1),   // tête du rôdeur (yeux qui luisent)
    r(0x4A505A, 0x2C3038, Machine, 16, 4, 0),    // machine (côté)
    r(0x4A505A, 0x0E151C, Machine, 8, 0, 0),     // écran (vitre)
    r(0x8A6238, 0x7CE0C8, Machine, 18, 1, 0),    // index (lentille)
    r(0x55585E, 0xFF8A2A, Machine, 24, 2, 0),    // incinérateur (grille)
    r(0x4A505A, 0xF2D25A, Machine, 16, 3, 0),    // quai (fente)
    r(0x3A4048, 0x7CF07C, Machine, 14, 5, 0),    // console : invite et curseur
    r(0x8A6238, 0xEFE6CC, Machine, 18, 5, 1),    // pupitre : page écrite
    r(0x4A505A, 0xF2D25A, Machine, 16, 5, 2),    // calculateur : touches
    r(0x9E7344, 0xE05A4A, Machine, 20, 5, 3),    // chevalet : toile et couleurs
    r(0x4A505A, 0x8AC8F0, Machine, 16, 5, 4),    // visionneuse : cadre et montagnes
    r(0x7D5532, 0xD8B060, Machine, 18, 5, 5),    // phonographe : pavillon
    r(0x3A4048, 0xFFF0B0, Machine, 14, 5, 6),    // projecteur : lentille et faisceau
    r(0x2A2620, 0xB06A3A, Circuit, 10, 1, 0),    // câble
    r(0x2A2620, 0xFFB050, Circuit, 4, 1, 1),     // câble sous tension
    r(0x5A5E66, 0x7A6A5A, Circuit, 16, 0, 0),    // levier
    r(0x5A5E66, 0xFF7A3A, Circuit, 16, 0, 1),    // levier levé
    r(0x5A5E66, 0x7A3A30, Circuit, 16, 0, 2),    // bouton
    r(0x5A5E66, 0xFF5040, Circuit, 16, 0, 2),    // bouton enfoncé
    r(0x8E9298, 0x6A6E74, Circuit, 20, 0, 3),    // dalle
    r(0x8E9298, 0xF2D25A, Circuit, 20, 0, 3),    // dalle pressée
    r(0x3A4048, 0x5A6A7A, Circuit, 14, 0, 4),    // cellule
    r(0x3A4048, 0xFFE070, Circuit, 14, 0, 4),    // cellule éclairée
    r(0x5A5E66, 0x8A9098, Circuit, 16, 0, 5),    // cadran
    r(0x5A5E66, 0xF2D25A, Circuit, 16, 0, 5),    // cadran de jour
    r(0x4A505A, 0x5A7A8A, Circuit, 16, 0, 6),    // horloge
    r(0x4A505A, 0x7CF0FF, Circuit, 16, 0, 6),    // horloge qui bat
    r(0x4A4232, 0x8A8064, Circuit, 8, 2, 0),     // lampe
    r(0xB8A880, 0xFFF4C0, Circuit, 0, 2, 1),     // lampe allumée
    r(0x3A2A2A, 0x8A5A4A, Circuit, 16, 0, 7),    // sceau
    r(0x3A2A2A, 0xFF6A50, Circuit, 16, 0, 7),    // sceau qui scelle
    r(0x5A5E66, 0xD8B070, Circuit, 16, 0, 8),    // jonction ET
    r(0x5A5E66, 0xD8B070, Circuit, 16, 0, 9),    // jonction OU
    r(0x5A5E66, 0xD8B070, Circuit, 16, 0, 10),   // jonction OU exclusif
    r(0x5A5E66, 0xD8B070, Circuit, 16, 0, 11),   // inverseur
    r(0x5A5E66, 0xB06A3A, Circuit, 16, 3, 1),    // entrée
    r(0x5A5E66, 0xF2D25A, Circuit, 16, 3, 2),    // sortie
    r(0x5A5E66, 0x7A6A9A, Circuit, 16, 0, 12),   // bascule
    r(0x5A5E66, 0xC08AFF, Circuit, 16, 0, 13),   // bascule active
    r(0x5A5E66, 0x6A8A6A, Circuit, 16, 0, 14),   // relais
    r(0x5A5E66, 0x9CE07A, Circuit, 16, 0, 14),   // relais actif
    r(0x6E7680, 0x4A505A, Circuit, 16, 4, 0),    // vérin (côté)
    r(0x6E7680, 0xB88A50, Circuit, 16, 5, 0),    // vérin (tête)
    r(0x6E7680, 0x1E2024, Circuit, 16, 6, 0),    // vérin sorti
    r(0xB8BEC6, 0x8E9298, Circuit, 10, 7, 0),    // tige
    r(0x5A5E66, 0xB06A3A, Circuit, 16, 3, 0),    // socle
    r(0x3A4048, 0x7AD0E8, Machine, 14, 5, 7),    // antenne : mât et ondes
    r(0x3E3A36, 0xE8B45A, Machine, 14, 5, 8),    // caisson : une caisse et sa fenêtre
];

/// Emblèmes des circuits (10 × 10, comme ceux des machines).
const EMBLEMES_CIRCUITS: [[u16; 10]; 15] = [
    // levier au repos, levier levé
    [0, 0b0110000000, 0b0011000000, 0b0001100000, 0b0000110000, 0b0000011000, 0, 0b0011111100, 0b0111111110, 0],
    [0, 0b0000000110, 0b0000001100, 0b0000011000, 0b0000110000, 0b0001100000, 0, 0b0011111100, 0b0111111110, 0],
    // bouton
    [0, 0b0001111000, 0b0011111100, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0b0011111100, 0b0001111000, 0],
    // dalle
    [0b1010101010, 0, 0b0101010101, 0, 0b1010101010, 0, 0b0101010101, 0, 0b1010101010, 0],
    // cellule : un soleil
    [0b0000110000, 0b0100000010, 0b0001111000, 0b0011111100, 0b1011111101, 0b1011111101, 0b0011111100, 0b0001111000, 0b0100000010, 0b0000110000],
    // cadran : une horloge à aiguilles
    [0b0011111100, 0b0100000010, 0b1000100001, 0b1000100001, 0b1000111001, 0b1000000001, 0b1000000001, 0b0100000010, 0b0011111100, 0],
    // horloge : des créneaux
    [0, 0, 0b0111001110, 0b0101001010, 0b0101001010, 0b0101001010, 0b0101001010, 0b1101111011, 0, 0],
    // sceau : un écu coché
    [0b1111111111, 0b1000000001, 0b1000000101, 0b1000001001, 0b1010010001, 0b1001100001, 0b0100000010, 0b0010000100, 0b0001111000, 0],
    // ET : « & »
    [0b0011100000, 0b0100010000, 0b0100010000, 0b0011100000, 0b0111000010, 0b1000100100, 0b1000011000, 0b1000011000, 0b0111100110, 0],
    // OU : « ≥1 »
    [0b0000000110, 0b1100001110, 0b0011000110, 0b0000110110, 0b0011000110, 0b1100000110, 0b0000000110, 0b1111000110, 0b0000001111, 0],
    // OU exclusif : « =1 »
    [0b0000000110, 0b0000001110, 0b1111000110, 0b0000000110, 0b1111000110, 0b0000000110, 0b0000000110, 0b0000000110, 0b0000001111, 0],
    // inverseur : un triangle et sa bulle
    [0b1000000000, 0b1110000000, 0b1001100000, 0b1000011011, 0b1000000111, 0b1000000111, 0b1000011011, 0b1001100000, 0b1110000000, 0b1000000000],
    // bascule : un carré vide, puis plein
    [0, 0b0111111110, 0b0100000010, 0b0100000010, 0b0100000010, 0b0100000010, 0b0100000010, 0b0100000010, 0b0111111110, 0],
    [0, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0b0111111110, 0],
    // relais : un sablier
    [0b1111111111, 0b0100000010, 0b0010000100, 0b0001001000, 0b0000110000, 0b0000110000, 0b0001001000, 0b0010110100, 0b0101111010, 0b1111111111],
];

/// Emblèmes des machines (10 × 10, un bit par pixel, ligne par ligne du haut ; bit 9 à gauche).
const EMBLEMES: [[u16; 10]; 9] = [
    // console : « >_ »
    [0, 0b1000000000, 0b0100000000, 0b0010000000, 0b0100000000, 0b1000000000, 0, 0, 0b0000111111, 0],
    // pupitre : lignes de texte
    [0b1111111110, 0, 0b1111111000, 0, 0b1111111110, 0, 0b1111110000, 0, 0b1111111100, 0],
    // calculateur : touches
    [0b1101101100, 0b1101101100, 0, 0b1101101100, 0b1101101100, 0, 0b1101101100, 0b1101101100, 0, 0b1111111100],
    // chevalet : pinceau en travers
    [0b0000000011, 0b0000000111, 0b0000001110, 0b0000011100, 0b0000111000, 0b0001110000, 0b0011100000, 0b0111000000, 0b1110000000, 0b1100000000],
    // visionneuse : cadre et montagne
    [0b1111111111, 0b1000000001, 0b1000001101, 0b1000001101, 0b1001000001, 0b1011100001, 0b1111110001, 0b1111111101, 0b1111111111, 0],
    // phonographe : pavillon
    [0b0000001111, 0b0000011111, 0b0000111111, 0b0001110000, 0b0011100000, 0b0011000000, 0b0110000000, 0b1111111000, 0b1111111000, 0],
    // projecteur : lentille et faisceau
    [0, 0b0000000011, 0b0111000110, 0b1111101100, 0b1111111000, 0b1111111000, 0b1111101100, 0b0111000110, 0b0000000011, 0],
    // antenne : mât et ondes
    [0b1000000001, 0b0100110010, 0b1001001001, 0b0010110100, 0b0000110000, 0b0000110000, 0b0000110000, 0b0001111000, 0b0011111100, 0],
    // caisson : une caisse cerclée, une fenêtre et son invite
    [0b1111111111, 0b1000000001, 0b1011111101, 0b1010000101, 0b1010100101, 0b1010010101, 0b1010000101, 0b1011111101, 0b1000000001, 0b1111111111],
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
        Etabli | Foyer | Coffre | Couverture | Porte | Visage | Machine => motif_meuble(t, x, y, hasard, r),
        Circuit => motif_circuit(x, y, hasard, r),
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

fn motif_meuble(t: u32, x: u32, y: u32, hasard: u32, r: &Recette) -> (u32, u32) {
    let bas = hasard & 255;
    let bord = x == 0 || y == 0 || x == 15 || y == 15;
    match r.motif {
        Etabli => {
            if bord {
                (r.b, 256)
            } else if (y == 4 && (3..=12).contains(&x)) || (x == 11 && (5..=11).contains(&y)) || (x == 4 && (7..=12).contains(&y)) {
                (r.b, 200)
            } else {
                (r.a, 256 - (h(t, y >> 2, 31) & 31))
            }
        }
        Foyer => {
            if (4..=11).contains(&x) && (6..=13).contains(&y) {
                if y >= 11 {
                    (if bas < 120 { 0xFF8A2A } else { 0xFFC24A }, 256)
                } else {
                    (0x15161A, 256)
                }
            } else {
                motif(t, x, y, hasard, &Recette { motif: Pierres, ..*r })
            }
        }
        Coffre => {
            if bord || y == 6 {
                (r.b, 230)
            } else if (7..=8).contains(&x) && (5..=8).contains(&y) {
                (0xD8C070, 256)
            } else {
                (r.a, if x & 3 == 3 { 190 } else { 256 - (h(t, x >> 2, 9) & 31) })
            }
        }
        Couverture => {
            if r.reglage == 1 {
                // Côté : bois en bas, couverture en haut.
                return if y >= 9 { (0xB88A50, if y == 9 { 180 } else { 240 }) } else { (r.b, if bas < 40 { 220 } else { 256 }) };
            }
            if y < 5 {
                (r.a, if y == 4 { 200 } else { 256 })
            } else {
                (r.b, if (x + y) & 3 == 0 { 225 } else { 256 })
            }
        }
        Porte => {
            if bord || y == 7 || y == 8 {
                (r.b, 256)
            } else if x == 12 && (9..=11).contains(&y) {
                (0xC9B062, 256)
            } else {
                (r.a, if x & 3 == 0 { 180 } else { 256 - (h(t, x >> 2, 5) & 31) })
            }
        }
        Visage => {
            let oeil = (3..=5).contains(&x) || (10..=12).contains(&x);
            if oeil && (6..=7).contains(&y) {
                (r.b, 256)
            } else if r.reglage2 == 0 && (6..=9).contains(&x) && (11..=12).contains(&y) {
                (0x4A3524, 256)
            } else {
                (r.a, if bas < r.reglage { 225 } else { 256 })
            }
        }
        Machine => {
            let bas = hasard & 255;
            let rivet = (x == 1 || x == 14) && (y == 1 || y == 14);
            if rivet {
                return (0xB8BEC6, 256);
            }
            if bord {
                return (r.b, 256);
            }
            match r.reglage {
                0 if (2..=13).contains(&x) && (2..=13).contains(&y) => (r.b, if x + y < 9 && (x + y) & 1 == 0 { 150 } else { 256 }),
                1 if (x as i32 - 8).pow(2) + (y as i32 - 8).pow(2) <= 12 => (r.b, if x < 8 && y < 8 { 256 } else { 200 }),
                1 if (x as i32 - 8).pow(2) + (y as i32 - 8).pow(2) <= 20 => (0xC9B062, 230),
                2 if (3..=12).contains(&x) && (4..=12).contains(&y) => {
                    if x % 3 == 0 {
                        (0x2A2C30, 256)
                    } else if y >= 9 {
                        (if bas < 110 { r.b } else { 0xFFC24A }, 256)
                    } else {
                        (0x15161A, 256)
                    }
                }
                3 if (3..=12).contains(&x) && (7..=8).contains(&y) => (0x101216, 256),
                3 if (11..=12).contains(&x) && (3..=4).contains(&y) => (r.b, 256),
                5 if (3..=12).contains(&x) && (3..=12).contains(&y) => {
                    let ligne = EMBLEMES[r.reglage2 as usize][(y - 3) as usize];
                    if ligne >> (12 - x) & 1 == 1 { (r.b, 256) } else { (0x15181E, 256) }
                }
                _ => (r.a, if bas < 30 { 220 } else { 256 }),
            }
        }
        _ => motif(t, x, y, hasard, r),
    }
}

fn motif_circuit(x: u32, y: u32, hasard: u32, r: &Recette) -> (u32, u32) {
    let bas = hasard & 255;
    let bord = x == 0 || y == 0 || x == 15 || y == 15;
    let dedans = |a: u32, b: u32| (a..=b).contains(&x) && (a..=b).contains(&y);
    match r.reglage {
        0 => {
            if bord {
                (0x2A2C30, 256)
            } else if dedans(3, 12) && EMBLEMES_CIRCUITS[r.reglage2 as usize][(y - 3) as usize] >> (12 - x) & 1 == 1 {
                (r.b, 256)
            } else {
                (r.a, if bas < 30 { 220 } else { 256 })
            }
        }
        // Câble : deux bandes de cuivre qui se croisent, gaine sombre autour.
        1 => {
            let bande = (6..=9).contains(&x) || (6..=9).contains(&y);
            if bande {
                (r.b, if (6..=9).contains(&x) && (6..=9).contains(&y) { 256 } else if x == 6 || y == 6 { 230 } else { 210 })
            } else {
                (r.a, if bas < 60 { 200 } else { 256 })
            }
        }
        // Lampe : un cadre et des croisillons de métal, du verre entre.
        2 => {
            if bord || x == 7 || x == 8 || y == 7 || y == 8 {
                (r.a, 220)
            } else {
                (r.b, if r.reglage2 == 0 && bas < 80 { 210 } else { 256 })
            }
        }
        // Socle : métal, bord de cuivre ; une prise (entrée) ou une flèche (sortie).
        3 => {
            if bord {
                (r.b, 200)
            } else if r.reglage2 == 1 && dedans(6, 9) {
                (r.b, 256)
            } else if r.reglage2 == 2 && (5..=10).contains(&y) && x >= 3 + (y as i32 - 7).unsigned_abs().min(3) * 2 && x <= 12 - ((y as i32 - 8).max(7 - y as i32).max(0) as u32) {
                (r.b, 256)
            } else {
                (r.a, if bas < 30 { 220 } else { 256 })
            }
        }
        4 => {
            if (6..=9).contains(&y) {
                (r.b, if y == 6 { 200 } else { 256 })
            } else {
                (r.a, if x & 3 == 0 { 200 } else { 256 })
            }
        }
        5 | 6 => {
            if bord || x == 1 || y == 1 || x == 14 || y == 14 {
                (r.a, 220)
            } else {
                (r.b, if r.reglage == 5 && (x & 3) == 0 { 190 } else { 256 })
            }
        }
        _ => (if (5..=10).contains(&x) { r.a } else { r.b }, if x == 5 || x == 10 { 200 } else { 256 - (bas & 15) }),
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
                // Les yeux qui luisent ne prennent pas de grain.
                let luit = matches!(r.motif, Visage) && r.reglage2 != 0 && c == r.b;
                let assombri = if luit { 0 } else { ((hasard >> 24) * r.grain) >> 8 };
                tex[(y as usize) * COTE + x as usize] = eclairer(c, l * (256 - assombri) >> 8);
            }
        }
    }
    tout
}
