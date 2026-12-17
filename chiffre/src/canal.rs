//! Canal chiffré entre deux mondes (antennes) qui partagent un code d'ami : clés éphémères X25519, clés de
//! session tirées (HKDF-SHA256) du secret commun, du code et des deux bonjours, messages ChaCha20-Poly1305.
//! Sans le bon code, le premier message ne s'ouvre pas : l'autre côté est refusé. Sans entrées-sorties.
//!
//! Sur le fil : un bonjour de 52 octets (« VXA1 », clé publique, 16 octets de hasard), puis des messages
//! (longueur sur 4 octets gros-boutistes, puis le message chiffré et son étiquette).

use alloc::vec::Vec;

use crate::aead::{Aead, ChaCha20Poly1305};
use crate::c25519::{x25519, x25519_publique};
use crate::sha2::{Hachage, Sha256, hkdf_etendre, hkdf_extraire};

pub const BONJOUR: usize = 52;
/// Taille maximale d'un message.
pub const MESSAGE_MAX: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErreurCanal {
    /// Le bonjour de l'autre n'est pas celui d'une antenne.
    Etranger,
    /// Un message ne s'ouvre pas : mauvais code, ou message abîmé.
    MauvaisCode,
    Trop,
}

pub struct Canal {
    privee: [u8; 32],
    bonjour: [u8; BONJOUR],
    hote: bool,
    code: Vec<u8>,
    sortant: Option<(ChaCha20Poly1305, u64)>,
    entrant: Option<(ChaCha20Poly1305, u64)>,
    tampon: Vec<u8>,
    ouvert: bool,
}

fn nonce(n: u64) -> [u8; 12] {
    let mut r = [0u8; 12];
    r[4..].copy_from_slice(&n.to_be_bytes());
    r
}

impl Canal {
    /// `hote` : le côté qui écoute. `hasard` : 48 octets de vrai hasard.
    pub fn new(code: &[u8], hasard: &[u8; 48], hote: bool) -> Canal {
        let privee: [u8; 32] = hasard[..32].try_into().unwrap();
        let mut bonjour = [0u8; BONJOUR];
        bonjour[..4].copy_from_slice(b"VXA1");
        bonjour[4..36].copy_from_slice(&x25519_publique(&privee));
        bonjour[36..].copy_from_slice(&hasard[32..]);
        Canal { privee, bonjour, hote, code: code.to_vec(), sortant: None, entrant: None, tampon: Vec::new(), ouvert: false }
    }

    /// Le bonjour à envoyer en premier.
    pub fn bonjour(&self) -> [u8; BONJOUR] {
        self.bonjour
    }

    /// Le canal est-il prêt (bonjour de l'autre reçu) ?
    pub fn pret(&self) -> bool {
        self.sortant.is_some()
    }

    /// Le canal a-t-il déjà ouvert un message de l'autre (le code est donc le bon) ?
    pub fn confirme(&self) -> bool {
        self.ouvert
    }

    fn cles(&mut self, autre: &[u8]) -> Result<(), ErreurCanal> {
        if autre.len() != BONJOUR || &autre[..4] != b"VXA1" {
            return Err(ErreurCanal::Etranger);
        }
        let commun = x25519(&self.privee, autre[4..36].try_into().unwrap());
        if commun == [0; 32] {
            return Err(ErreurCanal::Etranger);
        }
        let sel = Sha256::empreinte(&[b"antenne VoxelAsm, code ".as_slice(), &self.code].concat());
        let prk = hkdf_extraire::<Sha256>(&sel[..32], &commun);
        let (h, v) = if self.hote { (&self.bonjour[..], autre) } else { (autre, &self.bonjour[..]) };
        let mut t = Sha256::new();
        t.ajouter(h);
        t.ajouter(v);
        let t = t.finir();
        let cle = |etiquette: &[u8]| {
            let mut k = [0u8; 32];
            hkdf_etendre::<Sha256>(&prk[..32], &[etiquette, &t[..32]].concat(), &mut k);
            ChaCha20Poly1305::new(&k)
        };
        let (hv, vh) = (cle(b"hote vers visiteur"), cle(b"visiteur vers hote"));
        let (s, e) = if self.hote { (hv, vh) } else { (vh, hv) };
        self.sortant = Some((s, 0));
        self.entrant = Some((e, 0));
        Ok(())
    }

    /// Chiffre un message, prêt à envoyer (le canal doit être prêt).
    pub fn sceller(&mut self, m: &[u8]) -> Vec<u8> {
        let (aead, n) = self.sortant.as_mut().expect("canal pas prêt");
        let mut d = m.to_vec();
        aead.sceller(&nonce(*n), &[], &mut d);
        *n += 1;
        let mut r = (d.len() as u32).to_be_bytes().to_vec();
        r.extend_from_slice(&d);
        r
    }

    /// Des octets reçus : rend les messages complets.
    pub fn recevoir(&mut self, d: &[u8]) -> Result<Vec<Vec<u8>>, ErreurCanal> {
        self.tampon.extend_from_slice(d);
        let mut r = Vec::new();
        if self.entrant.is_none() {
            if self.tampon.len() < BONJOUR {
                return Ok(r);
            }
            let autre: Vec<u8> = self.tampon.drain(..BONJOUR).collect();
            self.cles(&autre)?;
        }
        while self.tampon.len() >= 4 {
            let n = u32::from_be_bytes(self.tampon[..4].try_into().unwrap()) as usize;
            if n > MESSAGE_MAX + 16 {
                return Err(ErreurCanal::Trop);
            }
            if self.tampon.len() < 4 + n {
                break;
            }
            let mut m: Vec<u8> = self.tampon.drain(..4 + n).skip(4).collect();
            let (aead, k) = self.entrant.as_mut().unwrap();
            if !aead.ouvrir(&nonce(*k), &[], &mut m) {
                return Err(ErreurCanal::MauvaisCode);
            }
            *k += 1;
            self.ouvert = true;
            r.push(m);
        }
        Ok(r)
    }
}
