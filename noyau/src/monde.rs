//! Le moteur du monde : chargé depuis `\VOXELASM\MONDE.ELF` (compilé à part, avec SSE), projeté en haut de
//! l'espace d'adressage avec les droits du noyau, puis lancé dans une tâche dont les registres SSE sont sauvés.
//! Il reçoit les services du noyau (contrat dans `services/`) et prend l'écran, le clavier et la souris.

extern crate alloc;

use alloc::sync::Arc;
use core::alloc::Layout;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use demarrage::{FormatPixel, InfosDemarrage};
use alloc::string::String;
use alloc::vec::Vec;
use services::{Ecran, Entree, EtatMagasin, Evenement, ImageProgramme, MONDE_TAILLE, MONDE_VIRTUEL, Services};

use crate::fat::Volume;
use crate::memoire::{self, PAGE};
use crate::taches::{self, Signal};
use crate::{coeurs, cpu, ecran, entrees, horloge};

static ACTIF: AtomicBool = AtomicBool::new(false);

/// Vrai quand le moteur du monde tourne : il a l'écran.
pub fn actif() -> bool {
    ACTIF.load(Ordering::Acquire)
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

/// Projette les segments de l'ELF ; rend le point d'entrée.
fn charger(d: &[u8]) -> Result<u64, &'static str> {
    if d.len() < 64 || &d[0..4] != b"\x7FELF" || d[4] != 2 || d[5] != 1 || u16_(d, 16) != 2 || u16_(d, 18) != 0x3E {
        return Err("pas un exécutable ELF x86-64");
    }
    let entree = u64_(d, 24);
    let (phoff, phentsize, phnum) = (u64_(d, 32) as usize, u16_(d, 54) as usize, u16_(d, 56) as usize);
    if phentsize < 56 || phoff.checked_add(phentsize * phnum).is_none_or(|f| f > d.len()) {
        return Err("en-têtes de programme invalides");
    }
    let dedans = |v: u64, n: u64| v >= MONDE_VIRTUEL && v.checked_add(n).is_some_and(|f| f <= MONDE_VIRTUEL + MONDE_TAILLE);
    let mut segments = alloc::vec::Vec::new();
    for i in 0..phnum {
        let h = &d[phoff + i * phentsize..];
        if u32_(h, 0) != 1 {
            continue;
        }
        let drapeaux = u32_(h, 4);
        let (offset, vaddr, filesz, memsz) = (u64_(h, 8), u64_(h, 16), u64_(h, 32), u64_(h, 40));
        if memsz == 0 {
            continue;
        }
        if filesz > memsz || offset.checked_add(filesz).is_none_or(|f| f > d.len() as u64) || !dedans(vaddr, memsz) {
            return Err("segment hors de sa place");
        }
        let debut = vaddr & !(PAGE - 1);
        let pages = (vaddr + memsz - debut).div_ceil(PAGE);
        // Les segments sont alignés sur des pages (monde/link.ld) : aucune page n'est partagée.
        memoire::projeter_neuf(debut, pages).ok_or("plus de mémoire")?;
        unsafe {
            core::ptr::copy_nonoverlapping(d.as_ptr().add(offset as usize), vaddr as *mut u8, filesz as usize);
        }
        segments.push((debut, pages, drapeaux & 2 != 0, drapeaux & 1 != 0));
    }
    if segments.is_empty() || !dedans(entree, 1) {
        return Err("point d'entrée hors de l'image");
    }
    for (debut, pages, ecriture, execution) in segments {
        memoire::proteger(debut, pages, ecriture, execution);
    }
    Ok(entree)
}

