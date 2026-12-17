//! Chargeur UEFI du système (`\EFI\BOOT\BOOTX64.EFI`).
//!
//! 1. choisit l'emplacement du système (`\VOXELASM\A\` ou `\VOXELASM\B\`, d'après `\VOXELASM\ETAT.TXT` : voir
//!    `demarrage::ab` ; essai d'une mise à jour, retour à l'emplacement actif si elle ne démarre pas), y lit le
//!    noyau (`NOYAU.ELF`) et le moteur du monde (`MONDE.ELF`), et les options (`\VOXELASM\OPTIONS.TXT`, facultatif)
//!    sur le volume de démarrage ;
//! 2. copie le noyau en mémoire et prépare les tables des pages : mémoire vue à l'identique (pages de 1 Gio si le
//!    processeur les connaît, sinon de 2 Mio) jusqu'au bout de la carte de la mémoire et de l'écran, noyau en haut
//!    de l'espace d'adressage ;
//! 3. relève l'écran (GOP), la table ACPI, la fréquence du processeur ;
//! 4. quitte le firmware (`ExitBootServices`) et saute au noyau avec [`InfosDemarrage`] dans `rdi`.

#![no_std]
#![no_main]

mod efi;

use core::arch::asm;
use core::ffi::c_void;
use core::fmt::{self, Write};
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use demarrage::ab::{self, Etat};
use demarrage::{Ecran, FormatPixel, InfosDemarrage, MAGIE, NOYAU_VIRTUEL, OPTIONS_MAX, VolumeDemarrage};
use efi::*;

const PAGE: u64 = 4096;
const GIO: u64 = 1 << 30;
const PILE_PAGES: u64 = 64; // 256 Kio
const PRESENT: u64 = 1;
const ECRITURE: u64 = 2;
const GRANDE_PAGE: u64 = 0x80;

static SYSTEME: AtomicPtr<TableSysteme> = AtomicPtr::new(null_mut());
static FIRMWARE_QUITTE: AtomicBool = AtomicBool::new(false);

/// Texte vers la console du firmware (tant qu'il est là), par morceaux convertis en UTF-16.
struct Console;

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let st = SYSTEME.load(Ordering::Relaxed);
        if st.is_null() || FIRMWARE_QUITTE.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut tampon = [0u16; 130];
        let mut n = 0;
        let vider = |tampon: &mut [u16; 130], n: &mut usize| {
            tampon[*n] = 0;
            unsafe {
                let sortie = (*st).console_sortie;
                ((*sortie).ecrire)(sortie, tampon.as_ptr());
            }
            *n = 0;
        };
        for c in s.chars() {
            if c == '\n' {
                tampon[n] = b'\r' as u16;
                n += 1;
            }
            let mut unites = [0u16; 2];
            for u in c.encode_utf16(&mut unites) {
                tampon[n] = *u;
                n += 1;
            }
            if n >= 126 {
                vider(&mut tampon, &mut n);
            }
        }
        if n > 0 {
            vider(&mut tampon, &mut n);
        }
        Ok(())
    }
}

macro_rules! ecrire {
    ($($a:tt)*) => {{ let _ = write!(Console, $($a)*); }};
}

#[panic_handler]
fn panique(info: &core::panic::PanicInfo) -> ! {
    ecrire!("\nChargeur : erreur interne : {}\n", info);
    loop {
        unsafe { asm!("cli; hlt") };
    }
}

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: Handle, st: *mut TableSysteme) -> Status {
    SYSTEME.store(st, Ordering::Relaxed);
    match unsafe { principal(image, st) } {
        Ok(()) => SUCCES,
        Err(message) => {
            ecrire!("Chargeur : {}\n", message);
            // Laisse le temps de lire avant de rendre la main au firmware.
            unsafe { ((*(*st).services_demarrage).attendre)(10_000_000) };
            ERREUR_CHARGEMENT
        }
    }
}

