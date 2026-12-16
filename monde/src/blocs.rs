//! Les blocs du monde (originaux, repris de la version 1).

pub const AIR: u8 = 0;
pub const HERBE: u8 = 1;
pub const TERRE: u8 = 2;
pub const PIERRE: u8 = 3;
pub const SABLE: u8 = 4;
pub const TRONC: u8 = 5;
pub const FEUILLAGE: u8 = 6;
pub const PLANCHES: u8 = 7;
pub const PAVES: u8 = 8;
pub const BRIQUES: u8 = 9;
pub const EAU: u8 = 10;
pub const NEIGE: u8 = 11;
pub const GRAVIER: u8 = 12;
pub const MINERAI_SOMBRE: u8 = 13;
pub const MINERAI_FER: u8 = 14;
pub const CRISTAL: u8 = 15;
pub const TORCHE: u8 = 16;
pub const NOMBRE: usize = 17;

pub const NOMS: [&str; NOMBRE] = [
    "Air", "Herbe", "Terre", "Pierre", "Sable", "Tronc", "Feuillage", "Planches", "Pavés", "Briques", "Eau", "Neige",
    "Gravier", "Minerai sombre", "Minerai de fer", "Cristal", "Torche",
];

// Textures.
pub const T_HERBE: u8 = 0;
pub const T_HERBE_COTE: u8 = 1;
pub const T_TERRE: u8 = 2;
pub const T_PIERRE: u8 = 3;
pub const T_SABLE: u8 = 4;
pub const T_TRONC_COTE: u8 = 5;
pub const T_TRONC_COUPE: u8 = 6;
pub const T_FEUILLAGE: u8 = 7;
pub const T_PLANCHES: u8 = 8;
pub const T_PAVES: u8 = 9;
pub const T_BRIQUES: u8 = 10;
pub const T_EAU: u8 = 11;
pub const T_NEIGE: u8 = 12;
pub const T_NEIGE_COTE: u8 = 13;
pub const T_GRAVIER: u8 = 14;
pub const T_SOMBRE: u8 = 15;
pub const T_FER: u8 = 16;
pub const T_CRISTAL: u8 = 17;
pub const T_TORCHE: u8 = 18;
pub const TEXTURES: usize = 19;

/// Textures de chaque bloc : dessus, côtés, dessous.
pub const FACES: [[u8; 3]; NOMBRE] = [
    [0, 0, 0],
    [T_HERBE, T_HERBE_COTE, T_TERRE],
    [T_TERRE; 3],
    [T_PIERRE; 3],
    [T_SABLE; 3],
    [T_TRONC_COUPE, T_TRONC_COTE, T_TRONC_COUPE],
    [T_FEUILLAGE; 3],
    [T_PLANCHES; 3],
    [T_PAVES; 3],
    [T_BRIQUES; 3],
    [T_EAU; 3],
    [T_NEIGE, T_NEIGE_COTE, T_TERRE],
    [T_GRAVIER; 3],
    [T_SOMBRE; 3],
    [T_FER; 3],
    [T_CRISTAL; 3],
    [T_TORCHE; 3],
];

/// Le bloc cache ce qui est derrière lui (la lumière ne le traverse pas).
#[inline]
pub fn opaque(b: u8) -> bool {
    !matches!(b, AIR | EAU | TORCHE)
}

/// Le joueur ne le traverse pas.
#[inline]
pub fn solide(b: u8) -> bool {
    !matches!(b, AIR | EAU | TORCHE)
}

/// Lumière émise (0 à 15).
#[inline]
pub fn lumiere(b: u8) -> u8 {
    if b == TORCHE { 14 } else { 0 }
}

/// Texture d'une face : `dir` 0 +X, 1 −X, 2 +Y (dessus), 3 −Y (dessous), 4 +Z, 5 −Z.
#[inline]
pub fn texture(b: u8, dir: usize) -> u8 {
    FACES[b as usize][match dir {
        2 => 0,
        3 => 2,
        _ => 1,
    }]
}
