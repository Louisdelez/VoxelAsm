//! Le disque du caisson (`/dev/vda`, virtio-blk : chaque bloc est rangé dans le magasin du monde). Au démarrage :
//! les modules (`virtio_blk`, puis `ext4` et ce qu'il demande, pris à l'installateur de Debian), un système de
//! fichiers ext2 s'il est vierge (formateur ci-dessous : busybox n'en a pas), monté sur `/disque`. Alpine y est
//! copié au premier `alpine` : ce qu'on y installe est gardé d'un démarrage à l'autre.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::time::{Duration, Instant};

use crate::appel;

/// Les modules, dans l'ordre où ils dépendent l'un de l'autre.
const MODULES: [&str; 6] = ["virtio_blk", "crc32c_generic", "crc16", "mbcache", "jbd2", "ext4"];
pub const PERIPHERIQUE: &str = "/dev/vda";
pub const POINT: &str = "/disque";

/// Charge des modules de `/modules` (déjà là : bien) ; faux s'il en manque un.
pub fn charger(noms: &[&str]) -> bool {
    for m in noms {
        let Ok(f) = File::open(format!("/modules/{m}.ko")) else { return false };
        // finit_module(fd, "", 0)
        let r = appel(313, [std::os::fd::AsRawFd::as_raw_fd(&f) as u64, b"\0".as_ptr() as u64, 0, 0, 0]);
        if r < 0 && r != -17 {
            println!("caisson : module {m} non charge ({r})");
            return false;
        }
    }
    true
}

