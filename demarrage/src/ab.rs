//! Les deux emplacements du système (A et B) et le texte `\VOXELASM\ETAT.TXT` qui dit lequel démarrer.
//!
//! Le système est rangé deux fois : `\VOXELASM\A\` et `\VOXELASM\B\` (noyau, moteur du monde, programmes,
//! racines de confiance). L'un est **actif** ; une mise à jour s'écrit dans l'autre (la **relève**), puis demande
//! un **essai** : au démarrage suivant le chargeur démarre la relève, en comptant les essais. Le système essayé se
//! **confirme** une fois le monde en marche (la relève devient active). S'il ne démarre pas (noyau illisible,
//! monde qui ne se lance pas, panne, machine qui s'arrête avant la confirmation), les essais s'épuisent et le
//! chargeur revient à l'emplacement actif, qui n'a jamais été touché.
//!
//! ```text
//! actif A
//! essai B 2      (facultatif : la relève à essayer, essais restants)
//! echec B        (facultatif : la dernière relève essayée n'a pas démarré)
//! ```
//!
//! Sans `ETAT.TXT`, l'emplacement A est actif ; un système rangé à l'ancienne (`\VOXELASM\NOYAU.ELF`, sans
//! emplacement) démarre encore (emplacement « aucun »). Rien ici n'alloue : le chargeur s'en sert avant d'avoir
//! un tas.

/// Le chemin du texte d'état, depuis la racine du volume du système.
pub const CHEMIN_ETAT: &str = "/VOXELASM/ETAT.TXT";
/// Essais d'une relève avant de revenir à l'emplacement actif.
pub const ESSAIS: u8 = 2;
/// Taille maximale du texte d'état.
pub const ETAT_MAX: usize = 64;

/// L'autre emplacement.
pub const fn autre(e: u8) -> u8 {
    if e == b'B' { b'A' } else { b'B' }
}

pub const fn valide(e: u8) -> bool {
    e == b'A' || e == b'B'
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Etat {
    /// `b'A'` ou `b'B'`.
    pub actif: u8,
    /// La relève à essayer et ses essais restants.
    pub essai: Option<(u8, u8)>,
    /// La dernière relève essayée, qui n'a pas démarré.
    pub echec: Option<u8>,
}

impl Default for Etat {
    fn default() -> Self {
        Etat { actif: b'A', essai: None, echec: None }
    }
}

impl Etat {
    /// Lit le texte d'état ; ce qui ne se comprend pas est ignoré (un texte abîmé donne l'emplacement A).
    pub fn lire(texte: &[u8]) -> Etat {
        let mut e = Etat::default();
        let texte = core::str::from_utf8(texte).unwrap_or("");
        for ligne in texte.lines() {
            let mut mots = ligne.split_ascii_whitespace();
            let lettre = |m: Option<&str>| m.and_then(|m| (m.len() == 1).then(|| m.as_bytes()[0])).filter(|&c| valide(c));
            match mots.next() {
                Some("actif") => {
                    if let Some(c) = lettre(mots.next()) {
                        e.actif = c;
                    }
                }
                Some("essai") => {
                    if let (Some(c), Some(n)) = (lettre(mots.next()), mots.next().and_then(|n| n.parse::<u8>().ok())) {
                        e.essai = Some((c, n.min(9)));
                    }
                }
                Some("echec") => e.echec = lettre(mots.next()),
                _ => {}
            }
        }
        if e.essai.is_some_and(|(c, _)| c == e.actif) {
            e.essai = None;
        }
        e
    }

    /// Écrit le texte d'état dans `sortie` ; rend sa longueur.
    pub fn ecrire(&self, sortie: &mut [u8; ETAT_MAX]) -> usize {
        let mut n = 0;
        let mut pousser = |s: &[u8]| {
            for &o in s {
                if n < ETAT_MAX {
                    sortie[n] = o;
                    n += 1;
                }
            }
        };
        pousser(b"actif ");
        pousser(&[self.actif, b'\n']);
        if let Some((c, k)) = self.essai {
            pousser(b"essai ");
            pousser(&[c, b' ', b'0' + k.min(9), b'\n']);
        }
        if let Some(c) = self.echec {
            pousser(b"echec ");
            pousser(&[c, b'\n']);
        }
        n
    }

    /// Une relève à essayer : l'autre emplacement, avec tous ses essais.
    pub fn essayer(&self) -> Etat {
        Etat { actif: self.actif, essai: Some((autre(self.actif), ESSAIS)), echec: None }
    }

    /// La relève a démarré : elle devient active.
    pub fn confirmer(&self, emplacement: u8) -> Etat {
        Etat { actif: emplacement, essai: None, echec: None }
    }

    /// La relève n'a pas démarré : retour à l'emplacement actif.
    pub fn echouer(&self, emplacement: u8) -> Etat {
        Etat { actif: self.actif, essai: None, echec: Some(emplacement) }
    }
}

/// Ce que le chargeur fait au démarrage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choix {
    /// L'emplacement à démarrer.
    pub emplacement: u8,
    /// Démarrage d'essai (une relève pas encore confirmée).
    pub essai: bool,
    /// La relève n'a pas démarré (essais épuisés, ou échec noté par le noyau) : retour à l'emplacement actif
    /// (`Some(relève)`). Dit une seule fois : l'échec est effacé de l'état.
    pub repli: Option<u8>,
    /// Le nouvel état à écrire avant de démarrer (`None` : rien ne change).
    pub nouvel: Option<Etat>,
}

