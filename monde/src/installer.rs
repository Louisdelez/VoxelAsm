//! Installer le système sur un disque de la machine, depuis le monde (I dans la pause ; le gardien seulement,
//! s'il y a des habitants). On choisit le disque, puis **disque entier** (tout ce qu'il contenait est effacé) ou
//! **à côté d'un autre système** (sa partition EFI est partagée, le monde va dans la place libre). La table des
//! partitions et le volume EFI sont écrits par la bibliothèque `installation` ; le noyau relit la table et monte
//! le volume, où le système qui tourne est copié (emplacement A, chargeur) ; le monde (le magasin, chiffré) est
//! copié tel quel ; enfin une entrée de démarrage du firmware (`Boot####`, en tête de `BootOrder`) désigne le
//! chargeur installé. Option d'essai : `test-installer=entier` ou `test-installer=a-cote` (le premier disque
//! possible, sans clavier).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use installation::gpt::{self, Table};
use installation::plan::{self, Mode, Plan};
use installation::{Disque, Erreur, fat32, uefi};
use monde::dessin::Image;

use crate::jeu::{Ecran, Etat, ascii};
use crate::journal;
use crate::systeme::{ns, s};

const T_ENTREE: u32 = 0x28;
const T_ECHAP: u32 = 0x29;
const T_HAUT: u32 = 0x52;
const T_BAS: u32 = 0x51;
const T_UN: u32 = 0x1E;
const T_DEUX: u32 = 0x1F;
const T_O: u32 = 0x12;

const BLANC: u32 = 0xF0F0F0;
const GRIS: u32 = 0xA8B4C0;
const ROUGE: u32 = 0xF08080;
const VERT: u32 = 0x90E090;
const OMBRE: u32 = 0x202020;

/// Un disque de la machine, et ce qu'on pourrait y faire.
pub struct Candidat {
    pub numero: u32,
    pub nom: String,
    pub ts: u32,
    pub secteurs: u64,
    /// Pourquoi on ne peut pas l'écrire (le disque du système qui tourne, celui du monde ouvert).
    pub protege: Option<&'static str>,
    pub table: Option<Table>,
    pub entier: Result<Plan, Erreur>,
    pub a_cote: Result<Plan, Erreur>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Etape {
    #[default]
    Liste,
    Mode,
    Confirmer(Mode),
    Fini,
}

#[derive(Default)]
pub struct Installateur {
    pub disques: Vec<Candidat>,
    pub choix: usize,
    pub etape: Etape,
    pub message: String,
    pub reussi: bool,
    /// L'option d'essai a été traitée.
    essai: bool,
}

/// Un disque entier vu par les services du noyau.
struct DisqueNoyau {
    numero: u32,
    ts: u32,
    secteurs: u64,
}

impl Disque for DisqueNoyau {
    fn taille_secteur(&self) -> u32 {
        self.ts
    }
    fn secteurs(&self) -> u64 {
        self.secteurs
    }
    fn lire(&mut self, lba: u64, t: &mut [u8]) -> bool {
        let max = 1 << 20;
        let mut fait = 0;
        while fait < t.len() {
            let n = (t.len() - fait).min(max);
            let lba = lba + (fait / self.ts as usize) as u64;
            if (s().disque_lire)(self.numero, lba, t[fait..].as_mut_ptr(), n) != n as i64 {
                return false;
            }
            fait += n;
        }
        true
    }
    fn ecrire(&mut self, lba: u64, t: &[u8]) -> bool {
        let max = 1 << 20;
        let mut fait = 0;
        while fait < t.len() {
            let n = (t.len() - fait).min(max);
            let lba = lba + (fait / self.ts as usize) as u64;
            if (s().disque_ecrire)(self.numero, lba, t[fait..].as_ptr(), n) != n as i64 {
                return false;
            }
            fait += n;
        }
        true
    }
}

fn hasard<const N: usize>() -> [u8; N] {
    let mut o = [0u8; N];
    for c in o.chunks_mut(8) {
        let x = (s().aleatoire)().to_le_bytes();
        c.copy_from_slice(&x[..c.len()]);
    }
    o
}

fn taille(octets: u64) -> String {
    match octets {
        o if o >= 1 << 30 => format!("{},{} Gio", o >> 30, (o % (1 << 30)) * 10 >> 30),
        o => format!("{} Mio", o >> 20),
    }
}

fn erreur(e: Erreur) -> &'static str {
    match e {
        Erreur::Disque => "disque illisible",
        Erreur::PasDeTable => "pas de table GPT",
        Erreur::TropPetit => "pas assez de place",
        Erreur::PasDePartitionEfi => "pas de partition EFI (pas d'autre système UEFI)",
        Erreur::TablePleine => "table des partitions pleine",
        Erreur::Secteur => "secteurs non pris en charge",
    }
}