/// Charge le moteur du monde et le lance : de préférence la copie lue par le chargeur (qui ne dépend d'aucun
/// pilote de disque), sinon depuis le volume de démarrage. Rend faux s'il n'est pas là.
pub fn lancer(infos: &InfosDemarrage, volume: Option<&Arc<Volume>>) -> bool {
    let fichier;
    let d: &[u8] = if infos.monde_taille != 0 {
        // Pages du chargeur, que le noyau garde : lues par la carte directe.
        let p = memoire::virt(infos.monde_physique) as *const u8;
        unsafe { core::slice::from_raw_parts(p, infos.monde_taille as usize) }
    } else {
        let chemin = crate::systeme::traduire("/SYSTEME/MONDE.ELF").unwrap_or_default();
        match volume.map(|v| v.lire(&chemin)) {
            Some(Ok(f)) => {
                fichier = f;
                &fichier
            }
            _ => {
                journal!("Monde : MONDE.ELF absent\n");
                return false;
            }
        }
    };
    let Some(surface) = ecran::principal() else {
        journal!("Monde : pas d'écran\n");
        return false;
    };
    let (base, pas, format) = surface.brut();
    if format == FormatPixel::Masques {
        journal!("Monde : format d'écran non géré\n");
        return false;
    }
    let entree = match charger(d) {
        Ok(e) => e,
        Err(e) => {
            journal!("Monde : {}\n", e);
            return false;
        }
    };
    let services = alloc::boxed::Box::leak(alloc::boxed::Box::new(Services {
        magie: services::MAGIE,
        coeurs: coeurs::nombre() as u32,
        ecran: Ecran { base, largeur: surface.largeur, hauteur: surface.hauteur, pas, bvr: format == FormatPixel::Bvr },
        journal: s_journal,
        panne: s_panne,
        allouer: s_allouer,
        liberer: s_liberer,
        ns: s_ns,
        lancer: s_lancer,
        ceder: s_ceder,
        dormir: s_dormir,
        attendre: s_attendre,
        reveiller: s_reveiller,
        evenement: s_evenement,
        aleatoire: s_aleatoire,
        magasin_lire: s_magasin_lire,
        magasin_ecrire: s_magasin_ecrire,
        magasin_cles: s_magasin_cles,
        magasin_instantane: s_magasin_instantane,
        magasin_etat: s_magasin_etat,
        magasin_effacer: s_magasin_effacer,
        options: infos.options.as_ptr(),
        options_taille: (infos.options_taille as usize).min(infos.options.len()),
        date: s_date,
        volumes: s_volumes,
        dossier: s_dossier,
        fichier_lire: s_fichier_lire,
        fichier_ecrire: s_fichier_ecrire,
        programme_lancer: s_programme_lancer,
        programme_arreter: s_programme_arreter,
        programme_etat: s_programme_etat,
        programme_image: s_programme_image,
        programme_entree: s_programme_entree,
        programme_son: s_programme_son,
        son_place: s_son_place,
        son_ecrire: s_son_ecrire,
        programme_demande: s_programme_demande,
        programme_repondre: s_programme_repondre,
        code_installer: s_code_installer,
        code_retirer: s_code_retirer,
        reseau: s_reseau,
        refus: s_refus,
        systeme: s_systeme,
        disques: s_disques,
        disque_lire: s_disque_lire,
        disque_ecrire: s_disque_ecrire,
        disque_explorer: s_disque_explorer,
        variable_lire: s_variable_lire,
        variable_ecrire: s_variable_ecrire,
        magasin_copier: s_magasin_copier,
        dossier_creer: s_dossier_creer,
        supprimer: s_supprimer,
        maison: s_maison,
        magasin_lire_liste: s_magasin_lire_liste,
    }));
    journal!("Monde : MONDE.ELF charge ({} Kio), entree {:#x}\n", d.len() / 1024, entree);
    ACTIF.store(true, Ordering::Release);
    entrees::brancher_monde();
    let f: extern "sysv64" fn(usize) = unsafe { core::mem::transmute(entree as usize) };
    taches::lancer_monde(f, services as *const Services as usize);
    true
}

// --- Services --------------------------------------------------------------------------------------------------

/// Les droits refusés aux programmes, en attendant que le monde les prenne (les plus vieux s'en vont).
static REFUS: crate::verrou::Verrou<alloc::collections::VecDeque<services::Refus>> = crate::verrou::Verrou::new(alloc::collections::VecDeque::new());

/// Un programme s'est vu refuser un droit (le monde le note dans son journal de sécurité).
pub fn noter_refus(pid: u64, nom: &str, droit: u32) {
    let mut n = [0u8; 16];
    let k = nom.len().min(16);
    n[..k].copy_from_slice(&nom.as_bytes()[..k]);
    let mut r = REFUS.prendre();
    if r.len() >= 64 {
        r.pop_front();
    }
    r.push_back(services::Refus { pid, droit, nom: n });
}

extern "sysv64" fn s_refus(sortie: *mut services::Refus) -> bool {
    match REFUS.prendre().pop_front() {
        Some(r) => {
            unsafe { sortie.write(r) };
            true
        }
        None => false,
    }
}

fn texte<'a>(t: *const u8, n: usize) -> &'a str {
    let octets = unsafe { core::slice::from_raw_parts(t, n) };
    core::str::from_utf8(octets).unwrap_or("(texte invalide)")
}

extern "sysv64" fn s_journal(t: *const u8, n: usize) {
    crate::serie::ecrire(format_args!("{}", texte(t, n)));
}

extern "sysv64" fn s_panne(t: *const u8, n: usize) -> ! {
    crate::panne::monde(texte(t, n))
}

extern "sysv64" fn s_allouer(taille: usize, alignement: usize) -> *mut u8 {
    match Layout::from_size_align(taille.max(1), alignement.max(1)) {
        Ok(l) => unsafe { alloc::alloc::alloc(l) },
        Err(_) => core::ptr::null_mut(),
    }
}