/// Choisit l'emplacement à démarrer d'après l'état. Un essai consomme un essai **avant** de démarrer : une
/// relève qui plante ou se bloque finit par être abandonnée, même sans rien pouvoir écrire. Un échec noté (par
/// le noyau, qui a vu la relève tomber) est dit au système démarré, puis effacé.
pub fn choisir(e: &Etat) -> Choix {
    let actif = Etat { actif: e.actif, essai: None, echec: None };
    match e.essai {
        Some((c, 0)) => Choix { emplacement: e.actif, essai: false, repli: Some(c), nouvel: Some(actif) },
        Some((c, n)) => Choix {
            emplacement: c,
            essai: true,
            repli: None,
            nouvel: Some(Etat { actif: e.actif, essai: Some((c, n - 1)), echec: None }),
        },
        None => match e.echec {
            Some(c) => Choix { emplacement: e.actif, essai: false, repli: Some(c), nouvel: Some(actif) },
            None => Choix { emplacement: e.actif, essai: false, repli: None, nouvel: None },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texte(e: &Etat) -> ([u8; ETAT_MAX], usize) {
        let mut t = [0u8; ETAT_MAX];
        let n = e.ecrire(&mut t);
        (t, n)
    }

    #[test]
    fn lire_et_ecrire() {
        assert_eq!(Etat::lire(b""), Etat::default());
        assert_eq!(Etat::lire(b"n'importe quoi\n\xff\xfe"), Etat::default());
        let e = Etat::lire(b"actif B\r\nessai A 2\n");
        assert_eq!(e, Etat { actif: b'B', essai: Some((b'A', 2)), echec: None });
        let (t, n) = texte(&e);
        assert_eq!(&t[..n], b"actif B\nessai A 2\n");
        assert_eq!(Etat::lire(&t[..n]), e);
        // Un essai de l'emplacement actif n'a pas de sens.
        assert_eq!(Etat::lire(b"actif A\nessai A 2\n").essai, None);
        assert_eq!(Etat::lire(b"actif C\n").actif, b'A');
        let e = Etat::lire(b"actif A\nechec B\n");
        assert_eq!(e.echec, Some(b'B'));
        let (t, n) = texte(&e);
        assert_eq!(Etat::lire(&t[..n]), e);
    }

    #[test]
    fn un_essai_reussi() {
        let e = Etat::default().essayer();
        assert_eq!(e.essai, Some((b'B', ESSAIS)));
        let c = choisir(&e);
        assert_eq!((c.emplacement, c.essai, c.repli), (b'B', true, None));
        let apres = c.nouvel.unwrap();
        assert_eq!(apres.essai, Some((b'B', ESSAIS - 1)));
        // Le système essayé se confirme : B devient actif, et la mise à jour suivante ira dans A.
        let e = apres.confirmer(b'B');
        assert_eq!(choisir(&e), Choix { emplacement: b'B', essai: false, repli: None, nouvel: None });
        assert_eq!(e.essayer().essai, Some((b'A', ESSAIS)));
    }

    #[test]
    fn un_essai_rate() {
        // La relève plante sans rien écrire : chaque démarrage consomme un essai, puis retour à A.
        let mut e = Etat::default().essayer();
        let mut demarrages = 0;
        loop {
            let c = choisir(&e);
            if let Some(n) = c.nouvel {
                e = n;
            }
            if !c.essai {
                assert_eq!((c.emplacement, c.repli), (b'A', Some(b'B')));
                break;
            }
            demarrages += 1;
            assert!(demarrages <= ESSAIS);
        }
        assert_eq!(demarrages, ESSAIS);
        assert_eq!(e, Etat { actif: b'A', essai: None, echec: None });
        // Ensuite : A, sans plus rien changer ni rien dire.
        assert_eq!(choisir(&e), Choix { emplacement: b'A', essai: false, repli: None, nouvel: None });
    }

    #[test]
    fn un_echec_vu_par_le_noyau() {
        // La relève démarre, son monde ne se lance pas : le noyau note l'échec et redémarre.
        let e = Etat::default().essayer();
        let c = choisir(&e);
        assert!(c.essai);
        let e = c.nouvel.unwrap().echouer(b'B');
        // Le chargeur revient à A et le dit une fois.
        let c = choisir(&e);
        assert_eq!((c.emplacement, c.essai, c.repli), (b'A', false, Some(b'B')));
        let e = c.nouvel.unwrap();
        assert_eq!(choisir(&e), Choix { emplacement: b'A', essai: false, repli: None, nouvel: None });
    }
}
