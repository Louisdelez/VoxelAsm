//! Les habitants du monde et sa sûreté (phase M) : comptes et mots de passe, chiffrement du magasin, accès
//! aux coffres et aux machines, droits des programmes, journal de sécurité. Rien ici ne touche au disque : le
//! moteur lit et écrit, ces fonctions disent quoi.
//!
//! **Le chiffrement.** Le monde a une clé maîtresse de 32 octets, tirée au hasard quand le premier habitant
//! arrive. Chaque compte la garde enveloppée (AES-256-GCM) sous une clé tirée de son mot de passe
//! (PBKDF2-HMAC-SHA-256, sel de 16 octets, [`ITERATIONS`] tours) : un mot de passe juste ouvre l'enveloppe, un
//! faux la laisse fermée. Le nom, le rôle et la date du compte sont liés à l'enveloppe (données associées) :
//! changer son rôle sur le disque la rend illisible.
//!
//! Toute autre valeur du magasin est scellée par [`Sceau`] : `VXS1`, nonce (12 octets), texte chiffré,
//! étiquette (16 octets), en AES-256-GCM sous une clé tirée de la clé maîtresse ; le nom de la clé du magasin
//! est lié au sceau (on ne peut pas échanger deux valeurs). Restent en clair : les noms des clés, les comptes
//! (`comptes/NOM`), les tentatives de connexion manquées avant qu'un habitant entre (`securite/attente`) et la
//! marque d'un chiffrement en cours (`securite/migration`).
//!
//! **Les accès.** Un coffre ou une machine a un propriétaire (qui l'a posé) et un mode : privé (lui seul),
//! partagé (lui et ses invités) ou public. Une machine a aussi ses droits (fichiers, coffre, réseau, son), que
//! son propriétaire choisit : ce sont ceux de son programme. Un programme n'ouvre le coffre de sa machine que si
//! tous ceux qui peuvent se servir de la machine peuvent aussi ouvrir ce coffre ([`inclus`]).

use alloc::string::String;
use alloc::vec::Vec;

use chiffre::aead::{Aead, AesGcm};
use chiffre::sha2::{Sha256, egaux, hkdf_etendre, hkdf_extraire, pbkdf2_sha256};

/// Tours de PBKDF2 pour un nouveau mot de passe (gardé dans le compte : on pourra l'augmenter).
pub const ITERATIONS: u32 = 150_000;
/// Au plus tant de caractères dans un nom d'habitant.
pub const NOM_MAX: usize = 16;
/// Un mot de passe a au moins tant de caractères.
pub const MDP_MIN: usize = 4;
pub const MDP_MAX: usize = 64;
/// Au plus tant d'habitants.
pub const HABITANTS_MAX: usize = 32;

pub const PREFIXE_COMPTES: &[u8] = b"comptes/";
/// Les tentatives manquées avant qu'un habitant entre (en clair : pas de clé pour les sceller).
pub const CLE_ATTENTE: &[u8] = b"securite/attente";
/// Présente pendant qu'un ancien monde se chiffre.
pub const CLE_MIGRATION: &[u8] = b"securite/migration";
/// Le journal de sécurité (scellé).
pub const CLE_JOURNAL: &[u8] = b"securite/journal";
pub const PREFIXE_ACCES: &[u8] = b"monde/acces/";
/// Ce qui change d'un habitant à l'autre : `habitants/NOM/partie` et `habitants/NOM/joueur`.
pub const PREFIXE_HABITANTS: &str = "habitants/";

/// Au plus tant d'événements dans le journal de sécurité (les plus vieux s'en vont).
pub const JOURNAL_MAX: usize = 400;
pub const ATTENTE_MAX: usize = 50;

// --- Habitants -------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Le premier habitant : il accueille les autres et lit tout le journal de sécurité.
    Gardien,
    Habitant,
}

impl Role {
    pub fn code(self) -> u8 {
        match self {
            Role::Gardien => 1,
            Role::Habitant => 2,
        }
    }

