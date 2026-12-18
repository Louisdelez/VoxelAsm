//! Un terminal texte (cases de caractères, curseur) : ce qu'écrit un autre système ou une coquille, avec les
//! retours, effacements et séquences ANSI les plus courantes ; et son dessin sur un écran.

use alloc::string::String;
use alloc::vec::Vec;

use crate::ecran::Ecran;

#[derive(PartialEq)]
enum Echappement {
    Non,
    Esc,
    Csi,
}

/// Un terminal simple : texte, retours, effacements, et les séquences ANSI les plus courantes.
pub struct Terminal {
    pub colonnes: usize,
    pub lignes: usize,
    pub cases: Vec<char>,
    pub x: usize,
    pub y: usize,
    echappement: Echappement,
    parametres: String,
    utf8: Vec<u8>,
    /// La ligne en cours, telle qu'écrite (pour les essais : invite et réponses).
    pub ligne: String,
    /// Les lignes finies depuis la dernière fois qu'on les a prises.
    pub finies: Vec<String>,
}

impl Terminal {
    pub fn new(colonnes: usize, lignes: usize) -> Terminal {
        Terminal {
            colonnes,
            lignes,
            cases: crate::vec![' '; colonnes * lignes],
            x: 0,
            y: 0,
            echappement: Echappement::Non,
            parametres: String::new(),
            utf8: Vec::new(),
            ligne: String::new(),
            finies: Vec::new(),
        }
    }

    fn descendre(&mut self) {
        if self.y + 1 < self.lignes {
            self.y += 1;
        } else {
            let c = self.colonnes;
            self.cases.copy_within(c.., 0);
            let n = self.cases.len();
            self.cases[n - c..].fill(' ');
        }
    }

    fn poser(&mut self, c: char) {
        if self.x >= self.colonnes {
            self.x = 0;
            self.descendre();
        }
        self.cases[self.y * self.colonnes + self.x] = c;
        self.x += 1;
        if self.ligne.len() < 400 {
            self.ligne.push(c);
        }
    }

    fn effacer(&mut self, de: usize, a: usize) {
        let n = self.cases.len();
        self.cases[de.min(n)..a.min(n)].fill(' ');
    }

    fn sequence(&mut self, fin: char) {
        let p: Vec<usize> = self.parametres.split(';').map(|x| x.parse().unwrap_or(0)).collect();
        let n = p.first().copied().unwrap_or(0).max(1);
        let ici = self.y * self.colonnes + self.x.min(self.colonnes - 1);
        match fin {
            'A' => self.y = self.y.saturating_sub(n),
            'B' => self.y = (self.y + n).min(self.lignes - 1),
            'C' => self.x = (self.x + n).min(self.colonnes - 1),
            'D' => self.x = self.x.saturating_sub(n),
            'H' | 'f' => {
                self.y = (p.first().copied().unwrap_or(1).max(1) - 1).min(self.lignes - 1);
                self.x = (p.get(1).copied().unwrap_or(1).max(1) - 1).min(self.colonnes - 1);
            }
            'J' => match p.first().copied().unwrap_or(0) {
                0 => self.effacer(ici, self.colonnes * self.lignes),
                1 => self.effacer(0, ici + 1),
                _ => self.effacer(0, self.colonnes * self.lignes),
            },
            'K' => {
                let debut = self.y * self.colonnes;
                match p.first().copied().unwrap_or(0) {
                    0 => self.effacer(ici, debut + self.colonnes),
                    1 => self.effacer(debut, ici + 1),
                    _ => self.effacer(debut, debut + self.colonnes),
                }
            }
            _ => {} // couleurs, modes : ignorés
        }
    }

    fn caractere(&mut self, c: char) {
        match self.echappement {
            Echappement::Esc => {
                self.echappement = if c == '[' { Echappement::Csi } else { Echappement::Non };
                self.parametres.clear();
                return;
            }
            Echappement::Csi => {
                if c.is_ascii_digit() || c == ';' || c == '?' {
                    if self.parametres.len() < 32 && c != '?' {
                        self.parametres.push(c);
                    }
                } else {
                    self.echappement = Echappement::Non;
                    self.sequence(c);
                }
                return;
            }
            Echappement::Non => {}
        }
        match c {
            '\x1B' => self.echappement = Echappement::Esc,
            '\r' => self.x = 0,
            '\n' => {
                self.descendre();
                self.finies.push(core::mem::take(&mut self.ligne));
            }
            '\x08' => {
                self.x = self.x.saturating_sub(1);
                self.ligne.pop();
            }
            '\t' => {
                for _ in 0..8 - self.x % 8 {
                    self.poser(' ');
                }
            }
            c if (c as u32) < 32 || c == '\x7F' => {}
            c => self.poser(c),
        }
    }

    /// Reçoit des octets (UTF-8, séquences ANSI).
    pub fn recevoir(&mut self, d: &[u8]) {
        for &b in d {
            if b < 0x80 && self.utf8.is_empty() {
                self.caractere(b as char);
                continue;
            }
            self.utf8.push(b);
            let attendu = match self.utf8[0] {
                0xC0..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF7 => 4,
                _ => 1,
            };
            if self.utf8.len() >= attendu {
                let c = core::str::from_utf8(&self.utf8).ok().and_then(|s| s.chars().next()).unwrap_or('?');
                self.utf8.clear();
                self.caractere(c);
            }
        }
    }

    pub fn ecrire(&mut self, s: &str) {
        self.recevoir(s.as_bytes());
    }
}


impl Terminal {
    /// Dessine les cases à partir de (x, y) (6 × 9 points par case) ; le curseur s'il est `visible`.
    pub fn dessiner(&self, e: &mut Ecran, x0: i32, y0: i32, couleur: u32, curseur: bool) {
        let mut b = [0u8; 4];
        for y in 0..self.lignes {
            for x in 0..self.colonnes {
                let c = self.cases[y * self.colonnes + x];
                if c != ' ' {
                    e.texte(x0 + x as i32 * 6, y0 + y as i32 * 9, c.encode_utf8(&mut b), 1, couleur);
                }
            }
        }
        if curseur {
            let (x, y) = (self.x.min(self.colonnes - 1), self.y);
            e.rectangle(x0 + x as i32 * 6, y0 + y as i32 * 9 + 7, 5, 1, couleur);
        }
    }
}
