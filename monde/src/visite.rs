//! Les visites entre mondes (l'antenne) : messages échangés sur le canal chiffré, et l'allure des visiteurs.
//!
//! Le visiteur dit bonjour (son nom) ; l'hôte répond par sa graine, l'heure du jour et l'endroit où apparaître,
//! puis par les blocs changés de son monde, colonne par colonne : le visiteur génère le reste lui-même. Ensuite
//! chacun envoie sa position et les blocs qu'il change ; l'hôte relaie à tous.

use alloc::string::String;
use alloc::vec::Vec;

use crate::creatures::torche_proche;
use crate::math::{cos, sin, v3};
use crate::rendu::Boite;

pub const PORT: u16 = 7700;
pub const PORT_ANNONCES: u16 = 7701;
pub const VERSION: u16 = 1;
/// Colonnes par message `Colonnes` (pour rester loin de la taille maximale d'un message).
pub const COLONNES_PAR_MESSAGE: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Bonjour { version: u16, nom: String },
    Monde { graine: u32, temps: f32, apparition: (f32, f32, f32), lacet: f32 },
    Colonnes(Vec<((i32, i32), Vec<(u16, u8)>)>),
    /// Tout le monde est envoyé.
    Pret,
    Arrivee { id: u8, nom: String },
    Position { id: u8, x: f32, y: f32, z: f32, lacet: f32 },
    Bloc { x: i32, y: i32, z: i32, b: u8 },
    Parole { id: u8, texte: String },
    Parti { id: u8 },
    AuRevoir,
}

struct Lecteur<'a>(&'a [u8]);

impl Lecteur<'_> {
    fn prendre(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.prendre(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.prendre(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.prendre(4)?.try_into().ok()?))
    }
    fn i32(&mut self) -> Option<i32> {
        Some(self.u32()? as i32)
    }
    fn f32(&mut self) -> Option<f32> {
        let v = f32::from_bits(self.u32()?);
        v.is_finite().then_some(v)
    }
    fn texte(&mut self) -> Option<String> {
        let n = usize::from(self.u16()?);
        Some(String::from_utf8_lossy(self.prendre(n)?).into_owned())
    }
}

fn texte(d: &mut Vec<u8>, t: &str) {
    let t = &t.as_bytes()[..t.len().min(1000)];
    d.extend_from_slice(&(t.len() as u16).to_le_bytes());
    d.extend_from_slice(t);
}

impl Message {
    pub fn coder(&self) -> Vec<u8> {
        let mut d = Vec::new();
        match self {
            Message::Bonjour { version, nom } => {
                d.push(1);
                d.extend_from_slice(&version.to_le_bytes());
                texte(&mut d, nom);
            }
            Message::Monde { graine, temps, apparition, lacet } => {
                d.push(2);
                d.extend_from_slice(&graine.to_le_bytes());
                for v in [*temps, apparition.0, apparition.1, apparition.2, *lacet] {
                    d.extend_from_slice(&v.to_bits().to_le_bytes());
                }
            }
            Message::Colonnes(c) => {
                d.push(3);
                d.extend_from_slice(&(c.len() as u32).to_le_bytes());
                for ((cx, cz), m) in c {
                    d.extend_from_slice(&cx.to_le_bytes());
                    d.extend_from_slice(&cz.to_le_bytes());
                    d.extend_from_slice(&(m.len() as u32).to_le_bytes());
                    for (i, b) in m {
                        d.extend_from_slice(&i.to_le_bytes());
                        d.push(*b);
                    }
                }
            }
            Message::Pret => d.push(4),
            Message::Arrivee { id, nom } => {
                d.extend_from_slice(&[5, *id]);
                texte(&mut d, nom);
            }
            Message::Position { id, x, y, z, lacet } => {
                d.extend_from_slice(&[6, *id]);
                for v in [*x, *y, *z, *lacet] {
                    d.extend_from_slice(&v.to_bits().to_le_bytes());
                }
            }
            Message::Bloc { x, y, z, b } => {
                d.push(7);
                for v in [*x, *y, *z] {
                    d.extend_from_slice(&v.to_le_bytes());
                }
                d.push(*b);
            }
            Message::Parole { id, texte: t } => {
                d.extend_from_slice(&[8, *id]);
                texte(&mut d, t);
            }
            Message::Parti { id } => d.extend_from_slice(&[9, *id]),
            Message::AuRevoir => d.push(10),
        }
        d
    }