    pub fn de(c: u8) -> Option<Role> {
        match c {
            1 => Some(Role::Gardien),
            2 => Some(Role::Habitant),
            _ => None,
        }
    }

    pub fn nom(self) -> &'static str {
        match self {
            Role::Gardien => "gardien",
            Role::Habitant => "habitant",
        }
    }
}

/// Un nom d'habitant : 1 à [`NOM_MAX`] lettres `a`–`z`, chiffres, `-` ou `_`, commençant par une lettre.
pub fn nom_valide(nom: &str) -> bool {
    !nom.is_empty()
        && nom.len() <= NOM_MAX
        && nom.starts_with(|c: char| c.is_ascii_lowercase())
        && nom.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
}

/// Un mot de passe acceptable (caractères imprimables, longueur).
pub fn mdp_valide(mdp: &str) -> bool {
    let n = mdp.chars().count();
    (MDP_MIN..=MDP_MAX).contains(&n) && !mdp.chars().any(char::is_control)
}

pub fn cle_compte(nom: &str) -> String {
    alloc::format!("comptes/{nom}")
}

pub fn decoder_cle_compte(cle: &[u8]) -> Option<&str> {
    core::str::from_utf8(cle.strip_prefix(PREFIXE_COMPTES)?).ok().filter(|n| nom_valide(n))
}

pub fn cle_habitant(nom: &str, quoi: &str) -> String {
    alloc::format!("{PREFIXE_HABITANTS}{nom}/{quoi}")
}

const VERSION_COMPTE: u8 = 1;
const ENVELOPPE: usize = 32 + 16;

/// Un compte : la clé maîtresse enveloppée sous son mot de passe.
#[derive(Clone, Debug, PartialEq)]
pub struct Compte {
    pub nom: String,
    pub role: Role,
    pub cree: i64,
    pub iterations: u32,
    sel: [u8; 16],
    nonce: [u8; 12],
    enveloppe: [u8; ENVELOPPE],
}

fn cle_de_mdp(mdp: &str, sel: &[u8; 16], iterations: u32) -> [u8; 32] {
    let mut k = [0u8; 32];
    pbkdf2_sha256(mdp.as_bytes(), sel, iterations, &mut k);
    k
}

impl Compte {
    fn associees(nom: &str, role: Role, cree: i64, iterations: u32) -> Vec<u8> {
        let mut a = Vec::from(&b"VoxelAsm habitant\0"[..]);
        a.extend_from_slice(nom.as_bytes());
        a.push(0);
        a.push(role.code());
        a.extend_from_slice(&cree.to_le_bytes());
        a.extend_from_slice(&iterations.to_le_bytes());
        a
    }

    /// Enveloppe `maitre` sous `mdp` (`sel` et `nonce` tirés au hasard par l'appelant).
    pub fn creer(nom: &str, role: Role, cree: i64, mdp: &str, maitre: &[u8; 32], sel: [u8; 16], nonce: [u8; 12], iterations: u32) -> Compte {
        let k = cle_de_mdp(mdp, &sel, iterations);
        let mut d = Vec::from(&maitre[..]);
        AesGcm::new(&k).sceller(&nonce, &Self::associees(nom, role, cree, iterations), &mut d);
        let mut enveloppe = [0u8; ENVELOPPE];
        enveloppe.copy_from_slice(&d);
        Compte { nom: String::from(nom), role, cree, iterations, sel, nonce, enveloppe }
    }

    /// La clé maîtresse, si le mot de passe est le bon.
    pub fn ouvrir(&self, mdp: &str) -> Option<[u8; 32]> {
        let k = cle_de_mdp(mdp, &self.sel, self.iterations);
        let mut d = Vec::from(&self.enveloppe[..]);
        if !AesGcm::new(&k).ouvrir(&self.nonce, &Self::associees(&self.nom, self.role, self.cree, self.iterations), &mut d) {
            return None;
        }
        let mut m = [0u8; 32];
        m.copy_from_slice(&d);
        Some(m)
    }