extern "sysv64" fn s_liberer(p: *mut u8, taille: usize, alignement: usize) {
    if let Ok(l) = Layout::from_size_align(taille.max(1), alignement.max(1)) {
        unsafe { alloc::alloc::dealloc(p, l) };
    }
}

extern "sysv64" fn s_ns() -> u64 {
    horloge::ns()
}

extern "sysv64" fn s_lancer(f: extern "sysv64" fn(usize), arg: usize) -> u64 {
    taches::lancer_monde(f, arg)
}

extern "sysv64" fn s_ceder() {
    taches::ceder();
}

extern "sysv64" fn s_dormir(us: u64) {
    taches::dormir_ns(us.saturating_mul(1000));
}

/// Attentes sur une adresse : un signal par seau.
static SEAUX: [Signal; 64] = [const { Signal::new() }; 64];

fn seau(a: *const u32) -> &'static Signal {
    &SEAUX[((a as usize >> 2).wrapping_mul(0x9E37_79B9) >> 26) & 63]
}

extern "sysv64" fn s_attendre(a: *const u32, valeur: u32, delai_ms: u64) -> bool {
    let mot = unsafe { &*(a as *const AtomicU32) };
    seau(a).attendre_que(delai_ms, || mot.load(Ordering::Acquire) != valeur)
}

extern "sysv64" fn s_reveiller(a: *const u32) {
    seau(a).signaler();
}

extern "sysv64" fn s_evenement(sortie: *mut Evenement) -> bool {
    let Some(e) = entrees::lire_monde() else { return false };
    let x = match e {
        entrees::Evenement::Touche { usage, appuyee, caractere, .. } => Evenement {
            genre: services::TOUCHE,
            usage: u32::from(usage),
            appuyee,
            caractere: caractere.map_or(0, u32::from),
            ..Evenement::default()
        },
        entrees::Evenement::Souris { dx, dy, molette, boutons } => Evenement {
            genre: services::SOURIS,
            dx,
            dy,
            molette,
            boutons: u32::from(boutons),
            ..Evenement::default()
        },
    };
    unsafe { *sortie = x };
    true
}

/// Un nombre aléatoire (rdrand si le processeur l'a, sinon horloge mêlée).
pub fn aleatoire() -> u64 {
    s_aleatoire()
}

fn octets<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(p, n) } }
}

/// Copie ce qui tient dans le tampon ; rend la longueur entière.
fn rendre(d: &[u8], tampon: *mut u8, capacite: usize) -> i64 {
    let n = d.len().min(capacite);
    if n > 0 {
        unsafe { core::ptr::copy_nonoverlapping(d.as_ptr(), tampon, n) };
    }
    d.len() as i64
}

fn code(e: magasin::Erreur) -> i64 {
    match e {
        magasin::Erreur::Plein | magasin::Erreur::TropGros => services::PLEIN,
        _ => services::ERREUR,
    }
}

extern "sysv64" fn s_magasin_lire(cle: *const u8, n: usize, tampon: *mut u8, capacite: usize) -> i64 {
    match crate::magasin::avec(|m| m.lire(octets(cle, n))) {
        None => services::SANS_MAGASIN,
        Some(Ok(Some(v))) => rendre(&v, tampon, capacite),
        Some(Ok(None)) => services::ABSENT,
        Some(Err(e)) => code(e),
    }
}

extern "sysv64" fn s_magasin_ecrire(ops: *const u8, n: usize) -> i64 {
    if !crate::magasin::present() {
        return services::SANS_MAGASIN;
    }
    match crate::magasin::ecrire_code(octets(ops, n)) {
        Ok(numero) => numero as i64,
        Err(e) => code(e),
    }
}

extern "sysv64" fn s_magasin_effacer() -> i64 {
    let debut = crate::horloge::ns();
    match crate::magasin::avec(|m| m.effacer_passe(crate::magasin::date())) {
        None => services::SANS_MAGASIN,
        Some(Ok(n)) => {
            journal!("Magasin : passe efface ({} blocs mis a zero, {} ms)\n", n, (crate::horloge::ns() - debut) / 1_000_000);
            n as i64
        }
        Some(Err(e)) => code(e),
    }
}

extern "sysv64" fn s_magasin_cles(prefixe: *const u8, n: usize, tampon: *mut u8, capacite: usize) -> i64 {
    let Some(cles) = crate::magasin::avec(|m| m.cles(octets(prefixe, n))) else { return services::SANS_MAGASIN };
    let mut d = alloc::vec::Vec::new();
    for c in cles {
        d.extend_from_slice(&(c.len() as u16).to_le_bytes());
        d.extend_from_slice(&c);
    }
    rendre(&d, tampon, capacite)
}