    /// Lit un message ; rien s'il est abîmé ou inconnu.
    pub fn decoder(d: &[u8]) -> Option<Message> {
        let mut l = Lecteur(d);
        let m = match l.u8()? {
            1 => Message::Bonjour { version: l.u16()?, nom: l.texte()? },
            2 => Message::Monde { graine: l.u32()?, temps: l.f32()?, apparition: (l.f32()?, l.f32()?, l.f32()?), lacet: l.f32()? },
            3 => {
                let n = l.u32()? as usize;
                let mut c = Vec::new();
                for _ in 0..n.min(4096) {
                    let (cx, cz) = (l.i32()?, l.i32()?);
                    let k = l.u32()? as usize;
                    if k > 16 * 16 * 64 {
                        return None;
                    }
                    let mut m = Vec::with_capacity(k);
                    for _ in 0..k {
                        let i = l.u16()?;
                        if i >= 16 * 16 * 64 {
                            return None;
                        }
                        m.push((i, l.u8()?));
                    }
                    c.push(((cx, cz), m));
                }
                Message::Colonnes(c)
            }
            4 => Message::Pret,
            5 => Message::Arrivee { id: l.u8()?, nom: l.texte()? },
            6 => Message::Position { id: l.u8()?, x: l.f32()?, y: l.f32()?, z: l.f32()?, lacet: l.f32()? },
            7 => Message::Bloc { x: l.i32()?, y: l.i32()?, z: l.i32()?, b: l.u8()? },
            8 => Message::Parole { id: l.u8()?, texte: l.texte()? },
            9 => Message::Parti { id: l.u8()? },
            10 => Message::AuRevoir,
            _ => return None,
        };
        l.0.is_empty().then_some(m)
    }
}

/// Le monde de l'hôte découpé en messages : `Monde`, des `Colonnes`, puis `Pret`.
pub fn monde_en_messages(
    graine: u32,
    temps: f32,
    apparition: (f32, f32, f32),
    lacet: f32,
    colonnes: impl Iterator<Item = ((i32, i32), Vec<(u16, u8)>)>,
) -> Vec<Message> {
    let mut r = alloc::vec![Message::Monde { graine, temps, apparition, lacet }];
    let mut lot = Vec::new();
    for c in colonnes {
        lot.push(c);
        if lot.len() == COLONNES_PAR_MESSAGE {
            r.push(Message::Colonnes(core::mem::take(&mut lot)));
        }
    }
    if !lot.is_empty() {
        r.push(Message::Colonnes(lot));
    }
    r.push(Message::Pret);
    r
}

/// L'annonce d'un monde ouvert aux visites (diffusée sur le réseau local) : « VXA monde », port, nom.
pub fn annonce(nom: &str, port: u16) -> Vec<u8> {
    let mut d = b"VXA monde ".to_vec();
    d.extend_from_slice(&port.to_le_bytes());
    texte(&mut d, nom);
    d
}

pub fn lire_annonce(d: &[u8]) -> Option<(u16, String)> {
    let mut l = Lecteur(d.strip_prefix(b"VXA monde ")?);
    let port = l.u16()?;
    let nom = l.texte()?;
    l.0.is_empty().then_some((port, nom))
}

