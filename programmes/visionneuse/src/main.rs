//! La visionneuse : montre les toiles (PNG, JPEG, PPM) du coffre posé contre elle ; GAUCHE et DROITE passent
//! d'une toile à l'autre, ESPACE fait défiler toutes les cinq secondes.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::{String, Vec, format, println, temps};

voxel::principal!(principal);

const L: usize = 400;
const H: usize = 260;
const FOND: u32 = 0x141618;

struct Visionneuse {
    e: Ecran,
    toiles: Vec<Fiche>,
    k: usize,
    /// L'image montrée, déjà à la taille de l'écran.
    image: Option<medias::Image>,
    taille: (usize, usize),
    message: String,
    defile: bool,
    prochaine: u64,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut v = Visionneuse { e, toiles: Vec::new(), k: 0, image: None, taille: (0, 0), message: String::new(), defile: false, prochaine: 0 };
    v.relister();
    println!("visionneuse prete, {} toile(s)", v.toiles.len());
    v.charger();
    v.dessiner();
    loop {
        if let Some(x) = ecran::entree(500) {
            v.entree(x);
            while let Some(x) = ecran::entree(0) {
                v.entree(x);
            }
            v.dessiner();
        }
        if v.defile && temps::ns() > v.prochaine {
            v.aller(1);
            v.dessiner();
        }
    }
}

impl Visionneuse {
    fn relister(&mut self) {
        match documents::liste() {
            Ok(v) => self.toiles = v.into_iter().filter(|f| f.genre == documents::TOILE).collect(),
            Err(x) => self.message = format!("Coffre : {}", x),
        }
    }

    fn charger(&mut self) {
        self.image = None;
        let Some(f) = self.toiles.get(self.k).cloned() else {
            if self.message.is_empty() {
                self.message = String::from("Posez des toiles dans le coffre voisin");
            }
            return;
        };
        let d = match documents::lire_tout(f.id, f.taille) {
            Ok(d) => d,
            Err(x) => {
                self.message = format!("{} : {}", f.nom, x);
                return;
            }
        };
        match medias::image(&d) {
            Ok(im) => {
                println!("visionneuse : {} ({}x{})", f.nom, im.largeur, im.hauteur);
                self.taille = (im.largeur, im.hauteur);
                // Réduite une fois pour toutes ; agrandie au dessin si elle est petite.
                self.image = Some(if im.largeur > L || im.hauteur > H - 26 { im.reduite(L, H - 26) } else { im });
                self.message.clear();
            }
            Err(x) => self.message = format!("{} : {:?}", f.nom, x),
        }
        self.prochaine = temps::ns() + 5_000_000_000;
    }

    fn aller(&mut self, d: i32) {
        self.relister();
        if self.toiles.is_empty() {
            self.image = None;
            return;
        }
        let n = self.toiles.len() as i32;
        self.k = ((self.k as i32 + d).rem_euclid(n)) as usize;
        self.charger();
    }

    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                touches::DROITE | touches::BAS => self.aller(1),
                touches::GAUCHE | touches::HAUT => self.aller(-1),
                touches::ESPACE => {
                    self.defile = !self.defile;
                    self.prochaine = temps::ns() + 5_000_000_000;
                }
                touches::DEBUT => {
                    self.k = 0;
                    self.aller(0);
                }
                _ => {}
            },
            ENTREE_SOURIS if x.boutons & 1 != 0 => self.aller(if x.x < L as i32 / 2 { -1 } else { 1 }),
            ENTREE_SOURIS if x.molette != 0 => self.aller(x.molette.signum()),
            _ => {}
        }
    }

    fn dessiner(&mut self) {
        let titre = match self.toiles.get(self.k) {
            Some(f) => format!("VISIONNEUSE  {}  {}/{}  {}x{}", f.nom, self.k + 1, self.toiles.len(), self.taille.0, self.taille.1),
            None => String::from("VISIONNEUSE"),
        };
        let aide = if self.defile { "Defilement : ESPACE pour arreter" } else { "GAUCHE DROITE : toiles  ESPACE : defiler" };
        let e = &mut self.e;
        e.cadre(&titre, aide, FOND, 0x2E4A60);
        match &self.image {
            Some(im) => {
                e.image(0, 13, L as i32, H as i32 - 24, &im.pixels, im.largeur, im.hauteur);
            }
            None => {
                let w = self.message.chars().count() as i32 * 6;
                e.texte((L as i32 - w) / 2, H as i32 / 2 - 4, &self.message, 1, 0xC8D0D8);
            }
        }
        e.montrer();
    }
}
