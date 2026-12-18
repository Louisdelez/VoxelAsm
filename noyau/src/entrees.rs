//! Entrées : touches et souris de tous les claviers et souris (PS/2, USB), mises dans une seule file.
//!
//! Les claviers donnent des positions de touches en « usages » USB (le PS/2 est converti par son pilote). Le
//! caractère produit dépend de la disposition (AZERTY de France, QWERTZ de Suisse romande, QWERTY américain), de
//! Maj, d'AltGr et du verrouillage des majuscules. Pas encore de touches mortes (^ et ¨ donnent le caractère seul).

extern crate alloc;

use alloc::collections::VecDeque;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::taches::Signal;
use crate::verrou::Verrou;

#[derive(Clone, Copy, Debug)]
pub enum Evenement {
    /// `source` : 0 pour le PS/2, 1 et plus pour les claviers USB.
    Touche { usage: u8, appuyee: bool, caractere: Option<char>, source: u8 },
    /// Déplacement (vers la droite et vers le bas), molette (vers soi : positive), boutons (bit 0 gauche, 1 droit,
    /// 2 milieu).
    Souris { dx: i32, dy: i32, molette: i32, boutons: u8 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Azerty,
    Qwertz,
    Qwerty,
}

impl Disposition {
    pub fn nom(self) -> &'static str {
        match self {
            Disposition::Azerty => "AZERTY (France)",
            Disposition::Qwertz => "QWERTZ (Suisse)",
            Disposition::Qwerty => "QWERTY (États-Unis)",
        }
    }
}

const TAILLE_FILE: usize = 512;

static FILE: Verrou<VecDeque<Evenement>> = Verrou::new(VecDeque::new());
/// Copie des entrées pour le moteur du monde, quand il tourne.
static FILE_MONDE: Verrou<VecDeque<Evenement>> = Verrou::new(VecDeque::new());
static MONDE: AtomicBool = AtomicBool::new(false);
/// Avancé à chaque événement : une tâche peut l'attendre.
pub static SIGNAL: Signal = Signal::new();
static DISPOSITION: AtomicU8 = AtomicU8::new(0);
/// Touches de modification tenues, par source (bits : 0 Maj gauche, 1 Maj droite, 2 AltGr, 3 Ctrl, 4 Alt).
static MODIFICATEURS: [AtomicU8; 8] = [const { AtomicU8::new(0) }; 8];
static MAJUSCULES: AtomicU8 = AtomicU8::new(0);

pub fn regler_disposition(d: Disposition) {
    DISPOSITION.store(d as u8, Ordering::Relaxed);
}

pub fn disposition() -> Disposition {
    match DISPOSITION.load(Ordering::Relaxed) {
        1 => Disposition::Qwertz,
        2 => Disposition::Qwerty,
        _ => Disposition::Azerty,
    }
}

fn pousser(e: Evenement) {
    for (file, oui) in [(&FILE, true), (&FILE_MONDE, MONDE.load(Ordering::Acquire))] {
        if oui {
            let mut f = file.prendre();
            if f.len() >= TAILLE_FILE {
                f.pop_front();
            }
            f.push_back(e);
        }
    }
    SIGNAL.signaler();
}

pub fn en_attente() -> bool {
    !FILE.prendre().is_empty()
}

/// Prochain événement, s'il y en a.
pub fn lire() -> Option<Evenement> {
    FILE.prendre().pop_front()
}

/// Le moteur du monde reçoit désormais lui aussi les entrées.
pub fn brancher_monde() {
    MONDE.store(true, Ordering::Release);
}

/// Prochain événement pour le moteur du monde.
pub fn lire_monde() -> Option<Evenement> {
    FILE_MONDE.prendre().pop_front()
}

/// Une touche appuyée ou relâchée sur le clavier `source` (0 : PS/2, 1 et plus : USB).
pub fn touche(usage: u8, appuyee: bool, source: usize) {
    let m = &MODIFICATEURS[source % 8];
    let bit = match usage {
        0xE1 => 1,
        0xE5 => 2,
        0xE6 => 4,
        0xE0 | 0xE4 => 8,
        0xE2 => 16,
        _ => 0,
    };
    if bit != 0 {
        if appuyee { m.fetch_or(bit, Ordering::Relaxed) } else { m.fetch_and(!bit, Ordering::Relaxed) };
    }
    if usage == 0x39 && appuyee {
        MAJUSCULES.fetch_xor(1, Ordering::Relaxed);
    }
    let caractere = if appuyee { caractere(usage, m.load(Ordering::Relaxed)) } else { None };
    pousser(Evenement::Touche { usage, appuyee, caractere, source: source as u8 });
}

pub fn souris(dx: i32, dy: i32, molette: i32, boutons: u8) {
    pousser(Evenement::Souris { dx, dy, molette, boutons });
}