const ERREUR_CHARGEMENT: Status = (1 << (usize::BITS - 1)) | 1;

type Resultat<T> = Result<T, &'static str>;

fn verifier(s: Status, message: &'static str) -> Resultat<()> {
    if s == SUCCES { Ok(()) } else { Err(message) }
}

unsafe fn principal(image: Handle, st: *mut TableSysteme) -> Resultat<()> {
    let bs = unsafe { &*(*st).services_demarrage };
    // Le chien de garde du firmware redémarre la machine au bout de 5 minutes : on le coupe.
    unsafe { (bs.chien_de_garde)(0, 0, 0, null()) };
    ecrire!("VoxelAsm : chargeur UEFI (Rust)\n");

    // Pagination à 5 niveaux : pas encore prise en charge (le firmware l'active rarement).
    let cr4: u64;
    unsafe { asm!("mov {}, cr4", out(reg) cr4) };
    if cr4 & (1 << 12) != 0 {
        return Err("pagination a 5 niveaux active : non prise en charge");
    }

    // Volume de démarrage : celui d'où le chargeur a été lu.
    let mut p: *mut c_void = null_mut();
    verifier(unsafe { (bs.protocole)(image, &GUID_IMAGE_CHARGEE, &mut p) }, "image chargee introuvable")?;
    let image_chargee = p as *mut ImageChargee;
    verifier(
        unsafe { (bs.protocole)((*image_chargee).peripherique, &GUID_FICHIERS, &mut p) },
        "volume de demarrage sans systeme de fichiers",
    )?;
    let volume = p as *mut SystemeFichiers;
    let volume_demarrage = unsafe { chemin_volume(bs, (*image_chargee).peripherique) };
    let mut racine: *mut Fichier = null_mut();
    verifier(unsafe { ((*volume).ouvrir_volume)(volume, &mut racine) }, "volume de demarrage illisible")?;

    // L'emplacement du système : l'actif, ou la relève d'une mise à jour à essayer.
    let texte_etat = unsafe { lire_fichier(bs, racine, w!("\\VOXELASM\\ETAT.TXT"))? };
    let mut etat = texte_etat.map(Etat::lire).unwrap_or_default();
    let mut choix = ab::choisir(&etat);
    let mut repli = choix.repli.unwrap_or(0);
    if let Some(c) = choix.repli {
        ecrire!("Systeme : la mise a jour en {} n'a pas demarre, retour a {}\n", c as char, choix.emplacement as char);
    }
    // Un système rangé à l'ancienne (sans emplacement) démarre encore.
    let ancien = texte_etat.is_none() && unsafe { lire_fichier(bs, racine, w!("\\VOXELASM\\A\\NOYAU.ELF"))? }.is_none();
    let (noyau, monde, emplacement) = if ancien {
        let noyau = unsafe { lire_fichier(bs, racine, w!("\\VOXELASM\\NOYAU.ELF"))? }.ok_or("noyau absent : \\VOXELASM\\NOYAU.ELF")?;
        (noyau, unsafe { lire_fichier(bs, racine, w!("\\VOXELASM\\MONDE.ELF"))? }, 0)
    } else {
        let mut lu = unsafe { lire_emplacement(bs, racine, choix.emplacement)? };
        if lu.is_none() && choix.essai {
            // La relève est illisible : elle ne sera pas essayée.
            ecrire!("Systeme : la mise a jour en {} est illisible, retour a {}\n", choix.emplacement as char, etat.actif as char);
            repli = choix.emplacement;
            choix = ab::Choix { emplacement: etat.actif, essai: false, repli: Some(repli), nouvel: Some(etat.echouer(repli)) };
            lu = unsafe { lire_emplacement(bs, racine, choix.emplacement)? };
        }
        let (noyau, monde) = lu.ok_or("noyau absent ou illisible (\\VOXELASM\\A ou B\\NOYAU.ELF)")?;
        (noyau, monde, choix.emplacement)
    };
    if let Some(n) = choix.nouvel {
        etat = n;
        let mut t = [0u8; ab::ETAT_MAX];
        let n = etat.ecrire(&mut t);
        if let Err(e) = unsafe { ecrire_fichier(racine, w!("\\VOXELASM\\ETAT.TXT"), &t[..n]) } {
            ecrire!("Systeme : etat non ecrit ({})\n", e);
        }
    }
    if emplacement != 0 {
        ecrire!("Systeme : emplacement {}{}\n", emplacement as char, if choix.essai { " (essai d'une mise a jour)" } else { "" });
    }
    let options = unsafe { lire_fichier(bs, racine, w!("\\VOXELASM\\OPTIONS.TXT"))? };
    ecrire!("Noyau lu : {} octets\n", noyau.len());
    if let Some(m) = monde {
        ecrire!("Monde lu : {} octets\n", m.len());
    }

    let elf = unsafe { charger_elf(bs, noyau)? };
    ecrire!("Noyau copie a {:#x} ({} Kio), entree {:#x}\n", elf.physique, elf.taille / 1024, elf.entree);

    // Écran.
    verifier(unsafe { (bs.chercher_protocole)(&GUID_ECRAN, null_mut(), &mut p) }, "pas d'ecran graphique (GOP)")?;
    let mode = unsafe { &*(*(p as *mut efi::Ecran)).mode };
    let im = unsafe { &*mode.infos };
    let format = match im.format {
        0 => FormatPixel::Rvb,
        1 => FormatPixel::Bvr,
        2 => FormatPixel::Masques,
        _ => return Err("ecran sans acces direct a l'image"),
    };
    let ecran = Ecran {
        base: mode.base,
        taille: mode.taille as u64,
        largeur: im.largeur,
        hauteur: im.hauteur,
        pas: im.pas,
        format,
        masques: im.masques,
    };
    ecrire!("Ecran : {} x {}\n", ecran.largeur, ecran.hauteur);

    // ACPI.
    let mut rsdp = 0u64;
    let tables = unsafe { core::slice::from_raw_parts((*st).tables, (*st).nb_tables) };
    for guid in [&GUID_ACPI2, &GUID_ACPI1] {
        if let Some(t) = tables.iter().find(|t| t.guid.egal(guid)) {
            rsdp = t.table as u64;
            break;
        }
    }

    // Fréquence du compteur du processeur, mesurée sur 50 ms avec le firmware.
    let t0 = tsc();
    unsafe { (bs.attendre)(50_000) };
    let tsc_hz = (tsc() - t0) * 20;

    // Carte de la mémoire provisoire : jusqu'où voir la mémoire à l'identique.
    let mut taille = 0usize;
    let mut cle = 0usize;
    let mut pas = 0usize;
    let mut version = 0u32;
    unsafe { (bs.carte_memoire)(&mut taille, null_mut(), &mut cle, &mut pas, &mut version) };
    if pas == 0 {
        return Err("carte de la memoire illisible");
    }
    // Place pour la carte définitive, qui grandit avec les allocations qui suivent.
    let capacite = taille + 64 * pas;
    let carte = unsafe { allouer(bs, capacite)? };
    taille = capacite;
    verifier(
        unsafe { (bs.carte_memoire)(&mut taille, carte, &mut cle, &mut pas, &mut version) },
        "carte de la memoire illisible",
    )?;
    let mut fin = 4 * GIO;
    for i in 0..taille / pas {
        let z = unsafe { core::ptr::read_unaligned(carte.add(i * pas) as *const demarrage::ZoneMemoire) };
        fin = fin.max(z.physique + z.pages * PAGE);
    }
    fin = fin.max(ecran.base + ecran.taille);
    fin = fin.div_ceil(GIO) * GIO;
    if fin > 512 * GIO * 2 {
        // Au-delà de 1 Tio : rien d'utile pour l'instant ; l'écran doit rester visible.
        if ecran.base + ecran.taille > 1024 * GIO {
            return Err("ecran au-dela de 1 Tio : non pris en charge");
        }
        fin = 1024 * GIO;
    }

    let pml4 = unsafe { tables_pages(bs, fin, &elf)? };
    ecrire!("Memoire vue a l'identique jusqu'a {} Gio\n", fin / GIO);

    let pile = unsafe { allouer_pages(bs, PILE_PAGES)? };
    let infos_pages = (core::mem::size_of::<InfosDemarrage>() as u64).div_ceil(PAGE);
    let infos = unsafe { &mut *(allouer_pages(bs, infos_pages)? as *mut InfosDemarrage) };
    infos.magie = MAGIE;
    infos.ecran = ecran;
    infos.rsdp = rsdp;
    infos.services_execution = unsafe { (*st).services_execution } as u64;
    infos.noyau_physique = elf.physique;
    infos.noyau_taille = elf.taille;
    if let Some(m) = monde {
        infos.monde_physique = m.as_ptr() as u64;
        infos.monde_taille = m.len() as u64;
    }
    infos.pile_base = pile;
    infos.pile_taille = PILE_PAGES * PAGE;
    infos.tables_pages = pml4;
    infos.identite_fin = fin;
    infos.tsc_hz = tsc_hz;
    infos.volume = volume_demarrage;
    infos.emplacement = emplacement;
    infos.essai = u8::from(choix.essai);
    infos.repli = repli;
    if volume_demarrage.genre_signature != 0 {
        ecrire!("Volume de demarrage : partition {}, secteur {}\n", volume_demarrage.numero, volume_demarrage.debut);
    }
    if let Some(o) = options {
        let n = o.len().min(OPTIONS_MAX);
        infos.options[..n].copy_from_slice(&o[..n]);
        infos.options_taille = n as u32;
        ecrire!("Options : {}\n", infos.options().trim());
    }
    ecrire!("Lancement du noyau\n");

    // Quitter le firmware : la clé doit venir de la toute dernière carte de la mémoire (aucune allocation, aucun
    // affichage entre les deux). Une nouvelle tentative suffit si la carte a changé entre-temps.
    let mut essai = 0;
    loop {
        taille = capacite;
        verifier(
            unsafe { (bs.carte_memoire)(&mut taille, carte, &mut cle, &mut pas, &mut version) },
            "carte de la memoire illisible",
        )?;
        if unsafe { (bs.quitter)(image, cle) } == SUCCES {
            break;
        }
        essai += 1;
        if essai == 3 {
            return Err("le firmware refuse de rendre la main (ExitBootServices)");
        }
    }
    FIRMWARE_QUITTE.store(true, Ordering::Relaxed);
    infos.carte = carte as u64;
    infos.carte_taille = taille as u64;
    infos.carte_pas = pas as u64;

    unsafe { sauter(pml4, pile + PILE_PAGES * PAGE, elf.entree, infos as *const _ as u64) }
}