/// Les disques de la machine.
fn chercher() -> Vec<Candidat> {
    let mut t = vec![0u8; 8192];
    let n = (s().disques)(t.as_mut_ptr(), t.len());
    t.truncate(n.clamp(0, 8192) as usize);
    let mut v = Vec::new();
    for l in String::from_utf8_lossy(&t).lines() {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() < 7 {
            continue;
        }
        let (Ok(numero), Ok(ts), Ok(secteurs)) = (c[0].parse::<u32>(), c[3].parse::<u32>(), c[4].parse::<u64>()) else { continue };
        let protege = if c[5] == "1" {
            Some("le système qui tourne")
        } else if c[6] == "1" {
            Some("le monde ouvert")
        } else {
            None
        };
        let mut d = DisqueNoyau { numero, ts, secteurs };
        let table = gpt::lire(&mut d).ok().flatten();
        let entier = plan::disque_entier(secteurs, u64::from(ts), hasard());
        let a_cote = table.as_ref().ok_or(Erreur::PasDePartitionEfi).and_then(|t| plan::a_cote(t, u64::from(ts), hasard()));
        v.push(Candidat { numero, nom: format!("{}, {}", c[1], c[2].trim()), ts, secteurs, protege, table, entier, a_cote });
    }
    v
}

/// I dans la pause.
pub fn ouvrir(e: &mut Etat) {
    if e.h.actif && !e.h.gardien() {
        e.dire(String::from("Seul le gardien du monde peut installer le système"));
        return;
    }
    e.inst.disques = chercher();
    e.inst.choix = e.inst.disques.iter().position(|d| d.protege.is_none()).unwrap_or(0);
    e.inst.etape = Etape::Liste;
    e.inst.message.clear();
    e.ecran = Ecran::Installation;
}

fn decrire(c: &Candidat) -> String {
    let contenu = match &c.table {
        Some(t) => {
            let n = t.partitions().count();
            let efi = t.partitions().any(|(_, e)| e.genre == gpt::TYPE_EFI);
            let libre = t.libre((plan::MIO / u64::from(c.ts)).max(1)).first().map_or(0, |(a, b)| (b - a + 1) * u64::from(c.ts));
            format!("GPT, {} partition(s){}, {} libres", n, if efi { " dont EFI" } else { "" }, taille(libre))
        }
        None => String::from("sans table GPT"),
    };
    format!("Disque {} : {}, {} - {}", c.numero, c.nom, taille(c.secteurs * u64::from(c.ts)), contenu)
}

