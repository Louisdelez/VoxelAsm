//! Le terminal : la coquille de Linux (le `sh` de busybox, d'Alpine) sur une machine du monde, sans machine
//! virtuelle. Le programme Linux est lancé par le système ; son entrée, sa sortie et ses erreurs sont un canal.
//! Le terminal édite la ligne (écho, effacement) et l'envoie à Entrée ; Ctrl-C interrompt la commande en cours
//! (SIGINT à tout son groupe : la commande, pas la coquille, qui le gère), Ctrl-D ferme l'entrée (la coquille
//! finit). Quand elle a fini, Entrée en relance une.
//!
//! Avec l'argument `essai`, il tape lui-même une suite de commandes et note au journal ce qui s'affiche ;
//! `@ctrl-c` interrompt la commande en cours.

#![no_std]
#![no_main]

use voxel::canal::{self, Canal};
use voxel::contrat::{DROITS_TOUS, EVIDE, Entree, SIGNAL_INTERRUPTION};
use voxel::ecran::{self, ENTREE_TOUCHE, Ecran, touches};
use voxel::terminal::Terminal;
use voxel::{String, Vec, format, println, processus, temps};

voxel::principal!(principal);

const COLONNES: usize = 80;
const LIGNES: usize = 25;
const L: usize = COLONNES * 6 + 8;
const H: usize = 16 + LIGNES * 9 + 12;
const FOND: u32 = 0x101418;
const TEXTE: u32 = 0xD0E8D0;
const BANDEAU: u32 = 0x24483A;
const COQUILLE: &str = "/SYSTEME/LINUX/bin/busybox";

/// Les commandes de l'essai (`@ctrl-c` : interrompre, une seconde après la commande précédente).
const ESSAI: [&str; 8] = [
    "echo bonjour du terminal",
    "ls /bin | wc -l",
    "sleep 30",
    "@ctrl-c",
    "echo \"statut $?\"",
    "sleep 30 & sleep 1; kill $!; wait $!; echo \"tue $?\"",
    "trap 'echo attrape' USR1; kill -USR1 $$; echo apres",
    "exit 7",
];

struct Machine {
    ecran: Option<Ecran>,
    t: Terminal,
    /// La coquille en cours : son canal et son numéro.
    coquille: Option<(Canal, u64)>,
    saisie: String,
    /// Une commande tourne (envoyée, l'invite pas encore revenue) : Ctrl-C est pour elle.
    occupe: bool,
    /// La dernière invite vue (réécrite après un Ctrl-C sur une ligne vide).
    invite: String,
    essai: bool,
    etape: usize,
    depuis: u64,
    change: bool,
}

fn principal() -> i32 {
    let essai = processus::arguments().trim() == "essai";
    let ecran = ecran::ouvrir(L, H).ok();
    let mut m = Machine {
        ecran,
        t: Terminal::new(COLONNES, LIGNES),
        coquille: None,
        saisie: String::new(),
        occupe: false,
        invite: String::new(),
        essai,
        etape: 0,
        depuis: temps::ns(),
        change: true,
    };
    m.demarrer();
    let mut tampon = voxel::vec![0u8; 4096];
    loop {
        m.lire(&mut tampon);
        if let Some(x) = ecran::entree(20) {
            m.touche(x);
            while let Some(x) = ecran::entree(0) {
                m.touche(x);
            }
        }
        if m.essai && !m.suivre_essai() {
            return 0;
        }
        if m.change {
            m.change = false;
            m.dessiner();
        }
    }
}

/// Une invite de la coquille : la ligne en cours finit par « # » ou « $ ».
fn est_invite(ligne: &str) -> bool {
    ligne.ends_with("# ") || ligne.ends_with("$ ")
}

impl Machine {
    fn demarrer(&mut self) {
        let lance = canal::canal().and_then(|(ici, la)| {
            let r = processus::lancer(COQUILLE, "sh -i", DROITS_TOUS, &[la.0, la.0, la.0]);
            la.fermer();
            r.map(|pid| (ici, pid))
        });
        match lance {
            Ok(x) => {
                println!("terminal : coquille lancee (processus {})", x.1);
                self.coquille = Some(x);
                self.occupe = true;
            }
            Err(x) => {
                println!("terminal : pas de coquille ({})", x);
                self.t.ecrire(&format!("Pas de coquille Linux ({}) : il faut {}.\r\n", x, COQUILLE));
            }
        }
        self.change = true;
    }

