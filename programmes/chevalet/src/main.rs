//! Le chevalet : on peint à la souris sur une toile (pinceau, trois tailles, gomme, pot de peinture pour remplir),
//! on l'enregistre en PNG dans le coffre posé contre lui (F2), on reprend une toile du coffre (TAB).

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::documents::{self, Fiche};
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::{String, Vec, format, println, temps, vec};

voxel::principal!(principal);

const L: usize = 320;
const H: usize = 200;
/// La toile, et où elle est sur l'image.
const TL: usize = 256;
const TH: usize = 160;
const TX: i32 = 6;
const TY: i32 = 18;
const BLANC: u32 = 0xFAF8F2;
const COULEURS: [u32; 12] =
    [0x1E1E1E, 0xFAF8F2, 0x8A8A8A, 0xC0392B, 0xE67E22, 0xF1C40F, 0x27AE60, 0x16A085, 0x2980B9, 0x8E44AD, 0x7D5532, 0xF5B7B1];
const TAILLES: [i32; 3] = [2, 5, 10];
/// Colonne des outils, à droite de la toile.
const OX: i32 = TX + TL as i32 + 8;

#[derive(Clone, Copy, PartialEq)]
enum Outil {
    Pinceau,
    Gomme,
    Pot,
}

struct Chevalet {
    e: Ecran,
    toile: Vec<u32>,
    couleur: usize,
    taille: usize,
    outil: Outil,
    dernier: Option<(i32, i32)>,
    /// La toile ouverte depuis le coffre (son nom), ou `None`.
    nom: Option<String>,
    modifie: bool,
    message: String,
    traits: u32,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut c = Chevalet {
        e,
        toile: vec![BLANC; TL * TH],
        couleur: 3,
        taille: 1,
        outil: Outil::Pinceau,
        dernier: None,
        nom: None,
        modifie: false,
        message: String::new(),
        traits: 0,
    };
    println!("chevalet pret");
    c.dessiner();
    loop {
        if let Some(x) = ecran::entree(u64::MAX) {
            c.entree(x);
            while let Some(x) = ecran::entree(0) {
                c.entree(x);
            }
            c.dessiner();
        }
    }
}

impl Chevalet {
    fn toiles() -> Vec<Fiche> {
        documents::liste().map(|v| v.into_iter().filter(|f| f.genre == documents::TOILE).collect()).unwrap_or_default()
    }

    fn enregistrer(&mut self) {
        let png = voxel::png::coder(&self.toile, TL, TH);
        let nom = self.nom.clone().filter(|n| n.to_lowercase().ends_with(".png")).unwrap_or_else(|| {
            let n = Self::toiles().len() + 1;
            format!("peinture-{}.png", n)
        });
        // Une toile n'est jamais écrasée : chaque enregistrement en range une nouvelle.
        let nom = if self.nom.as_deref() == Some(nom.as_str()) { format!("{}-{}.png", nom.trim_end_matches(".png"), temps::date() % 100_000) } else { nom };
        match documents::ecrire(0, &nom, &png) {
            Ok(id) => {
                println!("chevalet : {} enregistree ({} octets, document {})", nom, png.len(), id);
                self.message = format!("{} rangee dans le coffre", nom);
                self.nom = Some(nom);
                self.modifie = false;
            }
            Err(x) => self.message = format!("Pas enregistree : {}", x),
        }
    }

    fn reprendre(&mut self) {
        let v = Self::toiles();
        if v.is_empty() {
            self.message = String::from("Pas de toile dans le coffre");
            return;
        }
        let k = self.nom.as_ref().and_then(|n| v.iter().position(|f| &f.nom == n)).map_or(0, |k| (k + 1) % v.len());
        let f = &v[k];
        let im = documents::lire_tout(f.id, f.taille).map_err(|x| format!("{}", x)).and_then(|d| medias::image(&d).map_err(|x| format!("{:?}", x)));
        match im {
            Ok(im) => {
                let r = im.reduite(TL, TH);
                self.toile.fill(BLANC);
                let (x0, y0) = ((TL - r.largeur) / 2, (TH - r.hauteur) / 2);
                for y in 0..r.hauteur {
                    for x in 0..r.largeur {
                        self.toile[(y0 + y) * TL + x0 + x] = r.pixels[y * r.largeur + x] & 0xFF_FFFF;
                    }
                }
                println!("chevalet : repris {} ({}x{})", f.nom, im.largeur, im.hauteur);
                self.message = format!("{} reprise", f.nom);
                self.nom = Some(f.nom.clone());
                self.modifie = false;
            }
            Err(x) => self.message = format!("{} : {}", f.nom, x),
        }
    }

