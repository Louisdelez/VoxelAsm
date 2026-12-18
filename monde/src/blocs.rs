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
// Circuits (phase K). Les blocs vont par deux : au repos, puis actif.
/// Câble de cuivre : relie tout ce qui le touche ; actif quand un de ses voisins l'alimente.
pub const CABLE: u8 = 41;
pub const CABLE_ACTIF: u8 = 42;
/// Sources : levier (clic droit), bouton (une seconde), dalle (quelqu'un dessus), cellule (le jour la touche),
/// cadran (heures du jour), horloge (battement réglable).
pub const LEVIER: u8 = 43;
pub const LEVIER_ACTIF: u8 = 44;
pub const BOUTON: u8 = 45;
pub const BOUTON_ACTIF: u8 = 46;
pub const DALLE: u8 = 47;
pub const DALLE_ACTIVE: u8 = 48;
pub const CELLULE: u8 = 49;
pub const CELLULE_ACTIVE: u8 = 50;
pub const CADRAN: u8 = 51;
pub const CADRAN_ACTIF: u8 = 52;
pub const HORLOGE: u8 = 53;
pub const HORLOGE_ACTIVE: u8 = 54;
/// Lampe : éclaire quand elle est alimentée.
pub const LAMPE: u8 = 55;
pub const LAMPE_ALLUMEE: u8 = 56;
/// Sceau : à chaque fois qu'il est alimenté, le magasin du monde prend un instantané.
pub const SCEAU: u8 = 57;
pub const SCEAU_ACTIF: u8 = 58;
/// Jonctions (portes logiques), orientées (+ direction 0 à 3) : sortie devant, entrées sur les autres faces.
pub const ET: u8 = 59;
pub const OU: u8 = 63;
pub const OUX: u8 = 67;
pub const NON: u8 = 71;
/// Bascule (mémoire : change d'état à chaque impulsion) et relais (retard réglable) : + direction × 2 + actif.
pub const BASCULE: u8 = 75;
pub const RELAIS: u8 = 83;
/// Vérin : pousse le bloc devant lui quand il est alimenté (+ direction × 2 + sorti) ; sa tige occupe la case.
pub const VERIN: u8 = 91;
pub const TIGE: u8 = 99;
/// Antenne (phase L) : une machine à programme qui parle au réseau (amis, lettres, téléchargements, mises à jour).
pub const ANTENNE: u8 = 100;
/// Caisson (phase O) : une machine à programme qui fait tourner un autre système (Linux) sur son écran.
pub const CAISSON: u8 = 101;
pub const NOMBRE: usize = 102;