fn tsc() -> u64 {
    let (bas, haut): (u32, u32);
    unsafe { asm!("rdtsc", out("eax") bas, out("edx") haut, options(nomem, nostack)) };
    (u64::from(haut) << 32) | u64::from(bas)
}

/// Lit un fichier entier ; `None` s'il n'existe pas.
unsafe fn lire_fichier(
    bs: &ServicesDemarrage,
    racine: *mut Fichier,
    chemin: *const u16,
) -> Resultat<Option<&'static [u8]>> {
    let mut f: *mut Fichier = null_mut();
    let s = unsafe { ((*racine).ouvrir)(racine, &mut f, chemin, LECTURE, 0) };
    if s == INTROUVABLE {
        return Ok(None);
    }
    verifier(s, "fichier illisible")?;
    let mut taille = 0u64;
    unsafe {
        ((*f).placer)(f, u64::MAX);
        ((*f).position)(f, &mut taille);
        ((*f).placer)(f, 0);
    }
    let taille = taille as usize;
    let tampon = unsafe { allouer(bs, taille.max(1))? };
    let mut lu = 0;
    while lu < taille {
        let mut n = taille - lu;
        verifier(unsafe { ((*f).lire)(f, &mut n, tampon.add(lu)) }, "lecture d'un fichier impossible")?;
        if n == 0 {
            return Err("fichier plus court que prevu");
        }
        lu += n;
    }
    unsafe { ((*f).fermer)(f) };
    Ok(Some(unsafe { core::slice::from_raw_parts(tampon, taille) }))
}

