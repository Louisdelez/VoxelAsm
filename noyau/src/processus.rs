//! Les processus : des programmes (ELF 64 bits, x86-64) lancés en mode utilisateur (anneau 3), chacun dans son
//! espace mémoire ([`Espace`]), avec ses fils, ses objets (fichiers, canaux, mémoires partagées, sortie), ses
//! droits et ses signaux. Un programme qui fait une faute n'arrête que lui-même.
//!
//! Le contrat avec les programmes (numéros des appels, erreurs, droits, signaux) est dans la caisse `appels`.
//!
//! Fin d'un processus : `quitter`, un signal non géré, ou la fin de son dernier fil. Les autres fils le voient en
//! revenant vers le programme ([`avant_retour`], au plus tard au tic suivant de la minuterie) ou au bout de leur
//! attente (les attentes du noyau se font par tranches de 100 ms). Le dernier fil ferme les objets ; l'espace
//! mémoire est rendu quand la dernière tâche qui le tenait est détruite (son cœur a déjà changé de tables).

extern crate alloc;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};

use appels::*;

use crate::espace::{Espace, Partage};
use crate::fat::{self, Volume};
use crate::interruptions::{Cadre, NOMS_EXCEPTIONS};
use crate::memoire::PAGE;
use crate::taches::{self, Exclusif, Signal};
use crate::verrou::Verrou;
use crate::{cpu, horloge, memoire, rtc, stockage};

mod linux;
mod proc;
mod terminal;
pub mod maison;
mod tmp;
mod vif;

/// Pile du fil principal : 256 Kio sous cette adresse.
const PILE_HAUT: u64 = 0x7FFF_FFF0_0000;
const PILE_PAGES: u64 = 64;
/// Parent d'un processus dont le parent est parti : personne ne l'attendra.
const ORPHELIN: u64 = u64::MAX;
const OBJETS_MAX: usize = 256;

type R = Result<i64, i64>;

// --- Objets -----------------------------------------------------------------------------------------------------

#[derive(Clone)]
enum Objet {
    /// Entrée (rien pour l'instant), sortie et erreurs : le journal du système.
    Entree,
    Sortie,
    Fichier(Arc<Exclusif<Fichier>>),
    Canal(Arc<Bout>),
    Partage(Arc<Partage>),
    /// Une prise réseau (connexion ou écouteur TCP, prise UDP).
    Prise(Arc<Prise>),
    /// Un autre système dans une machine virtuelle.
    Caisson(Arc<crate::hyperviseur::linux::Caisson>),
    /// Un dossier ouvert par un programme Linux (ses entrées, pour `getdents64`).
    Dossier(Arc<Exclusif<linux::Dossier>>),
    /// Un bout de tube (`pipe` des programmes Linux).
    Tube(Arc<linux::BoutTube>),
    /// Une prise réseau (`socket` des programmes Linux).
    PriseLx(Arc<linux::prises::PriseLx>),
    /// `epoll` et `eventfd` des programmes Linux.
    Epoll(Arc<linux::epoll::Epoll>),
    Evenement(Arc<linux::epoll::Evenement>),
    /// `/dev/null`, `/dev/zero`, `/dev/urandom` des programmes Linux.
    Special(linux::Special),
    /// Un bout de terminal.
    Terminal(Arc<terminal::BoutTerminal>),
}

/// L'appel `CAISSON` : démarrer Linux, lire et taper sur sa console, répondre à ses demandes de fichiers.
fn appel_caisson(a: [u64; 6], p: &Processus, e: &Espace) -> R {
    use crate::hyperviseur::linux;
    if a[0] == caisson::DEMARRER {
        exiger(p, DROIT_LIRE)?;
        if crate::hyperviseur::genre().is_none() {
            return Err(-EVIRTUALISATION);
        }
        let mio = a[1];
        if !(64..=2048).contains(&mio) || a[3] > 256 || a[4] > caisson::DISQUE_MAX_MIO {
            return Err(-EINVALIDE);
        }
        let plus = texte(e, a[2], a[3])?;
        if plus.bytes().any(|c| !(c.is_ascii_graphic() || c == b' ')) {
            return Err(-EINVALIDE);
        }
        let (Some(image), Some(initrd)) = (linux::fichier("/SYSTEME/CAISSON/LINUX.BIN"), linux::fichier("/SYSTEME/CAISSON/INITRD.IMG"))
        else {
            return Err(-EINTROUVABLE);
        };
        let ligne = alloc::format!("{} {}", linux::LIGNE_BASE, plus);
        // Le réseau (une carte branchée sur le pont) si le programme y a droit.
        let reseau = p.droits & DROIT_RESEAU != 0;
        let disque = (a[4] > 0).then_some(a[4] << 20);
        let c = linux::demarrer(image, initrd, ligne, mio << 20, false, reseau, disque).map_err(|x| {
            journal!("Caisson : processus {} : Linux ne demarre pas ({})\n", p.pid, x);
            -EMEMOIRE
        })?;
        journal!(
            "Caisson : processus {} ({}) : Linux demarre ({} Mio, {}, disque de {} Mio)\n",
            p.pid,
            p.nom,
            mio,
            if c.reseau { "reseau branche" } else { "sans reseau" },
            a[4]
        );
        return p.ajouter(Objet::Caisson(Arc::new(c)));
    }
    let Objet::Caisson(c) = p.objet(a[1])? else { return Err(-EOBJET) };
    let console = &c.console;
    match a[0] {
        caisson::LIRE => {
            // Une demande du disque réveille aussi le programme (il n'aura alors rien à lire).
            let disque = || c.disque.as_ref().is_some_and(|d| d.en_attente());
            let pret = || !console.sortie.prendre().is_empty() || console.fini.load(Ordering::Acquire) || disque();
            if !attendre_sur(p, &console.signal, a[4], pret)? {
                return Err(-EVIDE);
            }
            if console.sortie.prendre().is_empty() && !console.fini.load(Ordering::Acquire) {
                return Err(-EVIDE);
            }
            let d: Vec<u8> = {
                let mut s = console.sortie.prendre();
                let n = s.len().min(a[3] as usize).min(65536);
                s.drain(..n).collect()
            };
            if d.is_empty() {
                return Err(-EFERME);
            }
            if !e.ecrire(a[2], &d) {
                return Err(-EINVALIDE);
            }
            Ok(d.len() as i64)
        }
        caisson::TAPER => {
            if a[3] > 4096 {
                return Err(-ETROP);
            }
            let mut d = vec![0; a[3] as usize];
            if !e.lire(a[2], &mut d) {
                return Err(-EINVALIDE);
            }
            console.taper(&d);
            Ok(0)
        }
        caisson::DEMANDE => {
            let r = console.echange.prendre().prendre(a[3] as usize);
            match r {
                Ok(d) => {
                    if !e.ecrire(a[2], &d) {
                        return Err(-EINVALIDE);
                    }
                    Ok(d.len() as i64)
                }
                Err(0) => Err(-EVIDE),
                Err(_) => Err(-ETROP),
            }
        }
        caisson::REPONDRE => {
            if a[3] as usize > caisson::ECHANGE_MAX {
                return Err(-ETROP);
            }
            let mut d = vec![0; a[3] as usize];
            if !e.lire(a[2], &mut d) {
                return Err(-EINVALIDE);
            }
            if console.echange.prendre().repondre(d) { Ok(0) } else { Err(-EVIDE) }
        }
        caisson::ETAT => Ok(i64::from(console.fini.load(Ordering::Acquire))),
        caisson::DISQUE_DEMANDE => {
            let Some(d) = &c.disque else { return Err(-EVIDE) };
            match d.prendre(a[3] as usize) {
                Ok(x) => {
                    if !e.ecrire(a[2], &x) {
                        return Err(-EINVALIDE);
                    }
                    Ok(x.len() as i64)
                }
                Err(0) => Err(-EVIDE),
                Err(_) => Err(-ETROP),
            }
        }
        caisson::ECRAN => {
            if a[3] as usize != caisson::ECRAN_OCTETS {
                return Err(-EINVALIDE);
            }
            let mut x = vec![0; caisson::ECRAN_OCTETS];
            if !c.image(&mut x) || !e.ecrire(a[2], &x) {
                return Err(-EINVALIDE);
            }
            Ok(0)
        }
        caisson::CLAVIER => {
            if a[3] > 256 {
                return Err(-ETROP);
            }
            let mut d = vec![0; a[3] as usize];
            if !e.lire(a[2], &mut d) {
                return Err(-EINVALIDE);
            }
            console.clavier.prendre().extend(d);
            Ok(0)
        }
        caisson::DISQUE_FINIR => {
            let Some(d) = &c.disque else { return Err(-EINVALIDE) };
            if a[3] < 5 || a[3] as usize > 5 + (2 << 20) {
                return Err(-EINVALIDE);
            }
            let mut x = vec![0; a[3] as usize];
            if !e.lire(a[2], &mut x) {
                return Err(-EINVALIDE);
            }
            let id = u32::from_le_bytes(x[..4].try_into().unwrap());
            let ok = x[4] != 0;
            x.drain(..5);
            d.finir(id, ok, x);
            Ok(0)
        }
        _ => Err(-EINVALIDE),
    }
}

use crate::reseau::{GenrePrise, Prise, erreur_reseau, pile};

fn prise(p: &Processus, n: u64, genre: GenrePrise) -> Result<Arc<Prise>, i64> {
    match p.objet(n)? {
        Objet::Prise(x) if x.genre == genre => Ok(x),
        _ => Err(-EOBJET),
    }
}