    pub fn coder(&self) -> Vec<u8> {
        let mut d = alloc::vec![VERSION_COMPTE, self.role.code(), self.nom.len() as u8];
        d.extend_from_slice(self.nom.as_bytes());
        d.extend_from_slice(&self.cree.to_le_bytes());
        d.extend_from_slice(&self.iterations.to_le_bytes());
        d.extend_from_slice(&self.sel);
        d.extend_from_slice(&self.nonce);
        d.extend_from_slice(&self.enveloppe);
        d
    }

    pub fn decoder(d: &[u8]) -> Option<Compte> {
        if d.len() < 3 || d[0] != VERSION_COMPTE {
            return None;
        }
        let role = Role::de(d[1])?;
        let n = usize::from(d[2]);
        let reste = d.get(3..)?;
        if reste.len() != n + 8 + 4 + 16 + 12 + ENVELOPPE {
            return None;
        }
        let nom = core::str::from_utf8(&reste[..n]).ok().filter(|x| nom_valide(x))?;
        let r = &reste[n..];
        let iterations = u32::from_le_bytes(r[8..12].try_into().ok()?);
        if iterations == 0 || iterations > 10_000_000 {
            return None;
        }
        Some(Compte {
            nom: String::from(nom),
            role,
            cree: i64::from_le_bytes(r[..8].try_into().ok()?),
            iterations,
            sel: r[12..28].try_into().ok()?,
            nonce: r[28..40].try_into().ok()?,
            enveloppe: r[40..].try_into().ok()?,
        })
    }
}

// --- Sceau des valeurs ------------------------------------------------------------------------------------------

pub const MARQUE: &[u8; 4] = b"VXS1";
/// Ce qu'un sceau ajoute à une valeur.
pub const SURCOUT: usize = 4 + 12 + 16;

/// Les clés du magasin qui restent en clair.
pub fn en_clair(cle: &[u8]) -> bool {
    cle.starts_with(PREFIXE_COMPTES) || cle == CLE_ATTENTE || cle == CLE_MIGRATION
}

/// La valeur porte un sceau.
pub fn scellee(v: &[u8]) -> bool {
    v.len() >= SURCOUT && v[..4] == *MARQUE
}

/// Scelle et ouvre les valeurs du magasin (AES-256-GCM, clé tirée de la clé maîtresse).
pub struct Sceau {
    aead: AesGcm,
    /// Une empreinte de la clé, pour reconnaître le monde (journal) sans rien révéler.
    pub empreinte: [u8; 8],
}

impl Sceau {
    pub fn new(maitre: &[u8; 32]) -> Sceau {
        let prk = hkdf_extraire::<Sha256>(b"VoxelAsm magasin", maitre);
        let mut k = [0u8; 32];
        hkdf_etendre::<Sha256>(&prk[..32], b"valeurs v1", &mut k);
        let mut e = [0u8; 8];
        hkdf_etendre::<Sha256>(&prk[..32], b"empreinte v1", &mut e);
        Sceau { aead: AesGcm::new(&k), empreinte: e }
    }

    pub fn sceller(&self, cle: &[u8], valeur: &[u8], nonce: [u8; 12]) -> Vec<u8> {
        let mut d = Vec::with_capacity(valeur.len() + SURCOUT);
        d.extend_from_slice(MARQUE);
        d.extend_from_slice(&nonce);
        let mut c = Vec::from(valeur);
        self.aead.sceller(&nonce, cle, &mut c);
        d.extend_from_slice(&c);
        d
    }

    /// La valeur, si le sceau est intact et fait pour cette clé.
    pub fn ouvrir(&self, cle: &[u8], v: &[u8]) -> Option<Vec<u8>> {
        if !scellee(v) {
            return None;
        }
        let nonce: [u8; 12] = v[4..16].try_into().ok()?;
        let mut d = Vec::from(&v[16..]);
        self.aead.ouvrir(&nonce, cle, &mut d).then_some(d)
    }
}

// --- Accès ------------------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Prive,
    Partage,
    Public,
}