/// Le noyau et le moteur du monde de l'emplacement `e` ; `None` si le noyau manque ou n'est pas un ELF.
unsafe fn lire_emplacement(
    bs: &ServicesDemarrage,
    racine: *mut Fichier,
    e: u8,
) -> Resultat<Option<(&'static [u8], Option<&'static [u8]>)>> {
    let chemin = |nom: &str| {
        let mut c = [0u16; 40];
        for (i, u) in "\\VOXELASM\\".encode_utf16().chain([u16::from(e), u16::from(b'\\')]).chain(nom.encode_utf16()).enumerate() {
            c[i] = u;
        }
        c
    };
    let n = chemin("NOYAU.ELF");
    let Some(noyau) = (unsafe { lire_fichier(bs, racine, n.as_ptr())? }) else { return Ok(None) };
    if noyau.len() < 64 || &noyau[..4] != b"\x7fELF" {
        return Ok(None);
    }
    let m = chemin("MONDE.ELF");
    Ok(Some((noyau, unsafe { lire_fichier(bs, racine, m.as_ptr())? })))
}

/// Remplace un fichier (supprimé puis recréé) par `donnees`, écrites sur le support.
unsafe fn ecrire_fichier(racine: *mut Fichier, chemin: *const u16, donnees: &[u8]) -> Resultat<()> {
    let mut f: *mut Fichier = null_mut();
    if unsafe { ((*racine).ouvrir)(racine, &mut f, chemin, LECTURE | ECRITURE_FICHIER, 0) } == SUCCES {
        unsafe { ((*f).supprimer)(f) };
    }
    verifier(
        unsafe { ((*racine).ouvrir)(racine, &mut f, chemin, LECTURE | ECRITURE_FICHIER | CREATION, 0) },
        "fichier impossible a creer",
    )?;
    let mut n = donnees.len();
    let s = unsafe { ((*f).ecrire)(f, &mut n, donnees.as_ptr()) };
    unsafe {
        ((*f).vider)(f);
        ((*f).fermer)(f);
    }
    verifier(s, "ecriture impossible")?;
    if n != donnees.len() { Err("ecriture incomplete") } else { Ok(()) }
}

