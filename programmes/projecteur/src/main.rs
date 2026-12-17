//! Le projecteur : passe les bobines (vidéo AVI en JPEG animé ou RVB, avec son son) du coffre posé contre lui.
//! ESPACE : pause, GAUCHE et DROITE : bobine, ENTRÉE : reprendre du début.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::lecteur::Sortie;
use voxel::{String, Vec, format, println, son, temps};

use medias::Lecteur;

voxel::principal!(principal);

const L: usize = 400;
const H: usize = 260;

#[derive(PartialEq)]
enum Ordre {
    Rien,
    Bobine(i32),
    Reprendre,
}

struct Projecteur {
    e: Ecran,
    bobines: Vec<Fiche>,
    k: usize,
    pause: bool,
    message: String,
    ordre: Ordre,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut p = Projecteur { e, bobines: Vec::new(), k: 0, pause: false, message: String::new(), ordre: Ordre::Rien };
    p.relister();
    println!("projecteur pret, {} bobine(s)", p.bobines.len());
    loop {
        if p.bobines.is_empty() {
            p.message = String::from("Posez des bobines dans le coffre voisin");
            p.ecran_vide();
            ecran::entree(1000);
            p.relister();
            continue;
        }
        p.k %= p.bobines.len();
        let fin = p.passer();
        p.relister();
        match core::mem::replace(&mut p.ordre, Ordre::Rien) {
            Ordre::Bobine(d) if !p.bobines.is_empty() => p.k = (p.k as i32 + d).rem_euclid(p.bobines.len() as i32) as usize,
            Ordre::Reprendre => {}
            // À la fin d'une bobine, l'image reste jusqu'à un ordre.
            _ if fin => {
                while p.ordre == Ordre::Rien {
                    if let Some(x) = ecran::entree(u64::MAX) {
                        p.entree(x);
                    }
                }
                if let Ordre::Bobine(d) = core::mem::replace(&mut p.ordre, Ordre::Rien)
                    && !p.bobines.is_empty()
                {
                    p.k = (p.k as i32 + d).rem_euclid(p.bobines.len() as i32) as usize;
                }
            }
            _ => {}
        }
    }
}

impl Projecteur {
    fn relister(&mut self) {
        if let Ok(v) = documents::liste() {
            self.bobines = v.into_iter().filter(|f| f.genre == documents::BOBINE).collect();
        }
    }

    fn ecran_vide(&mut self) {
        let e = &mut self.e;
        e.cadre("PROJECTEUR", "GAUCHE DROITE : bobines", 0x0A0A0C, 0x2C2C34);
        let w = self.message.chars().count() as i32 * 6;
        e.texte((L as i32 - w) / 2, H as i32 / 2 - 4, &self.message, 1, 0xD8D8E0);
        e.montrer();
    }

    /// Passe la bobine `k` ; vrai si elle est allée au bout.
    fn passer(&mut self) -> bool {
        let f = self.bobines[self.k].clone();
        let d = match documents::lire_tout(f.id, f.taille) {
            Ok(d) => d,
            Err(x) => {
                self.message = format!("{} : {}", f.nom, x);
                self.ecran_vide();
                return true;
            }
        };
        let a = match medias::avi::Avi::ouvrir(&d) {
            Ok(a) => a,
            Err(x) => {
                self.message = format!("{} : {:?}", f.nom, x);
                self.ecran_vide();
                return true;
            }
        };
        let n = a.images();
        let duree = a.duree_image.max(1000);
        println!("projecteur : {} ({}x{}, {} images, {} ms chacune)", f.nom, a.largeur, a.hauteur, n, duree / 1000);
        let mut son_ = a.son();
        let mut r = son_.as_ref().map(|s| medias::Reechantillonneur::new(s.frequence(), son::FREQUENCE));
        let mut sortie = Sortie::new();
        let (mut brut, mut a48) = (Vec::new(), Vec::new());
        let mut montree = usize::MAX;
        let mut image: Option<medias::Image> = None;
        // L'horloge de la bobine : temps écoulé hors pauses, en microsecondes.
        let mut ecoule = 0u64;
        let mut avant = temps::ns();
        let mut mauvaises = 0;
        loop {
            let maintenant = temps::ns();
            if !self.pause {
                ecoule += (maintenant - avant) / 1000;
            }
            avant = maintenant;
            let k = (ecoule / duree) as usize;
            if k >= n {
                println!("projecteur : fin de {} ({} images, {} mauvaises)", f.nom, n, mauvaises);
                return true;
            }
            if k != montree {
                match a.image(k) {
                    Ok(im) => image = Some(im),
                    Err(_) => mauvaises += 1,
                }
                montree = k;
                self.dessiner(&f, image.as_ref(), k, n);
            }
            if !self.pause
                && let (Some(s), Some(r)) = (son_.as_mut(), r.as_mut())
            {
                while sortie.a_faim() {
                    brut.clear();
                    a48.clear();
                    let encore = s.suite(&mut brut).unwrap_or(false);
                    r.pousser(&brut, &mut a48);
                    sortie.ajouter(&a48);
                    if !encore {
                        son_ = None;
                        break;
                    }
                }
            }
            if !self.pause {
                sortie.pousser();
            }
            if let Some(x) = ecran::entree(5) {
                self.entree(x);
                while let Some(x) = ecran::entree(0) {
                    self.entree(x);
                }
                if self.ordre != Ordre::Rien {
                    return false;
                }
                self.dessiner(&f, image.as_ref(), k, n);
            }
        }
    }

    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                touches::ESPACE => self.pause = !self.pause,
                touches::DROITE => self.ordre = Ordre::Bobine(1),
                touches::GAUCHE => self.ordre = Ordre::Bobine(-1),
                touches::ENTREE | touches::DEBUT => self.ordre = Ordre::Reprendre,
                _ => {}
            },
            ENTREE_SOURIS if x.boutons & 1 != 0 => self.pause = !self.pause,
            _ => {}
        }
    }

    fn dessiner(&mut self, f: &Fiche, im: Option<&medias::Image>, k: usize, n: usize) {
        let titre = format!("PROJECTEUR  {}  {}/{}", f.nom, self.k + 1, self.bobines.len());
        let aide = if self.pause { "EN PAUSE : ESPACE pour reprendre" } else { "ESPACE pause  GAUCHE DROITE bobine  ENTREE debut" };
        let e = &mut self.e;
        e.cadre(&titre, aide, 0x0A0A0C, 0x2C2C34);
        if let Some(im) = im {
            e.image(0, 13, L as i32, H as i32 - 28, &im.pixels, im.largeur, im.hauteur);
        }
        e.rectangle(0, H as i32 - 15, L as i32, 3, 0x2A2A30);
        e.rectangle(0, H as i32 - 15, (L * (k + 1) / n.max(1)) as i32, 3, 0xFFF0B0);
        e.montrer();
    }
}