/// Au démarrage : modules, formatage s'il le faut, montage. Rend ce qui s'est passé.
pub fn demarrer() -> Result<String, String> {
    if !charger(&MODULES) {
        return Err(String::from("modules absents"));
    }
    // Le pilote crée /dev/vda un instant après.
    let debut = Instant::now();
    while fs::metadata(PERIPHERIQUE).is_err() {
        if debut.elapsed() > Duration::from_secs(2) {
            return Err(String::from("pas de disque (le caisson n'en a pas)"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut f = OpenOptions::new().read(true).write(true).open(PERIPHERIQUE).map_err(|e| format!("{PERIPHERIQUE} : {e}"))?;
    let octets = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let mut magie = [0u8; 2];
    f.read_exact_at(&mut magie, 1024 + 56).map_err(|e| e.to_string())?;
    let mut fait = String::new();
    if u16::from_le_bytes(magie) != 0xEF53 {
        println!("caisson : disque vierge ({} Mio) : formatage en ext2...", octets >> 20);
        formater(&mut f, octets).map_err(|e| format!("formatage : {e}"))?;
        fait = String::from("formate, ");
    }
    drop(f);
    let _ = fs::create_dir_all(POINT);
    if !monter_disque() {
        return Err(String::from("ne se monte pas"));
    }
    Ok(format!("{fait}monte sur {POINT} ({} Mio)", octets >> 20))
}

fn monter_disque() -> bool {
    let c = |s: &str| format!("{s}\0").into_bytes();
    let (s, t) = (c(PERIPHERIQUE), c(POINT));
    ["ext2", "ext4"].iter().any(|g| {
        let g = c(g);
        appel(165, [s.as_ptr() as u64, t.as_ptr() as u64, g.as_ptr() as u64, 0, 0]) >= 0
    })
}

/// Le disque est monté.
pub fn monte() -> bool {
    fs::read_to_string("/proc/mounts").is_ok_and(|m| m.lines().any(|l| l.split_whitespace().nth(1) == Some(POINT)))
}

/// Avant l'extinction : tout est écrit, le système de fichiers démonté (propre).
pub fn fermer() {
    appel(162, [0; 5]); // sync
    if monte() {
        for d in ["proc", "sys", "dev", "tmp"] {
            let p = format!("{POINT}/alpine/{d}\0");
            appel(166, [p.as_ptr() as u64, 2, 0, 0, 0]); // umount2(…, MNT_DETACH)
        }
        let p = format!("{POINT}\0");
        appel(166, [p.as_ptr() as u64, 0, 0, 0, 0]);
        appel(162, [0; 5]);
    }
}

/// La commande `disque` : sa taille et sa place libre.
pub fn etat() {
    if !monte() {
        println!("disque : pas de disque monte");
        return;
    }
    let mut s = [0u64; 15];
    let p = format!("{POINT}\0");
    if appel(137, [p.as_ptr() as u64, s.as_mut_ptr() as u64, 0, 0, 0]) < 0 {
        println!("disque : statfs impossible");
        return;
    }
    let (bloc, total, libres, fichiers, fichiers_libres) = (s[1], s[2], s[4], s[5], s[6]);
    println!(
        "{PERIPHERIQUE} sur {POINT} : ext2, {} Mio, {} Mio libres, {} fichiers sur {}{}",
        total * bloc >> 20,
        libres * bloc >> 20,
        fichiers - fichiers_libres,
        fichiers,
        if fs::metadata(format!("{POINT}/alpine/bin/busybox")).is_ok() { ", Alpine installe" } else { "" }
    );
}

/// Copie Alpine du disque mémoire sur le disque (dans `alpine.part`, renommé à la fin : une copie
/// interrompue est refaite).
pub fn installer_alpine() -> io::Result<usize> {
    let part = format!("{POINT}/alpine.part");
    let _ = fs::remove_dir_all(&part);
    let n = copier("/alpine", &part)?;
    fs::rename(&part, format!("{POINT}/alpine"))?;
    appel(162, [0; 5]); // sync
    Ok(n)
}

/// Copie récursive (dossiers, fichiers, liens symboliques ; droits gardés) ; rend le nombre d'entrées.
fn copier(de: &str, vers: &str) -> io::Result<usize> {
    fs::create_dir(vers)?;
    let mut n = 0;
    for e in fs::read_dir(de)? {
        let e = e?;
        let (source, cible) = (e.path(), format!("{vers}/{}", e.file_name().to_string_lossy()));
        let m = fs::symlink_metadata(&source)?;
        if m.file_type().is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&source)?, &cible)?;
            n += 1;
        } else if m.is_dir() {
            n += copier(&source.to_string_lossy(), &cible)?;
        } else {
            fs::copy(&source, &cible)?;
            n += 1;
        }
        if !m.file_type().is_symlink() {
            fs::set_permissions(&cible, fs::Permissions::from_mode(m.permissions().mode()))?;
        }
    }
    Ok(n + 1)
}

// --- Formateur ext2 ------------------------------------------------------------------------------------------------
//
// Blocs de 4096 octets, groupes de 32768 blocs ; dans chaque groupe : copie du superbloc, table des descripteurs,
// carte des blocs, carte des inodes, table des inodes (8192 inodes de 256 octets), puis les données. Inode 2 : la
// racine ; inodes 3 à 10 réservés ; 11 : lost+found. Révision 1, entrées de dossier typées, gros fichiers.

const BLOC: u64 = 4096;
const BPG: u64 = 32768;
const IPG: u64 = 8192;
const TAILLE_INODE: u64 = 256;
const ITB: u64 = IPG * TAILLE_INODE / BLOC;
/// Blocs de tête de chaque groupe : superbloc, descripteurs, deux cartes, table des inodes.
const TETE: u64 = 4 + ITB;

fn poser16(b: &mut [u8], i: usize, v: u16) {
    b[i..i + 2].copy_from_slice(&v.to_le_bytes());
}

fn poser32(b: &mut [u8], i: usize, v: u32) {
    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
}

/// Met à 1 les bits `de..a` d'une carte.
fn marquer(carte: &mut [u8], de: u64, a: u64) {
    for i in de..a.min(carte.len() as u64 * 8) {
        carte[(i / 8) as usize] |= 1 << (i % 8);
    }
}

fn inode(mode: u16, liens: u16, bloc: u32, date: u32) -> [u8; TAILLE_INODE as usize] {
    let mut i = [0u8; TAILLE_INODE as usize];
    poser16(&mut i, 0, mode);
    poser32(&mut i, 4, BLOC as u32); // taille
    for t in [8, 12, 16] {
        poser32(&mut i, t, date);
    }
    poser16(&mut i, 26, liens);
    poser32(&mut i, 28, (BLOC / 512) as u32); // en secteurs
    poser32(&mut i, 40, bloc);
    i
}

/// Une entrée de dossier (inode, longueur de l'entrée, nom), de type dossier.
fn entree(b: &mut Vec<u8>, inode: u32, longueur: u16, nom: &str) {
    let debut = b.len();
    b.extend_from_slice(&inode.to_le_bytes());
    b.extend_from_slice(&longueur.to_le_bytes());
    b.push(nom.len() as u8);
    b.push(2);
    b.extend_from_slice(nom.as_bytes());
    b.resize(debut + usize::from(longueur), 0);
}

pub fn formater(f: &mut File, octets: u64) -> io::Result<()> {
    let mut blocs = octets / BLOC;
    let mut groupes = blocs.div_ceil(BPG);
    // Un dernier groupe trop petit pour ses tables est laissé de côté.
    if blocs - (groupes - 1) * BPG < TETE + 64 {
        groupes -= 1;
        blocs = groupes * BPG;
    }
    if groupes == 0 || groupes * 32 > BLOC {
        return Err(io::Error::other("taille de disque non prise en charge"));
    }
    let date = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    let (racine, perdus) = (TETE as u32, TETE as u32 + 1);
    // Descripteurs et cartes. Les tables des inodes ne sont pas écrites : un disque jamais formaté se lit en
    // zéros (ce qui n'a jamais été écrit n'est pas gardé dans le monde), et un formatage interrompu n'y a rien mis.
    let mut gdt = vec![0u8; BLOC as usize];
    let (mut libres, mut inodes_libres) = (0u64, 0u64);
    for g in 0..groupes {
        let base = g * BPG;
        let taille = BPG.min(blocs - base);
        let utilises = TETE + if g == 0 { 2 } else { 0 };
        let i_utilises = if g == 0 { 11 } else { 0 };
        let d = &mut gdt[(g * 32) as usize..(g * 32 + 32) as usize];
        poser32(d, 0, (base + 2) as u32);
        poser32(d, 4, (base + 3) as u32);
        poser32(d, 8, (base + 4) as u32);
        poser16(d, 12, (taille - utilises) as u16);
        poser16(d, 14, (IPG - i_utilises) as u16);
        poser16(d, 16, if g == 0 { 2 } else { 0 });
        libres += taille - utilises;
        inodes_libres += IPG - i_utilises;
        let mut carte = vec![0u8; BLOC as usize];
        marquer(&mut carte, 0, utilises);
        marquer(&mut carte, taille, BPG);
        f.write_all_at(&carte, (base + 2) * BLOC)?;
        let mut carte = vec![0u8; BLOC as usize];
        marquer(&mut carte, 0, i_utilises);
        marquer(&mut carte, IPG, BLOC * 8);
        f.write_all_at(&carte, (base + 3) * BLOC)?;
    }
    // Le superbloc (et ses copies, une par groupe, avec le numéro du groupe).
    let mut sb = [0u8; 1024];
    poser32(&mut sb, 0, (groupes * IPG) as u32);
    poser32(&mut sb, 4, blocs as u32);
    poser32(&mut sb, 12, libres as u32);
    poser32(&mut sb, 16, inodes_libres as u32);
    poser32(&mut sb, 24, 2); // 1024 << 2
    poser32(&mut sb, 28, 2);
    poser32(&mut sb, 32, BPG as u32);
    poser32(&mut sb, 36, BPG as u32);
    poser32(&mut sb, 40, IPG as u32);
    poser32(&mut sb, 48, date);
    poser16(&mut sb, 54, 0xFFFF); // pas de vérification imposée
    poser16(&mut sb, 56, 0xEF53);
    poser16(&mut sb, 58, 1); // propre
    poser16(&mut sb, 60, 1); // erreurs : continuer
    poser32(&mut sb, 64, date);
    poser32(&mut sb, 76, 1); // révision 1
    poser32(&mut sb, 84, 11); // premier inode libre
    poser16(&mut sb, 88, TAILLE_INODE as u16);
    poser32(&mut sb, 96, 0x2); // entrées de dossier typées
    poser32(&mut sb, 100, 0x2); // gros fichiers
    appel(318, [sb[104..120].as_mut_ptr() as u64, 16, 0, 0, 0]); // identifiant (getrandom)
    sb[120..127].copy_from_slice(b"caisson");
    for g in 0..groupes {
        poser16(&mut sb, 90, g as u16);
        let base = g * BPG * BLOC;
        f.write_all_at(&sb, if g == 0 { 1024 } else { base })?;
        f.write_all_at(&gdt, base + BLOC)?;
    }
    // La racine et lost+found : leurs inodes, leurs blocs.
    let table = 4 * BLOC;
    f.write_all_at(&inode(0o040755, 3, racine, date), table + TAILLE_INODE)?;
    f.write_all_at(&inode(0o040700, 2, perdus, date), table + 10 * TAILLE_INODE)?;
    let mut b = Vec::new();
    entree(&mut b, 2, 12, ".");
    entree(&mut b, 2, 12, "..");
    entree(&mut b, 11, (BLOC - 24) as u16, "lost+found");
    f.write_all_at(&b, u64::from(racine) * BLOC)?;
    let mut b = Vec::new();
    entree(&mut b, 11, 12, ".");
    entree(&mut b, 2, (BLOC - 12) as u16, "..");
    f.write_all_at(&b, u64::from(perdus) * BLOC)?;
    f.flush()?;
    f.sync_all()
}