unsafe fn allouer(bs: &ServicesDemarrage, taille: usize) -> Resultat<*mut u8> {
    let mut p: *mut u8 = null_mut();
    verifier(unsafe { (bs.allouer)(DONNEES_CHARGEUR, taille, &mut p) }, "memoire insuffisante")?;
    Ok(p)
}

/// Pages remises à zéro.
unsafe fn allouer_pages(bs: &ServicesDemarrage, n: u64) -> Resultat<u64> {
    let mut adresse = 0u64;
    verifier(
        unsafe { (bs.allouer_pages)(ALLOUER_N_IMPORTE_OU, DONNEES_CHARGEUR, n as usize, &mut adresse) },
        "memoire insuffisante",
    )?;
    unsafe { core::ptr::write_bytes(adresse as *mut u8, 0, (n * PAGE) as usize) };
    Ok(adresse)
}

struct Elf {
    entree: u64,
    virtuel: u64,
    physique: u64,
    taille: u64,
}

fn lire<const N: usize>(d: &[u8], o: u64) -> Resultat<[u8; N]> {
    let o = o as usize;
    d.get(o..o.checked_add(N).ok_or("noyau tronque")?)
        .map(|s| s.try_into().unwrap())
        .ok_or("noyau tronque")
}
fn u16_(d: &[u8], o: u64) -> Resultat<u16> {
    Ok(u16::from_le_bytes(lire(d, o)?))
}
fn u32_(d: &[u8], o: u64) -> Resultat<u32> {
    Ok(u32::from_le_bytes(lire(d, o)?))
}
fn u64_(d: &[u8], o: u64) -> Resultat<u64> {
    Ok(u64::from_le_bytes(lire(d, o)?))
}

