//! Le phonographe : fait entendre les cristaux sonores (WAV, FLAC) du coffre posé contre lui, l'un après
//! l'autre. ESPACE : pause, GAUCHE et DROITE : morceau, HAUT et BAS : volume.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::lecteur::Sortie;
use voxel::{String, Vec, format, println, son, temps};

voxel::principal!(principal);

const L: usize = 320;
const H: usize = 200;
const BOIS: u32 = 0x5E3E22;

/// Ce que le joueur demande.
enum Ordre {
    Rien,
    Morceau(i32),
}

struct Phonographe {
    e: Ecran,
    cristaux: Vec<Fiche>,
    k: usize,
    pause: bool,
    sortie: Sortie,
    /// Durée du morceau en trames à 48 kHz, si elle est connue.
    duree: Option<u64>,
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
    let mut p = Phonographe { e, cristaux: Vec::new(), k: 0, pause: false, sortie: Sortie::new(), duree: None, message: String::new(), ordre: Ordre::Rien };
    p.relister();
    println!("phonographe pret, {} cristal(aux)", p.cristaux.len());
    loop {
        if p.cristaux.is_empty() {
            p.message = String::from("Posez des cristaux sonores dans le coffre");
            p.dessiner();
            ecran::entree(1000);
            p.relister();
            continue;
        }
        p.k %= p.cristaux.len();
        p.jouer();
        match core::mem::replace(&mut p.ordre, Ordre::Rien) {
            Ordre::Morceau(d) => {
                p.relister();
                if !p.cristaux.is_empty() {
                    p.k = (p.k as i32 + d).rem_euclid(p.cristaux.len() as i32) as usize;
                }
            }
            Ordre::Rien => {
                // Au bout du dernier morceau, le phonographe s'arrête jusqu'à un ordre.
                p.relister();
                if p.k + 1 >= p.cristaux.len() {
                    p.pause = false;
                    p.message = String::from("Fin. GAUCHE DROITE : morceau");
                    p.attendre_ordre();
                    if let Ordre::Morceau(d) = core::mem::replace(&mut p.ordre, Ordre::Rien)
                        && !p.cristaux.is_empty()
                    {
                        p.k = (p.k as i32 + d).rem_euclid(p.cristaux.len() as i32) as usize;
                    }
                } else {
                    p.k += 1;
                }
            }
        }
    }
}

impl Phonographe {
    fn relister(&mut self) {
        if let Ok(v) = documents::liste() {
            self.cristaux = v.into_iter().filter(|f| f.genre == documents::CRISTAL).collect();
        }
    }

    /// Joue le morceau `k` jusqu'au bout, ou jusqu'à un ordre.
    fn jouer(&mut self) {
        let f = self.cristaux[self.k].clone();
        let d = match documents::lire_tout(f.id, f.taille) {
            Ok(d) => d,
            Err(x) => {
                self.message = format!("{} : {}", f.nom, x);
                self.attendre_ordre();
                return;
            }
        };
        let mut l = match medias::son(&d) {
            Ok(l) => l,
            Err(x) => {
                self.message = format!("{} : {:?}", f.nom, x);
                self.attendre_ordre();
                return;
            }
        };
        let frequence = l.frequence();
        self.duree = l.trames().map(|n| n * u64::from(son::FREQUENCE) / u64::from(frequence.max(1)));
        println!("phonographe : {} ({} Hz)", f.nom, frequence);
        self.message.clear();
        let volume = self.sortie.volume;
        self.sortie = Sortie::new();
        self.sortie.volume = volume;
        let mut r = medias::Reechantillonneur::new(frequence, son::FREQUENCE);
        let (mut brut, mut a48) = (Vec::new(), Vec::new());
        let mut fini = false;
        let mut image = 0u64;
        loop {
            if !self.pause {
                while !fini && self.sortie.a_faim() {
                    brut.clear();
                    a48.clear();
                    fini = !l.suite(&mut brut).unwrap_or(false);
                    r.pousser(&brut, &mut a48);
                    self.sortie.ajouter(&a48);
                }
                self.sortie.pousser();
                if fini && self.sortie.vide() {
                    println!("phonographe : fin de {} ({} trames)", f.nom, self.sortie.donnees);
                    return;
                }
            }
            if let Some(x) = ecran::entree(10) {
                self.entree(x);
                while let Some(x) = ecran::entree(0) {
                    self.entree(x);
                }
                if !matches!(self.ordre, Ordre::Rien) {
                    return;
                }
            }
            let t = temps::ns() / 50_000_000;
            if t != image {
                image = t;
                self.dessiner();
            }
        }
    }

