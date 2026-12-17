//! Calcul d'une expression : nombres (décimaux), `+ - * / %`, puissance `^`, parenthèses, moins devant, et
//! quelques fonctions (`racine`, `abs`). Utilisé par le calculateur et la console.

use alloc::format;
use alloc::string::String;

pub fn evaluer(texte: &str) -> Result<f64, &'static str> {
    let c: alloc::vec::Vec<char> = texte.chars().filter(|c| !c.is_whitespace()).map(|c| if c == ',' { '.' } else { c }).collect();
    if c.is_empty() {
        return Err("rien à calculer");
    }
    let mut p = Lecteur { c: &c, i: 0, profondeur: 0 };
    let v = p.somme()?;
    if p.i != c.len() {
        return Err("expression mal formée");
    }
    if !v.is_finite() {
        return Err("résultat infini");
    }
    Ok(v)
}

/// Un nombre écrit simplement (entier s'il l'est, sinon au plus 10 chiffres après la virgule).
pub fn ecrire(v: f64) -> String {
    if v == (v as i64) as f64 && v.abs() < 1e15 {
        return format!("{}", v as i64);
    }
    let t = format!("{:.10}", v);
    let t = t.trim_end_matches('0').trim_end_matches('.');
    String::from(t)
}

struct Lecteur<'a> {
    c: &'a [char],
    i: usize,
    profondeur: u32,
}

impl Lecteur<'_> {
    fn voir(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn somme(&mut self) -> Result<f64, &'static str> {
        let mut v = self.produit()?;
        while let Some(o @ ('+' | '-')) = self.voir() {
            self.i += 1;
            let w = self.produit()?;
            v = if o == '+' { v + w } else { v - w };
        }
        Ok(v)
    }

    fn produit(&mut self) -> Result<f64, &'static str> {
        let mut v = self.puissance()?;
        while let Some(o @ ('*' | '/' | '%' | 'x' | '×' | '÷')) = self.voir() {
            self.i += 1;
            let w = self.puissance()?;
            v = match o {
                '*' | 'x' | '×' => v * w,
                '%' => {
                    if w == 0.0 {
                        return Err("division par zéro");
                    }
                    v - w * libm_trunc(v / w)
                }
                _ => {
                    if w == 0.0 {
                        return Err("division par zéro");
                    }
                    v / w
                }
            };
        }
        Ok(v)
    }

    fn puissance(&mut self) -> Result<f64, &'static str> {
        let b = self.unaire()?;
        if self.voir() == Some('^') {
            self.i += 1;
            let e = self.puissance()?;
            if e != (e as i64) as f64 || e.abs() > 1000.0 {
                return Err("puissance entière seulement");
            }
            let mut r = 1.0;
            for _ in 0..(e.abs() as i64) {
                r *= b;
            }
            return Ok(if e < 0.0 { 1.0 / r } else { r });
        }
        Ok(b)
    }

    fn unaire(&mut self) -> Result<f64, &'static str> {
        match self.voir() {
            Some('-') => {
                self.i += 1;
                Ok(-self.unaire()?)
            }
            Some('+') => {
                self.i += 1;
                self.unaire()
            }
            _ => self.atome(),
        }
    }

    fn atome(&mut self) -> Result<f64, &'static str> {
        match self.voir() {
            Some('(') => {
                self.profondeur += 1;
                if self.profondeur > 64 {
                    return Err("trop de parenthèses");
                }
                self.i += 1;
                let v = self.somme()?;
                if self.voir() != Some(')') {
                    return Err("parenthèse non fermée");
                }
                self.i += 1;
                self.profondeur -= 1;
                Ok(v)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let debut = self.i;
                while self.voir().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.i += 1;
                }
                let t: String = self.c[debut..self.i].iter().collect();
                t.parse::<f64>().map_err(|_| "nombre mal écrit")
            }
            Some(c) if c.is_alphabetic() => {
                let debut = self.i;
                while self.voir().is_some_and(char::is_alphabetic) {
                    self.i += 1;
                }
                let nom: String = self.c[debut..self.i].iter().collect::<String>().to_lowercase();
                let x = self.atome()?;
                match nom.as_str() {
                    "racine" | "sqrt" => {
                        if x < 0.0 {
                            Err("racine d'un nombre négatif")
                        } else {
                            Ok(racine(x))
                        }
                    }
                    "abs" => Ok(x.abs()),
                    _ => Err("fonction inconnue"),
                }
            }
            _ => Err("expression mal formée"),
        }
    }
}

fn libm_trunc(v: f64) -> f64 {
    if v.abs() < 9.0e15 { (v as i64) as f64 } else { v }
}

/// Racine carrée (méthode de Newton).
fn racine(x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let mut r = if x > 1.0 { x / 2.0 } else { 1.0 };
    for _ in 0..80 {
        let s = 0.5 * (r + x / r);
        if s == r {
            break;
        }
        r = s;
    }
    r
}