extern "sysv64" fn s_magasin_lire_liste(cles: *const u8, n: usize, f: services::RecevoirValeur, contexte: *mut u8) -> i64 {
    let mut reste = octets(cles, n);
    let suite = core::iter::from_fn(|| {
        let (l, d) = reste.split_first_chunk::<2>()?;
        let (cle, d) = d.split_at_checked(usize::from(u16::from_le_bytes(*l)))?;
        reste = d;
        Some(cle)
    });
    crate::magasin::avec(|m| m.lire_liste(suite, &mut |c, v| f(contexte, c.as_ptr(), c.len(), v.as_ptr(), v.len())))
        .map_or(services::SANS_MAGASIN, |n| n as i64)
}

extern "sysv64" fn s_magasin_instantane(nom: *const u8, n: usize, garder: u32) -> i64 {
    if !crate::magasin::present() {
        return services::SANS_MAGASIN;
    }
    match crate::magasin::instantane(texte(nom, n), garder as usize) {
        Ok(numero) => numero as i64,
        Err(e) => code(e),
    }
}

extern "sysv64" fn s_magasin_etat(sortie: *mut EtatMagasin) -> bool {
    let Some(e) = crate::magasin::avec(|m| {
        let e = m.etat();
        EtatMagasin { blocs: e.blocs, utilises: e.utilises, cles: e.cles as u64, numero: e.numero, instantanes: m.instantanes().len() as u32 }
    }) else {
        return false;
    };
    unsafe { *sortie = e };
    true
}

extern "sysv64" fn s_aleatoire() -> u64 {
    cpu::aleatoire()
}

// --- Système, disques, variables du firmware (installation et mises à jour) -------------------------------------

extern "sysv64" fn s_systeme(operation: u32) -> i64 {
    use crate::systeme;
    match operation {
        services::systeme::ETAT => {
            let e = systeme::emplacement();
            let releve = if e == 0 { 0 } else { demarrage::ab::autre(e) };
            i64::from(e) | i64::from(releve) << 8 | i64::from(u8::from(systeme::en_essai())) << 16 | i64::from(systeme::repli()) << 24
        }
        services::systeme::CONFIRMER => {
            systeme::confirmer();
            0
        }
        services::systeme::ESSAYER => match systeme::essayer() {
            Ok(()) => 0,
            Err(e) => {
                journal!("Systeme : essai impossible ({})\n", e);
                services::ERREUR
            }
        },
        _ => services::ERREUR,
    }
}

/// Un disque entier, d'après son numéro.
fn disque_entier(n: u32) -> Option<Arc<crate::disques::Disque>> {
    crate::disques::liste().into_iter().find(|d| d.numero == n && d.partition.is_none() && !d.retire())
}

/// Disque qu'on ne doit pas écrire en entier : celui du système qui tourne, celui du magasin ouvert.
fn disque_protege(n: u32) -> bool {
    crate::stockage::disque_demarrage() == Some(n) || crate::magasin::disque() == Some(n)
}

extern "sysv64" fn s_disques(tampon: *mut u8, capacite: usize) -> i64 {
    let demarrage = crate::stockage::disque_demarrage();
    let magasin = crate::magasin::disque();
    let mut s = String::new();
    for d in crate::disques::liste().iter().filter(|d| d.partition.is_none() && !d.retire()) {
        s.push_str(&alloc::format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            d.numero,
            d.genre,
            d.modele.replace('\t', " "),
            d.taille_secteur,
            d.secteurs,
            u8::from(demarrage == Some(d.numero)),
            u8::from(magasin == Some(d.numero))
        ));
    }
    rendre(s.as_bytes(), tampon, capacite)
}

const DISQUE_MAX: usize = 1 << 20;

extern "sysv64" fn s_disque_lire(disque: u32, lba: u64, tampon: *mut u8, n: usize) -> i64 {
    let Some(d) = disque_entier(disque) else { return services::INTROUVABLE };
    if n > DISQUE_MAX || n % d.taille_secteur as usize != 0 || tampon.is_null() {
        return services::ERREUR;
    }
    let t = unsafe { core::slice::from_raw_parts_mut(tampon, n) };
    match d.lire(lba, t) {
        Ok(()) => n as i64,
        Err(_) => services::MATERIEL,
    }
}