fn caractere(usage: u8, modificateurs: u8) -> Option<char> {
    let maj = modificateurs & 3 != 0;
    let altgr = modificateurs & 4 != 0 || (modificateurs & 0x18 == 0x18);
    // Ctrl + lettre : le caractère de contrôle (Ctrl-C : 3), comme un terminal ; Ctrl + autre chose : rien.
    let ctrl = modificateurs & 8 != 0 && !altgr;
    let d = disposition();
    if ctrl && !(0x04..=0x1D).contains(&usage) {
        return None;
    }
    match usage {
        0x28 | 0x58 => return Some('\n'),
        0x2A => return Some('\u{8}'),
        0x2B => return Some('\t'),
        0x2C => return Some(' '),
        0x54 => return Some('/'),
        0x55 => return Some('*'),
        0x56 => return Some('-'),
        0x57 => return Some('+'),
        0x59..=0x61 => return char::from_digit(u32::from(usage - 0x58), 10),
        0x62 => return Some('0'),
        0x63 => return Some(if d == Disposition::Qwerty { '.' } else { ',' }),
        _ => {}
    }
    if (0x04..=0x1D).contains(&usage) {
        if altgr {
            return (usage == 0x08).then_some('€');
        }
        let mut l = (b'a' + usage - 0x04) as char;
        l = match (d, l) {
            (Disposition::Azerty, 'a') => 'q',
            (Disposition::Azerty, 'q') => 'a',
            (Disposition::Azerty, 'w') => 'z',
            (Disposition::Azerty, 'z') => 'w',
            (Disposition::Azerty, 'm') => ',',
            (Disposition::Qwertz, 'y') => 'z',
            (Disposition::Qwertz, 'z') => 'y',
            (_, l) => l,
        };
        if ctrl {
            return l.is_ascii_lowercase().then(|| ((l as u8) & 0x1F) as char);
        }
        if l == ',' {
            return Some(if maj { '?' } else { ',' });
        }
        let majuscule = maj ^ (MAJUSCULES.load(Ordering::Relaxed) != 0);
        return Some(if majuscule { l.to_ascii_uppercase() } else { l });
    }
    let (normal, majuscule, alt) = signes(d, usage)?;
    if altgr {
        alt
    } else if maj {
        majuscule
    } else {
        normal
    }
}

/// Touches autres que les lettres : (sans modificateur, Maj, AltGr).
fn signes(d: Disposition, usage: u8) -> Option<(Option<char>, Option<char>, Option<char>)> {
    let t = |a: char, b: char, c: Option<char>| Some((Some(a), Some(b), c));
    match d {
        Disposition::Azerty => match usage {
            0x1E => t('&', '1', None),
            0x1F => t('é', '2', Some('~')),
            0x20 => t('"', '3', Some('#')),
            0x21 => t('\'', '4', Some('{')),
            0x22 => t('(', '5', Some('[')),
            0x23 => t('-', '6', Some('|')),
            0x24 => t('è', '7', Some('`')),
            0x25 => t('_', '8', Some('\\')),
            0x26 => t('ç', '9', Some('^')),
            0x27 => t('à', '0', Some('@')),
            0x2D => t(')', '°', Some(']')),
            0x2E => t('=', '+', Some('}')),
            0x2F => t('^', '¨', None),
            0x30 => t('$', '£', Some('¤')),
            0x31 | 0x32 => t('*', 'µ', None),
            0x33 => t('m', 'M', None),
            0x34 => t('ù', '%', None),
            0x35 => Some((Some('²'), None, None)),
            0x36 => t(';', '.', None),
            0x37 => t(':', '/', None),
            0x38 => t('!', '§', None),
            0x64 => t('<', '>', None),
            _ => None,
        },
        Disposition::Qwertz => match usage {
            0x1E => t('1', '+', Some('¦')),
            0x1F => t('2', '"', Some('@')),
            0x20 => t('3', '*', Some('#')),
            0x21 => t('4', 'ç', None),
            0x22 => t('5', '%', None),
            0x23 => t('6', '&', Some('¬')),
            0x24 => t('7', '/', Some('|')),
            0x25 => t('8', '(', Some('¢')),
            0x26 => t('9', ')', None),
            0x27 => t('0', '=', None),
            0x2D => t('\'', '?', Some('´')),
            0x2E => t('^', '`', Some('~')),
            0x2F => t('è', 'ü', Some('[')),
            0x30 => t('¨', '!', Some(']')),
            0x31 | 0x32 => t('$', '£', Some('}')),
            0x33 => t('é', 'ö', None),
            0x34 => t('à', 'ä', Some('{')),
            0x35 => t('§', '°', None),
            0x36 => t(',', ';', None),
            0x37 => t('.', ':', None),
            0x38 => t('-', '_', None),
            0x64 => t('<', '>', Some('\\')),
            _ => None,
        },
        Disposition::Qwerty => match usage {
            0x1E => t('1', '!', None),
            0x1F => t('2', '@', None),
            0x20 => t('3', '#', None),
            0x21 => t('4', '$', None),
            0x22 => t('5', '%', None),
            0x23 => t('6', '^', None),
            0x24 => t('7', '&', None),
            0x25 => t('8', '*', None),
            0x26 => t('9', '(', None),
            0x27 => t('0', ')', None),
            0x2D => t('-', '_', None),
            0x2E => t('=', '+', None),
            0x2F => t('[', '{', None),
            0x30 => t(']', '}', None),
            0x31 | 0x32 | 0x64 => t('\\', '|', None),
            0x33 => t(';', ':', None),
            0x34 => t('\'', '"', None),
            0x35 => t('`', '~', None),
            0x36 => t(',', '<', None),
            0x37 => t('.', '>', None),
            0x38 => t('/', '?', None),
            _ => None,
        },
    }
}

/// Nom court d'une touche sans caractère (pour le journal).
pub fn nom_touche(usage: u8) -> &'static str {
    match usage {
        0x29 => "Échap",
        0x39 => "Verr. maj",
        0x3A..=0x45 => "F1-F12",
        0x46 => "Impr. écran",
        0x48 => "Pause",
        0x49 => "Inser",
        0x4A => "Début",
        0x4B => "Page préc.",
        0x4C => "Suppr",
        0x4D => "Fin",
        0x4E => "Page suiv.",
        0x4F => "Droite",
        0x50 => "Gauche",
        0x51 => "Bas",
        0x52 => "Haut",
        0x53 => "Verr. num",
        0x65 => "Menu",
        0xE0 | 0xE4 => "Ctrl",
        0xE1 | 0xE5 => "Maj",
        0xE2 => "Alt",
        0xE6 => "AltGr",
        0xE3 | 0xE7 => "Logo",
        _ => "?",
    }
}