    fn peindre(&mut self, (x0, y0): (i32, i32), (x1, y1): (i32, i32)) {
        let c = if self.outil == Outil::Gomme { BLANC } else { COULEURS[self.couleur] };
        let r = TAILLES[self.taille];
        let n = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for k in 0..=n {
            let (cx, cy) = (x0 + (x1 - x0) * k / n, y0 + (y1 - y0) * k / n);
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx * dx + dy * dy <= r * r {
                        let (x, y) = (cx + dx, cy + dy);
                        if (0..TL as i32).contains(&x) && (0..TH as i32).contains(&y) {
                            self.toile[y as usize * TL + x as usize] = c;
                        }
                    }
                }
            }
        }
        self.modifie = true;
    }

    /// Remplit la zone de même couleur autour de (x, y).
    fn remplir(&mut self, x: i32, y: i32) {
        let avant = self.toile[y as usize * TL + x as usize];
        let c = COULEURS[self.couleur];
        if avant == c {
            return;
        }
        let mut pile = vec![(x, y)];
        while let Some((x, y)) = pile.pop() {
            if !(0..TL as i32).contains(&x) || !(0..TH as i32).contains(&y) {
                continue;
            }
            let i = y as usize * TL + x as usize;
            if self.toile[i] != avant {
                continue;
            }
            self.toile[i] = c;
            pile.extend_from_slice(&[(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]);
        }
        self.modifie = true;
    }

    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_SOURIS => {
                if x.boutons & 1 == 0 {
                    self.dernier = None;
                    return;
                }
                let (px, py) = (x.x - TX, x.y - TY);
                if (0..TL as i32).contains(&px) && (0..TH as i32).contains(&py) {
                    if self.outil == Outil::Pot {
                        if self.dernier.is_none() {
                            self.remplir(px, py);
                        }
                    } else {
                        let debut = self.dernier.unwrap_or((px, py));
                        if self.dernier.is_none() {
                            self.traits += 1;
                            if self.traits == 1 {
                                println!("chevalet : premier trait");
                            }
                        }
                        self.peindre(debut, (px, py));
                    }
                    self.dernier = Some((px, py));
                    return;
                }
                if self.dernier.is_some() {
                    return;
                }
                // Couleurs : deux colonnes de six.
                let (cx, cy) = ((x.x - OX) / 26, (x.y - TY) / 14);
                if x.x >= OX && x.y >= TY && (0..2).contains(&cx) && (0..6).contains(&cy) {
                    self.couleur = (cy * 2 + cx) as usize;
                    if self.outil == Outil::Gomme {
                        self.outil = Outil::Pinceau;
                    }
                }
                // Tailles, puis outils.
                let y = x.y - (TY + 88);
                if x.x >= OX && (0..18).contains(&y) {
                    self.taille = (((x.x - OX) / 17) as usize).min(2);
                }
                let y = x.y - (TY + 110);
                if x.x >= OX && (0..18).contains(&y) {
                    self.outil = [Outil::Pinceau, Outil::Gomme, Outil::Pot][(((x.x - OX) / 17) as usize).min(2)];
                }
            }
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                touches::F1 => {
                    self.toile.fill(BLANC);
                    self.nom = None;
                    self.modifie = false;
                    self.message = String::from("Toile neuve");
                }
                touches::F2 => self.enregistrer(),
                touches::TAB => self.reprendre(),
                _ => match char::from_u32(x.caractere) {
                    Some('p' | 'P') => self.outil = Outil::Pinceau,
                    Some('g' | 'G') => self.outil = Outil::Gomme,
                    Some('r' | 'R') => self.outil = Outil::Pot,
                    Some(c @ '1'..='3') => self.taille = c as usize - '1' as usize,
                    _ => {}
                },
            },
            _ => {}
        }
    }

    fn dessiner(&mut self) {
        let titre = format!("CHEVALET  {}{}", self.nom.as_deref().unwrap_or("toile neuve"), if self.modifie { " *" } else { "" });
        let e = &mut self.e;
        let aide = if self.message.is_empty() { "F1 neuve  F2 ranger  TAB reprendre" } else { self.message.as_str() };
        e.cadre(&titre, aide, 0x9E7344, 0x5E3E20);
        e.rectangle(TX - 2, TY - 2, TL as i32 + 4, TH as i32 + 4, 0x3A2412);
        for y in 0..TH {
            e.pixels()[(TY as usize + y) * L + TX as usize..(TY as usize + y) * L + TX as usize + TL].copy_from_slice(&self.toile[y * TL..(y + 1) * TL]);
        }
        for (k, &c) in COULEURS.iter().enumerate() {
            let (x, y) = (OX + (k as i32 % 2) * 26, TY + (k as i32 / 2) * 14);
            if k == self.couleur && self.outil != Outil::Gomme {
                e.rectangle(x - 2, y - 2, 26, 16, 0xFFFFFF);
            }
            e.rectangle(x, y, 22, 12, c);
        }
        for (k, &t) in TAILLES.iter().enumerate() {
            let x = OX + k as i32 * 17;
            let y = TY + 88;
            e.rectangle(x, y, 15, 18, if k == self.taille { 0xF2D25A } else { 0x6E4A28 });
            let r = (t / 2).max(1);
            e.rectangle(x + 7 - r, y + 9 - r, 2 * r + 1, 2 * r + 1, 0x1E1E1E);
        }
        for (k, (o, nom)) in [(Outil::Pinceau, "P"), (Outil::Gomme, "G"), (Outil::Pot, "R")].into_iter().enumerate() {
            let x = OX + k as i32 * 17;
            let y = TY + 110;
            e.rectangle(x, y, 15, 18, if o == self.outil { 0xF2D25A } else { 0x6E4A28 });
            e.texte(x + 5, y + 6, nom, 1, 0x1E1E1E);
        }
        e.montrer();
    }
}