impl Mode {
    pub fn nom(self) -> &'static str {
        match self {
            Mode::Prive => "privé",
            Mode::Partage => "partagé",
            Mode::Public => "public",
        }
    }

    pub fn suivant(self) -> Mode {
        match self {
            Mode::Prive => Mode::Partage,
            Mode::Partage => Mode::Public,
            Mode::Public => Mode::Prive,
        }
    }

    fn code(self) -> u8 {
        self as u8
    }

    fn de(c: u8) -> Option<Mode> {
        [Mode::Prive, Mode::Partage, Mode::Public].into_iter().find(|m| m.code() == c)
    }
}

/// Droits d'une machine (ceux de son programme).
pub const D_FICHIERS: u8 = 1;
pub const D_COFFRE: u8 = 2;
pub const D_RESEAU: u8 = 4;
pub const D_SON: u8 = 8;
/// Lancer d'autres programmes (le terminal lance la coquille) ; ils ont au plus les droits de celui-ci.
pub const D_PROGRAMMES: u8 = 16;
pub const D_TOUS: u8 = 31;
pub const NOMS_DROITS: [(u8, &str); 5] =
    [(D_FICHIERS, "fichiers"), (D_COFFRE, "coffre"), (D_RESEAU, "réseau"), (D_SON, "son"), (D_PROGRAMMES, "programmes")];

/// Les droits du noyau (`appels`) pour des droits de machine.
pub fn droits_programme(d: u8) -> u32 {
    use services::appels::*;
    let mut r = 0;
    if d & D_FICHIERS != 0 {
        r |= DROIT_LIRE | DROIT_ECRIRE;
    }
    if d & D_COFFRE != 0 {
        r |= DROIT_DOCUMENTS;
    }
    if d & D_RESEAU != 0 {
        r |= DROIT_RESEAU;
    }
    if d & D_SON != 0 {
        r |= DROIT_SON;
    }
    if d & D_PROGRAMMES != 0 {
        r |= DROIT_LANCER;
    }
    r
}

/// Les droits qu'une machine reçoit quand on la pose : ceux dont son programme a besoin ; un écran, qui lance
/// le programme qu'on choisit, les a tous (son propriétaire en retire).
pub fn droits_par_defaut(b: u8) -> u8 {
    use crate::blocs::*;
    match b {
        CONSOLE => D_FICHIERS | D_COFFRE | D_RESEAU,
        PUPITRE | CALCULATEUR | CHEVALET | VISIONNEUSE => D_COFFRE,
        PHONOGRAPHE | PROJECTEUR => D_COFFRE | D_SON,
        // Les mises à jour (signées) s'écrivent sur le volume du système.
        ANTENNE => D_FICHIERS | D_COFFRE | D_RESEAU,
        // Le caisson lit son système dans /SYSTEME/CAISSON ; ses fichiers passent par le coffre voisin.
        CAISSON => D_FICHIERS | D_COFFRE | D_RESEAU,
        _ => D_TOUS,
    }
}

/// L'habitant dont le programme de cette machine voit la maison (son dossier personnel) : son propriétaire, s'il
/// est seul à s'en servir. Un écran partagé ne montre pas les fichiers de son propriétaire.
pub fn maison(a: Option<&Acces>) -> Option<&str> {
    a.filter(|a| a.mode == Mode::Prive).map(|a| a.proprietaire.as_str())
}

/// Les noms des droits de `d`, à la suite (« coffre, son »), ou « aucun ».
pub fn decrire_droits(d: u8) -> String {
    let v: Vec<&str> = NOMS_DROITS.iter().filter(|(b, _)| d & b != 0).map(|(_, n)| *n).collect();
    if v.is_empty() { String::from("aucun") } else { v.join(", ") }
}

/// Le nom d'un droit du noyau refusé (pour le journal).
pub fn nom_droit_noyau(d: u32) -> &'static str {
    use services::appels::*;
    match d {
        DROIT_LIRE => "lire des fichiers",
        DROIT_ECRIRE => "écrire des fichiers",
        DROIT_LANCER => "lancer un programme",
        DROIT_SIGNAUX => "envoyer un signal",
        DROIT_DOCUMENTS => "ouvrir le coffre",
        DROIT_RESEAU => "le réseau",
        DROIT_SON => "le son",
        _ => "un droit inconnu",
    }
}

