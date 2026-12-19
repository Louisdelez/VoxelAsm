//! Les terminaux : deux bouts reliés. Le **maître** est tenu par le programme qui l'affiche (il lit ce qu'il
//! faut montrer, il envoie les touches) ; l'autre bout est l'entrée, la sortie et les erreurs d'un programme
//! (Linux ou du système), qui le règle comme un terminal de Linux (`termios`).
//!
//! Entre les deux, la « discipline de ligne » de Linux : en mode canonique, la ligne est éditée ici (écho,
//! effacement, Ctrl-U, Ctrl-W, Ctrl-D) et lue quand elle est finie ; en mode brut (éditeurs, coquille qui édite
//! sa ligne), chaque octet est lu tel quel. Ctrl-C, Ctrl-\ et Ctrl-Z envoient leur signal au groupe au premier
//! plan ; un programme en arrière-plan qui lit le terminal est arrêté (SIGTTIN). Quand le maître se ferme,
//! SIGHUP.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use appels::EFERME;

use super::{Processus, Verrou, attendre_sur, linux};
use crate::taches::Signal;

/// Au plus tant d'octets en attente d'être montrés, ou tapés d'avance.
const SORTIE_MAX: usize = 65536;
const SAISIE_MAX: usize = 4096;

// `c_iflag`, `c_oflag`, `c_lflag` de Linux.
const INLCR: u32 = 0o100;
const IGNCR: u32 = 0o200;
const ICRNL: u32 = 0o400;
const IUTF8: u32 = 0o40000;
const OPOST: u32 = 1;
const ONLCR: u32 = 4;
const ISIG: u32 = 1;
const ICANON: u32 = 2;
const ECHO: u32 = 0o10;
const ECHOE: u32 = 0o20;
const ECHOK: u32 = 0o40;
const ECHONL: u32 = 0o100;
const NOFLSH: u32 = 0o200;
const ECHOCTL: u32 = 0o1000;
const ECHOKE: u32 = 0o4000;
const IEXTEN: u32 = 0o100000;

// Places dans `c_cc`.
const VINTR: usize = 0;
const VQUIT: usize = 1;
const VERASE: usize = 2;
const VKILL: usize = 3;
const VEOF: usize = 4;
const VTIME: usize = 5;
const VMIN: usize = 6;
const VSUSP: usize = 10;
const VEOL: usize = 11;
const VWERASE: usize = 14;

/// Taille de `struct termios` dans le noyau de Linux : quatre mots, `c_line`, 19 caractères.
const TERMIOS: usize = 36;

struct Etat {
    /// `c_iflag`, `c_oflag`, `c_cflag`, `c_lflag`.
    modes: [u32; 4],
    cc: [u8; 19],
    lignes: u16,
    colonnes: u16,
    /// La ligne en cours d'édition (mode canonique).
    ligne: Vec<u8>,
    /// Ce qui est prêt à être lu : une ligne par élément (vide : fin, Ctrl-D), ou des octets bruts.
    entree: VecDeque<Vec<u8>>,
    /// Ce que le maître n'a pas encore montré.
    sortie: VecDeque<u8>,
    /// Le groupe de processus au premier plan (0 : aucun) et sa session.
    groupe: u64,
    session: u64,
}

pub struct Terminal {
    etat: Verrou<Etat>,
    signal: Signal,
    maitre: AtomicBool,
    programmes: AtomicU32,
    /// Le programme qui menait la session (la coquille) a fini : plus rien à montrer après ce qui attend.
    raccroche: AtomicBool,
    /// L'historique de la coquille (`/dev/histoire`) et sa version.
    histoire: Verrou<(u32, Vec<u8>)>,
}

/// Un bout de terminal ; il se ferme quand plus personne ne le tient.
pub struct BoutTerminal {
    pub t: Arc<Terminal>,
    pub maitre: bool,
}