pub const NOMS: [&str; NOMBRE] = [
    "Air", "Herbe", "Terre", "Pierre", "Sable", "Tronc", "Feuillage", "Planches", "Pavés", "Briques", "Eau", "Neige",
    "Gravier", "Minerai sombre", "Minerai de fer", "Cristal", "Torche", "Établi", "Fourneau", "Coffre", "Couchette",
    "Sacoche", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Porte", "Écran", "Index", "Incinérateur",
    "Quai d'échange", "Console", "Pupitre d'écriture", "Calculateur", "Chevalet", "Visionneuse", "Phonographe",
    "Projecteur", "Câble de cuivre", "Câble de cuivre", "Levier", "Levier", "Bouton", "Bouton", "Dalle de présence",
    "Dalle de présence", "Cellule de lumière", "Cellule de lumière", "Cadran horaire", "Cadran horaire", "Horloge",
    "Horloge", "Lampe", "Lampe", "Sceau", "Sceau", "Jonction ET", "Jonction ET", "Jonction ET", "Jonction ET",
    "Jonction OU", "Jonction OU", "Jonction OU", "Jonction OU", "Jonction OU exclusif", "Jonction OU exclusif",
    "Jonction OU exclusif", "Jonction OU exclusif", "Inverseur", "Inverseur", "Inverseur", "Inverseur", "Bascule",
    "Bascule", "Bascule", "Bascule", "Bascule", "Bascule", "Bascule", "Bascule", "Relais", "Relais", "Relais", "Relais",
    "Relais", "Relais", "Relais", "Relais", "Vérin", "Vérin", "Vérin", "Vérin", "Vérin", "Vérin", "Vérin", "Vérin",
    "Tige de vérin", "Antenne", "Caisson",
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
// Circuits : par deux (repos, actif) de T_CABLE à T_SCEAU, dans l'ordre des blocs.
pub const T_CABLE: u8 = 44;
pub const T_LAMPE: u8 = 58;
pub const T_SCEAU: u8 = 60;
/// Dessus des jonctions ET, OU, OU exclusif, inverseur.
pub const T_ET: u8 = 62;
pub const T_ENTREE: u8 = 66;
pub const T_SORTIE: u8 = 67;
/// Dessus des bascules et des relais (repos, actif).
pub const T_BASCULE: u8 = 68;
pub const T_RELAIS: u8 = 70;
pub const T_VERIN: u8 = 72;
pub const T_VERIN_FACE: u8 = 73;
pub const T_VERIN_SORTI: u8 = 74;
pub const T_TIGE: u8 = 75;
pub const T_SOCLE: u8 = 76;
pub const T_ANTENNE: u8 = 77;
pub const T_CAISSON: u8 = 78;
pub const TEXTURES: usize = 79;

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
    [T_CABLE; 3],
    [T_CABLE + 1; 3],
    [T_CABLE + 2, T_SOCLE, T_SOCLE],
    [T_CABLE + 3, T_SOCLE, T_SOCLE],
    [T_CABLE + 4, T_SOCLE, T_SOCLE],
    [T_CABLE + 5, T_SOCLE, T_SOCLE],
    [T_CABLE + 6, T_SOCLE, T_SOCLE],
    [T_CABLE + 7, T_SOCLE, T_SOCLE],
    [T_CABLE + 8, T_SOCLE, T_SOCLE],
    [T_CABLE + 9, T_SOCLE, T_SOCLE],
    [T_CABLE + 10, T_SOCLE, T_SOCLE],
    [T_CABLE + 11, T_SOCLE, T_SOCLE],
    [T_CABLE + 12, T_SOCLE, T_SOCLE],
    [T_CABLE + 13, T_SOCLE, T_SOCLE],
    [T_LAMPE; 3],
    [T_LAMPE + 1; 3],
    [T_SCEAU, T_SOCLE, T_SOCLE],
    [T_SCEAU + 1, T_SOCLE, T_SOCLE],
    [T_ET, T_ENTREE, T_SOCLE],
    [T_ET, T_ENTREE, T_SOCLE],
    [T_ET, T_ENTREE, T_SOCLE],
    [T_ET, T_ENTREE, T_SOCLE],
    [T_ET + 1, T_ENTREE, T_SOCLE],
    [T_ET + 1, T_ENTREE, T_SOCLE],
    [T_ET + 1, T_ENTREE, T_SOCLE],
    [T_ET + 1, T_ENTREE, T_SOCLE],
    [T_ET + 2, T_ENTREE, T_SOCLE],
    [T_ET + 2, T_ENTREE, T_SOCLE],
    [T_ET + 2, T_ENTREE, T_SOCLE],
    [T_ET + 2, T_ENTREE, T_SOCLE],
    [T_ET + 3, T_ENTREE, T_SOCLE],
    [T_ET + 3, T_ENTREE, T_SOCLE],
    [T_ET + 3, T_ENTREE, T_SOCLE],
    [T_ET + 3, T_ENTREE, T_SOCLE],
    [T_BASCULE, T_ENTREE, T_SOCLE],
    [T_BASCULE + 1, T_ENTREE, T_SOCLE],
    [T_BASCULE, T_ENTREE, T_SOCLE],
    [T_BASCULE + 1, T_ENTREE, T_SOCLE],
    [T_BASCULE, T_ENTREE, T_SOCLE],
    [T_BASCULE + 1, T_ENTREE, T_SOCLE],
    [T_BASCULE, T_ENTREE, T_SOCLE],
    [T_BASCULE + 1, T_ENTREE, T_SOCLE],
    [T_RELAIS, T_ENTREE, T_SOCLE],
    [T_RELAIS + 1, T_ENTREE, T_SOCLE],
    [T_RELAIS, T_ENTREE, T_SOCLE],
    [T_RELAIS + 1, T_ENTREE, T_SOCLE],
    [T_RELAIS, T_ENTREE, T_SOCLE],
    [T_RELAIS + 1, T_ENTREE, T_SOCLE],
    [T_RELAIS, T_ENTREE, T_SOCLE],
    [T_RELAIS + 1, T_ENTREE, T_SOCLE],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_VERIN; 3],
    [T_TIGE; 3],
    [T_MACHINE, T_ANTENNE, T_MACHINE],
    [T_MACHINE, T_CAISSON, T_MACHINE],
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
    (ECRAN..=PROJECTEUR).contains(&b) || b == ANTENNE || b == CAISSON
}