pub fn dessiner(e: &Etat, im: &mut Image) {
    im.assombrir();
    im.assombrir();
    let (l, h) = (im.largeur as i32, im.hauteur as i32);
    let t = (h / 360).max(1);
    let x = 16 * t;
    let mut y = 14 * t;
    let titre = "Installer VoxelAsm sur un disque";
    im.texte((l - Image::largeur_texte(titre, 2 * t)) / 2, y, titre, 2 * t, BLANC, Some(OMBRE));
    y += 26 * t;
    let i = &e.inst;
    let mut ligne = |im: &mut Image, texte: &str, c: u32| {
        im.texte(x, y, texte, t, c, Some(OMBRE));
        y += 11 * t;
    };
    match i.etape {
        Etape::Liste => {
            if i.disques.is_empty() {
                ligne(im, "Aucun disque.", GRIS);
            }
            for (k, d) in i.disques.iter().enumerate() {
                let marque = if k == i.choix { "> " } else { "  " };
                let mut s = format!("{marque}{}", decrire(d));
                if let Some(p) = d.protege {
                    s.push_str(&format!(" ({p})"));
                }
                ligne(im, &s, if d.protege.is_some() { GRIS } else if k == i.choix { BLANC } else { GRIS });
            }
            ligne(im, "", GRIS);
            ligne(im, "Flèches : choisir   Entrée : ce disque   Échap : retour", GRIS);
        }
        Etape::Mode => {
            let d = &i.disques[i.choix];
            ligne(im, &decrire(d), BLANC);
            ligne(im, "", GRIS);
            match &d.entier {
                Ok(p) => ligne(
                    im,
                    &format!("1 : disque entier - TOUT ce qu'il contient sera effacé (EFI {}, monde {})", taille(p.efi.1.secteurs() * u64::from(d.ts)), taille(p.magasin.1.secteurs() * u64::from(d.ts))),
                    BLANC,
                ),
                Err(x) => ligne(im, &format!("1 : disque entier - impossible : {}", erreur(*x)), GRIS),
            }
            match &d.a_cote {
                Ok(p) if !p.magasin_neuf => ligne(im, "2 : à côté de l'autre système - mise à jour d'une installation précédente (son monde sera remplacé)", BLANC),
                Ok(p) => ligne(im, &format!("2 : à côté de l'autre système - rien n'est effacé (monde : {} libres)", taille(p.magasin.1.secteurs() * u64::from(d.ts))), BLANC),
                Err(x) => ligne(im, &format!("2 : à côté d'un autre système - impossible : {}", erreur(*x)), GRIS),
            }
            ligne(im, "", GRIS);
            ligne(im, "Échap : retour", GRIS);
        }
        Etape::Confirmer(m) => {
            let d = &i.disques[i.choix];
            ligne(im, &decrire(d), BLANC);
            ligne(im, "", GRIS);
            if m == Mode::DisqueEntier {
                ligne(im, "Tout ce que ce disque contient sera EFFACÉ.", ROUGE);
            } else {
                ligne(im, "Le système ira dans la partition EFI, le monde dans la place libre. Rien d'autre ne bouge.", BLANC);
            }
            ligne(im, "Ce monde (habitants, coffres, documents) vient avec, chiffré comme ici.", GRIS);
            ligne(im, "", GRIS);
            ligne(im, "O : installer   Échap : retour", BLANC);
        }
        Etape::Fini => {
            for l in i.message.lines() {
                ligne(im, l, if i.reussi { VERT } else { ROUGE });
            }
            ligne(im, "", GRIS);
            ligne(im, "Échap : retour", GRIS);
        }
    }
}

pub fn touche(e: &mut Etat, usage: u32) {
    let i = &mut e.inst;
    match (i.etape, usage) {
        (Etape::Liste, T_ECHAP) | (Etape::Fini, T_ECHAP) => e.ecran = Ecran::Pause,
        (Etape::Liste, T_HAUT) => i.choix = i.choix.saturating_sub(1),
        (Etape::Liste, T_BAS) => i.choix = (i.choix + 1).min(i.disques.len().saturating_sub(1)),
        (Etape::Liste, T_ENTREE) if i.disques.get(i.choix).is_some_and(|d| d.protege.is_none()) => i.etape = Etape::Mode,
        (Etape::Mode, T_ECHAP) | (Etape::Confirmer(_), T_ECHAP) => i.etape = Etape::Liste,
        (Etape::Mode, T_UN) if i.disques[i.choix].entier.is_ok() => i.etape = Etape::Confirmer(Mode::DisqueEntier),
        (Etape::Mode, T_DEUX) if i.disques[i.choix].a_cote.is_ok() => i.etape = Etape::Confirmer(Mode::ACote),
        (Etape::Confirmer(m), T_O) => {
            let k = i.choix;
            lancer(e, k, m);
        }
        _ => {}
    }
}

fn lancer(e: &mut Etat, k: usize, m: Mode) {
    let debut = ns();
    let r = installer(e, k, m);
    let ms = (ns() - debut) / 1_000_000;
    e.inst.reussi = r.is_ok();
    e.inst.message = match r {
        Ok(m) => {
            journal!("Installation : reussie en {} ms\n", ms);
            m
        }
        Err(x) => {
            journal!("Installation : echec ({})\n", ascii(&x));
            format!("L'installation n'a pas pu se faire : {x}")
        }
    };
    e.inst.etape = Etape::Fini;
}