/// Lit une connexion TCP : attend des octets (au plus `delai_ms`), ou la fin (0).
fn lire_tcp(p: &Processus, e: &Espace, x: &Prise, adresse: u64, n: usize, delai_ms: u64) -> R {
    let id = x.id;
    if !attendre_sur(p, &crate::reseau::CHANGE, delai_ms, || crate::reseau::avec(|r| r.tcp_lisible(id)).unwrap_or(true))? {
        return Err(-EVIDE);
    }
    let mut b = vec![0u8; n.min(65536)];
    let k = pile(|r| r.tcp_lire(id, &mut b))?;
    if !e.ecrire(adresse, &b[..k]) {
        return Err(-EINVALIDE);
    }
    Ok(k as i64)
}

/// Écrit sur une connexion TCP : attend la place qu'il faut dans le tampon d'émission.
fn ecrire_tcp(p: &Processus, x: &Prise, d: &[u8]) -> R {
    let id = x.id;
    let mut fait = 0;
    while fait < d.len() {
        fait += pile(|r| r.tcp_envoyer(id, &d[fait..]))?;
        if fait < d.len() {
            attendre_sur(p, &crate::reseau::CHANGE, 100, || crate::reseau::avec(|r| r.tcp_place(id) > 0 || r.tcp_erreur(id).is_some()).unwrap_or(true))?;
        }
    }
    Ok(d.len() as i64)
}

/// Les appels du réseau (droit DROIT_RESEAU).
fn appel_reseau(n: u64, a: [u64; 6], p: &Arc<Processus>, e: &Espace) -> R {
    use appels::reseau::{ip_vers_nombre, nombre_vers_ip};
    use ::reseau::tcp::Etat;
    exiger(p, DROIT_RESEAU)?;
    let signal = &crate::reseau::CHANGE;
    match n {
        RESEAU_ETAT => {
            let s = crate::reseau::etat().ok_or(-ERESEAU)?;
            let o = unsafe { core::slice::from_raw_parts((&raw const s).cast::<u8>(), size_of::<appels::reseau::EtatReseau>()) };
            if !e.ecrire(a[0], o) {
                return Err(-EINVALIDE);
            }
            Ok(0)
        }
        RESOUDRE => {
            let nom = texte(e, a[0], a[1])?;
            if !crate::reseau::present() {
                return Err(-ERESEAU);
            }
            crate::reseau::resoudre(&nom, a[2]).map(|ip| ip_vers_nombre(ip) as i64).map_err(erreur_reseau)
        }
        CONNECTER => {
            let id = pile(|r| r.tcp_connecter(nombre_vers_ip(a[0]), a[1] as u16))?;
            let x = Arc::new(Prise { id, genre: GenrePrise::Tcp });
            let en_cours = |r: &mut ::reseau::Pile| matches!(r.tcp_etat(id), Some(Etat::SynEnvoye | Etat::SynRecu));
            attendre_sur(p, signal, a[2], || crate::reseau::avec(|r| !en_cours(r)).unwrap_or(true))?;
            match crate::reseau::avec(|r| (r.tcp_etat(id), r.tcp_erreur(id))) {
                Some((Some(Etat::Etabli | Etat::AttenteFermeture), _)) => p.ajouter(Objet::Prise(x)),
                Some((_, Some(err))) => Err(erreur_reseau(err)),
                _ => Err(-EDELAI),
            }
        }
        ECOUTER => {
            let id = pile(|r| r.tcp_ecouter(a[0] as u16))?;
            p.ajouter(Objet::Prise(Arc::new(Prise { id, genre: GenrePrise::Ecouteur })))
        }
        ACCEPTER => {
            let x = prise(p, a[0], GenrePrise::Ecouteur)?;
            let id = x.id;
            if !attendre_sur(p, signal, a[1], || crate::reseau::avec(|r| r.tcp_peut_accepter(id)).unwrap_or(true))? {
                return Err(-EVIDE);
            }
            let c = pile(|r| r.tcp_accepter(id))?.ok_or(-EVIDE)?;
            p.ajouter(Objet::Prise(Arc::new(Prise { id: c, genre: GenrePrise::Tcp })))
        }
        UDP_OUVRIR => {
            let id = pile(|r| r.udp_ouvrir(a[0] as u16))?;
            p.ajouter(Objet::Prise(Arc::new(Prise { id, genre: GenrePrise::Udp })))
        }
        UDP_ENVOYER => {
            let x = prise(p, a[0], GenrePrise::Udp)?;
            if a[4] > 1472 {
                return Err(-ETROP);
            }
            let mut d = vec![0u8; a[4] as usize];
            if !e.lire(a[3], &mut d) {
                return Err(-EINVALIDE);
            }
            pile(|r| r.udp_envoyer(x.id, nombre_vers_ip(a[1]), a[2] as u16, &d)).map(|_| 0)
        }
        UDP_RECEVOIR => {
            let x = prise(p, a[0], GenrePrise::Udp)?;
            let id = x.id;
            if !attendre_sur(p, signal, a[3], || crate::reseau::avec(|r| r.udp_attend(id)).unwrap_or(true))? {
                return Err(-EVIDE);
            }
            let (ip, port, d) = pile(|r| r.udp_recevoir(id))?.ok_or(-EVIDE)?;
            if !e.ecrire(a[1], &d[..d.len().min(a[2] as usize)]) {
                return Err(-EINVALIDE);
            }
            if a[4] != 0 && !e.ecrire(a[4], &((ip_vers_nombre(ip) << 16) | u64::from(port)).to_le_bytes()) {
                return Err(-EINVALIDE);
            }
            Ok(d.len() as i64)
        }
        ECHO => {
            let id = pile(|r| r.echo(nombre_vers_ip(a[0])))?;
            let mut rtt = None;
            attendre_sur(p, signal, a[1], || {
                rtt = crate::reseau::avec(|r| r.echo_resultat(id)).flatten();
                rtt.is_some()
            })?;
            crate::reseau::avec(|r| r.echo_oublier(id));
            rtt.map(|x| x as i64).ok_or(-EDELAI)
        }
        _ => Err(-EINCONNU),
    }
}

/// Où s'écrit un fichier ouvert.
enum Vers {
    Volume(Arc<Volume>),
    /// L'historique de la coquille d'un terminal.
    Histoire(Arc<terminal::Terminal>),
    /// Nulle part (`/proc`).
    Rien,
}

struct Fichier {
    vers: Vers,
    chemin: String,
    donnees: Vec<u8>,
    position: usize,
    ecriture: bool,
    modifie: bool,
}

impl Fichier {
    /// Écrit le contenu à sa place, s'il a changé.
    fn enregistrer(&mut self) -> Result<(), i64> {
        if !core::mem::take(&mut self.modifie) {
            return Ok(());
        }
        match &self.vers {
            Vers::Volume(v) => v.ecrire(&self.chemin, &self.donnees).map_err(|e| {
                journal!("Fichier {} : non écrit ({:?})\n", self.chemin, e);
                erreur_fat(e)
            }),
            Vers::Histoire(t) => {
                t.poser_histoire(&self.donnees);
                Ok(())
            }
            Vers::Rien => Ok(()),
        }
    }
}

impl Drop for Fichier {
    fn drop(&mut self) {
        // Le contenu est écrit à la fermeture (dernière copie de l'objet).
        let _ = self.enregistrer();
        linux::verrous::fin_ouverture(self);
    }
}

/// Un canal : deux files de messages, une par sens.
struct Canal {
    files: [Verrou<VecDeque<Vec<u8>>>; 2],
    ouverts: [AtomicBool; 2],
    signal: Signal,
}

/// Un bout d'un canal ; le bout se ferme quand plus personne ne le tient.
struct Bout {
    canal: Arc<Canal>,
    cote: usize,
    /// Lu par un programme Linux (un flot d'octets) : la fin d'un message pas encore lue.
    reste: Verrou<VecDeque<u8>>,
}

impl Drop for Bout {
    fn drop(&mut self) {
        self.canal.ouverts[self.cote].store(false, Ordering::Release);
        self.canal.signal.signaler();
    }
}

// --- Processus --------------------------------------------------------------------------------------------------

pub struct Processus {
    pub pid: u64,
    pub nom: String,
    parent: AtomicU64,
    pub droits: u32,
    /// Les droits déjà refusés une fois (notés au journal de sécurité).
    refus: AtomicU32,
    espace: Verrou<Option<Arc<Espace>>>,
    objets: Verrou<Vec<Option<Objet>>>,
    pub fils: AtomicU32,
    mourant: AtomicBool,
    pub fini: AtomicBool,
    code: AtomicI64,
    signaux: AtomicU32,
    gestionnaires: [AtomicU64; SIGNAUX as usize],
    fin: Signal,
    ligne: Verrou<String>,
    pub pages: AtomicU64,
    /// Image du programme (appel `ecran`) : mémoire, largeur, hauteur ; et le numéro de la dernière montrée.
    /// Son image : mémoire partagée avec le monde, largeur, hauteur, adresse chez le programme.
    ecran: Verrou<Option<(Arc<Partage>, u32, u32, u64)>>,
    images: AtomicU64,
    /// Entrées données par le monde (écran pris en main).
    entrees: Verrou<VecDeque<Entree>>,
    signal_entrees: Signal,
    /// Son du programme, pris par le monde ([`prendre_son`]).
    son: Verrou<VecDeque<[i16; 2]>>,
    signal_son: Signal,
    /// Demandes au monde (appel `MONDE`) : (numéro, octets), et réponses (numéro → statut, octets).
    demandes: Verrou<VecDeque<(u64, Vec<u8>)>>,
    reponses: Verrou<BTreeMap<u64, (i64, Vec<u8>)>>,
    signal_reponses: Signal,
    prochaine_demande: AtomicU64,
    /// Un programme Linux : ses appels système sont ceux de Linux ([`linux`]).
    linux: Option<linux::Linux>,
    /// La maison de l'habitant pour qui il tourne (dossier personnel).
    maison: Option<Arc<maison::Maison>>,
    /// Signalé quand un de ses enfants finit (`wait4` de Linux).
    signal_enfants: Signal,
    /// Son temps de calcul et celui de ses enfants attendus (ns) ; quand il a été lancé.
    pub temps: AtomicU64,
    temps_enfants: AtomicU64,
    debut: u64,
}

