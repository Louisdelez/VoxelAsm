//! Le terminal : la coquille de Linux (le `sh` de busybox, d'Alpine) sur une machine du monde, sans machine
//! virtuelle. Le programme Linux est lancé par le système sur un vrai terminal (`voxel::terminal::ouvrir`) : il le
//! règle lui-même, donc la coquille édite sa ligne (flèches, historique, Tab), les éditeurs sont en plein écran,
//! Ctrl-C interrompt la commande en cours, Ctrl-Z la suspend (`fg`, `bg`), Ctrl-D finit l'entrée. Ce programme
//! ne fait qu'afficher ce qui arrive et envoyer les touches. Quand la coquille a fini, Entrée en relance une.
//! L'historique de la coquille est gardé dans la machine, chiffré dans le monde (`voxel::documents::retenir`).
//!
//! Avec l'argument `journal`, il note au journal les lignes qui s'affichent (et tape la commande qui le suit) ; avec `essai`, il tape en plus
//! lui-même une suite de commandes.

#![no_std]
#![no_main]

use voxel::contrat::{DROITS_TOUS, EDROIT, EVIDE, Entree};
use voxel::ecran::{self, Ecran, touches};
use voxel::terminal::{self, Maitre, Terminal};
use voxel::{documents, fichier, format, println, processus, temps};

voxel::principal!(principal);

const COLONNES: usize = 80;
const LIGNES: usize = 25;
const L: usize = COLONNES * 6 + 8;
const H: usize = 16 + LIGNES * 9 + 12;
const FOND: u32 = 0x101418;
const TEXTE: u32 = 0xD0E8D0;
const BANDEAU: u32 = 0x24483A;
const COQUILLE: &str = "/SYSTEME/LINUX/bin/busybox";

