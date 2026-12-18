//! Inventaires (le sac du joueur, un coffre, une sacoche) et recettes de fabrication.
//!
//! Le sac a 36 cases : les 9 premières forment la barre du bas. Une recette prend des objets du sac et en donne
//! d'autres ; certaines demandent un poste à côté (établi, fourneau).

use alloc::vec;
use alloc::vec::Vec;

use crate::blocs::*;
use crate::objets::{self, *};

pub const SAC: usize = 36;
pub const BARRE: usize = 9;
pub const COFFRE_CASES: usize = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pile {
    pub objet: Objet,
    pub nombre: u8,
    /// Usages déjà faits (outils).
    pub usure: u16,
    /// Numéro du document (carnet écrit, toile…), 0 sinon.
    pub doc: u32,
}

impl Pile {
    pub fn new(objet: Objet, nombre: u8) -> Pile {
        Pile { objet, nombre, usure: 0, doc: 0 }
    }

    /// Un document.
    pub fn document(objet: Objet, doc: u32) -> Pile {
        Pile { objet, nombre: 1, usure: 0, doc }
    }

    /// Seule dans sa case (outil usé, document).
    pub fn unique(&self) -> bool {
        self.usure != 0 || self.doc != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inventaire {
    pub cases: Vec<Option<Pile>>,
}

impl Inventaire {
    pub fn new(n: usize) -> Inventaire {
        Inventaire { cases: vec![None; n] }
    }

    pub fn vide(&self) -> bool {
        self.cases.iter().all(Option::is_none)
    }

    pub fn compter(&self, o: Objet) -> u32 {
        self.cases.iter().flatten().filter(|p| p.objet == o && p.doc == 0).map(|p| u32::from(p.nombre)).sum()
    }

    /// Ajoute `n` objets (sur les piles déjà là, puis dans les cases vides) ; rend ce qui n'a pas tenu.
    pub fn ajouter(&mut self, o: Objet, mut n: u8) -> u8 {
        let max = objets::pile_max(o);
        for p in self.cases.iter_mut().flatten() {
            if n == 0 {
                return 0;
            }
            if p.objet == o && p.doc == 0 && p.usure == 0 && p.nombre < max {
                let k = n.min(max - p.nombre);
                p.nombre += k;
                n -= k;
            }
        }
        for c in self.cases.iter_mut() {
            if n == 0 {
                break;
            }
            if c.is_none() {
                let k = n.min(max);
                *c = Some(Pile::new(o, k));
                n -= k;
            }
        }
        n
    }

    /// Ajoute une pile entière (garde l'usure d'un outil) ; rend ce qui n'a pas tenu.
    pub fn ajouter_pile(&mut self, p: Pile) -> Option<Pile> {
        if p.unique() {
            let c = self.cases.iter_mut().find(|c| c.is_none())?;
            *c = Some(p);
            return None;
        }
        let reste = self.ajouter(p.objet, p.nombre);
        (reste > 0).then(|| Pile::new(p.objet, reste))
    }

    /// Retire `n` objets, tous ou aucun.
    pub fn retirer(&mut self, o: Objet, mut n: u32) -> bool {
        if self.compter(o) < n {
            return false;
        }
        // Les dernières cases d'abord : la barre garde ses objets.
        for c in self.cases.iter_mut().rev() {
            if n == 0 {
                break;
            }
            if let Some(p) = c
                && p.objet == o
                && p.doc == 0
            {
                let k = n.min(u32::from(p.nombre));
                p.nombre -= k as u8;
                n -= k;
                if p.nombre == 0 {
                    *c = None;
                }
            }
        }
        true
    }

    /// Retire un objet de la case `i`.
    pub fn prendre_un(&mut self, i: usize) -> Option<Objet> {
        let c = self.cases.get_mut(i)?;
        let p = c.as_mut()?;
        let o = p.objet;
        p.nombre -= 1;
        if p.nombre == 0 {
            *c = None;
        }
        Some(o)
    }

    /// Use l'outil de la case `i` d'un usage ; rend vrai s'il vient de casser.
    pub fn user(&mut self, i: usize) -> bool {
        let Some(Some(p)) = self.cases.get_mut(i) else { return false };
        let max = objets::usure_max(p.objet);
        if max == 0 {
            return false;
        }
        p.usure += 1;
        if p.usure >= max {
            self.cases[i] = None;
            return true;
        }
        false
    }

    /// Vide l'inventaire : rend tout ce qu'il contenait.
    pub fn vider(&mut self) -> Vec<Pile> {
        self.cases.iter_mut().filter_map(Option::take).collect()
    }

    /// Numéros des documents qu'il contient.
    pub fn documents(&self) -> impl Iterator<Item = u32> + '_ {
        self.cases.iter().flatten().filter(|p| p.doc != 0).map(|p| p.doc)
    }

    /// Codage : [`VERSION_CASES`], puis par case objet (u16, 0 = vide), nombre (u8), usure (u16), document (u32).
    pub fn coder(&self) -> Vec<u8> {
        let mut d = Vec::with_capacity(1 + self.cases.len() * 9);
        d.push(VERSION_CASES);
        for c in &self.cases {
            let p = c.unwrap_or(Pile { objet: 0, nombre: 0, usure: 0, doc: 0 });
            d.extend_from_slice(&p.objet.to_le_bytes());
            d.push(p.nombre);
            d.extend_from_slice(&p.usure.to_le_bytes());
            d.extend_from_slice(&p.doc.to_le_bytes());
        }
        d
    }

    /// Nombre de cases d'un inventaire codé (aussi de l'ancien codage, 5 octets par case, sans documents).
    pub fn cases_codees(d: &[u8]) -> Option<usize> {
        if d.first() == Some(&VERSION_CASES) && (d.len() - 1) % 9 == 0 {
            Some((d.len() - 1) / 9)
        } else {
            (d.len() % 5 == 0).then_some(d.len() / 5)
        }
    }

    /// Relit un inventaire de `n` cases ; ce qui est inconnu ou abîmé est laissé vide.
    pub fn decoder(d: &[u8], n: usize) -> Option<Inventaire> {
        let (corps, pas) = if d.first() == Some(&VERSION_CASES) && d.len() == 1 + n * 9 {
            (&d[1..], 9)
        } else if d.len() == n * 5 {
            (d, 5)
        } else {
            return None;
        };
        let mut inv = Inventaire::new(n);
        for (i, c) in corps.chunks(pas).enumerate() {
            let o = u16::from_le_bytes([c[0], c[1]]);
            let nombre = c[2];
            let usure = u16::from_le_bytes([c[3], c[4]]);
            let doc = if pas == 9 { u32::from_le_bytes([c[5], c[6], c[7], c[8]]) } else { 0 };
            let doc = if objets::document(o) { doc } else { 0 };
            if o != 0 && objets::existe(o) && nombre > 0 && nombre <= objets::pile_max(o) && (doc == 0 || nombre == 1) {
                inv.cases[i] = Some(Pile { objet: o, nombre, usure: usure.min(objets::usure_max(o).saturating_sub(1)), doc });
            }
        }
        Some(inv)
    }

    /// Relit un inventaire codé, quel que soit son nombre de cases.
    pub fn relire(d: &[u8]) -> Option<Inventaire> {
        Inventaire::decoder(d, Inventaire::cases_codees(d)?)
    }
}

/// Premier octet du codage des inventaires (avec les numéros de documents). L'ancien codage commence par le
/// numéro d'un objet, dont l'octet bas n'est jamais celui-ci.
pub const VERSION_CASES: u8 = 0xD2;

// --- Recettes -----------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poste {
    Aucun,
    Etabli,
    Fourneau,
}