/// Les boîtes d'un visiteur (corps, tête, bras, jambes), vu depuis `cam` ; sa couleur vient de son numéro.
pub fn boites_visiteur(carte: &crate::carte::Carte, id: u8, pos: (f32, f32, f32), lacet: f32, pas: f32, cam: (f64, f64, f64), sortie: &mut Vec<Boite>) {
    use crate::blocs::{T_ANTENNE, T_BRIQUES, T_COUCHETTE_COTE, T_PLANCHES, T_SACOCHE, T_TRONC_COTE};
    let (dx, dz) = (f64::from(pos.0) - cam.0, f64::from(pos.2) - cam.2);
    if dx * dx + dz * dz > 96.0 * 96.0 {
        return;
    }
    let o = v3(dx as f32, (f64::from(pos.1) - cam.1) as f32, dz as f32);
    let (s, co) = (sin(lacet), cos(lacet));
    let (ax, az) = (v3(co, 0.0, -s), v3(-s, 0.0, -co));
    let (bx, by, bz) = (crate::math::plancher64(f64::from(pos.0)) as i32, crate::math::plancher64(f64::from(pos.1) + 1.0) as i32, crate::math::plancher64(f64::from(pos.2)) as i32);
    let ciel = if crate::creatures::ciel_ouvert(carte, bx, by, bz) { 255 } else { 90 };
    let torche = if torche_proche(carte, bx, by, bz, 3) { 200 } else { 0 };
    let habit = [T_ANTENNE, T_COUCHETTE_COTE, T_BRIQUES, T_SACOCHE][usize::from(id) % 4];
    let jambe = sin(pas) * 0.15;
    let mut partie = |min, max, tex: [u8; 6]| sortie.push(Boite { o, ax, az, min, max, tex, ciel, torche, rouge: false });
    let h = [habit; 6];
    partie(v3(-0.22, 0.0, -0.1 + jambe), v3(-0.02, 0.8, 0.1 + jambe), [T_TRONC_COTE; 6]);
    partie(v3(0.02, 0.0, -0.1 - jambe), v3(0.22, 0.8, 0.1 - jambe), [T_TRONC_COTE; 6]);
    partie(v3(-0.28, 0.8, -0.14), v3(0.28, 1.45, 0.14), h);
    partie(v3(-0.4, 0.75, -0.08 - jambe), v3(-0.28, 1.42, 0.08 - jambe), h);
    partie(v3(0.28, 0.75, -0.08 + jambe), v3(0.4, 1.42, 0.08 + jambe), h);
    let mut tete = [T_PLANCHES; 6];
    tete[4] = habit;
    partie(v3(-0.22, 1.45, -0.22), v3(0.22, 1.86, 0.22), tete);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_aller_retour() {
        let colonnes = (0..150).map(|k| ((k - 70, 3 * k), (0..k as u16).map(|i| (i * 37 % 16384, (i % 100) as u8)).collect::<Vec<_>>()));
        let mut tout = monde_en_messages(0xDEAD_BEEF, 0.25, (1.5, 70.0, -3.25), 3.0, colonnes);
        assert_eq!(tout.len(), 1 + 3 + 1);
        tout.extend([
            Message::Bonjour { version: VERSION, nom: "Alice".into() },
            Message::Arrivee { id: 3, nom: "Bob é".into() },
            Message::Position { id: 1, x: 1.0, y: -2.0, z: 3.5, lacet: 0.7 },
            Message::Bloc { x: -12, y: 40, z: 99999, b: 7 },
            Message::Parole { id: 0, texte: "bonjour !".into() },
            Message::Parti { id: 2 },
            Message::AuRevoir,
        ]);
        for m in &tout {
            assert_eq!(Message::decoder(&m.coder()).as_ref(), Some(m));
        }
        // Abîmés : rien, jamais de panique.
        let mut x = 99u32;
        for m in &tout {
            let d = m.coder();
            for k in 0..d.len() {
                assert!(Message::decoder(&d[..k]).is_none() || k == d.len());
            }
            for _ in 0..200 {
                let mut e = d.clone();
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let i = (x as usize >> 8) % e.len();
                e[i] = (x >> 24) as u8;
                let _ = Message::decoder(&e);
            }
        }
        assert_eq!(lire_annonce(&annonce("Le monde de Zoé", PORT)), Some((PORT, "Le monde de Zoé".into())));
        assert_eq!(lire_annonce(b"VXA autre"), None);
    }
}