/// À qui est un coffre ou une machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Acces {
    pub proprietaire: String,
    pub mode: Mode,
    pub invites: Vec<String>,
    /// Pour une machine : ses droits ([`D_FICHIERS`]…).
    pub droits: u8,
}

const VERSION_ACCES: u8 = 1;
pub const INVITES_MAX: usize = 8;

impl Acces {
    pub fn new(proprietaire: &str, mode: Mode, droits: u8) -> Acces {
        Acces { proprietaire: String::from(proprietaire), mode, invites: Vec::new(), droits }
    }

    /// `nom` peut l'ouvrir (ou s'en servir).
    pub fn peut(&self, nom: &str) -> bool {
        match self.mode {
            Mode::Public => true,
            Mode::Prive => nom == self.proprietaire,
            Mode::Partage => nom == self.proprietaire || self.invites.iter().any(|i| i == nom),
        }
    }

    /// Ceux qui peuvent l'ouvrir (`None` : tout le monde).
    pub fn personnes(&self) -> Option<Vec<&str>> {
        match self.mode {
            Mode::Public => None,
            Mode::Prive => Some(alloc::vec![self.proprietaire.as_str()]),
            Mode::Partage => Some(core::iter::once(self.proprietaire.as_str()).chain(self.invites.iter().map(String::as_str)).collect()),
        }
    }

    /// « privé (à ada) », « partagé (ada, bob) », « public ».
    pub fn decrire(&self) -> String {
        match self.personnes() {
            None => alloc::format!("public (à {})", self.proprietaire),
            Some(p) => alloc::format!("{} ({})", self.mode.nom(), p.join(", ")),
        }
    }

    pub fn coder(&self) -> Vec<u8> {
        let mut d = alloc::vec![VERSION_ACCES, self.mode.code(), self.droits, self.invites.len() as u8];
        for n in core::iter::once(&self.proprietaire).chain(&self.invites) {
            d.push(n.len() as u8);
            d.extend_from_slice(n.as_bytes());
        }
        d
    }

    pub fn decoder(d: &[u8]) -> Option<Acces> {
        if d.len() < 4 || d[0] != VERSION_ACCES || usize::from(d[3]) > INVITES_MAX {
            return None;
        }
        let mode = Mode::de(d[1])?;
        let mut r = &d[4..];
        let mut noms = Vec::new();
        for _ in 0..=d[3] {
            let n = usize::from(*r.first()?);
            let nom = core::str::from_utf8(r.get(1..1 + n)?).ok().filter(|x| nom_valide(x))?;
            noms.push(String::from(nom));
            r = &r[1 + n..];
        }
        if !r.is_empty() {
            return None;
        }
        let proprietaire = noms.remove(0);
        Some(Acces { proprietaire, mode, invites: noms, droits: d[2] & D_TOUS })
    }
}

/// Un coffre ou une machine sans fiche d'accès (posé avant la phase M) est public.
pub fn peut(a: Option<&Acces>, nom: &str) -> bool {
    a.is_none_or(|a| a.peut(nom))
}

/// Tous ceux qui peuvent se servir de la machine peuvent ouvrir le coffre (sinon son programme ouvrirait
/// pour eux un coffre qui leur est fermé).
pub fn inclus(machine: Option<&Acces>, coffre: Option<&Acces>) -> bool {
    let Some(c) = coffre.filter(|c| c.mode != Mode::Public) else { return true };
    match machine.and_then(Acces::personnes) {
        None => false,
        Some(p) => p.iter().all(|n| c.peut(n)),
    }
}

pub fn cle_acces(p: (i32, i32, i32)) -> String {
    alloc::format!("monde/acces/{},{},{}", p.0, p.1, p.2)
}

// --- Journal de sécurité ----------------------------------------------------------------------------------------