pub struct Recette {
    pub resultat: Objet,
    pub nombre: u8,
    pub ingredients: &'static [(Objet, u8)],
    pub poste: Poste,
}

const fn r(resultat: Objet, nombre: u8, ingredients: &'static [(Objet, u8)], poste: Poste) -> Recette {
    Recette { resultat, nombre, ingredients, poste }
}

const PL: Objet = PLANCHES as Objet;
const PV: Objet = PAVES as Objet;

/// Matière de chaque niveau d'outil.
const MATIERE: [Objet; 4] = [PL, PV, LINGOT_FER, ECLAT_CRISTAL];

macro_rules! outils {
    ($n:expr) => {
        [
            r(outil(PIOCHE, $n), 1, &[(MATIERE[$n], 3), (BATON, 2)], Poste::Etabli),
            r(outil(HACHE, $n), 1, &[(MATIERE[$n], 3), (BATON, 2)], Poste::Etabli),
            r(outil(PELLE, $n), 1, &[(MATIERE[$n], 1), (BATON, 2)], Poste::Etabli),
            r(outil(LAME, $n), 1, &[(MATIERE[$n], 2), (BATON, 1)], Poste::Etabli),
        ]
    };
}

const OUTILS_0: [Recette; 4] = outils!(0);
const OUTILS_1: [Recette; 4] = outils!(1);
const OUTILS_2: [Recette; 4] = outils!(2);
const OUTILS_3: [Recette; 4] = outils!(3);