impl Processus {
    pub fn mourant(&self) -> bool {
        self.mourant.load(Ordering::Acquire)
    }

    /// Le processus doit finir avec ce code (le premier donné compte).
    fn mourir(&self, code: i64) {
        if !self.mourant.swap(true, Ordering::AcqRel) {
            self.code.store(code, Ordering::Release);
        }
    }

    fn objet(&self, n: u64) -> Result<Objet, i64> {
        self.objets.prendre().get(n as usize).and_then(|o| o.clone()).ok_or(-EOBJET)
    }

    fn ajouter(&self, o: Objet) -> R {
        let mut t = self.objets.prendre();
        if let Some(i) = t.iter().position(|x| x.is_none()) {
            t[i] = Some(o);
            return Ok(i as i64);
        }
        if t.len() >= OBJETS_MAX {
            return Err(-ETROP);
        }
        t.push(Some(o));
        Ok(t.len() as i64 - 1)
    }

}

static PROCESSUS: Verrou<BTreeMap<u64, Arc<Processus>>> = Verrou::new(BTreeMap::new());
static PROCHAIN_PID: AtomicU64 = AtomicU64::new(1);
/// Dernières lignes écrites par les programmes (pour l'écran).
static RECENTES: Verrou<VecDeque<String>> = Verrou::new(VecDeque::new());
static LANCES: AtomicU64 = AtomicU64::new(0);
static ARRETES: AtomicU64 = AtomicU64::new(0);

fn chercher(pid: u64) -> Option<Arc<Processus>> {
    PROCESSUS.prendre().get(&pid).cloned()
}

/// (processus en vie, lancés depuis le démarrage, arrêtés par une faute ou un signal)
pub fn bilan() -> (usize, u64, u64) {
    let vivants = PROCESSUS.prendre().values().filter(|p| !p.fini.load(Ordering::Relaxed)).count();
    (vivants, LANCES.load(Ordering::Relaxed), ARRETES.load(Ordering::Relaxed))
}

/// Les processus en vie : (numéro, nom, fils, pages).
pub fn liste() -> Vec<(u64, String, u32, u64)> {
    PROCESSUS
        .prendre()
        .values()
        .filter(|p| !p.fini.load(Ordering::Relaxed))
        .map(|p| (p.pid, p.nom.clone(), p.fils.load(Ordering::Relaxed), p.pages.load(Ordering::Relaxed)))
        .collect()
}

pub fn recentes() -> Vec<String> {
    RECENTES.prendre().iter().cloned().collect()
}

fn processus_courant() -> Arc<Processus> {
    taches::courante().processus.clone().expect("appel système hors d'un programme")
}

// --- Lancement --------------------------------------------------------------------------------------------------

/// Volume et chemin : `NOM:/chemin` (volume nommé), `#N:/chemin` (le volume de la partition N, des disques du
/// noyau) ou `/chemin` (volume de démarrage ; `/SYSTEME` et `/RELEVE` : les emplacements du système).
pub fn resoudre(chemin: &str) -> Result<(Arc<Volume>, String), i64> {
    if let Some((nom, reste)) = chemin.split_once(':')
        && !nom.contains('/')
    {
        if let Some(n) = nom.strip_prefix('#') {
            let n = n.parse::<u32>().map_err(|_| -EINVALIDE)?;
            return Ok((stockage::volume_de(n).ok_or(-EINTROUVABLE)?, String::from(reste)));
        }
        let v = stockage::volume(nom).ok_or(-EINTROUVABLE)?;
        return Ok((v, String::from(reste)));
    }
    let chemin = crate::systeme::traduire(chemin).ok_or(-EINTROUVABLE)?;
    Ok((stockage::demarrage().ok_or(-EINTROUVABLE)?, chemin))
}

/// Ce qui suit `/MAISON` dans le chemin que donne un programme du système.
fn sous_maison(chemin: &str) -> Option<&str> {
    let c = chemin.strip_prefix('/')?;
    let (premier, _) = c.split_once('/').unwrap_or((c, ""));
    premier.eq_ignore_ascii_case("MAISON").then(|| &c[premier.len()..])
}

/// De même pour un chemin demandé par ce programme : `/tmp` pour un programme Linux, et la maison de son habitant.
fn resoudre_pour(p: &Processus, chemin: &str) -> Result<(Arc<Volume>, String), i64> {
    let dans_maison = if p.linux.is_some() { linux::sous_maison(chemin) } else { sous_maison(chemin) };
    if let Some(reste) = dans_maison {
        let v = p.maison.as_ref().ok_or(-EINTROUVABLE)?.volume(p)?;
        return Ok((v, String::from(if reste.is_empty() { "/" } else { reste })));
    }
    if let Some(l) = &p.linux
        && let Some(reste) = linux::sous_tmp(chemin)
    {
        return Ok((l.famille.tmp()?, String::from(if reste.is_empty() { "/" } else { reste })));
    }
    resoudre(chemin)
}

pub fn erreur_fat(e: fat::Erreur) -> i64 {
    -match e {
        fat::Erreur::Introuvable => EINTROUVABLE,
        fat::Erreur::Existe => EEXISTE,
        fat::Erreur::DossierNonVide => ENONVIDE,
        fat::Erreur::PasUnDossier | fat::Erreur::EstUnDossier | fat::Erreur::NomInvalide => EINVALIDE,
        fat::Erreur::Plein => EPLEIN,
        fat::Erreur::Abime | fat::Erreur::Disque(_) => EDISQUE,
    }
}

fn u16_(d: &[u8], i: usize) -> u64 {
    u64::from(u16::from_le_bytes([d[i], d[i + 1]]))
}
fn u32_(d: &[u8], i: usize) -> u64 {
    u64::from(u32::from_le_bytes(d[i..i + 4].try_into().unwrap()))
}
fn u64_(d: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(d[i..i + 8].try_into().unwrap())
}

/// Charge les segments d'un ELF dans `espace` ; rend l'adresse d'entrée.
fn charger_elf(espace: &Espace, d: &[u8]) -> Result<u64, i64> {
    let invalide = -EPROGRAMME;
    if d.len() < 64 || &d[0..4] != b"\x7FELF" || d[4] != 2 || d[5] != 1 || u16_(d, 16) != 2 || u16_(d, 18) != 0x3E {
        return Err(invalide);
    }
    let entree = u64_(d, 24);
    let (phoff, phentsize, phnum) = (u64_(d, 32) as usize, u16_(d, 54) as usize, u16_(d, 56) as usize);
    if phentsize < 56 || phoff.checked_add(phentsize * phnum).is_none_or(|f| f > d.len()) {
        return Err(invalide);
    }
    let mut charge = false;
    for i in 0..phnum {
        let h = &d[phoff + i * phentsize..];
        if u32_(h, 0) != 1 {
            continue; // seulement PT_LOAD
        }
        let drapeaux = u32_(h, 4);
        let (offset, vaddr, filesz, memsz) = (u64_(h, 8), u64_(h, 16), u64_(h, 32), u64_(h, 40));
        if memsz == 0 {
            continue;
        }
        if filesz > memsz
            || offset.checked_add(filesz).is_none_or(|f| f > d.len() as u64)
            || vaddr < DEBUT_PROGRAMME
            || vaddr.checked_add(memsz).is_none_or(|f| f > 0x1000_0000_0000)
        {
            return Err(invalide);
        }
        let debut = vaddr & !(PAGE - 1);
        let pages = (vaddr + memsz - debut).div_ceil(PAGE);
        espace.projeter_fixe(debut, pages, drapeaux & 2 != 0, drapeaux & 1 != 0).ok_or(-EMEMOIRE)?;
        if !espace.ecrire_charge(vaddr, &d[offset as usize..(offset + filesz) as usize]) {
            return Err(invalide);
        }
        charge = true;
    }
    if !charge || entree < DEBUT_PROGRAMME {
        return Err(invalide);
    }
    Ok(entree)
}