/// Copie les segments du noyau (ELF 64 bits, x86-64, exécutable) dans un bloc de pages contigu.
unsafe fn charger_elf(bs: &ServicesDemarrage, d: &[u8]) -> Resultat<Elf> {
    if d.len() < 64 || &d[0..4] != b"\x7fELF" || d[4] != 2 || d[5] != 1 {
        return Err("noyau : pas un ELF 64 bits");
    }
    if u16_(d, 16)? != 2 || u16_(d, 18)? != 0x3E {
        return Err("noyau : pas un executable x86-64");
    }
    let entree = u64_(d, 24)?;
    let phoff = u64_(d, 32)?;
    let phentsize = u64::from(u16_(d, 54)?);
    let phnum = u64::from(u16_(d, 56)?);
    let segment = |i: u64| -> Resultat<Option<(u64, u64, u64, u64)>> {
        let h = phoff + i * phentsize;
        if u32_(d, h)? != 1 {
            return Ok(None); // pas PT_LOAD
        }
        Ok(Some((u64_(d, h + 8)?, u64_(d, h + 16)?, u64_(d, h + 32)?, u64_(d, h + 40)?)))
    };
    let (mut debut, mut fin) = (u64::MAX, 0u64);
    for i in 0..phnum {
        if let Some((_, virtuel, _, memoire)) = segment(i)? {
            debut = debut.min(virtuel);
            fin = fin.max(virtuel + memoire);
        }
    }
    debut &= !(PAGE - 1);
    fin = fin.div_ceil(PAGE) * PAGE;
    if debut < NOYAU_VIRTUEL || fin > NOYAU_VIRTUEL + GIO || debut >= fin || entree < debut || entree >= fin {
        return Err("noyau : adresses hors des 2 derniers Gio");
    }
    let pages = (fin - debut) / PAGE;
    let physique = unsafe { allouer_pages(bs, pages)? };
    for i in 0..phnum {
        if let Some((decalage, virtuel, fichier, _)) = segment(i)? {
            let source = d
                .get(decalage as usize..(decalage + fichier) as usize)
                .ok_or("noyau tronque")?;
            unsafe {
                core::ptr::copy_nonoverlapping(
                    source.as_ptr(),
                    (physique + virtuel - debut) as *mut u8,
                    source.len(),
                )
            };
        }
    }
    Ok(Elf { entree, virtuel: debut, physique, taille: fin - debut })
}