    /// Ce qu'écrit la coquille ; sa fin quand son canal se ferme.
    fn lire(&mut self, tampon: &mut [u8]) {
        let Some((c, pid)) = self.coquille else { return };
        loop {
            match c.recevoir(tampon, 0) {
                Ok(n) => {
                    self.t.recevoir(&tampon[..n]);
                    self.change = true;
                    if est_invite(&self.t.ligne) {
                        self.occupe = false;
                        self.invite = self.t.ligne.clone();
                    }
                }
                Err(x) if x.0 == -EVIDE => break,
                Err(_) => {
                    let code = processus::attendre(pid).unwrap_or(-1);
                    println!("terminal : coquille finie, code {}", code);
                    self.t.ecrire(&format!("\r\n[coquille finie, code {} : Entree pour en relancer une]\r\n", code));
                    c.fermer();
                    self.coquille = None;
                    self.change = true;
                    break;
                }
            }
        }
        if self.essai {
            for l in core::mem::take(&mut self.t.finies) {
                println!("terminal > {}", l.trim_end());
            }
        }
    }

    /// Envoie une ligne à la coquille (`affichee` : déjà à l'écran, tapée au clavier).
    fn envoyer(&mut self, ligne: &str, affichee: bool) {
        let Some((c, _)) = self.coquille else { return };
        if !affichee {
            self.t.ecrire(ligne);
        }
        self.t.ecrire("\r\n");
        let mut d = Vec::from(ligne.as_bytes());
        d.push(b'\n');
        let _ = c.envoyer(&d);
        self.occupe = true;
        self.change = true;
    }

    /// Ctrl-C : la commande en cours est interrompue ; sur une ligne en cours d'écriture, elle est effacée.
    fn interrompre(&mut self) {
        let Some((_, pid)) = self.coquille else { return };
        self.t.ecrire("^C\r\n");
        self.saisie.clear();
        if self.occupe {
            let _ = processus::envoyer_signal(pid, SIGNAL_INTERRUPTION);
        } else {
            let invite = self.invite.clone();
            self.t.ecrire(&invite);
        }
        self.change = true;
    }

    fn touche(&mut self, x: Entree) {
        if x.genre != ENTREE_TOUCHE || x.appuyee == 0 {
            return;
        }
        if self.coquille.is_none() {
            if x.usage == touches::ENTREE || x.usage == touches::ENTREE_PAVE {
                self.t = Terminal::new(COLONNES, LIGNES);
                self.demarrer();
            }
            return;
        }
        match x.usage {
            touches::ENTREE | touches::ENTREE_PAVE => {
                let ligne = core::mem::take(&mut self.saisie);
                self.envoyer(&ligne, true);
            }
            touches::EFFACER => {
                if self.saisie.pop().is_some() {
                    self.t.ecrire("\x08 \x08");
                }
            }
            _ => match char::from_u32(x.caractere) {
                Some('\u{3}') => self.interrompre(),
                Some('\u{4}') if self.saisie.is_empty() => {
                    // Ctrl-D : la coquille ne lira plus rien.
                    if let Some((c, _)) = self.coquille {
                        let _ = c.envoyer(b"");
                    }
                }
                Some(ch) if !ch.is_control() && self.saisie.len() < 512 => {
                    self.saisie.push(ch);
                    let mut b = [0u8; 4];
                    self.t.ecrire(ch.encode_utf8(&mut b));
                }
                _ => {}
            },
        }
        self.change = true;
    }

    /// L'essai : la commande suivante est tapée quand l'invite revient ; faux quand tout est fait.
    fn suivre_essai(&mut self) -> bool {
        if self.coquille.is_none() {
            println!("terminal : essai fini");
            return false;
        }
        let Some(&commande) = ESSAI.get(self.etape) else { return true };
        if commande == "@ctrl-c" {
            if temps::ns() - self.depuis < 1_000_000_000 {
                return true;
            }
            println!("terminal : ctrl-c envoye a la commande en cours");
            self.interrompre();
        } else {
            if self.occupe {
                if temps::ns() - self.depuis > 60_000_000_000 {
                    println!("terminal : l'invite ne revient pas apres « {} »", ESSAI[self.etape.saturating_sub(1)]);
                    return false;
                }
                return true;
            }
            self.envoyer(commande, false);
        }
        self.etape += 1;
        self.depuis = temps::ns();
        true
    }

    fn dessiner(&mut self) {
        let Some(e) = &mut self.ecran else { return };
        let etat = if self.coquille.is_some() { "COQUILLE LINUX" } else { "ARRETEE" };
        e.cadre(&format!("TERMINAL - {etat}"), "CTRL-C : interrompre  ECHAP : lacher l'ecran", FOND, BANDEAU);
        self.t.dessiner(e, 4, 16, TEXTE, self.coquille.is_some());
        e.montrer();
    }
}