/// Lance le programme `chemin` (ELF) avec ces arguments et ces droits ; `objets` sont transmis (numéros 3, 4…).
fn lancer(chemin: &str, arguments: &str, droits: u32, parent: u64, objets: Vec<Objet>, maison: Option<Arc<maison::Maison>>) -> R {
    let (volume, fichier) = resoudre(chemin)?;
    let donnees = volume.lire(&fichier).map_err(erreur_fat)?;
    let espace = Espace::new().ok_or(-EMEMOIRE)?;
    let nom = fichier.rsplit('/').next().unwrap_or(&fichier);
    let nom = String::from(nom.strip_suffix(".ELF").or_else(|| nom.strip_suffix(".elf")).unwrap_or(nom)).to_lowercase();
    if arguments.len() > 16384 {
        return Err(-ETROP);
    }
    let (entree, pile, depart, linux) = if linux::est_linux(&donnees) {
        let sur_terminal = matches!(objets.first(), Some(Objet::Terminal(_)));
        let (entree, pile, l) = linux::charger(droits, &espace, &donnees, chemin, &nom, arguments, sur_terminal, maison.is_some())?;
        (entree, pile, [0; 2], Some(l))
    } else {
        let entree = charger_elf(&espace, &donnees)?;
        // Pile du fil principal, avec les arguments en haut.
        espace.projeter_fixe(PILE_HAUT - PILE_PAGES * PAGE, PILE_PAGES, true, false).ok_or(-EMEMOIRE)?;
        let args = arguments.as_bytes();
        let adresse_args = (PILE_HAUT - args.len() as u64 - 1) & !15;
        espace.ecrire(adresse_args, args);
        let pile = adresse_args - 16 - 8; // comme après un `call` (adresse de retour nulle)
        (entree, pile, [adresse_args, args.len() as u64], None)
    };
    drop(donnees);
    let mut table = vec![Some(Objet::Entree), Some(Objet::Sortie), Some(Objet::Sortie)];
    let transmis = objets.len() as u64;
    for (i, o) in objets.into_iter().enumerate() {
        // Un programme Linux reçoit les trois premiers comme entrée, sortie et erreurs.
        if linux.is_some() && i < 3 {
            table[i] = Some(o);
        } else {
            table.push(Some(o));
        }
    }
    let p = creer(nom, parent, droits, &espace, table, linux, maison);
    // Lancé sur un terminal : il est le sien, et lui au premier plan.
    if p.linux.is_some()
        && let Ok(Objet::Terminal(b)) = p.objet(0)
        && !b.maitre
    {
        b.t.attacher(p.pid);
        linux::poser_terminal(&p, Some(&b.t));
    }
    journal!(
        "Processus {} : {} lancé{}, {} Kio, droits {:#x}, entrée {:#x}\n",
        p.pid,
        p.nom,
        if p.linux.is_some() { " (programme Linux)" } else { "" },
        espace.pages.load(Ordering::Relaxed) * 4,
        droits,
        entree
    );
    let pid = p.pid;
    let depart = if p.linux.is_some() { [0; 3] } else { [depart[0], depart[1], transmis] };
    taches::lancer_fil(p, espace, entree, pile, depart);
    Ok(pid as i64)
}

/// Un processus neuf (un fil compté, à lancer par l'appelant), inscrit dans la table des processus.
fn creer(
    nom: String,
    parent: u64,
    droits: u32,
    espace: &Arc<Espace>,
    table: Vec<Option<Objet>>,
    linux: Option<linux::Linux>,
    maison: Option<Arc<maison::Maison>>,
) -> Arc<Processus> {
    let pid = PROCHAIN_PID.fetch_add(1, Ordering::Relaxed);
    let p = Arc::new(Processus {
        pid,
        nom,
        parent: AtomicU64::new(parent),
        droits,
        refus: AtomicU32::new(0),
        espace: Verrou::new(Some(espace.clone())),
        objets: Verrou::new(table),
        fils: AtomicU32::new(1),
        mourant: AtomicBool::new(false),
        fini: AtomicBool::new(false),
        code: AtomicI64::new(0),
        signaux: AtomicU32::new(0),
        gestionnaires: [const { AtomicU64::new(0) }; SIGNAUX as usize],
        fin: Signal::new(),
        ligne: Verrou::new(String::new()),
        pages: AtomicU64::new(0),
        ecran: Verrou::new(None),
        images: AtomicU64::new(0),
        entrees: Verrou::new(VecDeque::new()),
        signal_entrees: Signal::new(),
        son: Verrou::new(VecDeque::new()),
        signal_son: Signal::new(),
        demandes: Verrou::new(VecDeque::new()),
        reponses: Verrou::new(BTreeMap::new()),
        signal_reponses: Signal::new(),
        prochaine_demande: AtomicU64::new(1),
        linux,
        maison,
        signal_enfants: Signal::new(),
        temps: AtomicU64::new(0),
        temps_enfants: AtomicU64::new(0),
        debut: horloge::ns(),
    });
    p.pages.store(espace.pages.load(Ordering::Relaxed), Ordering::Relaxed);
    PROCESSUS.prendre().insert(pid, p.clone());
    LANCES.fetch_add(1, Ordering::Relaxed);
    p
}

/// Lancé par le noyau ou le monde (parent 0) ; `habitant` : celui dont il voit la maison (vide : aucune).
pub fn lancer_programme(chemin: &str, arguments: &str, droits: u32, habitant: &str) -> Result<u64, i64> {
    lancer(chemin, arguments, droits, 0, Vec::new(), maison::de(habitant)).map(|p| p as u64)
}

/// État d'un processus lancé par le noyau (ou par le monde) : `None` s'il est inconnu, `Some(None)` en marche,
/// `Some(Some(code))` fini (il est alors oublié).
pub fn etat(pid: u64) -> Option<Option<i64>> {
    let p = chercher(pid)?;
    if !p.fini.load(Ordering::Acquire) {
        return Some(None);
    }
    PROCESSUS.prendre().remove(&pid);
    Some(Some(p.code.load(Ordering::Acquire)))
}

/// Arrête un processus (signal « tuer »).
pub fn arreter(pid: u64) -> bool {
    match chercher(pid).filter(|c| !c.fini.load(Ordering::Acquire)) {
        Some(c) => {
            envoyer_signal(&c, SIGNAL_TUER);
            true
        }
        None => false,
    }
}

/// L'image d'un programme : (largeur, hauteur, numéro de la dernière montrée). Les pixels sont copiés dans
/// `sortie` (au moins largeur × hauteur) seulement si ce numéro n'est pas `deja`.
pub fn image(pid: u64, deja: u64, sortie: &mut [u32]) -> Option<(u32, u32, u64)> {
    let p = chercher(pid)?;
    let e = p.ecran.prendre();
    let (m, l, h, _) = e.as_ref()?;
    let numero = p.images.load(Ordering::Acquire);
    let n = (*l as usize) * (*h as usize);
    if numero != deja && sortie.len() >= n {
        let par_page = (PAGE / 4) as usize;
        for (i, &c) in m.cadres.iter().enumerate() {
            let debut = i * par_page;
            if debut >= n {
                break;
            }
            let k = par_page.min(n - debut);
            let source = memoire::ptr::<u32>(c);
            unsafe { core::ptr::copy_nonoverlapping(source, sortie[debut..].as_mut_ptr(), k) };
        }
    }
    Some((*l, *h, numero))
}

/// Donne une entrée (clavier, souris) à un programme.
pub fn donner_entree(pid: u64, x: Entree) -> bool {
    let Some(p) = chercher(pid).filter(|c| !c.fini.load(Ordering::Acquire)) else { return false };
    let mut f = p.entrees.prendre();
    if f.len() >= 256 {
        f.pop_front();
    }
    f.push_back(x);
    drop(f);
    p.signal_entrees.signaler();
    true
}

/// La plus ancienne demande au monde d'un programme : copiée si elle tient dans `tampon` (et retirée). Rend
/// (taille, numéro) ; `None` s'il n'y en a pas.
pub fn prendre_demande(pid: u64, tampon: &mut [u8]) -> Option<(usize, u64)> {
    let p = chercher(pid).filter(|c| !c.fini.load(Ordering::Acquire))?;
    let mut f = p.demandes.prendre();
    let (id, d) = f.front()?;
    let r = (d.len(), *id);
    if d.len() <= tampon.len() {
        tampon[..d.len()].copy_from_slice(d);
        f.pop_front();
    }
    Some(r)
}

/// La réponse du monde à la demande `id`.
pub fn repondre(pid: u64, id: u64, statut: i64, octets: &[u8]) -> bool {
    let Some(p) = chercher(pid).filter(|c| !c.fini.load(Ordering::Acquire)) else { return false };
    p.reponses.prendre().insert(id, (statut, octets.to_vec()));
    p.signal_reponses.signaler();
    true
}

/// Prend jusqu'à `sortie.len()` trames du son d'un programme ; rend le nombre prises (`None` : pas en marche).
pub fn prendre_son(pid: u64, sortie: &mut [[i16; 2]]) -> Option<usize> {
    let p = chercher(pid).filter(|c| !c.fini.load(Ordering::Acquire))?;
    let mut f = p.son.prendre();
    let n = sortie.len().min(f.len());
    for (s, x) in sortie.iter_mut().zip(f.drain(..n)) {
        *s = x;
    }
    drop(f);
    if n > 0 {
        p.signal_son.signaler();
    }
    Some(n)
}

/// Attend la fin d'un processus lancé par le noyau ; rend son code.
pub fn attendre(pid: u64) -> Option<i64> {
    let p = chercher(pid)?;
    while !p.fini.load(Ordering::Acquire) {
        p.fin.attendre_que(1000, || p.fini.load(Ordering::Acquire));
    }
    PROCESSUS.prendre().remove(&pid);
    Some(p.code.load(Ordering::Acquire))
}

// --- Fins -------------------------------------------------------------------------------------------------------

/// Rendu par un appel système qui doit finir le fil : le fil finit une fois sorti de l'appel ([`terminer`]).
const FIN_DU_FIL: i64 = i64::MIN;