/// Le programme d'une machine (`/SYSTEME/PROGRAMMES/…`), s'il est fixé par le bloc.
pub fn programme(b: u8) -> Option<&'static str> {
    Some(match b {
        CONSOLE => "CONSOLE.ELF",
        PUPITRE => "PUPITRE.ELF",
        CALCULATEUR => "CALCULATEUR.ELF",
        CHEVALET => "CHEVALET.ELF",
        VISIONNEUSE => "VISIONNEUSE.ELF",
        PHONOGRAPHE => "PHONOGRAPHE.ELF",
        PROJECTEUR => "PROJECTEUR.ELF",
        ANTENNE => "ANTENNE.ELF",
        CAISSON => "CAISSON.ELF",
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
    match b {
        TORCHE => 14,
        LAMPE_ALLUMEE => 15,
        _ => 0,
    }
}

/// Texture d'une face : `dir` 0 +X, 1 −X, 2 +Y (dessus), 3 −Y (dessous), 4 +Z, 5 −Z.
#[inline]
pub fn texture(b: u8, dir: usize) -> u8 {
    // La face avant d'un bloc orienté : la sortie d'une jonction, la tête d'un vérin.
    if let Some(d) = direction(b)
        && dir == FACE_DE[d as usize]
    {
        return match base(b) {
            VERIN if actif(b) => T_VERIN_SORTI,
            VERIN => T_VERIN_FACE,
            _ => T_SORTIE,
        };
    }
    FACES[b as usize][match dir {
        2 => 0,
        3 => 2,
        _ => 1,
    }]
}

// --- Circuits (phase K) -------------------------------------------------------------------------------------------

/// Les quatre directions des blocs orientés : +X, −X, +Z, −Z.
pub const DIRECTIONS: [(i32, i32, i32); 4] = [(1, 0, 0), (-1, 0, 0), (0, 0, 1), (0, 0, -1)];
/// La face (au sens du maillage) de chaque direction.
pub const FACE_DE: [usize; 4] = [0, 1, 4, 5];
/// Les six voisins d'un bloc.
pub const VOISINS: [(i32, i32, i32); 6] = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];

/// Un bloc de circuit (câble, source, jonction, bascule, relais, lampe, sceau, vérin, tige).
#[inline]
pub fn circuit(b: u8) -> bool {
    (CABLE..=TIGE).contains(&b)
}

/// Blocs qui vont par deux (repos, actif), sans direction : de `CABLE` à `SCEAU_ACTIF`.
#[inline]
fn par_deux(b: u8) -> bool {
    (CABLE..=SCEAU_ACTIF).contains(&b)
}

/// Blocs orientés qui vont par deux : bascules, relais, vérins.
#[inline]
fn oriente_par_deux(b: u8) -> bool {
    (BASCULE..TIGE).contains(&b)
}

/// Bloc orienté : jonctions, bascules, relais, vérins.
#[inline]
pub fn oriente(b: u8) -> bool {
    (ET..TIGE).contains(&b)
}

/// La direction d'un bloc orienté (0 +X, 1 −X, 2 +Z, 3 −Z).
#[inline]
pub fn direction(b: u8) -> Option<u8> {
    if (ET..BASCULE).contains(&b) {
        Some((b - ET) & 3)
    } else if oriente_par_deux(b) {
        Some(((b - BASCULE) >> 1) & 3)
    } else {
        None
    }
}

/// Le bloc tel qu'on le fabrique et le ramasse : au repos, tourné vers +X.
#[inline]
pub fn base(b: u8) -> u8 {
    if par_deux(b) {
        CABLE + ((b - CABLE) & !1)
    } else if (ET..BASCULE).contains(&b) {
        b - ((b - ET) & 3)
    } else if oriente_par_deux(b) {
        b - ((b - BASCULE) & 7)
    } else {
        b
    }
}

/// Actif (alimenté, levé, enfoncé, allumé, sorti…).
#[inline]
pub fn actif(b: u8) -> bool {
    if par_deux(b) {
        (b - CABLE) & 1 == 1
    } else if oriente_par_deux(b) {
        (b - BASCULE) & 1 == 1
    } else {
        false
    }
}

/// Le même bloc, actif ou au repos (inchangé s'il n'a pas les deux états).
#[inline]
pub fn avec_actif(b: u8, a: bool) -> u8 {
    if !(par_deux(b) || oriente_par_deux(b)) || actif(b) == a {
        b
    } else if a {
        b + 1
    } else {
        b - 1
    }
}

/// Le bloc `base` tourné vers `dir`.
#[inline]
pub fn orienter(base: u8, dir: u8) -> u8 {
    match base {
        ET | OU | OUX | NON => base + (dir & 3),
        BASCULE | RELAIS | VERIN => base + 2 * (dir & 3),
        _ => base,
    }
}

/// La direction (0 à 3) la plus proche d'un regard (x, z).
pub fn direction_du_regard(rx: f64, rz: f64) -> u8 {
    if rx.abs() > rz.abs() {
        if rx > 0.0 { 0 } else { 1 }
    } else if rz > 0.0 {
        2
    } else {
        3
    }
}