impl Drop for BoutTerminal {
    fn drop(&mut self) {
        if self.maitre {
            self.t.maitre.store(false, Ordering::Release);
            let (groupe, session) = {
                let e = self.t.etat.prendre();
                (e.groupe, e.session)
            };
            // Le terminal a disparu : SIGHUP, et SIGCONT pour ceux qui étaient arrêtés.
            for g in [groupe, session] {
                linux::envoyer_groupe(g, 1);
                linux::envoyer_groupe(g, linux::SIGCONT);
            }
        } else {
            self.t.programmes.fetch_sub(1, Ordering::AcqRel);
        }
        self.t.signal.signaler();
    }
}

/// Un nouveau terminal : le bout du maître, celui du programme.
pub fn creer(colonnes: u16, lignes: u16) -> (BoutTerminal, BoutTerminal) {
    let mut cc = [0u8; 19];
    cc[VINTR] = 3;
    cc[VQUIT] = 0x1C;
    cc[VERASE] = 0x7F;
    cc[VKILL] = 0x15;
    cc[VEOF] = 4;
    cc[VMIN] = 1;
    cc[VSUSP] = 0x1A;
    cc[VWERASE] = 0x17;
    let t = Arc::new(Terminal {
        etat: Verrou::new(Etat {
            // 38400 bauds, 8 bits, lecture permise : ce que montre un terminal ordinaire.
            modes: [ICRNL | IUTF8, OPOST | ONLCR, 0o277, ISIG | ICANON | ECHO | ECHOE | ECHOK | ECHOCTL | ECHOKE | IEXTEN],
            cc,
            lignes,
            colonnes,
            ligne: Vec::new(),
            entree: VecDeque::new(),
            sortie: VecDeque::new(),
            groupe: 0,
            session: 0,
        }),
        signal: Signal::new(),
        maitre: AtomicBool::new(true),
        programmes: AtomicU32::new(1),
        raccroche: AtomicBool::new(false),
        histoire: Verrou::new((0, Vec::new())),
    });
    (BoutTerminal { t: t.clone(), maitre: true }, BoutTerminal { t, maitre: false })
}

impl Etat {
    fn poser(&mut self, b: u8) {
        if b == b'\n' && self.modes[1] & OPOST != 0 && self.modes[1] & ONLCR != 0 {
            self.sortie.push_back(b'\r');
        }
        self.sortie.push_back(b);
    }

    /// L'écho d'un octet tapé (`^C` pour un caractère de contrôle).
    fn echo(&mut self, b: u8) {
        let l = self.modes[3];
        if l & ECHO == 0 {
            if b == b'\n' && l & ECHONL != 0 && l & ICANON != 0 {
                self.poser(b);
            }
            return;
        }
        if (b < 32 || b == 0x7F) && b != b'\n' && b != b'\t' && l & ECHOCTL != 0 {
            self.sortie.extend([b'^', b ^ 0x40]);
        } else {
            self.poser(b);
        }
    }

    /// Efface le dernier caractère de la ligne (tous ses octets en UTF-8), à l'écran aussi.
    fn effacer(&mut self) -> bool {
        let Some(mut b) = self.ligne.pop() else { return false };
        while self.modes[0] & IUTF8 != 0 && b & 0xC0 == 0x80 {
            let Some(x) = self.ligne.pop() else { break };
            b = x;
        }
        if self.modes[3] & ECHO != 0 && self.modes[3] & ECHOE != 0 {
            let cases = if (b < 32 || b == 0x7F) && b != b'\t' { 2 } else { 1 };
            for _ in 0..cases {
                self.sortie.extend(*b"\x08 \x08");
            }
        }
        true
    }