    fn attendre_ordre(&mut self) {
        self.dessiner();
        while matches!(self.ordre, Ordre::Rien) {
            if let Some(x) = ecran::entree(u64::MAX) {
                self.entree(x);
                self.dessiner();
            }
        }
    }

    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                touches::ESPACE | touches::ENTREE => self.pause = !self.pause,
                touches::DROITE => self.ordre = Ordre::Morceau(1),
                touches::GAUCHE => self.ordre = Ordre::Morceau(-1),
                touches::HAUT => self.sortie.volume = (self.sortie.volume + 32).min(512),
                touches::BAS => self.sortie.volume = (self.sortie.volume - 32).max(0),
                _ => {}
            },
            ENTREE_SOURIS if x.boutons & 1 != 0 => self.pause = !self.pause,
            _ => {}
        }
    }

    fn dessiner(&mut self) {
        let nom = self.cristaux.get(self.k).map_or(String::new(), |f| f.nom.clone());
        let titre = format!("PHONOGRAPHE  {}/{}", (self.k + 1).min(self.cristaux.len()), self.cristaux.len());
        let e = &mut self.e;
        e.cadre(&titre, "ESPACE pause  GAUCHE DROITE morceau  HAUT BAS volume", 0x2A1E14, BOIS);
        // Le disque qui tourne.
        let (cx, cy, r) = (80i32, 100i32, 60i32);
        for y in -r..=r {
            for x in -r..=r {
                let d = x * x + y * y;
                if d <= r * r {
                    let sillon = if d.isqrt() % 4 == 0 { 0x2A2A2A } else { 0x161616 };
                    let c = if d < 18 * 18 { 0xC0392B } else { sillon };
                    e.point(cx + x, cy + y, c);
                }
            }
        }
        let tour = if self.pause { 0 } else { (temps::ns() / 1_000_000) as u32 };
        let phase = tour.wrapping_mul(0x00C0_0000);
        let (s, c) = (i32::from(son::sinus(phase)), i32::from(son::sinus(phase.wrapping_add(1 << 30))));
        e.rectangle(cx + c * 12 / 32767 - 2, cy + s * 12 / 32767 - 2, 4, 4, 0xF2D25A);
        e.rectangle(cx - 2, cy - 2, 4, 4, 0x101010);
        // Le bras.
        e.trait_((cx + 70, cy - 60), (cx + 30, cy - 10), 3, 0xC8B080);
        // Morceau, temps, volume.
        let x0 = 160;
        e.texte(x0, 30, &nom.chars().take(26).collect::<String>(), 1, 0xF4E4C4);
        let secondes = self.sortie.donnees / u64::from(son::FREQUENCE);
        let temps_ = match self.duree {
            Some(d) => format!("{}:{:02} / {}:{:02}", secondes / 60, secondes % 60, d / 48000 / 60, d / 48000 % 60),
            None => format!("{}:{:02}", secondes / 60, secondes % 60),
        };
        e.texte(x0, 44, &temps_, 1, 0xC8B090);
        if let Some(d) = self.duree.filter(|&d| d > 0) {
            e.rectangle(x0, 58, 150, 4, 0x4A3A28);
            e.rectangle(x0, 58, (150 * self.sortie.donnees.min(d) / d) as i32, 4, 0xF2D25A);
        }
        e.texte(x0, 70, if self.pause { "EN PAUSE" } else { "" }, 1, 0xF08A7A);
        e.texte(x0, 84, &format!("VOLUME {}%", self.sortie.volume * 100 / 256), 1, 0xC8B090);
        // La liste.
        for (i, f) in self.cristaux.iter().enumerate().skip(self.k.saturating_sub(3)).take(7) {
            let c = if i == self.k { 0xF2D25A } else { 0x9A8A70 };
            e.texte(x0, 104 + (i as i32 - self.k.saturating_sub(3) as i32) * 10, &f.nom.chars().take(26).collect::<String>(), 1, c);
        }
        if !self.message.is_empty() {
            e.texte(x0, 176, &self.message.chars().take(26).collect::<String>(), 1, 0xF08A7A);
        }
        e.montrer();
    }
}