/// Fin du fil qui appelle ; le dernier fil termine le processus. Ne revient pas : rien de ce que tiennent les
/// fonctions appelantes n'est rendu, d'où `p` pris par valeur, et l'appel fait d'aussi haut que possible (une
/// copie d'`Arc` oubliée plus bas garderait l'espace du processus pour toujours).
fn terminer(p: Arc<Processus>) -> ! {
    cpu::permettre_interruptions();
    if p.fils.fetch_sub(1, Ordering::AcqRel) == 1 {
        finir_processus(&p);
    }
    drop(p);
    taches::finir()
}

fn finir_processus(p: &Arc<Processus>) {
    vider_ligne(p);
    // Les objets sont fermés ici, dans une tâche (les fichiers sont écrits).
    let objets = core::mem::take(&mut *p.objets.prendre());
    drop(objets);
    if let Some(e) = p.espace.prendre().as_ref() {
        p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
    }
    *p.espace.prendre() = None;
    let code = p.code.load(Ordering::Acquire);
    if code >= FIN_PAR_SIGNAL && code < FIN_PAR_SIGNAL + i64::from(SIGNAUX) {
        let s = (code - FIN_PAR_SIGNAL) as u32;
        journal!("Processus {} : {} arrêté par le signal {} ({})\n", p.pid, p.nom, s, nom_signal(s));
    } else {
        journal!("Processus {} : {} fini, code {}\n", p.pid, p.nom, code);
    }
    let mut t = PROCESSUS.prendre();
    // Ses enfants finis sont oubliés ; les autres le seront à leur fin.
    let enfants: Vec<u64> = t.values().filter(|e| e.parent.load(Ordering::Relaxed) == p.pid).map(|e| e.pid).collect();
    let mut laisses = Vec::new();
    for pid in enfants {
        if t[&pid].fini.load(Ordering::Acquire) {
            t.remove(&pid);
        } else {
            t[&pid].parent.store(ORPHELIN, Ordering::Relaxed);
            laisses.push(t[&pid].clone());
        }
    }
    let parent = p.parent.load(Ordering::Relaxed);
    let attendu = parent == 0 || t.get(&parent).is_some_and(|x| !x.fini.load(Ordering::Acquire));
    if !attendu {
        t.remove(&p.pid);
    }
    p.fini.store(true, Ordering::Release);
    let parent = t.get(&parent).cloned();
    drop(t);
    linux::fin(p, &laisses);
    p.fin.signaler();
    if let Some(x) = parent {
        if x.linux.is_some() {
            linux::envoyer(&x, linux::SIGCHLD);
        }
        x.signal_enfants.signaler();
    }
}

// --- Sortie -----------------------------------------------------------------------------------------------------

fn sortie_ligne(p: &Processus, ligne: &str) {
    journal!("[{}] {}\n", p.nom, ligne);
    let mut r = RECENTES.prendre();
    if r.len() >= 6 {
        r.pop_front();
    }
    r.push_back(alloc::format!("{} : {}", p.nom, ligne));
}

fn sortie(p: &Processus, octets: &[u8]) {
    let texte = String::from_utf8_lossy(octets);
    let mut l = p.ligne.prendre();
    for c in texte.chars() {
        if c == '\n' || l.len() >= 200 {
            let ligne = core::mem::take(&mut *l);
            drop(l);
            sortie_ligne(p, &ligne);
            l = p.ligne.prendre();
            if c == '\n' {
                continue;
            }
        }
        l.push(c);
    }
}

fn vider_ligne(p: &Processus) {
    let ligne = core::mem::take(&mut *p.ligne.prendre());
    if !ligne.is_empty() {
        sortie_ligne(p, &ligne);
    }
}

// --- Signaux et fautes ------------------------------------------------------------------------------------------

/// Juste avant de revenir dans un programme : fin demandée, signal en attente.
pub fn avant_retour(cadre: &mut Cadre) {
    let t = taches::courante();
    let Some(p) = t.processus.clone() else { return };
    if p.mourant() {
        terminer(p);
    }
    if p.linux.is_some() {
        if linux::livrer(cadre, &p) {
            terminer(p);
        }
        return;
    }
    let en_attente = p.signaux.load(Ordering::Acquire) & !t.masque.load(Ordering::Relaxed);
    if en_attente != 0 {
        let s = en_attente.trailing_zeros();
        if p.signaux.fetch_and(!(1 << s), Ordering::AcqRel) & (1 << s) != 0 && donner_signal(&p, cadre, s, 0, false) {
            terminer(p);
        }
    }
}

/// Donne le signal `s` au fil qui tourne (`faute` : venu d'une exception, qu'on ne peut pas ignorer) ; vrai si
/// le processus doit finir (à l'appelant de [`terminer`] le fil).
fn donner_signal(p: &Processus, cadre: &mut Cadre, s: u32, adresse: u64, faute: bool) -> bool {
    let t = taches::courante();
    let g = p.gestionnaires[s as usize].load(Ordering::Acquire);
    if g == 1 && !faute {
        return false;
    }
    let deja = t.masque.load(Ordering::Relaxed) & (1 << s) != 0;
    if g <= 1 || deja {
        ARRETES.fetch_add(1, Ordering::Relaxed);
        p.mourir(FIN_PAR_SIGNAL + i64::from(s));
        return true;
    }
    // Le contexte sur la pile du fil (sous la zone rouge de 128 octets), puis le gestionnaire.
    let ctx = Contexte {
        r15: cadre.r15,
        r14: cadre.r14,
        r13: cadre.r13,
        r12: cadre.r12,
        r11: cadre.r11,
        r10: cadre.r10,
        r9: cadre.r9,
        r8: cadre.r8,
        rbp: cadre.rbp,
        rdi: cadre.rdi,
        rsi: cadre.rsi,
        rdx: cadre.rdx,
        rcx: cadre.rcx,
        rbx: cadre.rbx,
        rax: cadre.rax,
        rip: cadre.rip,
        rflags: cadre.rflags,
        rsp: cadre.rsp,
        signal: u64::from(s),
        adresse,
        flottants: Flottants::default(),
    };
    let mut ctx = ctx;
    // Les registres flottants du fil sont ceux du processeur (le noyau n'y touche pas).
    unsafe { core::arch::asm!("fxsave64 [{}]", in(reg) &raw mut ctx.flottants, options(nostack)) };
    let taille = core::mem::size_of::<Contexte>() as u64;
    let place = (cadre.rsp.wrapping_sub(128 + taille)) & !15;
    let octets = unsafe { core::slice::from_raw_parts((&raw const ctx).cast::<u8>(), taille as usize) };
    let espace = t.espace.clone().unwrap();
    if !espace.ecrire(place, octets) || !espace.ecrire(place - 8, &0u64.to_le_bytes()) {
        ARRETES.fetch_add(1, Ordering::Relaxed);
        p.mourir(FIN_PAR_SIGNAL + i64::from(s));
        return true;
    }
    t.masque.fetch_or(1 << s, Ordering::Relaxed);
    cadre.rip = g;
    cadre.rdi = u64::from(s);
    cadre.rsi = place;
    cadre.rsp = place - 8;
    cadre.rflags = 0x202;
    false
}

/// Exception venue d'un programme : un signal pour lui (arrêt s'il ne le gère pas).
pub fn faute(cadre: &mut Cadre) {
    let v = cadre.vecteur as usize;
    let p = processus_courant();
    let s = match v {
        0 | 4 | 5 | 16 | 19 => SIGNAL_CALCUL,
        1 | 3 | 6 | 7 => SIGNAL_INSTRUCTION,
        _ => SIGNAL_MEMOIRE,
    };
    let adresse = if v == 14 { cpu::cr2() } else { 0 };
    if let Some(l) = &p.linux {
        l.fin_par(linux::signal_linux(s));
    }
    journal!(
        "Processus {} : {} : exception {} ({}) à {:#x}, adresse {:#x}, code {:#x}\n",
        p.pid,
        p.nom,
        v,
        NOMS_EXCEPTIONS[v],
        cadre.rip,
        adresse,
        cadre.code
    );
    if donner_signal(&p, cadre, s, adresse, true) {
        terminer(p);
    }
}

fn envoyer_signal(cible: &Processus, s: u32) {
    if s == SIGNAL_TUER {
        if let Some(l) = &cible.linux {
            l.fin_par(9);
        }
        ARRETES.fetch_add(1, Ordering::Relaxed);
        cible.mourir(FIN_PAR_SIGNAL + i64::from(s));
    } else {
        cible.signaux.fetch_or(1 << s, Ordering::AcqRel);
    }
}

// --- Attentes ---------------------------------------------------------------------------------------------------

/// Attend `condition` sur `signal` au plus `delai_ms`, par tranches de 100 ms pour voir si le processus doit
/// finir. `Ok(true)` : condition vraie ; `Ok(false)` : délai écoulé.
fn attendre_sur(p: &Processus, signal: &Signal, delai_ms: u64, mut condition: impl FnMut() -> bool) -> Result<bool, i64> {
    let fin = horloge::ns().saturating_add(delai_ms.saturating_mul(1_000_000));
    loop {
        if p.mourant() {
            return Err(-EPROCESSUS);
        }
        if p.linux.as_ref().is_some_and(linux::interrompu) {
            return Err(linux::EINTERROMPU);
        }
        let reste = fin.saturating_sub(horloge::ns()) / 1_000_000;
        if signal.attendre_que(reste.min(100), &mut condition) {
            return Ok(true);
        }
        if horloge::ns() >= fin {
            return Ok(false);
        }
    }
}

/// Attentes sur une adresse : un signal par seau.
static SEAUX: [Signal; 64] = [const { Signal::new() }; 64];