const AUTRES: [Recette; 44] = [
    r(PL, 4, &[(TRONC as Objet, 1)], Poste::Aucun),
    r(BATON, 4, &[(PL, 2)], Poste::Aucun),
    r(ETABLI as Objet, 1, &[(PL, 4)], Poste::Aucun),
    r(TORCHE as Objet, 4, &[(BATON, 1), (ECLAT_SOMBRE, 1)], Poste::Aucun),
    r(COFFRE as Objet, 1, &[(PL, 8)], Poste::Etabli),
    r(PORTE, 1, &[(PL, 6)], Poste::Etabli),
    r(COUCHETTE as Objet, 1, &[(PL, 3), (FEUILLAGE as Objet, 3)], Poste::Etabli),
    r(FOURNEAU as Objet, 1, &[(PV, 8)], Poste::Etabli),
    r(BRIQUES as Objet, 4, &[(PIERRE as Objet, 4)], Poste::Etabli),
    r(LINGOT_FER, 1, &[(MINERAI_FER as Objet, 1), (ECLAT_SOMBRE, 1)], Poste::Fourneau),
    r(VIANDE_GRILLEE, 1, &[(VIANDE_CRUE, 1)], Poste::Fourneau),
    r(PIERRE as Objet, 1, &[(PV, 1)], Poste::Fourneau),
    r(SABLE as Objet, 1, &[(GRAVIER as Objet, 1)], Poste::Fourneau),
    // Le bureau (phase H).
    r(CARNET, 2, &[(FEUILLAGE as Objet, 3), (PL, 1)], Poste::Aucun),
    r(FICELLE, 3, &[(FEUILLAGE as Objet, 2)], Poste::Aucun),
    r(INDEX as Objet, 1, &[(PL, 4), (ECLAT_CRISTAL, 1)], Poste::Etabli),
    r(INCINERATEUR as Objet, 1, &[(PV, 6), (LINGOT_FER, 2)], Poste::Etabli),
    r(QUAI as Objet, 1, &[(LINGOT_FER, 4), (ECLAT_SOMBRE, 2)], Poste::Etabli),
    r(ECRAN as Objet, 1, &[(LINGOT_FER, 4), (ECLAT_CRISTAL, 1), (ECLAT_SOMBRE, 2)], Poste::Etabli),
    // Les machines (phase J) : un écran et ce qui fait leur métier.
    r(CONSOLE as Objet, 1, &[(ECRAN as Objet, 1), (ECLAT_SOMBRE, 2)], Poste::Etabli),
    r(PUPITRE as Objet, 1, &[(ECRAN as Objet, 1), (PL, 3), (CARNET, 1)], Poste::Etabli),
    r(CALCULATEUR as Objet, 1, &[(ECRAN as Objet, 1), (ECLAT_CRISTAL, 1), (PV, 2)], Poste::Etabli),
    r(CHEVALET as Objet, 1, &[(ECRAN as Objet, 1), (PL, 3), (BATON, 3)], Poste::Etabli),
    r(VISIONNEUSE as Objet, 1, &[(ECRAN as Objet, 1), (ECLAT_CRISTAL, 2)], Poste::Etabli),
    r(PHONOGRAPHE as Objet, 1, &[(ECRAN as Objet, 1), (LINGOT_FER, 2), (PL, 2)], Poste::Etabli),
    r(PROJECTEUR as Objet, 1, &[(ECRAN as Objet, 1), (ECLAT_CRISTAL, 2), (LINGOT_FER, 2)], Poste::Etabli),
    r(ANTENNE as Objet, 1, &[(ECRAN as Objet, 1), (LINGOT_FER, 3), (ECLAT_CRISTAL, 1)], Poste::Etabli),
    r(CAISSON as Objet, 1, &[(ECRAN as Objet, 1), (COFFRE as Objet, 1), (LINGOT_FER, 4), (ECLAT_CRISTAL, 2)], Poste::Etabli),
    // Les circuits (phase K) : le cuivre vient du minerai de fer fondu (lingots), la logique de l'éclat sombre.
    r(CABLE as Objet, 8, &[(LINGOT_FER, 1)], Poste::Etabli),
    r(LEVIER as Objet, 1, &[(BATON, 1), (PAVES as Objet, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(BOUTON as Objet, 1, &[(PAVES as Objet, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(DALLE as Objet, 1, &[(PL, 2), (CABLE as Objet, 1)], Poste::Etabli),
    r(CELLULE as Objet, 1, &[(ECLAT_CRISTAL, 1), (CABLE as Objet, 2)], Poste::Etabli),
    r(CADRAN as Objet, 1, &[(LINGOT_FER, 1), (ECLAT_CRISTAL, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(HORLOGE as Objet, 1, &[(LINGOT_FER, 2), (ECLAT_CRISTAL, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(LAMPE as Objet, 1, &[(ECLAT_CRISTAL, 1), (TORCHE as Objet, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(SCEAU as Objet, 1, &[(LINGOT_FER, 2), (ECLAT_SOMBRE, 2), (CABLE as Objet, 1)], Poste::Etabli),
    r(ET as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_SOMBRE, 1), (CABLE as Objet, 2)], Poste::Etabli),
    r(OU as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_SOMBRE, 1), (CABLE as Objet, 3)], Poste::Etabli),
    r(OUX as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_SOMBRE, 2), (CABLE as Objet, 2)], Poste::Etabli),
    r(NON as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_SOMBRE, 1), (CABLE as Objet, 1)], Poste::Etabli),
    r(BASCULE as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_CRISTAL, 1), (ECLAT_SOMBRE, 1), (CABLE as Objet, 2)], Poste::Etabli),
    r(RELAIS as Objet, 1, &[(PAVES as Objet, 1), (ECLAT_SOMBRE, 1), (CABLE as Objet, 2), (BATON, 1)], Poste::Etabli),
    r(VERIN as Objet, 1, &[(LINGOT_FER, 3), (PL, 2), (CABLE as Objet, 1)], Poste::Etabli),
];

/// Toutes les recettes, dans l'ordre où on les montre.
pub fn recettes() -> impl Iterator<Item = &'static Recette> {
    AUTRES.iter().chain(&OUTILS_0).chain(&OUTILS_1).chain(&OUTILS_2).chain(&OUTILS_3)
}

/// Les postes à portée : (établi, fourneau).
pub fn poste_present(p: Poste, postes: (bool, bool)) -> bool {
    match p {
        Poste::Aucun => true,
        Poste::Etabli => postes.0,
        Poste::Fourneau => postes.1,
    }
}

impl Recette {
    /// De quoi la faire (ingrédients et poste) ?
    pub fn possible(&self, sac: &Inventaire, postes: (bool, bool)) -> bool {
        poste_present(self.poste, postes) && self.ingredients.iter().all(|&(o, n)| sac.compter(o) >= u32::from(n))
    }

    /// La fait : prend les ingrédients, met le résultat dans le sac (rien ne change s'il n'y a pas la place).
    pub fn faire(&self, sac: &mut Inventaire, postes: (bool, bool)) -> bool {
        if !self.possible(sac, postes) {
            return false;
        }
        let avant = sac.clone();
        for &(o, n) in self.ingredients {
            sac.retirer(o, u32::from(n));
        }
        if sac.ajouter(self.resultat, self.nombre) > 0 {
            *sac = avant;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recette(o: Objet) -> &'static Recette {
        recettes().find(|r| r.resultat == o).unwrap()
    }

    #[test]
    fn machines() {
        // Chaque machine (phase J) : une recette à l'établi (un écran et ce qui fait son métier), un programme,
        // une face à elle, une dureté et la pioche pour la casser ; on la fabrique, on la pose, elle s'allume.
        for b in (CONSOLE..=PROJECTEUR).chain([ANTENNE, CAISSON]) {
            let r = recette(b as Objet);
            assert_eq!(r.poste, Poste::Etabli, "{}", NOMS[b as usize]);
            assert!(r.ingredients.iter().any(|&(o, _)| o == ECRAN as Objet));
            assert!(machine(b) && a_ecran(b) && programme(b).is_some_and(|p| p.ends_with(".ELF")));
            assert!(FACES[b as usize][1] >= T_CONSOLE && (FACES[b as usize][1] as usize) < TEXTURES);
            assert!(objets::durete(b).is_finite());
            assert_eq!(objets::outil_du_bloc(b).0, Some(PIOCHE));
            let mut sac = Inventaire::new(SAC);
            for &(o, n) in r.ingredients {
                sac.ajouter(o, n);
            }
            assert!(r.faire(&mut sac, (true, false)) && sac.compter(b as Objet) == 1);
        }
        // Les noms des programmes sont distincts ; l'écran nu n'en a pas (on le choisit).
        let noms: Vec<_> = (CONSOLE..=PROJECTEUR).chain([ANTENNE, CAISSON]).filter_map(programme).collect();
        assert!(noms.iter().enumerate().all(|(k, n)| !noms[..k].contains(n)));
        assert!(programme(ECRAN).is_none() && a_ecran(ECRAN) && !a_ecran(INDEX));
    }

    #[test]
    fn sac() {
        let mut s = Inventaire::new(SAC);
        assert_eq!(s.ajouter(TERRE as Objet, 100), 0);
        assert_eq!(s.compter(TERRE as Objet), 100);
        assert_eq!(s.cases[0].unwrap().nombre, 64);
        assert!(s.retirer(TERRE as Objet, 70));
        assert!(!s.retirer(TERRE as Objet, 31));
        assert_eq!(s.compter(TERRE as Objet), 30);
        // Les outils ne s'empilent pas et s'usent.
        s.ajouter(outil(PIOCHE, 0), 2);
        assert_eq!(s.cases.iter().flatten().filter(|p| p.objet == outil(PIOCHE, 0)).count(), 2);
        let i = s.cases.iter().position(|c| c.is_some_and(|p| p.objet == outil(PIOCHE, 0))).unwrap();
        for k in 0..60 {
            assert_eq!(s.user(i), k == 59);
        }
        assert_eq!(s.compter(outil(PIOCHE, 0)), 1);
        // Plein.
        let mut petit = Inventaire::new(2);
        assert_eq!(petit.ajouter(PIERRE as Objet, 200), 72);
        // Codage.
        s.cases[5] = Some(Pile { objet: outil(LAME, 2), nombre: 1, usure: 17, doc: 0 });
        s.cases[6] = Some(Pile::document(TOILE, 77));
        let d = s.coder();
        assert_eq!(Inventaire::decoder(&d, SAC), Some(s.clone()));
        assert_eq!(Inventaire::decoder(&d[1..], SAC), None);
        assert_eq!(Inventaire::relire(&d), Some(s.clone()));
        let mut abime = d.clone();
        abime[1] = 0xFF;
        abime[2] = 0xFF;
        let relu = Inventaire::decoder(&abime, SAC).unwrap();
        assert!(relu.cases[0].is_none());
        // L'ancien codage (5 octets par case, sans documents) se relit.
        let mut ancien = Vec::new();
        for c in &s.cases {
            let p = c.filter(|p| p.doc == 0).unwrap_or(Pile { objet: 0, nombre: 0, usure: 0, doc: 0 });
            ancien.extend_from_slice(&p.objet.to_le_bytes());
            ancien.push(p.nombre);
            ancien.extend_from_slice(&p.usure.to_le_bytes());
        }
        let mut sans_doc = s.clone();
        sans_doc.cases[6] = None;
        assert_eq!(Inventaire::relire(&ancien), Some(sans_doc));
        // Un document ne s'empile pas, et ne compte pas dans les ingrédients.
        s.ajouter(CARNET, 2);
        assert!(s.ajouter_pile(Pile::document(CARNET, 5)).is_none());
        assert_eq!(s.compter(CARNET), 2);
        assert_eq!(s.documents().collect::<Vec<_>>(), [5, 77]);
    }

    #[test]
    fn du_tronc_a_la_pioche_de_fer() {
        let mut s = Inventaire::new(SAC);
        s.ajouter(TRONC as Objet, 6);
        let rien = (false, false);
        assert!(recette(PL).faire(&mut s, rien));
        assert_eq!(s.compter(PL), 4);
        assert!(recette(ETABLI as Objet).faire(&mut s, rien));
        assert!(recette(PL).faire(&mut s, rien));
        assert!(recette(PL).faire(&mut s, rien));
        assert!(recette(BATON).faire(&mut s, rien));
        // Sans établi, pas de pioche.
        assert!(!recette(outil(PIOCHE, 0)).faire(&mut s, rien));
        assert!(recette(outil(PIOCHE, 0)).faire(&mut s, (true, false)));
        assert_eq!(s.compter(outil(PIOCHE, 0)), 1);
        assert_eq!(s.compter(PL), 3);
        assert_eq!(s.compter(BATON), 2);
        // Au fourneau : du minerai et un éclat sombre font un lingot.
        s.ajouter(MINERAI_FER as Objet, 3);
        s.ajouter(ECLAT_SOMBRE, 3);
        let tout = (true, true);
        for _ in 0..3 {
            assert!(recette(LINGOT_FER).faire(&mut s, tout));
        }
        assert!(!recette(LINGOT_FER).faire(&mut s, tout));
        assert!(recette(outil(PIOCHE, 2)).faire(&mut s, tout));
        // Chaque recette donne un objet connu à partir d'objets connus.
        for r in recettes() {
            assert!(objets::existe(r.resultat), "{}", objets::nom(r.resultat));
            assert!(r.ingredients.iter().all(|&(o, n)| objets::existe(o) && n > 0));
        }
    }
}