// --- Fichiers par les services du noyau ---------------------------------------------------------------------------

fn lire(chemin: &str) -> Option<Vec<u8>> {
    let mut t = vec![0u8; 1 << 16];
    loop {
        let n = (s().fichier_lire)(chemin.as_ptr(), chemin.len(), t.as_mut_ptr(), t.len());
        if n < 0 {
            return None;
        }
        if n as usize <= t.len() {
            t.truncate(n as usize);
            return Some(t);
        }
        t = vec![0u8; n as usize];
    }
}

fn ecrire(chemin: &str, d: &[u8]) -> Result<(), String> {
    match (s().fichier_ecrire)(chemin.as_ptr(), chemin.len(), d.as_ptr(), d.len()) {
        0 => Ok(()),
        x => Err(format!("{} non écrit ({})", ascii(chemin), x)),
    }
}

fn creer_dossier(chemin: &str) {
    (s().dossier_creer)(chemin.as_ptr(), chemin.len());
}

/// Le contenu d'un dossier : (nom, dossier).
fn lister(chemin: &str) -> Vec<(String, bool)> {
    let mut t = vec![0u8; 1 << 16];
    let n = (s().dossier)(chemin.as_ptr(), chemin.len(), t.as_mut_ptr(), t.len());
    t.truncate(n.clamp(0, 1 << 16) as usize);
    String::from_utf8_lossy(&t)
        .lines()
        .filter_map(|l| {
            let nom = l.split('\t').next()?;
            let (nom, d) = match nom.strip_suffix('/') {
                Some(n) => (n, true),
                None => (nom, false),
            };
            (!nom.is_empty()).then(|| (String::from(nom), d))
        })
        .collect()
}

fn vider(chemin: &str) {
    for (nom, d) in lister(chemin) {
        let c = format!("{chemin}/{nom}");
        if d {
            vider(&c);
        }
        (s().supprimer)(c.as_ptr(), c.len());
    }
}

/// Copie un dossier ; rend (fichiers, octets).
fn copier(source: &str, cible: &str) -> Result<(u64, u64), String> {
    creer_dossier(cible);
    let (mut n, mut o) = (0, 0);
    for (nom, d) in lister(source) {
        let (a, b) = (format!("{source}/{nom}"), format!("{cible}/{nom}"));
        if d {
            let (x, y) = copier(&a, &b)?;
            n += x;
            o += y;
        } else {
            let donnees = lire(&a).ok_or_else(|| format!("{} illisible", ascii(&a)))?;
            ecrire(&b, &donnees)?;
            // Relu, pour être sûr de ce qui est sur le disque.
            if lire(&b).as_deref() != Some(&donnees[..]) {
                return Err(format!("{} mal écrit", ascii(&b)));
            }
            n += 1;
            o += donnees.len() as u64;
        }
    }
    Ok((n, o))
}

// --- L'installation ------------------------------------------------------------------------------------------------