/// Un pas de l'essai.
enum Pas {
    /// L'invite revenue, tape ces octets.
    Taper(&'static str),
    /// Cette ligne est quelque part à l'écran (en entier), tape ces octets.
    Apres(&'static str, &'static str),
    /// Attend tant de millisecondes, tape ces octets.
    Dormir(u64, &'static str),
    /// Note au journal les lignes non vides de l'écran.
    Ecran(&'static str),
}

use Pas::{Apres, Dormir, Taper};

const ESSAI: &[Pas] = &[
    Taper("echo bonjour du terminal\r"),
    Taper("ls /bin | wc -l\r"),
    Taper("stty size; tty; echo genre $TERM\r"),
    // Édition de ligne : flèche à gauche, historique, complétion.
    Taper("echo edtion\x1B[D\x1B[D\x1B[D\x1B[Di\r"),
    Taper("echo rappel\r"),
    Taper("\x1B[A fait\r"),
    Taper("cat /etc/alpine-r\t\r"),
    // `/proc` : processus, mémoire, charge, processeurs.
    Taper("ps -o pid,ppid,stat,comm,args | grep -v grep | tail -n 5\r"),
    Taper("awk '{print \"champs \" NF \" \" $2 \" \" $3}' /proc/self/stat\r"),
    Taper("free | awk '/Mem/ {print \"memoire \" ($2 > 100000 && $3 > 0 && $4 > 0)}'\r"),
    Taper("cd /proc/self; pwd -P | grep -c '^/proc/[0-9]*$'; cd; echo \"coeurs $(nproc) $(grep -c ^processor /proc/cpuinfo)\"\r"),
    Taper("uptime | sed 's/.*load/charge/'\r"),
    Taper("sleep 20 & pidof sleep | wc -w; killall sleep; wait; pidof sleep || echo plus de sommeil\r"),
    Taper("n=0; while [ $n -lt 20000 ]; do n=$((n+1)); done; times | awk 'NR==1 {print \"calcul \" ($1 != \"0m0.00s\")}'\r"),
    Taper("top\r"),
    Dormir(2500, ""),
    Pas::Ecran("top"),
    Dormir(0, "q"),
    // `/tmp`, `/dev`, renommer, dates, liens.
    Taper("cd /tmp; df . | tail -n 1 | awk '{print \"tmp \" $1 \" \" ($4 > 1000)}'\r"),
    Taper("echo un > a; echo deux > b; mv a c; mv -f b c; cat c; ls | wc -l; mkdir d; mv c d/e; cat d/e; pwd\r"),
    Taper("ln -s d/e l; readlink l; cat l; touch -d '2020-02-29 12:34:56' d/e; ls -l d/e | awk '{print \"date \" $6 $7 $8}'\r"),
    Taper("mv d d/f || echo refuse; mv d g; cat g/../g/e; cp g/e h && cmp h g/e && echo copie; rm -r g h l; ls | wc -l\r"),
    Taper("ls / /dev | tr '\\n' ' '; echo; echo x > /dev/full || echo plein; echo tube | cat /dev/stdin; cd\r"),
    // Le volume du système garde ce qu'il a lu : un fichier réécrit est relu neuf, un fichier effacé n'est plus là.
    Taper("cd /SYSTEME; echo un > cache.txt; a=$(cat cache.txt); echo deux > cache.txt; b=$(cat cache.txt); rm cache.txt; cat cache.txt 2>/dev/null; echo \"cache $a $b $? $(ls /bin | wc -l)\"; cd\r"),
    Taper("tail -n 1 $HISTFILE\r"),
    // Ctrl-C, Ctrl-Z et le contrôle des tâches.
    Taper("sleep 30\r"),
    Dormir(1000, "\x03"),
    Taper("echo \"statut $?\"\r"),
    Taper("sleep 30\r"),
    Dormir(1000, "\x1A"),
    Taper("jobs; kill %1; kill -CONT %1; wait; echo suite\r"),
    Taper("sleep 2\r"),
    Dormir(500, "\x1A"),
    Taper("fg; echo \"repris $?\"\r"),
    Taper("sleep 30 & sleep 1; kill $!; wait $!; echo \"tue $?\"\r"),
    Taper("trap 'echo attrape' USR1; kill -USR1 $$; echo apres\r"),
    // Mode canonique : une ligne corrigée (effacement, Ctrl-W), puis la fin (Ctrl-D).
    Taper("cat | tr a-z A-Z\r"),
    Dormir(1000, "lu faux\x17ligne\x7Fe\r\x04"),
    // L'éditeur plein écran : écrire, corriger, enregistrer.
    Taper("vi /SYSTEME/ESSAIVI.TXT\r"),
    Apres("~", "ibonjour de vi\rdeuxieme ligne\x1B"),
    Dormir(500, "kx"),
    Dormir(500, ""),
    Pas::Ecran("vi"),
    Dormir(0, ":wq\r"),
    Taper("cat /SYSTEME/ESSAIVI.TXT; rm /SYSTEME/ESSAIVI.TXT; ls /SYSTEME/ESSAIVI.TXT\r"),
    // La page à page, l'autre écran, puis l'écran ordinaire retrouvé.
    Taper("seq 1 100 | less\r"),
    Apres("20", "G"),
    Apres("100", "q"),
    // Quitter en laissant une tâche suspendue : la coquille prévient, puis la tâche reçoit SIGHUP.
    Taper("sleep 30\r"),
    Dormir(1000, "\x1A"),
    Taper("exit 6\r"),
    Taper("exit 7\r"),
];

struct Machine {
    ecran: Option<Ecran>,
    t: Terminal,
    /// La coquille en cours : son terminal et son numéro.
    coquille: Option<(Maitre, u64)>,
    essai: bool,
    journal: bool,
    /// À taper à la première invite.
    a_taper: Option<&'static str>,
    /// La version de l'historique déjà rangée dans la machine.
    histoire: u32,
    etape: usize,
    depuis: u64,
    /// Quand le dernier octet est arrivé.
    recu: u64,
    change: bool,
}

fn principal() -> i32 {
    let arguments = processus::arguments().trim();
    let essai = arguments == "essai";
    let journal = arguments.strip_prefix("journal").map(str::trim);
    let mut m = Machine {
        ecran: ecran::ouvrir(L, H).ok(),
        t: Terminal::new(COLONNES, LIGNES),
        coquille: None,
        essai,
        journal: essai || journal.is_some(),
        a_taper: journal.filter(|c| !c.is_empty()),
        histoire: 0,
        etape: 0,
        depuis: temps::ns(),
        recu: 0,
        change: true,
    };
    m.demarrer();
    let mut tampon = voxel::vec![0u8; 16384];
    loop {
        m.lire(&mut tampon);
        while let Some(x) = ecran::entree(0) {
            m.touche(&x);
        }
        if let Some(x) = m.a_taper
            && m.calme()
            && m.invite()
            && let Some((c, _)) = m.coquille
        {
            let _ = c.taper(format!("{x}\r").as_bytes());
            m.a_taper = None;
        }
        if m.essai && !m.suivre_essai() {
            return i32::from(m.etape < ESSAI.len());
        }
        if m.change {
            m.change = false;
            m.dessiner();
        }
    }
}

impl Machine {
    fn demarrer(&mut self) {
        // L'historique d'avant (l'essai du démarrage n'a pas de monde à qui le demander).
        let histoire = if self.essai { None } else { documents::memoire().ok().filter(|h| !h.is_empty()) };
        // Le dossier personnel de son propriétaire, que la coquille trouvera en `/maison`.
        let maison = if self.essai { None } else { Some(fichier::dossier("/MAISON")) };
        if let Some(Ok(l)) = &maison {
            println!("terminal : dossier personnel, {} entrees", l.len());
        } else if maison.is_some() {
            println!("terminal : pas de dossier personnel");
            self.t.ecrire("Pas de dossier personnel (écran partagé, ou sans le droit « fichiers ») :\r\nce qui est écrit ici ne sera pas gardé.\r\n");
        }
        let lance = terminal::ouvrir(COLONNES, LIGNES).and_then(|(maitre, la)| {
            if let Some(h) = &histoire {
                let _ = maitre.poser_histoire(h);
            }
            let r = processus::lancer(COQUILLE, "sh -i", DROITS_TOUS, &[la, la, la]);
            terminal::fermer(la);
            if r.is_err() {
                maitre.fermer();
            }
            r.map(|pid| (maitre, pid))
        });
        match lance {
            Ok(x) => {
                println!("terminal : coquille lancee (processus {}), historique de {} lignes", x.1, histoire.map_or(0, |h| h.iter().filter(|b| **b == b'\n').count()));
                self.histoire = x.0.version_histoire();
                self.coquille = Some(x);
            }
            Err(x) => {
                println!("terminal : pas de coquille ({})", x);
                if x.0 == -EDROIT {
                    self.t.ecrire("Cet écran n'a pas le droit de lancer des programmes.\r\nVisez-le, touche G, puis 5 : « programmes ». Entrée : réessayer.\r\n");
                } else {
                    self.t.ecrire(&format!("Pas de coquille Linux ({}) : il faut {}.\r\n", x, COQUILLE));
                }
            }
        }
        self.change = true;
    }

    /// Ce qu'écrivent les programmes (attend un peu s'il n'y a rien) ; la fin quand plus aucun ne tient le
    /// terminal.
    fn lire(&mut self, tampon: &mut [u8]) {
        let Some((c, pid)) = self.coquille else {
            temps::dormir_ms(20);
            return;
        };
        let mut delai = 20;
        // Au plus quelques tampons d'un coup : l'écran et les touches passent aussi pendant un long défilement.
        for _ in 0..8 {
            match c.lire(tampon, delai) {
                Ok(n) => {
                    self.t.recevoir(&tampon[..n]);
                    self.recu = temps::ns();
                    self.change = true;
                    delai = 0;
                }
                Err(x) if x.0 == -EVIDE => {
                    self.ranger(c);
                    break;
                }
                Err(_) => {
                    self.ranger(c);
                    c.fermer();
                    let code = processus::attendre(pid).unwrap_or(-1);
                    println!("terminal : coquille finie, code {}", code);
                    self.t.ecrire(&format!("\r\n[coquille finie, code {} : Entrée pour en relancer une]\r\n", code));
                    self.coquille = None;
                    self.change = true;
                    break;
                }
            }
        }
        // Ce que le terminal répond (la place du curseur…).
        let r = core::mem::take(&mut self.t.reponses);
        if !r.is_empty() && self.coquille.is_some() {
            let _ = c.taper(&r);
        }
        let finies = core::mem::take(&mut self.t.finies);
        if self.journal {
            for l in finies {
                println!("terminal > {}", l.trim_end());
            }
        }
    }

    /// Range l'historique dans la machine, s'il a changé.
    fn ranger(&mut self, c: Maitre) {
        if self.essai || c.version_histoire() == self.histoire {
            return;
        }
        if let Ok((version, h)) = c.histoire() {
            self.histoire = version;
            if let Err(x) = documents::retenir(&h) {
                println!("terminal : historique pas garde ({})", x);
            }
        }
    }

    fn touche(&mut self, x: &Entree) {
        let Some(d) = self.t.octets_touche(x) else { return };
        match self.coquille {
            Some((c, _)) => {
                let _ = c.taper(&d);
            }
            None if x.usage == touches::ENTREE || x.usage == touches::ENTREE_PAVE => {
                self.t = Terminal::new(COLONNES, LIGNES);
                self.demarrer();
            }
            None => {}
        }
    }

    /// L'écran est calme : une coquille qui demande où est le curseur ne doit pas lire nos touches avant la réponse.
    fn calme(&self) -> bool {
        temps::ns() - self.recu >= 60_000_000
    }

    /// La coquille attend une commande : la ligne du curseur finit par l'invite.
    fn invite(&self) -> bool {
        self.t.x >= 2 && self.t.texte_ligne(self.t.y).ends_with(" #") && self.t.ligne.ends_with("# ")
    }

    /// L'essai : tape la suite quand sa condition est remplie ; faux quand tout est fait (ou bloqué).
    fn suivre_essai(&mut self) -> bool {
        let Some((c, _)) = self.coquille else {
            println!("terminal : essai fini");
            return false;
        };
        let attendu = (temps::ns() - self.depuis) / 1_000_000;
        if !self.calme() {
            return true;
        }
        let Some(pas) = ESSAI.get(self.etape) else { return attendu < 60_000 };
        let (pret, octets) = match *pas {
            // L'invite : la ligne du curseur, vide après elle.
            Pas::Taper(o) => (self.invite(), o),
            Pas::Apres(l, o) => ((0..LIGNES).any(|y| self.t.texte_ligne(y) == l), o),
            Pas::Dormir(ms, o) => (attendu >= ms, o),
            Pas::Ecran(nom) => {
                for y in 0..LIGNES {
                    let l = self.t.texte_ligne(y);
                    if !l.is_empty() && l != "~" {
                        println!("terminal | {} {} : {}", nom, y + 1, l);
                    }
                }
                (true, "")
            }
        };
        if !pret {
            if attendu > 60_000 {
                println!("terminal : essai bloque au pas {}, ecran :", self.etape);
                for y in 0..LIGNES {
                    println!("terminal | {} : {}", y + 1, self.t.texte_ligne(y));
                }
                c.fermer();
                return false;
            }
            return true;
        }
        if !octets.is_empty() {
            self.t.ligne.clear();
            let _ = c.taper(octets.as_bytes());
        }
        self.etape += 1;
        self.depuis = temps::ns();
        true
    }

    fn dessiner(&mut self) {
        let Some(e) = &mut self.ecran else { return };
        let etat = if self.coquille.is_some() { "COQUILLE LINUX" } else { "ARRETEE" };
        e.cadre(&format!("TERMINAL - {etat}"), "ECHAP : lacher l'ecran  CTRL+ECHAP : Echap pour le programme", FOND, BANDEAU);
        self.t.dessiner(e, 4, 16, TEXTE, self.coquille.is_some());
        e.montrer();
    }
}
