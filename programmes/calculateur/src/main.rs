//! Le calculateur : des touches à cliquer (ou le clavier), une expression, son résultat, et les derniers calculs.

#![no_std]
#![no_main]

use voxel::contrat::Entree;
use voxel::ecran::{self, ENTREE_SOURIS, ENTREE_TOUCHE, Ecran, touches};
use voxel::{String, Vec, calcul, format, println, temps};

voxel::principal!(principal);

const L: usize = 240;
const H: usize = 220;
const FOND: u32 = 0x2C3036;
const AFFICHEUR: u32 = 0xB8C8A0;
const CHIFFRES: u32 = 0x1E2A14;

/// Les touches : 4 colonnes × 5 lignes.
const TOUCHES: [&str; 20] = ["C", "(", ")", "/", "7", "8", "9", "*", "4", "5", "6", "-", "1", "2", "3", "+", "0", ".", "<", "="];
const TL: i32 = 52;
const TH: i32 = 22;
const TX: i32 = 12;
const TY: i32 = 78;

struct Calculateur {
    e: Ecran,
    saisie: String,
    resultat: String,
    erreur: bool,
    historique: Vec<String>,
    /// Touche enfoncée (pour la montrer), et jusqu'à quand.
    appui: Option<(usize, u64)>,
}

fn principal() -> i32 {
    let e = match ecran::ouvrir(L, H) {
        Ok(e) => e,
        Err(x) => {
            println!("pas d'écran : {}", x);
            return 1;
        }
    };
    let mut c = Calculateur { e, saisie: String::new(), resultat: String::from("0"), erreur: false, historique: Vec::new(), appui: None };
    println!("calculateur pret");
    c.dessiner();
    loop {
        if let Some(x) = ecran::entree(100) {
            c.entree(x);
            while let Some(x) = ecran::entree(0) {
                c.entree(x);
            }
            c.dessiner();
        } else if c.appui.is_some_and(|(_, t)| temps::ns() > t) {
            c.appui = None;
            c.dessiner();
        }
    }
}

impl Calculateur {
    fn touche(&mut self, t: &str) {
        match t {
            "C" => {
                self.saisie.clear();
                self.resultat = String::from("0");
                self.erreur = false;
            }
            "<" => {
                self.saisie.pop();
            }
            "=" => self.calculer(),
            _ => {
                if self.saisie.len() < 60 {
                    self.saisie.push_str(t);
                }
            }
        }
    }

    fn calculer(&mut self) {
        if self.saisie.is_empty() {
            return;
        }
        match calcul::evaluer(&self.saisie) {
            Ok(v) => {
                let r = calcul::ecrire(v);
                println!("calculateur : {} = {}", self.saisie, r);
                self.historique.push(format!("{} = {}", self.saisie, r));
                if self.historique.len() > 3 {
                    self.historique.remove(0);
                }
                self.resultat = r.clone();
                self.erreur = false;
                // On peut continuer le calcul à partir du résultat.
                self.saisie = r;
            }
            Err(x) => {
                self.resultat = String::from(x);
                self.erreur = true;
            }
        }
    }

    fn entree(&mut self, x: Entree) {
        match x.genre {
            ENTREE_SOURIS if x.boutons & 1 != 0 => {
                let (cx, cy) = ((x.x - TX) / (TL + 2), (x.y - TY) / (TH + 2));
                if x.x >= TX && x.y >= TY && (0..4).contains(&cx) && (0..5).contains(&cy) {
                    let k = (cy * 4 + cx) as usize;
                    self.appui = Some((k, temps::ns() + 150_000_000));
                    self.touche(TOUCHES[k]);
                }
            }
            ENTREE_TOUCHE if x.appuyee != 0 => match x.usage {
                touches::ENTREE | touches::ENTREE_PAVE => self.touche("="),
                touches::EFFACER => self.touche("<"),
                touches::SUPPRIMER => self.touche("C"),
                _ => {
                    if let Some(c) = char::from_u32(x.caractere).filter(|c| "0123456789.,+-*/()^%xX=".contains(*c)) {
                        let mut b = [0u8; 4];
                        let t = match c {
                            '=' => "=",
                            ',' => ".",
                            'x' | 'X' => "*",
                            _ => c.encode_utf8(&mut b),
                        };
                        let t = String::from(t);
                        if let Some(k) = TOUCHES.iter().position(|x| *x == t) {
                            self.appui = Some((k, temps::ns() + 150_000_000));
                        }
                        self.touche(&t);
                    }
                }
            },
            _ => {}
        }
    }

    fn dessiner(&mut self) {
        let e = &mut self.e;
        e.cadre("CALCULATEUR", "Clavier ou souris  ECHAP : lacher", FOND, 0x484E58);
        // Afficheur : les derniers calculs, la saisie, le résultat.
        e.rectangle(10, 17, L as i32 - 20, 56, AFFICHEUR);
        for (k, h) in self.historique.iter().enumerate() {
            let t: String = h.chars().rev().take(36).collect::<Vec<_>>().into_iter().rev().collect();
            e.texte(14, 20 + k as i32 * 8, &t, 1, 0x5A6A44);
        }
        let t: String = self.saisie.chars().rev().take(36).collect::<Vec<_>>().into_iter().rev().collect();
        let w = t.chars().count() as i32 * 6;
        e.texte(L as i32 - 14 - w, 45, &t, 1, CHIFFRES);
        let r: String = self.resultat.chars().take(18).collect();
        let w = r.chars().count() as i32 * 12;
        e.texte(L as i32 - 14 - w, 56, &r, 2, if self.erreur { 0x8A2010 } else { CHIFFRES });
        for (k, t) in TOUCHES.iter().enumerate() {
            let (x, y) = (TX + (k as i32 % 4) * (TL + 2), TY + (k as i32 / 4) * (TH + 2));
            let couleur = match *t {
                "=" => 0xD07A2A,
                "C" | "<" => 0x8A4A3A,
                "/" | "*" | "-" | "+" | "(" | ")" => 0x5A6270,
                _ => 0x3E444E,
            };
            let enfoncee = self.appui.is_some_and(|(a, _)| a == k);
            e.rectangle(x, y, TL, TH, if enfoncee { 0xF2D25A } else { couleur });
            e.rectangle(x, y + TH - 2, TL, 2, 0x202328);
            e.texte(x + TL / 2 - 5, y + 4, t, 2, if enfoncee { 0x202328 } else { 0xF0F0F0 });
        }
        e.montrer();
    }
}