/// Un événement du journal de sécurité.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evenement {
    /// Secondes depuis 1970.
    pub date: i64,
    /// L'habitant concerné (vide : le système).
    pub qui: String,
    pub texte: String,
}

pub fn coder_journal(j: &[Evenement]) -> Vec<u8> {
    let mut d = Vec::new();
    for e in j {
        let t = &e.texte.as_bytes()[..e.texte.len().min(400)];
        let t = &t[..core::str::from_utf8(t).map_or_else(|x| x.valid_up_to(), str::len)];
        d.extend_from_slice(&e.date.to_le_bytes());
        d.push(e.qui.len().min(255) as u8);
        d.extend_from_slice(&e.qui.as_bytes()[..e.qui.len().min(255)]);
        d.extend_from_slice(&(t.len() as u16).to_le_bytes());
        d.extend_from_slice(t);
    }
    d
}

/// Le journal relu (ce qui est abîmé à la fin est laissé).
pub fn decoder_journal(mut d: &[u8]) -> Vec<Evenement> {
    let mut j = Vec::new();
    while d.len() >= 11 {
        let date = i64::from_le_bytes(d[..8].try_into().unwrap());
        let nq = usize::from(d[8]);
        let Some(qui) = d.get(9..9 + nq).and_then(|q| core::str::from_utf8(q).ok()) else { break };
        let Some(nt) = d.get(9 + nq..11 + nq).map(|n| usize::from(u16::from_le_bytes([n[0], n[1]]))) else { break };
        let Some(texte) = d.get(11 + nq..11 + nq + nt).and_then(|t| core::str::from_utf8(t).ok()) else { break };
        j.push(Evenement { date, qui: String::from(qui), texte: String::from(texte) });
        d = &d[11 + nq + nt..];
    }
    j
}

/// Ajoute au journal en gardant les `max` derniers.
pub fn noter(j: &mut Vec<Evenement>, e: Evenement, max: usize) {
    j.push(e);
    if j.len() > max {
        let trop = j.len() - max;
        j.drain(..trop);
    }
}

/// Attente imposée après `manques` tentatives manquées de suite, en secondes (0, 0, 0, puis 2, 4, 8… 60).
pub fn attente_apres(manques: u32) -> u64 {
    if manques < 3 { 0 } else { (1u64 << (manques - 2).min(6)).min(60) }
}