fn index_seau(phys: u64) -> usize {
    ((phys >> 2) as usize).wrapping_mul(0x9E37_79B9) >> 26 & 63
}

fn seau(phys: u64) -> &'static Signal {
    &SEAUX[index_seau(phys)]
}

// --- Appels système ---------------------------------------------------------------------------------------------

fn texte(e: &Espace, adresse: u64, n: u64) -> Result<String, i64> {
    if n > 4096 {
        return Err(-ETROP);
    }
    let mut b = vec![0; n as usize];
    if !e.lire(adresse, &mut b) {
        return Err(-EINVALIDE);
    }
    String::from_utf8(b).map_err(|_| -EINVALIDE)
}

/// Le droit `droit`, ou `EDROIT` (le premier refus de chaque droit est noté pour le journal de sécurité).
fn exiger(p: &Processus, droit: u32) -> Result<(), i64> {
    if p.droits & droit == droit {
        return Ok(());
    }
    if p.refus.fetch_or(droit, Ordering::Relaxed) & droit == 0 {
        journal!("Securite : processus {} ({}) : droit {:#x} refuse\n", p.pid, p.nom, droit);
        crate::monde::noter_refus(p.pid, &p.nom, droit);
    }
    Err(-EDROIT)
}

/// Appel système (`cadre.rax` : numéro ; résultat rendu dans `cadre.rax`). Les interruptions sont permises
/// pendant l'appel.
pub fn appel(cadre: &mut Cadre) {
    cpu::permettre_interruptions();
    let p = processus_courant();
    if p.linux.is_some() {
        if linux::appel(cadre, &p) {
            terminer(p);
        }
        return;
    }
    drop(p);
    let n = cadre.rax;
    let r = match n {
        RETOUR_SIGNAL => {
            if retour_signal(cadre) {
                terminer(processus_courant());
            }
            return;
        }
        _ => executer(n, [cadre.rdi, cadre.rsi, cadre.rdx, cadre.r10, cadre.r8, cadre.r9]),
    };
    if r == Err(FIN_DU_FIL) {
        terminer(processus_courant());
    }
    cadre.rax = match r {
        Ok(v) => v as u64,
        Err(e) => e as u64,
    };
}

/// Retour d'un gestionnaire de signal ; vrai si le processus doit finir (contexte illisible).
fn retour_signal(cadre: &mut Cadre) -> bool {
    let t = taches::courante();
    let p = processus_courant();
    let mut ctx = Contexte::default();
    let octets = unsafe { core::slice::from_raw_parts_mut((&raw mut ctx).cast::<u8>(), core::mem::size_of::<Contexte>()) };
    if !t.espace.as_ref().unwrap().lire(cadre.rdi, octets) || ctx.rip >= FIN_UTILISATEUR || ctx.signal >= u64::from(SIGNAUX) {
        ARRETES.fetch_add(1, Ordering::Relaxed);
        p.mourir(FIN_PAR_SIGNAL + i64::from(SIGNAL_MEMOIRE));
        return true;
    }
    t.masque.fetch_and(!(1 << ctx.signal), Ordering::Relaxed);
    // MXCSR sans les bits réservés (sinon `fxrstor` ferait une faute dans le noyau).
    let mxcsr = u32::from_le_bytes(ctx.flottants.0[24..28].try_into().unwrap()) & masque_mxcsr();
    ctx.flottants.0[24..28].copy_from_slice(&mxcsr.to_le_bytes());
    unsafe { core::arch::asm!("fxrstor64 [{}]", in(reg) &raw const ctx.flottants, options(nostack, readonly)) };
    cadre.r15 = ctx.r15;
    cadre.r14 = ctx.r14;
    cadre.r13 = ctx.r13;
    cadre.r12 = ctx.r12;
    cadre.r11 = ctx.r11;
    cadre.r10 = ctx.r10;
    cadre.r9 = ctx.r9;
    cadre.r8 = ctx.r8;
    cadre.rbp = ctx.rbp;
    cadre.rdi = ctx.rdi;
    cadre.rsi = ctx.rsi;
    cadre.rdx = ctx.rdx;
    cadre.rcx = ctx.rcx;
    cadre.rbx = ctx.rbx;
    cadre.rax = ctx.rax;
    cadre.rip = ctx.rip;
    cadre.rsp = ctx.rsp;
    // Drapeaux du calcul et direction seulement ; interruptions toujours permises.
    cadre.rflags = (ctx.rflags & 0xCD5) | 0x202;
    false
}

/// Bits de MXCSR que ce processeur accepte.
fn masque_mxcsr() -> u32 {
    static MASQUE: AtomicU32 = AtomicU32::new(0);
    let m = MASQUE.load(Ordering::Relaxed);
    if m != 0 {
        return m;
    }
    let mut f = Flottants::default();
    unsafe { core::arch::asm!("fxsave64 [{}]", in(reg) &raw mut f, options(nostack)) };
    let m = match u32::from_le_bytes(f.0[28..32].try_into().unwrap()) {
        0 => 0xFFBF,
        m => m,
    };
    MASQUE.store(m, Ordering::Relaxed);
    m
}

/// Écrit `b` dans un objet (sortie, fichier, canal, connexion TCP) ; rend le nombre d'octets écrits.
fn ecrire_objet(p: &Processus, o: Objet, b: Vec<u8>) -> R {
    let n = b.len();
    match o {
        Objet::Sortie => {
            sortie(p, &b);
            Ok(n as i64)
        }
        Objet::Fichier(f) => {
            let mut f = f.prendre();
            if !f.ecriture {
                return Err(-EDROIT);
            }
            let pos = f.position;
            if f.donnees.len() < pos + n {
                // Un volume en mémoire plein : dit tout de suite, pas seulement à la fermeture.
                if let Vers::Volume(v) = &f.vers {
                    v.assez(pos + n).map_err(erreur_fat)?;
                }
                f.donnees.resize(pos + n, 0);
            }
            f.donnees[pos..pos + n].copy_from_slice(&b);
            f.position += n;
            f.modifie = true;
            Ok(n as i64)
        }
        Objet::Canal(b2) => envoyer(p, &b2, b).map(|_| n as i64),
        Objet::Terminal(t) if t.maitre => terminal::taper(&t, &b).map(|_| n as i64),
        Objet::Terminal(t) => terminal::ecrire(p, &t, &b).map(|_| n as i64),
        Objet::Prise(x) if x.genre == GenrePrise::Tcp => ecrire_tcp(p, &x, &b),
        _ => Err(-EOBJET),
    }
}

/// Ferme un objet sorti de la table ; un fichier est écrit (dernière copie), et l'erreur se voit.
fn fermer_objet(o: Objet) -> Result<(), i64> {
    match &o {
        Objet::Fichier(f) if Arc::strong_count(f) == 1 => f.prendre().enregistrer(),
        _ => Ok(()),
    }
}

/// Lit au plus `n` octets d'un objet vers `adresse` (entrée : rien ; fichier ; canal ou connexion TCP : attend).
fn lire_objet(p: &Processus, e: &Espace, o: Objet, adresse: u64, n: usize) -> R {
    match o {
        Objet::Entree => Ok(0),
        Objet::Fichier(f) => {
            let mut f = f.prendre();
            let pos = f.position.min(f.donnees.len());
            let k = n.min(f.donnees.len() - pos);
            if !e.ecrire(adresse, &f.donnees[pos..pos + k]) {
                return Err(-EINVALIDE);
            }
            f.position = pos + k;
            Ok(k as i64)
        }
        Objet::Canal(b) => recevoir(p, e, &b, adresse, n, u64::MAX),
        Objet::Terminal(t) if t.maitre => recevoir_terminal(p, e, &t, adresse, n, u64::MAX),
        Objet::Terminal(t) => {
            let v = terminal::lire(p, &t, n.min(1 << 16))?;
            if e.ecrire(adresse, &v) { Ok(v.len() as i64) } else { Err(-EINVALIDE) }
        }
        Objet::Prise(x) if x.genre == GenrePrise::Tcp => lire_tcp(p, e, &x, adresse, n, u64::MAX),
        _ => Err(-EOBJET),
    }
}

/// Ouvre un fichier (`mode` : `LECTURE`, `ECRITURE` qui le vide, `AJOUT`) ; rend l'objet.
fn ouvrir_fichier(p: &Processus, chemin: &str, mode: u64) -> Result<Objet, i64> {
    exiger(p, if mode == LECTURE { DROIT_LIRE } else { DROIT_ECRIRE })?;
    let (volume, chemin) = resoudre_pour(p, chemin)?;
    let donnees = match mode {
        LECTURE => volume.lire(&chemin).map_err(erreur_fat)?,
        ECRITURE => Vec::new(),
        AJOUT => match volume.lire(&chemin) {
            Ok(d) => d,
            Err(fat::Erreur::Introuvable) => Vec::new(),
            Err(x) => return Err(erreur_fat(x)),
        },
        _ => return Err(-EINVALIDE),
    };
    let position = if mode == AJOUT { donnees.len() } else { 0 };
    let f = Fichier { vers: Vers::Volume(volume), chemin, donnees, position, ecriture: mode != LECTURE, modifie: mode == ECRITURE };
    Ok(Objet::Fichier(Arc::new(Exclusif::new(f))))
}