extern "sysv64" fn s_disque_ecrire(disque: u32, lba: u64, donnees: *const u8, n: usize) -> i64 {
    let Some(d) = disque_entier(disque) else { return services::INTROUVABLE };
    if disque_protege(disque) {
        journal!("Disque {} : ecriture refusee (disque du systeme ou du magasin)\n", disque);
        return services::REFUSE;
    }
    if n > DISQUE_MAX || n % d.taille_secteur as usize != 0 {
        return services::ERREUR;
    }
    match d.ecrire(lba, octets(donnees, n)).and_then(|_| d.vider()) {
        Ok(()) => n as i64,
        Err(_) => services::MATERIEL,
    }
}

extern "sysv64" fn s_disque_explorer(disque: u32) -> i64 {
    if disque_entier(disque).is_none() {
        return services::INTROUVABLE;
    }
    if disque_protege(disque) {
        return services::REFUSE;
    }
    crate::stockage::reexplorer(disque).len() as i64
}

extern "sysv64" fn s_magasin_copier(disque: u32, lba: u64, secteurs: u64) -> i64 {
    let Some(d) = disque_entier(disque) else { return services::INTROUVABLE };
    if disque_protege(disque) {
        return services::REFUSE;
    }
    let debut = crate::horloge::ns();
    match crate::magasin::copier(&d, lba, secteurs) {
        Ok((n, octets)) => {
            journal!(
                "Magasin : copie sur le disque {}, {} ({} ecrits et relus, {} ms)\n",
                disque,
                crate::disques::taille_lisible(n * u64::from(d.taille_secteur)),
                crate::disques::taille_lisible(octets),
                (crate::horloge::ns() - debut) / 1_000_000
            );
            n as i64
        }
        Err(e) => {
            journal!("Magasin : copie impossible ({})\n", e);
            services::ERREUR
        }
    }
}

/// Les services d'exécution du firmware s'appellent un à la fois.
static VARIABLES: taches::Exclusif<()> = taches::Exclusif::new(());

/// La fonction n° `decalage` (en octets) de la table des services d'exécution du firmware.
fn service_firmware(decalage: u64) -> Option<usize> {
    let rt = crate::alimentation::services_execution();
    if rt == 0 || memoire::traduire(rt).is_none() {
        return None;
    }
    let f = unsafe { *((rt + decalage) as *const usize) };
    (f != 0 && memoire::traduire(f as u64).is_some()).then_some(f)
}

/// Nom UTF-16 terminé par un zéro (aligné : le firmware le vérifie).
fn nom_variable(nom: *const u16, n: usize) -> Option<Vec<u16>> {
    if nom.is_null() || n == 0 || n > 256 {
        return None;
    }
    let mut v: Vec<u16> = unsafe { core::slice::from_raw_parts(nom, n) }.to_vec();
    v.push(0);
    Some(v)
}

extern "sysv64" fn s_variable_lire(nom: *const u16, n: usize, guid: *const u8, tampon: *mut u8, capacite: usize) -> i64 {
    let (Some(nom), Some(f)) = (nom_variable(nom, n), service_firmware(72)) else { return services::ERREUR };
    let mut g = [0u8; 16];
    g.copy_from_slice(octets(guid, 16));
    let mut t = alloc::vec![0u8; capacite.max(1)];
    let mut taille = capacite;
    let mut attributs = 0u32;
    let f: extern "efiapi" fn(*const u16, *const u8, *mut u32, *mut usize, *mut u8) -> usize = unsafe { core::mem::transmute(f) };
    let s = {
        let _v = VARIABLES.prendre();
        f(nom.as_ptr(), g.as_ptr(), &mut attributs, &mut taille, t.as_mut_ptr())
    };
    match s {
        0 => rendre(&t[..taille], tampon, capacite),
        _ if s == (1 << 63) | 14 => services::INTROUVABLE,
        // Tampon trop petit : la taille voulue (plus grande que la capacité).
        _ if s == (1 << 63) | 5 => taille as i64,
        _ => services::MATERIEL,
    }
}

extern "sysv64" fn s_variable_ecrire(nom: *const u16, n: usize, guid: *const u8, attributs: u32, donnees: *const u8, taille: usize) -> i64 {
    let (Some(nom), Some(f)) = (nom_variable(nom, n), service_firmware(88)) else { return services::ERREUR };
    let mut g = [0u8; 16];
    g.copy_from_slice(octets(guid, 16));
    let d: Vec<u8> = octets(donnees, taille).to_vec();
    let f: extern "efiapi" fn(*const u16, *const u8, u32, usize, *const u8) -> usize = unsafe { core::mem::transmute(f) };
    let s = {
        let _v = VARIABLES.prendre();
        f(nom.as_ptr(), g.as_ptr(), attributs, d.len(), if d.is_empty() { core::ptr::null() } else { d.as_ptr() })
    };
    if s == 0 {
        0
    } else {
        journal!("Firmware : variable non ecrite (etat {:#x})\n", s);
        services::MATERIEL
    }
}