fn installer(e: &mut Etat, k: usize, m: Mode) -> Result<String, String> {
    let c = &e.inst.disques[k];
    if c.protege.is_some() {
        return Err(String::from("disque protégé"));
    }
    let p = match m {
        Mode::DisqueEntier => c.entier.clone(),
        Mode::ACote => c.a_cote.clone(),
    }
    .map_err(|x| String::from(erreur(x)))?;
    let (numero, ts, secteurs) = (c.numero, c.ts, c.secteurs);
    journal!("Installation : disque {} ({}), {}\n", numero, ascii(&c.nom), if m == Mode::DisqueEntier { "disque entier" } else { "a cote d'un autre systeme" });

    // Le monde est enregistré avant d'être copié.
    crate::jeu::enregistrer_maintenant(e);

    // 1. La table des partitions, le volume EFI, la place du magasin.
    let mut d = DisqueNoyau { numero, ts, secteurs };
    if m == Mode::DisqueEntier || p.magasin_neuf {
        gpt::ecrire(&mut d, &p.table).map_err(|x| format!("table des partitions : {}", erreur(x)))?;
        journal!("Installation : table GPT ecrite ({} partitions)\n", p.table.partitions().count());
    }
    if p.efi_neuve {
        let v = fat32::formater(&mut d, p.efi.1.premier, p.efi.1.secteurs(), "VOXELASM", (s().aleatoire)() as u32)
            .map_err(|x| format!("volume EFI : {}", erreur(x)))?;
        journal!("Installation : volume EFI prepare (FAT32, {} clusters)\n", v.clusters);
    }
    // Le début du magasin à zéro : sans copie du monde, le noyau y préparera un magasin neuf.
    let vide = vec![0u8; 8192];
    if !d.ecrire(p.magasin.1.premier, &vide) {
        return Err(String::from("magasin : écriture impossible"));
    }

    // 2. Le noyau relit la table : le volume EFI est monté.
    let montes = (s().disque_explorer)(numero);
    let efi = volume_de(numero, p.efi.1.premier).ok_or_else(|| format!("volume EFI introuvable après relecture ({montes} volume(s))"))?;
    let v = format!("#{efi}:");
    journal!("Installation : volume EFI monte (partition {})\n", efi);

    // 3. Le système : le chargeur, l'emplacement A (une installation précédente est remplacée).
    for dossier in ["/EFI", "/EFI/VOXELASM", "/VOXELASM", "/VOXELASM/A"] {
        creer_dossier(&format!("{v}{dossier}"));
    }
    vider(&format!("{v}/VOXELASM/A"));
    vider(&format!("{v}/VOXELASM/B"));
    let b = format!("{v}/VOXELASM/B");
    (s().supprimer)(b.as_ptr(), b.len());
    let chargeur = lire("/EFI/BOOT/BOOTX64.EFI").ok_or("chargeur illisible")?;
    ecrire(&format!("{v}/EFI/VOXELASM/BOOTX64.EFI"), &chargeur)?;
    if m == Mode::DisqueEntier {
        // Le chemin par défaut : le disque démarre même sans entrée du firmware.
        creer_dossier(&format!("{v}/EFI/BOOT"));
        ecrire(&format!("{v}/EFI/BOOT/BOOTX64.EFI"), &chargeur)?;
    }
    let (fichiers, octets) = copier("/SYSTEME", &format!("{v}/VOXELASM/A"))?;
    ecrire(&format!("{v}/VOXELASM/ETAT.TXT"), b"actif A\n")?;
    // Les options de la machine (clavier…), sans celles des essais.
    let options: Vec<&str> = s().options().split_ascii_whitespace().filter(|o| !o.starts_with("test-") && !o.starts_with("sans-")).collect();
    let o = format!("{v}/VOXELASM/OPTIONS.TXT");
    if options.is_empty() {
        (s().supprimer)(o.as_ptr(), o.len());
    } else {
        ecrire(&o, format!("{}\n", options.join(" ")).as_bytes())?;
    }
    journal!("Installation : systeme copie ({} fichiers, {} octets) et chargeur\n", fichiers + 1, octets + chargeur.len() as u64);

    // 4. Le monde : le magasin copié (chiffré), qui prend toute sa partition.
    let copie = (s().magasin_copier)(numero, p.magasin.1.premier, p.magasin.1.secteurs());
    let monde = if copie > 0 {
        journal!("Installation : monde copie ({} secteurs)\n", copie);
        "ce monde est copié"
    } else {
        journal!("Installation : monde non copie ({}), un monde neuf sera cree\n", copie);
        "un monde neuf y sera créé"
    };

    // 5. L'entrée de démarrage du firmware.
    let chemin = uefi::chemin(p.efi.0, p.efi.1.premier, p.efi.1.secteurs(), p.efi.1.unique, uefi::CHEMIN_CHARGEUR);
    let entree = match entree_demarrage(&chemin) {
        Ok(n) => {
            journal!("Installation : entree de demarrage Boot{:04X} en tete de BootOrder\n", n);
            format!("Le firmware démarre VoxelAsm en premier (entrée Boot{n:04X}).")
        }
        Err(x) => {
            journal!("Installation : pas d'entree de demarrage ({})\n", ascii(&x));
            if m == Mode::DisqueEntier {
                String::from("Pas d'entrée du firmware : choisissez ce disque au démarrage.")
            } else {
                format!("Pas d'entrée du firmware ({x}) : ajoutez \\EFI\\VOXELASM\\BOOTX64.EFI à la main.")
            }
        }
    };
    Ok(format!("VoxelAsm est installé sur le disque {numero} ; {monde}.\n{entree}\nRetirez la clé et redémarrez."))
}