    /// Un octet tapé ; rend le signal à envoyer au groupe au premier plan, s'il en demande un.
    fn saisir(&mut self, mut b: u8) -> Option<u32> {
        let [i, _, _, l] = self.modes;
        if b == b'\r' {
            if i & IGNCR != 0 {
                return None;
            }
            if i & ICRNL != 0 {
                b = b'\n';
            }
        } else if b == b'\n' && i & INLCR != 0 {
            b = b'\r';
        }
        let est = |place: usize, cc: &[u8; 19]| cc[place] != 0 && cc[place] == b;
        if l & ISIG != 0 {
            for (place, s) in [(VINTR, 2), (VQUIT, 3), (VSUSP, linux::SIGTSTP)] {
                if est(place, &self.cc) {
                    if l & NOFLSH == 0 {
                        self.ligne.clear();
                        self.entree.clear();
                    }
                    self.echo(b);
                    return Some(s);
                }
            }
        }
        if l & ICANON == 0 {
            if self.entree.iter().map(Vec::len).sum::<usize>() >= SAISIE_MAX {
                return None;
            }
            self.echo(b);
            match self.entree.back_mut() {
                Some(x) if !x.is_empty() => x.push(b),
                _ => self.entree.push_back(alloc::vec![b]),
            }
            return None;
        }
        if est(VERASE, &self.cc) || b == 8 {
            self.effacer();
        } else if est(VKILL, &self.cc) {
            while self.effacer() {}
        } else if est(VWERASE, &self.cc) && l & IEXTEN != 0 {
            while self.ligne.last() == Some(&b' ') {
                self.effacer();
            }
            while self.ligne.last().is_some_and(|&x| x != b' ') {
                self.effacer();
            }
        } else if est(VEOF, &self.cc) {
            let x = core::mem::take(&mut self.ligne);
            self.entree.push_back(x);
        } else if b == b'\n' || est(VEOL, &self.cc) {
            self.echo(b);
            self.ligne.push(b);
            let x = core::mem::take(&mut self.ligne);
            self.entree.push_back(x);
        } else if self.ligne.len() < SAISIE_MAX - 1 {
            self.echo(b);
            self.ligne.push(b);
        }
        None
    }
}

impl Terminal {
    fn ouvert(&self) -> bool {
        self.maitre.load(Ordering::Acquire) && !self.raccroche.load(Ordering::Acquire)
    }

    /// Plus aucun programme à montrer.
    fn fini(&self) -> bool {
        self.programmes.load(Ordering::Acquire) == 0 || self.raccroche.load(Ordering::Acquire)
    }

    /// Le meneur de la session a fini : SIGHUP au groupe au premier plan, et le terminal se ferme des deux côtés
    /// (une tâche laissée en arrière-plan continue, sans lui).
    pub fn raccrocher(&self) {
        self.raccroche.store(true, Ordering::Release);
        let groupe = self.etat.prendre().groupe;
        linux::envoyer_groupe(groupe, 1);
        linux::envoyer_groupe(groupe, linux::SIGCONT);
        self.signal.signaler();
    }

    /// Le groupe au premier plan.
    pub fn premier(&self) -> u64 {
        self.etat.prendre().groupe
    }

    /// L'historique de la coquille et sa version.
    pub fn histoire(&self) -> (u32, Vec<u8>) {
        self.histoire.prendre().clone()
    }

    /// Remplace l'historique ; trop long, il perd ses plus vieilles lignes.
    pub fn poser_histoire(&self, d: &[u8]) {
        let trop = d.len().saturating_sub(appels::terminal::HISTOIRE_MAX);
        let debut = if trop == 0 { 0 } else { d[trop..].iter().position(|&b| b == b'\n').map_or(d.len(), |i| trop + i + 1) };
        let neuf = d[debut..].to_vec();
        let mut h = self.histoire.prendre();
        h.0 = h.0.wrapping_add(1) & 0x7FFF_FFFF;
        let ancien = core::mem::replace(&mut h.1, neuf);
        drop(h);
        drop(ancien);
    }

    /// Un bout de plus côté programme (`/dev/tty`).
    pub fn rouvrir(self: &Arc<Terminal>) -> BoutTerminal {
        self.programmes.fetch_add(1, Ordering::AcqRel);
        BoutTerminal { t: self.clone(), maitre: false }
    }

    /// Le programme lancé sur ce terminal : sa session, son groupe au premier plan.
    pub fn attacher(&self, pid: u64) {
        let mut e = self.etat.prendre();
        e.groupe = pid;
        e.session = pid;
    }