// --- Date, fichiers, programmes ---------------------------------------------------------------------------------

extern "sysv64" fn s_date() -> i64 {
    crate::processus::date_unix().unwrap_or(-1)
}

extern "sysv64" fn s_volumes(tampon: *mut u8, capacite: usize) -> i64 {
    let demarrage = crate::stockage::demarrage();
    let mut s = String::new();
    for (v, disque, partition, premier) in crate::stockage::volumes_detail() {
        let d = demarrage.as_ref().is_some_and(|x| Arc::ptr_eq(x, &v));
        s.push_str(&alloc::format!("{}\t{}\t{}\t{}\t{}\n", v.nom, disque, u8::from(d), partition, premier));
    }
    rendre(s.as_bytes(), tampon, capacite)
}

extern "sysv64" fn s_dossier(chemin: *const u8, n: usize, tampon: *mut u8, capacite: usize) -> i64 {
    let (volume, chemin) = match crate::processus::resoudre(texte(chemin, n)) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let liste = match volume.lister(&chemin) {
        Ok(l) => l,
        Err(e) => return crate::processus::erreur_fat(e),
    };
    let mut s = String::new();
    for x in liste.iter().filter(|x| !x.cache()) {
        s.push_str(&alloc::format!("{}{}\t{}\n", x.nom, if x.dossier { "/" } else { "" }, x.taille));
    }
    rendre(s.as_bytes(), tampon, capacite)
}

extern "sysv64" fn s_fichier_lire(chemin: *const u8, n: usize, tampon: *mut u8, capacite: usize) -> i64 {
    let (volume, chemin) = match crate::processus::resoudre(texte(chemin, n)) {
        Ok(x) => x,
        Err(e) => return e,
    };
    match volume.lire(&chemin) {
        Ok(d) => rendre(&d, tampon, capacite),
        Err(e) => crate::processus::erreur_fat(e),
    }
}

extern "sysv64" fn s_dossier_creer(chemin: *const u8, n: usize) -> i64 {
    let (volume, chemin) = match crate::processus::resoudre(texte(chemin, n)) {
        Ok(x) => x,
        Err(e) => return e,
    };
    match volume.creer_dossier(&chemin) {
        Ok(()) => 0,
        Err(e) => crate::processus::erreur_fat(e),
    }
}

extern "sysv64" fn s_supprimer(chemin: *const u8, n: usize) -> i64 {
    let (volume, chemin) = match crate::processus::resoudre(texte(chemin, n)) {
        Ok(x) => x,
        Err(e) => return e,
    };
    match volume.supprimer(&chemin) {
        Ok(()) => 0,
        Err(e) => crate::processus::erreur_fat(e),
    }
}

extern "sysv64" fn s_fichier_ecrire(chemin: *const u8, n: usize, donnees: *const u8, taille: usize) -> i64 {
    let (volume, chemin) = match crate::processus::resoudre(texte(chemin, n)) {
        Ok(x) => x,
        Err(e) => return e,
    };
    match volume.ecrire(&chemin, octets(donnees, taille)) {
        Ok(()) => 0,
        Err(e) => crate::processus::erreur_fat(e),
    }
}

extern "sysv64" fn s_maison(op: u32, nom: *const u8, n: usize, k: u64, tampon: *mut u8, taille: usize) -> i64 {
    let t: &mut [u8] = if tampon.is_null() || taille == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(tampon, taille) } };
    crate::processus::maison::service(op, texte(nom, n), k, t)
}

extern "sysv64" fn s_programme_lancer(
    chemin: *const u8,
    n: usize,
    args: *const u8,
    na: usize,
    droits: u32,
    maison: *const u8,
    nm: usize,
) -> i64 {
    match crate::processus::lancer_programme(texte(chemin, n), texte(args, na), droits & appels::DROITS_TOUS, texte(maison, nm)) {
        Ok(pid) => pid as i64,
        Err(e) => e,
    }
}

extern "sysv64" fn s_programme_arreter(pid: u64) -> bool {
    crate::processus::arreter(pid)
}

extern "sysv64" fn s_programme_etat(pid: u64, code: *mut i64) -> u32 {
    match crate::processus::etat(pid) {
        None => services::PROGRAMME_INCONNU,
        Some(None) => services::PROGRAMME_EN_MARCHE,
        Some(Some(c)) => {
            if !code.is_null() {
                unsafe { *code = c };
            }
            services::PROGRAMME_FINI
        }
    }
}

extern "sysv64" fn s_programme_image(pid: u64, deja: u64, pixels: *mut u32, capacite: usize, sortie: *mut ImageProgramme) -> bool {
    let tampon: &mut [u32] = if pixels.is_null() || capacite == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(pixels, capacite) } };
    match crate::processus::image(pid, deja, tampon) {
        Some((largeur, hauteur, numero)) => {
            unsafe { *sortie = ImageProgramme { largeur, hauteur, numero } };
            true
        }
        None => false,
    }
}