/// Compare deux mots de passe saisis (sans fuite de temps).
pub fn memes(a: &str, b: &str) -> bool {
    egaux(a.as_bytes(), b.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn comptes_et_sceaux() {
        assert!(nom_valide("ada") && nom_valide("bob-2") && nom_valide("a_b"));
        assert!(!nom_valide("") && !nom_valide("Ada") && !nom_valide("2ab") && !nom_valide("a b") && !nom_valide("abcdefghijklmnopq"));
        assert!(mdp_valide("soleil") && !mdp_valide("abc") && !mdp_valide("ab\ncd"));
        let maitre = [0x5Au8; 32];
        let c = Compte::creer("ada", Role::Gardien, 1_700_000_000, "lune claire", &maitre, [1; 16], [2; 12], 1000);
        assert_eq!(c.ouvrir("lune claire"), Some(maitre));
        assert_eq!(c.ouvrir("lune Claire"), None);
        let d = c.coder();
        assert_eq!(Compte::decoder(&d), Some(c.clone()));
        assert_eq!(Compte::decoder(&d[..d.len() - 1]), None);
        // Le rôle changé sur le disque : l'enveloppe ne s'ouvre plus.
        let mut d2 = d.clone();
        d2[1] = Role::Habitant.code();
        assert_eq!(Compte::decoder(&d2).unwrap().ouvrir("lune claire"), None);
        let mut d3 = d.clone();
        let n = d3.len();
        d3[n - 3] ^= 1;
        assert_eq!(Compte::decoder(&d3).unwrap().ouvrir("lune claire"), None);
        assert_eq!(decoder_cle_compte(cle_compte("ada").as_bytes()), Some("ada"));
        assert_eq!(decoder_cle_compte(b"comptes/A"), None);

        let s = Sceau::new(&maitre);
        let v = s.sceller(b"docs/1/0", b"le secret du carnet", [9; 12]);
        assert!(scellee(&v) && !v.windows(6).any(|w| w == b"secret"));
        assert_eq!(s.ouvrir(b"docs/1/0", &v).as_deref(), Some(&b"le secret du carnet"[..]));
        assert_eq!(s.ouvrir(b"docs/2/0", &v), None, "valeur déplacée sous une autre clé");
        assert_eq!(Sceau::new(&[1; 32]).ouvrir(b"docs/1/0", &v), None, "autre monde");
        let mut w = v.clone();
        w[20] ^= 0x10;
        assert_eq!(s.ouvrir(b"docs/1/0", &w), None);
        assert_eq!(s.ouvrir(b"x", &s.sceller(b"x", b"", [0; 12])).as_deref(), Some(&b""[..]));
        assert!(en_clair(b"comptes/ada") && en_clair(CLE_ATTENTE) && !en_clair(b"monde/graine") && !en_clair(CLE_JOURNAL));
    }

    #[test]
    fn acces_et_journal() {
        let mut a = Acces::new("ada", Mode::Prive, D_COFFRE | D_SON);
        assert!(a.peut("ada") && !a.peut("bob"));
        a.mode = Mode::Partage;
        a.invites.push(String::from("bob"));
        assert!(a.peut("bob") && !a.peut("cyd"));
        assert_eq!(Acces::decoder(&a.coder()), Some(a.clone()));
        assert_eq!(Acces::decoder(&a.coder()[..5]), None);
        assert_eq!(a.decrire(), "partagé (ada, bob)");
        assert!(peut(None, "qui"));

        let coffre_ada = Acces::new("ada", Mode::Prive, 0);
        let machine_ada = Acces::new("ada", Mode::Prive, D_COFFRE);
        let machine_publique = Acces::new("ada", Mode::Public, D_COFFRE);
        let coffre_public = Acces::new("bob", Mode::Public, 0);
        assert!(inclus(Some(&machine_ada), Some(&coffre_ada)));
        assert!(!inclus(Some(&machine_publique), Some(&coffre_ada)));
        assert!(!inclus(None, Some(&coffre_ada)));
        assert!(inclus(None, Some(&coffre_public)) && inclus(Some(&machine_ada), None));
        assert!(!inclus(Some(&a), Some(&coffre_ada)), "bob se sert de la machine partagée");
        let mut c2 = coffre_ada.clone();
        c2.mode = Mode::Partage;
        c2.invites = vec![String::from("bob"), String::from("cyd")];
        assert!(inclus(Some(&a), Some(&c2)));

        use services::appels::*;
        let mut a = Acces::new("ada", Mode::Prive, D_TOUS);
        assert_eq!((maison(Some(&a)), maison(None)), (Some("ada"), None));
        for m in [Mode::Partage, Mode::Public] {
            a.mode = m;
            assert_eq!(maison(Some(&a)), None);
        }
        assert_eq!(droits_programme(D_TOUS), DROIT_LIRE | DROIT_ECRIRE | DROIT_DOCUMENTS | DROIT_RESEAU | DROIT_SON | DROIT_LANCER);
        assert_eq!(droits_programme(D_COFFRE), DROIT_DOCUMENTS);

        let mut j = Vec::new();
        for i in 0..10 {
            noter(&mut j, Evenement { date: i, qui: String::from("ada"), texte: alloc::format!("événement {i}") }, 4);
        }
        assert_eq!(j.len(), 4);
        assert_eq!(j[0].texte, "événement 6");
        let d = coder_journal(&j);
        assert_eq!(decoder_journal(&d), j);
        assert_eq!(decoder_journal(&d[..d.len() - 2]).len(), 3);
        assert_eq!((attente_apres(2), attente_apres(3), attente_apres(5), attente_apres(30)), (0, 2, 8, 60));
    }
}