fn executer(n: u64, a: [u64; 6]) -> R {
    let t = taches::courante();
    let p = processus_courant();
    let e = t.espace.clone().unwrap();
    match n {
        QUITTER => {
            p.mourir(a[0] as i64);
            Err(FIN_DU_FIL)
        }
        ECRIRE => {
            let n = a[2].min(1 << 20) as usize;
            let mut b = vec![0; n];
            if !e.lire(a[1], &mut b) {
                return Err(-EINVALIDE);
            }
            ecrire_objet(&p, p.objet(a[0])?, b)
        }
        LIRE => lire_objet(&p, &e, p.objet(a[0])?, a[1], a[2].min(1 << 20) as usize),
        OUVRIR => {
            let chemin = texte(&e, a[0], a[1])?;
            let o = ouvrir_fichier(&p, &chemin, a[2])?;
            p.ajouter(o)
        }
        FERMER => {
            let o = p.objets.prendre().get_mut(a[0] as usize).and_then(|o| o.take());
            match o {
                Some(o) => fermer_objet(o).map(|_| 0),
                None => Err(-EOBJET),
            }
        }
        CEDER => {
            taches::ceder();
            Ok(0)
        }
        DORMIR => {
            let fin = horloge::ns().saturating_add(a[0].saturating_mul(1_000_000));
            while horloge::ns() < fin && !p.mourant() {
                taches::dormir_ms(((fin - horloge::ns()) / 1_000_000).clamp(1, 100));
            }
            Ok(0)
        }
        TEMPS => Ok(horloge::ns() as i64),
        DATE => date_unix().ok_or(-EINCONNU),
        PROJETER => {
            let v = e.reserver(a[0], None).ok_or(-EMEMOIRE)?;
            p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
            Ok(v as i64)
        }
        RETIRER => {
            if e.retirer(a[0], a[1]) {
                p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
                Ok(0)
            } else {
                Err(-EINVALIDE)
            }
        }
        LANCER => {
            exiger(&p, DROIT_LANCER)?;
            let chemin = texte(&e, a[0], a[1])?;
            let arguments = texte(&e, a[2], a[3])?;
            let mut objets = Vec::new();
            if a[5] != 0 {
                for i in 0..17 {
                    let o = e.lire_u32(a[5] + 4 * i).ok_or(-EINVALIDE)?;
                    if o == u32::MAX {
                        break;
                    }
                    if i == 16 {
                        return Err(-ETROP);
                    }
                    objets.push(p.objet(u64::from(o))?);
                }
            }
            lancer(&chemin, &arguments, a[4] as u32 & p.droits, p.pid, objets, p.maison.clone())
        }
        ATTENDRE => {
            let c = chercher(a[0]).filter(|c| c.parent.load(Ordering::Relaxed) == p.pid).ok_or(-EPROCESSUS)?;
            attendre_sur(&p, &c.fin, u64::MAX, || c.fini.load(Ordering::Acquire))?;
            PROCESSUS.prendre().remove(&c.pid);
            Ok(c.code.load(Ordering::Acquire))
        }
        NUMERO => Ok(p.pid as i64),
        FIL_NUMERO => Ok(t.id as i64),
        FIL => {
            if a[0] < DEBUT_PROGRAMME || a[0] >= FIN_UTILISATEUR || a[1] >= FIN_UTILISATEUR {
                return Err(-EINVALIDE);
            }
            p.fils.fetch_add(1, Ordering::AcqRel);
            Ok(taches::lancer_fil(p.clone(), e, a[0], a[1], [a[2], 0, 0]) as i64)
        }
        FIN_FIL => Err(FIN_DU_FIL),
        GERER_SIGNAL => {
            let s = a[0] as u32;
            if s == 0 || s >= SIGNAUX || s == SIGNAL_TUER || (a[1] > 1 && a[1] >= FIN_UTILISATEUR) {
                return Err(-EINVALIDE);
            }
            Ok(p.gestionnaires[s as usize].swap(a[1], Ordering::AcqRel) as i64)
        }
        ENVOYER_SIGNAL => {
            let s = a[1] as u32;
            if s == 0 || s >= SIGNAUX {
                return Err(-EINVALIDE);
            }
            let c = chercher(a[0]).filter(|c| !c.fini.load(Ordering::Acquire)).ok_or(-EPROCESSUS)?;
            if c.pid != p.pid && c.parent.load(Ordering::Relaxed) != p.pid {
                exiger(&p, DROIT_SIGNAUX)?;
            }
            if c.linux.is_some() {
                linux::depuis_systeme(&c, s);
            } else {
                envoyer_signal(&c, s);
            }
            Ok(0)
        }
        CANAL => {
            let canal = Arc::new(Canal {
                files: [Verrou::new(VecDeque::new()), Verrou::new(VecDeque::new())],
                ouverts: [AtomicBool::new(true), AtomicBool::new(true)],
                signal: Signal::new(),
            });
            let a0 = p.ajouter(Objet::Canal(Arc::new(Bout { canal: canal.clone(), cote: 0, reste: Verrou::new(VecDeque::new()) })))?;
            let a1 = p.ajouter(Objet::Canal(Arc::new(Bout { canal, cote: 1, reste: Verrou::new(VecDeque::new()) })))?;
            Ok(a0 | (a1 << 32))
        }
        ENVOYER => {
            let o = p.objet(a[0])?;
            if a[2] as usize > MESSAGE_MAX {
                return Err(-ETROP);
            }
            let mut m = vec![0; a[2] as usize];
            if !e.lire(a[1], &mut m) {
                return Err(-EINVALIDE);
            }
            match o {
                Objet::Canal(b) => envoyer(&p, &b, m).map(|_| 0),
                Objet::Terminal(b) if b.maitre => terminal::taper(&b, &m).map(|_| 0),
                _ => Err(-EOBJET),
            }
        }
        RECEVOIR => match p.objet(a[0])? {
            Objet::Canal(b) => recevoir(&p, &e, &b, a[1], a[2] as usize, a[3]),
            Objet::Terminal(b) if b.maitre => recevoir_terminal(&p, &e, &b, a[1], a[2] as usize, a[3]),
            Objet::Prise(x) if x.genre == GenrePrise::Tcp => lire_tcp(&p, &e, &x, a[1], a[2] as usize, a[3]),
            _ => Err(-EOBJET),
        },
        RESEAU_ETAT..=ECHO => appel_reseau(n, a, &p, &e),
        CAISSON => appel_caisson(a, &p, &e),
        TERMINAL => {
            let taille = |c: u64, l: u64| {
                if (1..=1000).contains(&c) && (1..=1000).contains(&l) { Ok((c as u16, l as u16)) } else { Err(-EINVALIDE) }
            };
            match a[0] {
                appels::terminal::OUVRIR => {
                    let (colonnes, lignes) = taille(a[1], a[2])?;
                    let (maitre, programme) = terminal::creer(colonnes, lignes);
                    let m = p.ajouter(Objet::Terminal(Arc::new(maitre)))?;
                    let q = p.ajouter(Objet::Terminal(Arc::new(programme)))?;
                    Ok(m | (q << 32))
                }
                appels::terminal::REGLER => {
                    let Objet::Terminal(b) = p.objet(a[1])? else { return Err(-EOBJET) };
                    let (colonnes, lignes) = taille(a[2], a[3])?;
                    b.t.regler_taille(colonnes, lignes);
                    Ok(0)
                }
                appels::terminal::HISTOIRE_LIRE | appels::terminal::HISTOIRE_POSER => {
                    let b = match p.objet(a[1])? {
                        Objet::Terminal(b) if b.maitre => b,
                        _ => return Err(-EOBJET),
                    };
                    if a[0] == appels::terminal::HISTOIRE_LIRE {
                        let (version, d) = b.t.histoire();
                        if !e.ecrire(a[2], &d[..d.len().min(a[3] as usize)]) {
                            return Err(-EINVALIDE);
                        }
                        return Ok(i64::from(version) << 32 | d.len() as i64);
                    }
                    if a[3] > 2 * appels::terminal::HISTOIRE_MAX as u64 {
                        return Err(-ETROP);
                    }
                    let mut d = vec![0u8; a[3] as usize];
                    if !e.lire(a[2], &mut d) {
                        return Err(-EINVALIDE);
                    }
                    b.t.poser_histoire(&d);
                    Ok(0)
                }
                _ => Err(-EINVALIDE),
            }
        }
        SYSTEME => match a[0] {
            appels::systeme::ETAT => {
                let e = crate::systeme::emplacement();
                let releve = if e == 0 { 0 } else { demarrage::ab::autre(e) };
                Ok(i64::from(e) | i64::from(releve) << 8 | i64::from(u8::from(crate::systeme::en_essai())) << 16 | i64::from(crate::systeme::repli()) << 24)
            }
            appels::systeme::ESSAYER => {
                exiger(&p, DROIT_ECRIRE)?;
                crate::systeme::essayer().map(|_| 0).map_err(|_| -EINVALIDE)
            }
            _ => Err(-EINVALIDE),
        },
        ALEATOIRE => {
            if a[1] > 4096 {
                return Err(-ETROP);
            }
            let d: Vec<u8> = (0..a[1].div_ceil(8)).flat_map(|_| cpu::aleatoire().to_le_bytes()).take(a[1] as usize).collect();
            if !e.ecrire(a[0], &d) {
                return Err(-EINVALIDE);
            }
            Ok(0)
        }
        PARTAGE => {
            if a[0] == 0 || a[0] > 65536 {
                return Err(-EINVALIDE);
            }
            p.ajouter(Objet::Partage(Partage::new(a[0]).ok_or(-EMEMOIRE)?))
        }
        PROJETER_PARTAGE => {
            let Objet::Partage(m) = p.objet(a[0])? else { return Err(-EOBJET) };
            let pages = m.cadres.len() as u64;
            Ok(e.reserver(pages, Some(m)).ok_or(-EMEMOIRE)? as i64)
        }
        REGLER_FS => {
            if a[0] >= FIN_UTILISATEUR {
                return Err(-EINVALIDE);
            }
            t.fs.store(a[0], Ordering::Relaxed);
            unsafe { cpu::ecrire_msr(cpu::MSR_FS_BASE, a[0]) };
            Ok(0)
        }
        ATTENDRE_ADRESSE => {
            let phys = e.mot(a[0]).ok_or(-EINVALIDE)?;
            let valeur = a[1] as u32;
            let mot = unsafe { &*memoire::ptr::<AtomicU32>(phys) };
            if attendre_sur(&p, seau(phys), a[2], || mot.load(Ordering::Acquire) != valeur)? { Ok(0) } else { Err(-EVIDE) }
        }
        REVEILLER_ADRESSE => {
            let phys = e.mot(a[0]).ok_or(-EINVALIDE)?;
            seau(phys).signaler();
            Ok(0)
        }
        DOSSIER => {
            exiger(&p, DROIT_LIRE)?;
            let chemin = texte(&e, a[0], a[1])?;
            let (volume, chemin) = resoudre_pour(&p, &chemin)?;
            let mut s = String::new();
            for x in volume.lister(&chemin).map_err(erreur_fat)?.iter().filter(|x| !x.cache()) {
                s.push_str(&x.nom);
                if x.dossier {
                    s.push('/');
                }
                s.push('\n');
            }
            let k = s.len().min(a[3] as usize);
            if !e.ecrire(a[2], &s.as_bytes()[..k]) {
                return Err(-EINVALIDE);
            }
            Ok(k as i64)
        }
        SUPPRIMER | CREER_DOSSIER => {
            exiger(&p, DROIT_ECRIRE)?;
            let chemin = texte(&e, a[0], a[1])?;
            let (volume, chemin) = resoudre_pour(&p, &chemin)?;
            let r = if n == SUPPRIMER { volume.supprimer(&chemin) } else { volume.creer_dossier(&chemin) };
            r.map(|_| 0).map_err(erreur_fat)
        }
        TAILLE => match p.objet(a[0])? {
            Objet::Fichier(f) => Ok(f.prendre().donnees.len() as i64),
            Objet::Partage(m) => Ok((m.cadres.len() as u64 * PAGE) as i64),
            _ => Err(-EOBJET),
        },
        POSITIONNER => match p.objet(a[0])? {
            Objet::Fichier(f) => {
                let mut f = f.prendre();
                if a[1] != u64::MAX {
                    f.position = a[1].min(1 << 32) as usize;
                }
                Ok(f.position as i64)
            }
            _ => Err(-EOBJET),
        },
        ECRAN => {
            let (l, h) = (a[0], a[1]);
            if l == 0 || h == 0 || l > ECRAN_LARGEUR_MAX || h > ECRAN_HAUTEUR_MAX {
                return Err(-EINVALIDE);
            }
            let pages = (l * h * 4).div_ceil(PAGE);
            let mut ecran = p.ecran.prendre();
            // Une image qui tient dans la précédente la réutilise (même adresse) : changer de taille ne coûte rien.
            if let Some((m, ml, mh, v)) = ecran.as_mut()
                && m.cadres.len() as u64 >= pages
            {
                (*ml, *mh) = (l as u32, h as u32);
                return Ok(*v as i64);
            }
            let m = Partage::new(pages).ok_or(-EMEMOIRE)?;
            let v = e.reserver(pages, Some(m.clone())).ok_or(-EMEMOIRE)?;
            p.pages.store(e.pages.load(Ordering::Relaxed), Ordering::Relaxed);
            *ecran = Some((m, l as u32, h as u32, v));
            Ok(v as i64)
        }
        MONTRER => {
            p.images.fetch_add(1, Ordering::AcqRel);
            Ok(0)
        }
        ENTREE => {
            let pret = || !p.entrees.prendre().is_empty();
            if !attendre_sur(&p, &p.signal_entrees, a[1], pret)? {
                return Err(-EVIDE);
            }
            let Some(x) = p.entrees.prendre().pop_front() else { return Err(-EVIDE) };
            let o = unsafe { core::slice::from_raw_parts((&raw const x).cast::<u8>(), core::mem::size_of::<Entree>()) };
            if !e.ecrire(a[0], o) {
                return Err(-EINVALIDE);
            }
            Ok(1)
        }
        SON => {
            exiger(&p, DROIT_SON)?;
            let n = a[1].min(SON_TRAMES_MAX) as usize;
            if n == 0 {
                return Ok(0);
            }
            let place = || p.son.prendre().len() < SON_TRAMES_MAX as usize;
            if !attendre_sur(&p, &p.signal_son, a[2], place)? {
                return Err(-EVIDE);
            }
            let libre = SON_TRAMES_MAX as usize - p.son.prendre().len();
            let n = n.min(libre);
            let mut t = alloc::vec![0u8; n * 4];
            if !e.lire(a[0], &mut t) {
                return Err(-EINVALIDE);
            }
            let mut f = p.son.prendre();
            for c in t.chunks_exact(4) {
                f.push_back([i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])]);
            }
            Ok(n as i64)
        }
        MONDE => {
            exiger(&p, DROIT_DOCUMENTS)?;
            if a[1] == 0 || a[1] > MONDE_REQUETE_MAX {
                return Err(-EINVALIDE);
            }
            let mut d = alloc::vec![0u8; a[1] as usize];
            if !e.lire(a[0], &mut d) {
                return Err(-EINVALIDE);
            }
            let id = p.prochaine_demande.fetch_add(1, Ordering::Relaxed);
            // Les réponses venues après leur délai ne sont plus attendues par personne.
            p.reponses.prendre().retain(|&k, _| k + 1024 > id);
            p.demandes.prendre().push_back((id, d));
            let pret = || p.reponses.prendre().contains_key(&id);
            if !attendre_sur(&p, &p.signal_reponses, a[4], pret)? {
                // Pas de réponse à temps : la demande est oubliée (sa réponse, si elle vient, aussi).
                p.demandes.prendre().retain(|x| x.0 != id);
                return Err(-EVIDE);
            }
            let Some((statut, r)) = p.reponses.prendre().remove(&id) else { return Err(-EVIDE) };
            if statut < 0 {
                return Err(statut);
            }
            let n = r.len().min(a[3] as usize);
            if n > 0 && !e.ecrire(a[2], &r[..n]) {
                return Err(-EINVALIDE);
            }
            Ok(r.len() as i64)
        }
        _ => Err(-EINCONNU),
    }
}