    /// Change la taille (SIGWINCH au groupe au premier plan si elle est autre).
    pub fn regler_taille(&self, colonnes: u16, lignes: u16) {
        let groupe = {
            let mut e = self.etat.prendre();
            if (e.colonnes, e.lignes) == (colonnes, lignes) {
                return;
            }
            (e.colonnes, e.lignes) = (colonnes, lignes);
            e.groupe
        };
        linux::envoyer_groupe(groupe, 28);
    }

    /// De quoi lire sans attendre (des octets, ou la fin), de quoi écrire, maître parti.
    pub fn pret(&self) -> (bool, bool, bool) {
        let e = self.etat.prendre();
        let ferme = !self.ouvert();
        (ferme || !e.entree.is_empty(), ferme || e.sortie.len() < SORTIE_MAX, ferme)
    }

    pub fn signal(&self) -> &Signal {
        &self.signal
    }
}

/// Des octets tapés au clavier (bout du maître).
pub fn taper(b: &BoutTerminal, octets: &[u8]) -> Result<(), i64> {
    let t = &b.t;
    if t.fini() {
        return Err(-EFERME);
    }
    for &o in octets {
        let (signal, groupe) = {
            let mut e = t.etat.prendre();
            (e.saisir(o), e.groupe)
        };
        if let Some(s) = signal {
            linux::envoyer_groupe(groupe, s);
        }
    }
    t.signal.signaler();
    Ok(())
}

/// Ce qu'il faut montrer (bout du maître), au plus `n` octets ; `None` si rien n'est venu dans le délai.
pub fn montrer(p: &Processus, b: &BoutTerminal, n: usize, delai_ms: u64) -> Result<Option<Vec<u8>>, i64> {
    let t = &b.t;
    let pret = || !t.etat.prendre().sortie.is_empty() || t.fini();
    if !attendre_sur(p, &t.signal, delai_ms, pret)? {
        return Ok(None);
    }
    let v: Vec<u8> = {
        let mut e = t.etat.prendre();
        let k = n.min(e.sortie.len());
        e.sortie.drain(..k).collect()
    };
    if v.is_empty() && n > 0 {
        return Err(-EFERME);
    }
    t.signal.signaler();
    Ok(Some(v))
}

/// `read` côté programme : une ligne (mode canonique) ou les octets venus (mode brut) ; vide à la fin.
pub fn lire(p: &Processus, b: &BoutTerminal, n: usize) -> Result<Vec<u8>, i64> {
    let t = &b.t;
    loop {
        let delai = {
            let mut e = t.etat.prendre();
            // En arrière-plan : arrêté (SIGTTIN), la lecture reprendra au premier plan.
            if e.groupe != 0 && linux::en_arriere_plan(p, e.session, e.groupe) {
                drop(e);
                return Err(linux::refuser_lecture(p));
            }
            if n == 0 {
                return Ok(Vec::new());
            }
            if let Some(mut x) = e.entree.pop_front() {
                if x.len() > n {
                    let reste = x.split_off(n);
                    e.entree.push_front(reste);
                }
                return Ok(x);
            }
            // Mode brut sans minimum : rend ce qu'il y a au bout de `VTIME` dixièmes de seconde.
            if e.modes[3] & ICANON == 0 && e.cc[VMIN] == 0 { u64::from(e.cc[VTIME]) * 100 } else { u64::MAX }
        };
        if !t.ouvert() {
            return Ok(Vec::new());
        }
        if !attendre_sur(p, &t.signal, delai, || !t.etat.prendre().entree.is_empty() || !t.ouvert())? {
            return Ok(Vec::new());
        }
    }
}

/// `write` côté programme.
pub fn ecrire(p: &Processus, b: &BoutTerminal, octets: &[u8]) -> Result<(), i64> {
    let t = &b.t;
    for morceau in octets.chunks(4096) {
        attendre_sur(p, &t.signal, u64::MAX, || t.etat.prendre().sortie.len() < SORTIE_MAX || !t.ouvert())?;
        if !t.ouvert() {
            return Err(-EFERME);
        }
        {
            let mut e = t.etat.prendre();
            for &o in morceau {
                e.poser(o);
            }
        }
        t.signal.signaler();
    }
    Ok(())
}