/// Le volume monté d'une partition (disque entier `disque`, premier secteur `premier`) : son numéro pour `#N:`.
fn volume_de(disque: u32, premier: u64) -> Option<u32> {
    let mut t = vec![0u8; 4096];
    let n = (s().volumes)(t.as_mut_ptr(), t.len());
    t.truncate(n.clamp(0, 4096) as usize);
    String::from_utf8_lossy(&t).lines().find_map(|l| {
        let c: Vec<&str> = l.split('\t').collect();
        (c.len() >= 5 && c[1].parse() == Ok(disque) && c[4].parse() == Ok(premier)).then(|| c[3].parse().ok()).flatten()
    })
}

fn variable(nom: &[u16]) -> Option<Vec<u8>> {
    let mut t = vec![0u8; 4096];
    let n = (s().variable_lire)(nom.as_ptr(), nom.len(), uefi::GUID_GLOBAL.as_ptr(), t.as_mut_ptr(), t.len());
    if n < 0 || n as usize > t.len() {
        return None;
    }
    t.truncate(n as usize);
    Some(t)
}

/// Écrit `Boot####` (un numéro libre, ou celui d'une installation précédente au même endroit) et le met en tête de
/// `BootOrder`.
fn entree_demarrage(chemin: &[u8]) -> Result<u16, String> {
    let ordre = variable(&uefi::nom("BootOrder")).unwrap_or_default();
    let mut numero = None;
    for n in uefi::numeros(&ordre) {
        if variable(&uefi::nom_option(n)).is_some_and(|o| uefi::chemin_de(&o) == Some(chemin)) {
            numero = Some(n);
            break;
        }
    }
    let n = match numero {
        Some(n) => n,
        None => (0..0xFFFFu16).find(|&n| variable(&uefi::nom_option(n)).is_none()).ok_or("plus de numéro libre")?,
    };
    let option = uefi::option(uefi::DESCRIPTION, chemin);
    let nom = uefi::nom_option(n);
    if (s().variable_ecrire)(nom.as_ptr(), nom.len(), uefi::GUID_GLOBAL.as_ptr(), uefi::ATTRIBUTS, option.as_ptr(), option.len()) != 0 {
        return Err(String::from("variable du firmware refusée"));
    }
    let nouvel = uefi::ordre_avec(&ordre, n);
    let o = uefi::nom("BootOrder");
    if (s().variable_ecrire)(o.as_ptr(), o.len(), uefi::GUID_GLOBAL.as_ptr(), uefi::ATTRIBUTS, nouvel.as_ptr(), nouvel.len()) != 0 {
        return Err(String::from("ordre de démarrage refusé"));
    }
    // Relu, pour être sûr.
    if variable(&nom).as_deref() != Some(&option[..]) {
        return Err(String::from("entrée relue différente"));
    }
    Ok(n)
}

/// L'option d'essai `test-installer=entier|a-cote` : une fois le monde prêt, sur le premier disque possible.
pub fn avancer(e: &mut Etat) {
    if e.inst.essai {
        return;
    }
    let Some(mode) = s().options().split_ascii_whitespace().find_map(|o| o.strip_prefix("test-installer=")) else {
        e.inst.essai = true;
        return;
    };
    if e.h.form.is_some() || e.ecran != Ecran::Jeu {
        return;
    }
    e.inst.essai = true;
    let m = if mode == "entier" { Mode::DisqueEntier } else { Mode::ACote };
    e.inst.disques = chercher();
    for c in &e.inst.disques {
        journal!(
            "Installation : {}{}\n",
            ascii(&decrire(c)),
            c.protege.map_or(String::new(), |p| format!(" ({})", ascii(p)))
        );
    }
    let Some(k) = e.inst.disques.iter().position(|c| c.protege.is_none() && if m == Mode::DisqueEntier { c.entier.is_ok() } else { c.a_cote.is_ok() }) else {
        journal!("Installation : aucun disque possible\n");
        return;
    };
    e.inst.choix = k;
    e.ecran = Ecran::Installation;
    lancer(e, k, m);
    journal!("Installation : essai fini\n");
}
