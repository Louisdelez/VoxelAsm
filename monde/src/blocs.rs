//! Les blocs du monde (originaux ; les 17 premiers repris de la version 1).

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
pub const ETABLI: u8 = 17;
pub const FOURNEAU: u8 = 18;
pub const COFFRE: u8 = 19;
pub const COUCHETTE: u8 = 20;
/// Ce qu'on laisse en tombant : un ballot qui garde tout (un coffre qui disparaît une fois vidé).
pub const SACOCHE: u8 = 21;
/// Portes : deux blocs (bas, haut) ; le battant traverse le bloc le long de x (`PORTE_X`) ou de z, fermé au
/// milieu du bloc, ouvert contre un côté.
pub const PORTE_X: u8 = 22;
pub const PORTE_X_HAUT: u8 = 23;
pub const PORTE_Z: u8 = 24;
pub const PORTE_Z_HAUT: u8 = 25;
pub const PORTE_X_OUVERTE: u8 = 26;
pub const PORTE_X_HAUT_OUVERTE: u8 = 27;
pub const PORTE_Z_OUVERTE: u8 = 28;
pub const PORTE_Z_HAUT_OUVERTE: u8 = 29;
// Machines du bureau (phase H).
/// Un écran : un programme y tourne, son image sur la face tournée vers celui qui l'a posé.
pub const ECRAN: u8 = 30;
/// Un index : trouve un document par son nom ou son contenu, et montre son coffre.
pub const INDEX: u8 = 31;
/// Un incinérateur : ce qu'on y jette brûle ; les documents y sont gardés 30 jours.
pub const INCINERATEUR: u8 = 32;
/// Un quai d'échange : la clé USB branchée y devient un coffre, ses fichiers des documents.
pub const QUAI: u8 = 33;
// Machines (phase J) : chacune fait tourner son programme, son image sur sa face avant.
pub const CONSOLE: u8 = 34;
pub const PUPITRE: u8 = 35;
pub const CALCULATEUR: u8 = 36;
pub const CHEVALET: u8 = 37;
pub const VISIONNEUSE: u8 = 38;
pub const PHONOGRAPHE: u8 = 39;
pub const PROJECTEUR: u8 = 40;
pub const NOMBRE: usize = 41;

pub const NOMS: [&str; NOMBRE] = [
    "Air", "Herbe", "Terre", "Pierre", "Sable", "Tronc", "Feuillage", "Planches", "Pavés", "Briques", "Eau", "Neige",
    "Gravier", "Minerai sombre", "Minerai de fer", "Cristal", "Torche", "Établi", "Fourneau", "Coffre", "Couchette",
    "Sacoche", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Écran", "Index", "Incinérateur",
    "Quai d'échange", "Console", "Pupitre d'écriture", "Calculateur", "Chevalet", "Visionneuse", "Phonographe",
    "Projecteur",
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
pub const T_ETABLI: u8 = 19;
pub const T_ETABLI_COTE: u8 = 20;
pub const T_FOURNEAU: u8 = 21;
pub const T_FOURNEAU_FACE: u8 = 22;
pub const T_COFFRE: u8 = 23;
pub const T_COUCHETTE: u8 = 24;
pub const T_COUCHETTE_COTE: u8 = 25;
pub const T_PORTE: u8 = 26;
pub const T_SACOCHE: u8 = 27;
// Créatures.
pub const T_PELAGE: u8 = 28;
pub const T_TROTTEUR_TETE: u8 = 29;
pub const T_OMBRE: u8 = 30;
pub const T_OMBRE_TETE: u8 = 31;
// Machines.
pub const T_MACHINE: u8 = 32;
pub const T_ECRAN_FACE: u8 = 33;
pub const T_INDEX: u8 = 34;
pub const T_INCINERATEUR: u8 = 35;
pub const T_QUAI: u8 = 36;
/// Côtés des machines (phase J), dans l'ordre des blocs.
pub const T_CONSOLE: u8 = 37;
pub const TEXTURES: usize = 44;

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
    [T_ETABLI, T_ETABLI_COTE, T_PLANCHES],
    [T_FOURNEAU, T_FOURNEAU_FACE, T_FOURNEAU],
    [T_COFFRE; 3],
    [T_COUCHETTE, T_COUCHETTE_COTE, T_PLANCHES],
    [T_SACOCHE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_PORTE; 3],
    [T_MACHINE; 3],
    [T_INDEX, T_PLANCHES, T_PLANCHES],
    [T_MACHINE, T_INCINERATEUR, T_PAVES],
    [T_MACHINE, T_QUAI, T_MACHINE],
    [T_MACHINE, T_CONSOLE, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 1, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 2, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 3, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 4, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 5, T_MACHINE],
    [T_MACHINE, T_CONSOLE + 6, T_MACHINE],
];

#[inline]
pub fn porte(b: u8) -> bool {
    (PORTE_X..=PORTE_Z_HAUT_OUVERTE).contains(&b)
}

#[inline]
pub fn porte_ouverte(b: u8) -> bool {
    (PORTE_X_OUVERTE..=PORTE_Z_HAUT_OUVERTE).contains(&b)
}

#[inline]
pub fn porte_haut(b: u8) -> bool {
    porte(b) && (b - PORTE_X) & 1 == 1
}

/// La même porte, ouverte ou fermée.
#[inline]
pub fn basculer_porte(b: u8) -> u8 {
    if porte_ouverte(b) { b - 4 } else { b + 4 }
}

/// Dessiné à part (pas un cube plein) : torche, porte.
#[inline]
pub fn forme(b: u8) -> bool {
    b == TORCHE || porte(b)
}

/// Une machine (écran, index, incinérateur, quai, et les machines à programme).
#[inline]
pub fn machine(b: u8) -> bool {
    (ECRAN..=PROJECTEUR).contains(&b)
}

/// Le programme d'une machine (`\VOXELASM\PROGRAMMES\…`), s'il est fixé par le bloc.
pub fn programme(b: u8) -> Option<&'static str> {
    Some(match b {
        CONSOLE => "CONSOLE.ELF",
        PUPITRE => "PUPITRE.ELF",
        CALCULATEUR => "CALCULATEUR.ELF",
        CHEVALET => "CHEVALET.ELF",
        VISIONNEUSE => "VISIONNEUSE.ELF",
        PHONOGRAPHE => "PHONOGRAPHE.ELF",
        PROJECTEUR => "PROJECTEUR.ELF",
        _ => return None,
    })
}

/// Un bloc qui montre l'image d'un programme : l'écran, et les machines à programme.
#[inline]
pub fn a_ecran(b: u8) -> bool {
    b == ECRAN || programme(b).is_some()
}

/// Garde des objets (coffre, sacoche).
#[inline]
pub fn contenant(b: u8) -> bool {
    b == COFFRE || b == SACOCHE
}

/// Le bloc cache ce qui est derrière lui (la lumière ne le traverse pas).
#[inline]
pub fn opaque(b: u8) -> bool {
    !matches!(b, AIR | EAU) && !forme(b)
}

/// Le joueur ne le traverse pas.
#[inline]
pub fn solide(b: u8) -> bool {
    !matches!(b, AIR | EAU | TORCHE) && !porte_ouverte(b)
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
