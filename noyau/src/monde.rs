//! Le moteur du monde : chargé depuis `\VOXELASM\MONDE.ELF` (compilé à part, avec SSE), projeté en haut de
//! l'espace d'adressage avec les droits du noyau, puis lancé dans une tâche dont les registres SSE sont sauvés.
//! Il reçoit les services du noyau (contrat dans `services/`) et prend l'écran, le clavier et la souris.

extern crate alloc;

use alloc::sync::Arc;
use core::alloc::Layout;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use demarrage::{FormatPixel, InfosDemarrage};
use services::{Ecran, Evenement, MONDE_TAILLE, MONDE_VIRTUEL, Services};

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
        match volume.map(|v| v.lire("/VOXELASM/MONDE.ELF")) {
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
    }));
    journal!("Monde : MONDE.ELF charge ({} Kio), entree {:#x}\n", d.len() / 1024, entree);
    ACTIF.store(true, Ordering::Release);
    entrees::brancher_monde();
    let f: extern "sysv64" fn(usize) = unsafe { core::mem::transmute(entree as usize) };
    taches::lancer_monde(f, services as *const Services as usize);
    true
}

// --- Services --------------------------------------------------------------------------------------------------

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

extern "sysv64" fn s_aleatoire() -> u64 {
    if cpu::cpuid(1)[2] & (1 << 30) != 0 {
        for _ in 0..10 {
            let (v, ok): (u64, u8);
            unsafe { core::arch::asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack)) };
            if ok != 0 {
                return v;
            }
        }
    }
    let t = unsafe { core::arch::x86_64::_rdtsc() };
    (t ^ (t >> 29)).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ horloge::ns().rotate_left(17)
}