extern "sysv64" fn s_programme_entree(pid: u64, x: *const Entree) -> bool {
    crate::processus::donner_entree(pid, unsafe { *x })
}

extern "sysv64" fn s_programme_son(pid: u64, t: *mut [i16; 2], capacite: usize) -> i64 {
    let tampon: &mut [[i16; 2]] = if t.is_null() || capacite == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(t, capacite) } };
    crate::processus::prendre_son(pid, tampon).map_or(-1, |n| n as i64)
}

extern "sysv64" fn s_programme_demande(pid: u64, t: *mut u8, capacite: usize, id: *mut u64) -> i64 {
    let tampon: &mut [u8] = if t.is_null() || capacite == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(t, capacite) } };
    match crate::processus::prendre_demande(pid, tampon) {
        Some((n, i)) => {
            if !id.is_null() {
                unsafe { id.write(i) };
            }
            n as i64
        }
        None => -1,
    }
}

/// Code machine du monde (circuits compilés) : des adresses jamais réutilisées, des pages écrites une fois
/// puis rendues exécutables et en lecture seule (jamais les deux droits à la fois).
static CODE_SUIVANT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(memoire::CODE);

extern "sysv64" fn s_code_installer(o: *const u8, n: usize) -> *const u8 {
    if o.is_null() || n == 0 || n > 64 << 20 {
        return core::ptr::null();
    }
    let pages = (n as u64).div_ceil(PAGE);
    // Une page vide entre deux codes : un saut hors du sien tombe dans un trou.
    let v = CODE_SUIVANT.fetch_add((pages + 1) * PAGE, Ordering::Relaxed);
    if memoire::projeter_neuf(v, pages).is_none() {
        return core::ptr::null();
    }
    unsafe { core::ptr::copy_nonoverlapping(o, v as *mut u8, n) };
    // Aucun autre cœur n'a encore vu ces pages : les droits changés ici valent partout.
    memoire::proteger(v, pages, false, true);
    v as *const u8
}

extern "sysv64" fn s_code_retirer(c: *const u8, n: usize) {
    let v = c as u64;
    if v < memoire::CODE || v >= CODE_SUIVANT.load(Ordering::Relaxed) || v % PAGE != 0 {
        return;
    }
    memoire::retirer(v, (n as u64).div_ceil(PAGE));
}

// --- Réseau du monde -------------------------------------------------------------------------------------------

/// Les prises ouvertes par le monde (poignée = index + 1).
static PRISES: crate::verrou::Verrou<alloc::vec::Vec<Option<alloc::sync::Arc<crate::reseau::Prise>>>> = crate::verrou::Verrou::new(alloc::vec::Vec::new());

fn prise_monde(h: u64, genre: crate::reseau::GenrePrise) -> Result<alloc::sync::Arc<crate::reseau::Prise>, i64> {
    let t = PRISES.prendre();
    match t.get((h as usize).wrapping_sub(1)) {
        Some(Some(p)) if p.genre == genre => Ok(p.clone()),
        _ => Err(-appels::EOBJET),
    }
}

fn ajouter_prise(id: ::reseau::Id, genre: crate::reseau::GenrePrise) -> i64 {
    let p = alloc::sync::Arc::new(crate::reseau::Prise { id, genre });
    let mut t = PRISES.prendre();
    if let Some(i) = t.iter().position(Option::is_none) {
        t[i] = Some(p);
        return i as i64 + 1;
    }
    t.push(Some(p));
    t.len() as i64
}