/// Tables des pages : [0, fin) vu à l'identique en pages de 1 Gio (ou 2 Mio si le processeur ne connaît pas les
/// pages de 1 Gio), et le noyau à son adresse virtuelle en pages de 4 Kio. Renvoie l'adresse de la PML4.
unsafe fn tables_pages(bs: &ServicesDemarrage, fin: u64, elf: &Elf) -> Resultat<u64> {
    let page = |bs| unsafe { allouer_pages(bs, 1) };
    let pages_1g = core::arch::x86_64::__cpuid(0x8000_0000).eax >= 0x8000_0001
        && core::arch::x86_64::__cpuid(0x8000_0001).edx & (1 << 26) != 0;
    let pml4 = page(bs)? as *mut u64;
    let mut gio = 0;
    while gio < fin / GIO {
        let i4 = (gio / 512) as usize;
        if unsafe { *pml4.add(i4) } == 0 {
            unsafe { *pml4.add(i4) = page(bs)? | PRESENT | ECRITURE };
        }
        let pdpt = (unsafe { *pml4.add(i4) } & !0xFFF) as *mut u64;
        if pages_1g {
            unsafe { *pdpt.add((gio % 512) as usize) = gio * GIO | PRESENT | ECRITURE | GRANDE_PAGE };
            gio += 1;
            continue;
        }
        let pd = page(bs)?;
        for j in 0..512 {
            unsafe { *(pd as *mut u64).add(j) = gio * GIO + j as u64 * (2 << 20) | PRESENT | ECRITURE | GRANDE_PAGE };
        }
        unsafe { *pdpt.add((gio % 512) as usize) = pd | PRESENT | ECRITURE };
        gio += 1;
    }
    // Noyau : PML4[511] → PDPT[510] → un PD → des PT de 4 Kio.
    let pdpt = page(bs)?;
    let pd = page(bs)? as *mut u64;
    unsafe {
        *pml4.add(511) = pdpt | PRESENT | ECRITURE;
        *(pdpt as *mut u64).add(510) = pd as u64 | PRESENT | ECRITURE;
    }
    let mut decalage = 0;
    while decalage < elf.taille {
        let v = elf.virtuel + decalage - NOYAU_VIRTUEL;
        let i2 = (v >> 21) as usize;
        if unsafe { *pd.add(i2) } == 0 {
            unsafe { *pd.add(i2) = page(bs)? | PRESENT | ECRITURE };
        }
        let pt = (unsafe { *pd.add(i2) } & !0xFFF) as *mut u64;
        unsafe { *pt.add(((v >> 12) & 511) as usize) = (elf.physique + decalage) | PRESENT | ECRITURE };
        decalage += PAGE;
    }
    Ok(pml4 as u64)
}

/// Passe aux nouvelles tables des pages et à la pile du noyau, puis saute au noyau (convention System V :
/// `rdi` = infos ; une fausse adresse de retour garde la pile alignée comme après un `call`).
unsafe fn sauter(pml4: u64, pile_haut: u64, entree: u64, infos: u64) -> ! {
    unsafe {
        asm!(
            "cli",
            "mov cr3, {pml4}",
            "mov rsp, {pile}",
            "push 0",
            "xor ebp, ebp",
            "jmp {entree}",
            pml4 = in(reg) pml4,
            pile = in(reg) pile_haut,
            entree = in(reg) entree,
            in("rdi") infos,
            options(noreturn)
        )
    }
}

/// Nœud « disque dur » (type 4, sous-type 1) du chemin du périphérique d'où vient le chargeur.
unsafe fn chemin_volume(bs: &ServicesDemarrage, peripherique: *mut c_void) -> VolumeDemarrage {
    let mut v = VolumeDemarrage::default();
    let mut p: *mut c_void = null_mut();
    if unsafe { (bs.protocole)(peripherique, &GUID_CHEMIN, &mut p) } != SUCCES || p.is_null() {
        return v;
    }
    let mut n = p as *const u8;
    for _ in 0..64 {
        let (genre, sous_genre) = unsafe { (*n, *n.add(1)) };
        let longueur = unsafe { u16::from_le_bytes([*n.add(2), *n.add(3)]) } as usize;
        if genre == 0x7F || longueur < 4 {
            break;
        }
        if genre == 4 && sous_genre == 1 && longueur >= 42 {
            let o = |i: usize| unsafe { *n.add(i) };
            let u64_ = |i: usize| u64::from_le_bytes(core::array::from_fn(|k| o(i + k)));
            v.numero = u32::from_le_bytes(core::array::from_fn(|k| o(4 + k)));
            v.debut = u64_(8);
            v.secteurs = u64_(16);
            v.signature = core::array::from_fn(|k| o(24 + k));
            v.genre_signature = o(41);
        }
        n = unsafe { n.add(longueur) };
    }
    v
}