/// Ce qu'un `ioctl` de Linux demande à un terminal (les octets lus et écrits dans le programme sont l'affaire
/// de l'appelant).
pub enum Reponse {
    Rien,
    Octets(Vec<u8>),
}

/// Combien d'octets cet `ioctl` lit dans le programme, à l'adresse de son argument.
pub fn octets_lus(op: u64) -> usize {
    match op {
        0x5402..=0x5404 => TERMIOS,
        0x5410 => 4,
        0x5414 => 8,
        _ => 0,
    }
}

/// `ioctl` d'un terminal (`TCGETS`, `TCSETS`, `TIOCGWINSZ`, `TIOCSPGRP`…) ; `None` : inconnu.
pub fn ioctl(p: &Processus, t: &Arc<Terminal>, op: u64, arg: u64, d: &[u8]) -> Option<Reponse> {
    let mut e = t.etat.prendre();
    let mot = |v: u64| Some(Reponse::Octets((v as u32).to_le_bytes().to_vec()));
    match op {
        // TCGETS
        0x5401 => {
            let mut r = Vec::with_capacity(TERMIOS);
            for m in e.modes {
                r.extend(m.to_le_bytes());
            }
            r.push(0);
            r.extend(e.cc);
            Some(Reponse::Octets(r))
        }
        // TCSETS, TCSETSW, TCSETSF (oublie ce qui est tapé d'avance)
        0x5402..=0x5404 => {
            let avant = e.modes[3];
            for (i, m) in e.modes.iter_mut().enumerate() {
                *m = u32::from_le_bytes(d[4 * i..4 * i + 4].try_into().unwrap());
            }
            e.cc.copy_from_slice(&d[17..36]);
            if op == 0x5404 {
                e.ligne.clear();
                e.entree.clear();
            } else if avant & ICANON != 0 && e.modes[3] & ICANON == 0 && !e.ligne.is_empty() {
                // Une ligne commencée devient lisible en passant au mode brut.
                let x = core::mem::take(&mut e.ligne);
                e.entree.push_back(x);
            }
            drop(e);
            t.signal.signaler();
            Some(Reponse::Rien)
        }
        // TCSBRK, TCXONC, TCSBRKP
        0x5409 | 0x540A | 0x5425 => Some(Reponse::Rien),
        // TCFLSH : 0 l'entrée, 1 la sortie, 2 les deux
        0x540B => {
            if arg != 1 {
                e.ligne.clear();
                e.entree.clear();
            }
            if arg != 0 {
                e.sortie.clear();
            }
            Some(Reponse::Rien)
        }
        // TIOCSCTTY, TIOCNOTTY
        0x540E => {
            if e.session == 0 || e.session == linux::session(p) {
                e.session = linux::session(p);
                e.groupe = linux::groupe(p);
                drop(e);
                linux::poser_terminal(p, Some(t));
            }
            Some(Reponse::Rien)
        }
        0x5422 => {
            drop(e);
            linux::poser_terminal(p, None);
            Some(Reponse::Rien)
        }
        // TIOCGPGRP, TIOCSPGRP, TIOCGSID
        0x540F => mot(e.groupe),
        0x5410 => {
            e.groupe = u64::from(u32::from_le_bytes(d[..4].try_into().unwrap()));
            Some(Reponse::Rien)
        }
        0x5429 => mot(e.session),
        // TIOCOUTQ, FIONREAD
        0x5411 => mot(e.sortie.len() as u64),
        0x541B => mot(e.entree.iter().map(|x| x.len() as u64).sum()),
        // TIOCGWINSZ, TIOCSWINSZ
        0x5413 => {
            let mut r = Vec::new();
            for v in [e.lignes, e.colonnes, 0, 0] {
                r.extend(v.to_le_bytes());
            }
            Some(Reponse::Octets(r))
        }
        0x5414 => {
            let v = |i: usize| u16::from_le_bytes([d[i], d[i + 1]]);
            let (lignes, colonnes) = (v(0), v(2));
            drop(e);
            t.regler_taille(colonnes, lignes);
            Some(Reponse::Rien)
        }
        _ => None,
    }
}