fn envoyer(p: &Processus, b: &Bout, m: Vec<u8>) -> Result<(), i64> {
    let c = &b.canal;
    let autre = 1 - b.cote;
    let place = || !c.ouverts[autre].load(Ordering::Acquire) || c.files[autre].prendre().len() < MESSAGES_MAX;
    attendre_sur(p, &c.signal, u64::MAX, place)?;
    if !c.ouverts[autre].load(Ordering::Acquire) {
        return Err(-EFERME);
    }
    c.files[autre].prendre().push_back(m);
    c.signal.signaler();
    Ok(())
}

/// Ce que le maître d'un terminal doit montrer.
fn recevoir_terminal(p: &Processus, e: &Espace, b: &terminal::BoutTerminal, adresse: u64, n: usize, delai_ms: u64) -> R {
    let v = terminal::montrer(p, b, n.min(1 << 16), delai_ms)?.ok_or(-EVIDE)?;
    if e.ecrire(adresse, &v) { Ok(v.len() as i64) } else { Err(-EINVALIDE) }
}

fn recevoir(p: &Processus, e: &Espace, b: &Bout, adresse: u64, n: usize, delai_ms: u64) -> R {
    let c = &b.canal;
    let pret = || !c.files[b.cote].prendre().is_empty() || !c.ouverts[1 - b.cote].load(Ordering::Acquire);
    if !attendre_sur(p, &c.signal, delai_ms, pret)? {
        return Err(-EVIDE);
    }
    let Some(m) = c.files[b.cote].prendre().pop_front() else { return Err(-EFERME) };
    c.signal.signaler();
    if !e.ecrire(adresse, &m[..m.len().min(n)]) {
        return Err(-EINVALIDE);
    }
    Ok(m.len() as i64)
}

/// La date, en secondes depuis le 1er janvier 1970 : celle du réseau (NTP) si elle est connue, sinon
/// l'horloge de la carte mère.
pub fn date_unix() -> Option<i64> {
    crate::reseau::date_unix().or_else(date_rtc)
}

/// Date de l'horloge de la carte mère, en secondes depuis le 1er janvier 1970.
pub fn date_rtc() -> Option<i64> {
    let d = rtc::maintenant()?;
    Some(secondes_unix(d.annee, d.mois, d.jour) + i64::from(d.heure * 3600 + d.minute * 60 + d.seconde))
}

/// Jours depuis le 1er janvier 1970 (calendrier grégorien), en secondes.
fn secondes_unix(annee: u32, mois: u32, jour: u32) -> i64 {
    let (a, m) = if mois <= 2 { (i64::from(annee) - 1, i64::from(mois) + 9) } else { (i64::from(annee), i64::from(mois) - 3) };
    let ere = a.div_euclid(400);
    let ade = a - ere * 400;
    let jda = (153 * m + 2) / 5 + i64::from(jour) - 1;
    let jde = ade * 365 + ade / 4 - ade / 100 + jda;
    (ere * 146_097 + jde - 719_468) * 86400
}