extern "sysv64" fn s_reseau(op: u32, args: *mut [u64; 4], tampon: *mut u8, n: usize) -> i64 {
    use crate::reseau::{GenrePrise, attendre, avec, pile};
    use ::reseau::tcp::Etat;
    use appels::reseau::{ip_vers_nombre, nombre_vers_ip};
    use services::reseau::*;
    let a = unsafe { &mut *args };
    let t = || unsafe { core::slice::from_raw_parts_mut(tampon, n) };
    let r: Result<i64, i64> = (|| match op {
        ETAT => {
            let e = crate::reseau::etat().ok_or(-appels::ERESEAU)?;
            let o = unsafe { core::slice::from_raw_parts((&raw const e).cast::<u8>(), size_of::<appels::reseau::EtatReseau>()) };
            let t = t();
            let k = o.len().min(t.len());
            t[..k].copy_from_slice(&o[..k]);
            Ok(0)
        }
        RESOUDRE => {
            let nom = core::str::from_utf8(t()).map_err(|_| -appels::EINVALIDE)?;
            crate::reseau::resoudre(nom, a[0]).map(|ip| ip_vers_nombre(ip) as i64).map_err(crate::reseau::erreur_reseau)
        }
        CONNECTER => {
            let id = pile(|r| r.tcp_connecter(nombre_vers_ip(a[0]), a[1] as u16))?;
            let h = ajouter_prise(id, GenrePrise::Tcp);
            attendre(a[2], |r| !matches!(r.tcp_etat(id), Some(Etat::SynEnvoye | Etat::SynRecu)));
            match avec(|r| (r.tcp_etat(id), r.tcp_erreur(id))) {
                Some((Some(Etat::Etabli | Etat::AttenteFermeture), _)) => Ok(h),
                x => {
                    PRISES.prendre()[h as usize - 1] = None;
                    Err(match x {
                        Some((_, Some(e))) => crate::reseau::erreur_reseau(e),
                        _ => -appels::EDELAI,
                    })
                }
            }
        }
        ECOUTER => Ok(ajouter_prise(pile(|r| r.tcp_ecouter(a[0] as u16))?, GenrePrise::Ecouteur)),
        ACCEPTER => {
            let e = prise_monde(a[0], GenrePrise::Ecouteur)?;
            if !attendre(a[1], |r| r.tcp_peut_accepter(e.id)) {
                return Err(-appels::EVIDE);
            }
            let c = pile(|r| r.tcp_accepter(e.id))?.ok_or(-appels::EVIDE)?;
            Ok(ajouter_prise(c, GenrePrise::Tcp))
        }
        LIRE => {
            let c = prise_monde(a[0], GenrePrise::Tcp)?;
            if !attendre(a[1], |r| r.tcp_lisible(c.id)) {
                return Err(-appels::EVIDE);
            }
            pile(|r| r.tcp_lire(c.id, t())).map(|k| k as i64)
        }
        ECRIRE => {
            let c = prise_monde(a[0], GenrePrise::Tcp)?;
            let d = t();
            let mut fait = 0;
            while fait < d.len() {
                fait += pile(|r| r.tcp_envoyer(c.id, &d[fait..]))?;
                if fait < d.len() {
                    attendre(100, |r| r.tcp_place(c.id) > 0 || r.tcp_erreur(c.id).is_some());
                }
            }
            Ok(d.len() as i64)
        }
        FERMER => {
            let mut p = PRISES.prendre();
            match p.get_mut((a[0] as usize).wrapping_sub(1)) {
                Some(x @ Some(_)) => {
                    let prise = x.take();
                    drop(p);
                    drop(prise);
                    Ok(0)
                }
                _ => Err(-appels::EOBJET),
            }
        }
        UDP_OUVRIR => Ok(ajouter_prise(pile(|r| r.udp_ouvrir(a[0] as u16))?, GenrePrise::Udp)),
        UDP_ENVOYER => {
            let u = prise_monde(a[0], GenrePrise::Udp)?;
            pile(|r| r.udp_envoyer(u.id, nombre_vers_ip(a[1]), a[2] as u16, t())).map(|_| 0)
        }
        UDP_RECEVOIR => {
            let u = prise_monde(a[0], GenrePrise::Udp)?;
            if !attendre(a[1], |r| r.udp_attend(u.id)) {
                return Err(-appels::EVIDE);
            }
            let (ip, port, d) = pile(|r| r.udp_recevoir(u.id))?.ok_or(-appels::EVIDE)?;
            let t = t();
            let k = d.len().min(t.len());
            t[..k].copy_from_slice(&d[..k]);
            a[3] = (ip_vers_nombre(ip) << 16) | u64::from(port);
            Ok(d.len() as i64)
        }
        DISTANT => {
            let c = prise_monde(a[0], GenrePrise::Tcp)?;
            let (ip, port) = avec(|r| r.tcp_distant(c.id)).flatten().ok_or(-appels::EOBJET)?;
            Ok(((ip_vers_nombre(ip) << 16) | u64::from(port)) as i64)
        }
        _ => Err(-appels::EINCONNU),
    })();
    r.unwrap_or_else(|e| e)
}

extern "sysv64" fn s_programme_repondre(pid: u64, id: u64, statut: i64, o: *const u8, n: usize) -> bool {
    let octets: &[u8] = if o.is_null() || n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(o, n) } };
    crate::processus::repondre(pid, id, statut, octets)
}

extern "sysv64" fn s_son_place() -> usize {
    crate::son::place()
}

extern "sysv64" fn s_son_ecrire(t: *const [i16; 2], n: usize) -> usize {
    if t.is_null() || n == 0 {
        return 0;
    }
    crate::son::ecrire(unsafe { core::slice::from_raw_parts(t, n) })
}
