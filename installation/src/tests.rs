//! Essais sur des disques simulés en mémoire ; les tables et volumes écrits sont aussi relus par d'autres que
//! nous : la GPT par Python (sommes CRC de zlib), le volume FAT32 par `fsck_msdos` de macOS.

use std::process::Command;
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

use crate::gpt::{self, Entree, TYPE_DONNEES, TYPE_EFI, TYPE_MAGASIN, Table};
use crate::plan::{self, MIO, Mode};
use crate::{Disque, Erreur, crc32, fat32, uefi};

struct Memoire {
    ts: u32,
    d: Vec<u8>,
}

impl Memoire {
    fn new(octets: u64, ts: u32) -> Memoire {
        Memoire { ts, d: vec![0; octets as usize] }
    }
}

impl Disque for Memoire {
    fn taille_secteur(&self) -> u32 {
        self.ts
    }
    fn secteurs(&self) -> u64 {
        self.d.len() as u64 / u64::from(self.ts)
    }
    fn lire(&mut self, lba: u64, t: &mut [u8]) -> bool {
        let o = (lba * u64::from(self.ts)) as usize;
        if o + t.len() > self.d.len() || t.len() % self.ts as usize != 0 {
            return false;
        }
        t.copy_from_slice(&self.d[o..o + t.len()]);
        true
    }
    fn ecrire(&mut self, lba: u64, t: &[u8]) -> bool {
        let o = (lba * u64::from(self.ts)) as usize;
        if o + t.len() > self.d.len() || t.len() % self.ts as usize != 0 {
            return false;
        }
        self.d[o..o + t.len()].copy_from_slice(t);
        true
    }
}

fn dossier() -> std::path::PathBuf {
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../build/essais/installation");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn hasard(n: u8) -> [u8; 48] {
    core::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(n))
}

/// La GPT relue par Python : entêtes, sommes, entrées (type, premier, dernier).
fn gpt_python(image: &std::path::Path, ts: u32) -> String {
    let code = r#"
import struct, sys, zlib
d = open(sys.argv[1], 'rb').read(); ts = int(sys.argv[2]); n = len(d) // ts
assert d[510:512] == b'\x55\xaa' and d[446 + 4] == 0xEE, 'MBR protecteur'
sortie = []
for lba in (1, n - 1):
    h = bytearray(d[lba * ts: lba * ts + ts])
    assert h[:8] == b'EFI PART', 'signature'
    taille, somme = struct.unpack_from('<II', h, 12)
    courant, autre = struct.unpack_from('<QQ', h, 24)
    assert courant == lba and autre == (n - 1 if lba == 1 else 1), 'positions'
    h2 = bytearray(h[:taille]); h2[16:20] = b'\0\0\0\0'
    assert zlib.crc32(bytes(h2)) == somme, 'somme de l entete'
    debut, nombre, te, st = struct.unpack_from('<QIII', h, 72)
    t = d[debut * ts: debut * ts + nombre * te]
    assert zlib.crc32(t) == st, 'somme de la table'
    if lba == 1:
        for i in range(nombre):
            e = t[i * te:(i + 1) * te]
            if any(e[:16]):
                p, der = struct.unpack_from('<QQ', e, 32)
                sortie.append('%d %s %d %d' % (i + 1, e[:16].hex(), p, der))
print('\n'.join(sortie))
"#;
    let s = Command::new("/usr/bin/python3").args(["-I", "-c", code]).arg(image).arg(ts.to_string()).output().unwrap();
    assert!(s.status.success(), "python : {}", String::from_utf8_lossy(&s.stderr));
    String::from_utf8(s.stdout).unwrap()
}

/// Le volume FAT32 d'une partition, vérifié par fsck_msdos.
fn fsck(disque: &Memoire, e: &Entree, nom: &str) {
    let ts = disque.ts as usize;
    let chemin = dossier().join(nom);
    std::fs::write(&chemin, &disque.d[e.premier as usize * ts..(e.dernier as usize + 1) * ts]).unwrap();
    let s = Command::new("/sbin/fsck_msdos").arg("-n").arg(&chemin).output().unwrap();
    let texte = String::from_utf8_lossy(&s.stdout).into_owned() + &String::from_utf8_lossy(&s.stderr);
    assert!(s.status.success(), "fsck_msdos : {texte}");
    std::fs::remove_file(&chemin).unwrap();
}

#[test]
fn crc32_connu() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32(b""), 0);
}

#[test]
fn disque_entier() {
    let mut d = Memoire::new(256 * MIO, 512);
    // Ce qui était là avant (une vieille table MBR) disparaît.
    d.d[446 + 4] = 0x07;
    d.d[510] = 0x55;
    d.d[511] = 0xAA;
    let p = plan::disque_entier(d.secteurs(), 512, hasard(1)).unwrap();
    assert_eq!(p.mode, Mode::DisqueEntier);
    assert_eq!((p.efi.0, p.magasin.0), (1, 2));
    assert_eq!(p.efi.1.premier, 2048, "alignée sur 1 Mio");
    assert_eq!(p.efi.1.secteurs() * 512, plan::efi_octets(d.secteurs(), 512));
    assert_eq!(p.magasin.1.premier, p.efi.1.dernier + 1);
    assert_eq!((p.magasin.1.dernier + 1) % 2048, 0);
    gpt::ecrire(&mut d, &p.table).unwrap();
    let v = fat32::formater(&mut d, p.efi.1.premier, p.efi.1.secteurs(), "VOXELASM", 0x1234_5678).unwrap();
    assert_eq!(v.secteurs_par_cluster, 1);

    // Relue par nous…
    let t = gpt::lire(&mut d).unwrap().unwrap();
    assert_eq!(t, p.table);
    assert_eq!(t.partitions().count(), 2);
    // … par Python…
    let image = dossier().join("entier.img");
    std::fs::write(&image, &d.d).unwrap();
    let lu = gpt_python(&image, 512);
    let lignes: Vec<&str> = lu.lines().collect();
    assert_eq!(lignes.len(), 2);
    assert!(lignes[0].starts_with(&std::format!("1 {} 2048 ", hex(&TYPE_EFI))));
    assert!(lignes[1].starts_with(&std::format!("2 {} ", hex(&TYPE_MAGASIN))));
    std::fs::remove_file(&image).unwrap();
    // … et le volume par fsck_msdos.
    fsck(&d, &p.efi.1, "entier-efi.img");

    // L'entête principal abîmé : la copie de secours suffit.
    d.d[512 + 100] ^= 0xFF;
    d.d[512 + 16] ^= 0xFF;
    assert_eq!(gpt::lire(&mut d).unwrap().unwrap(), p.table);
}

fn hex(o: &[u8]) -> String {
    o.iter().map(|b| std::format!("{b:02x}")).collect()
}

/// Un disque d'un « autre système » : partition EFI de 100 Mio, données de 40 Mio, puis de la place libre.
fn autre_systeme(libre_mio: u64) -> (Memoire, Table) {
    let octets = (1 + 100 + 40 + libre_mio + 1) * MIO;
    let mut d = Memoire::new(octets, 512);
    let mut t = Table::vide([7; 16], d.secteurs(), 512);
    let efi = Entree { genre: TYPE_EFI, unique: [1; 16], premier: 2048, dernier: 2048 + 100 * 2048 - 1, attributs: 0, nom: "EFI system partition".into() };
    let donnees =
        Entree { genre: TYPE_DONNEES, unique: [2; 16], premier: efi.dernier + 1, dernier: efi.dernier + 40 * 2048, attributs: 0, nom: "Basic data partition".into() };
    t.ajouter(efi.clone()).unwrap();
    t.ajouter(donnees).unwrap();
    gpt::ecrire(&mut d, &t).unwrap();
    fat32::formater(&mut d, efi.premier, efi.secteurs(), "SYSTEM", 42).unwrap();
    // Des données de l'autre système, qui ne doivent pas bouger.
    for (i, o) in d.d[(efi.dernier as usize + 1) * 512..(efi.dernier as usize + 1) * 512 + 4096].iter_mut().enumerate() {
        *o = i as u8;
    }
    (d, t)
}

#[test]
fn a_cote_d_un_autre_systeme() {
    let (mut d, t) = autre_systeme(100);
    let avant = d.d.clone();
    let lue = gpt::lire(&mut d).unwrap().unwrap();
    assert_eq!(lue, t);
    let p = plan::a_cote(&lue, 512, [9; 16]).unwrap();
    assert_eq!(p.mode, Mode::ACote);
    assert!(!p.efi_neuve && p.magasin_neuf);
    assert_eq!(p.efi.0, 1);
    assert_eq!(p.magasin.0, 3);
    let donnees = lue.entrees[1].clone().unwrap();
    assert_eq!(p.magasin.1.premier, donnees.dernier + 1);
    assert!(p.magasin.1.secteurs() * 512 >= 99 * MIO);
    assert!(p.magasin.1.dernier < lue.dernier_utilisable);
    gpt::ecrire(&mut d, &p.table).unwrap();
    // Seules les tables ont changé : le MBR protecteur, la partition EFI et les données sont intacts.
    let ts = 512;
    let st = (gpt::ENTREES * gpt::TAILLE_ENTREE / ts) as usize;
    let n = d.d.len() / ts;
    for (i, (a, b)) in avant.chunks(ts).zip(d.d.chunks(ts)).enumerate() {
        let table = i == 1 || (2..2 + st).contains(&i) || i == n - 1 || (n - 1 - st..n - 1).contains(&i);
        assert!(table || a == b, "secteur {i} changé");
    }
    let image = dossier().join("a-cote.img");
    std::fs::write(&image, &d.d).unwrap();
    assert_eq!(gpt_python(&image, 512).lines().count(), 3);
    std::fs::remove_file(&image).unwrap();
    fsck(&d, &p.efi.1, "a-cote-efi.img");

    // Une seconde installation reprend le magasin de la première.
    let t2 = gpt::lire(&mut d).unwrap().unwrap();
    let p2 = plan::a_cote(&t2, 512, [5; 16]).unwrap();
    assert!(!p2.magasin_neuf);
    assert_eq!(p2.magasin, p.magasin);
    assert_eq!(p2.table, t2);
}

#[test]
fn ce_qui_ne_va_pas() {
    // Pas assez de place libre à côté.
    let (mut d, _) = autre_systeme(40);
    let t = gpt::lire(&mut d).unwrap().unwrap();
    assert_eq!(plan::a_cote(&t, 512, [0; 16]).unwrap_err(), Erreur::TropPetit);
    // Pas de partition EFI.
    let mut t2 = t.clone();
    t2.entrees[0] = None;
    assert_eq!(plan::a_cote(&t2, 512, [0; 16]).unwrap_err(), Erreur::PasDePartitionEfi);
    // Disque trop petit pour tout prendre.
    assert_eq!(plan::disque_entier(150 * 2048, 512, hasard(0)).unwrap_err(), Erreur::TropPetit);
    // Un disque sans table.
    let mut vide = Memoire::new(8 * MIO, 512);
    assert_eq!(gpt::lire(&mut vide).unwrap(), None);
    // FAT32 : au moins 65 525 clusters.
    assert_eq!(fat32::calculer(32 * 2048, 512).unwrap_err(), Erreur::TropPetit);
    assert!(fat32::calculer(40 * 2048, 512).is_ok());
}

#[test]
fn secteurs_de_4096_octets() {
    let mut d = Memoire::new(400 * MIO, 4096);
    let p = plan::disque_entier(d.secteurs(), 4096, hasard(3)).unwrap();
    assert_eq!(p.efi.1.premier, 256);
    gpt::ecrire(&mut d, &p.table).unwrap();
    assert_eq!(gpt::lire(&mut d).unwrap().unwrap(), p.table);
    let image = dossier().join("4k.img");
    std::fs::write(&image, &d.d).unwrap();
    assert_eq!(gpt_python(&image, 4096).lines().count(), 2);
    std::fs::remove_file(&image).unwrap();
    // 128 Mio en secteurs de 4096 : un cluster par secteur, 32 768 clusters seulement : trop peu pour du FAT32.
    assert_eq!(fat32::calculer(128 * 256, 4096).unwrap_err(), Erreur::TropPetit);
    // La partition prévue convient, même sur un petit disque.
    assert!(fat32::formater(&mut d, p.efi.1.premier, p.efi.1.secteurs(), "VOXELASM", 1).is_ok());
    // Un disque trop petit est refusé avant qu'on y touche.
    assert_eq!(plan::disque_entier(256 * 256, 4096, hasard(3)).unwrap_err(), Erreur::TropPetit);
    let v = fat32::calculer(1024 * 256, 4096).unwrap();
    assert!(v.clusters >= 65_525);
}

#[test]
fn taille_de_la_partition_efi() {
    const GIO: u64 = 1024 * MIO;
    let mio = |octets: u64, ts: u64| plan::efi_octets(octets / ts, ts) / MIO;
    assert_eq!([mio(512 * MIO, 512), mio(4 * GIO, 512), mio(8 * GIO, 512), mio(2000 * GIO, 512)], [128, 512, 1024, 1024]);
    assert_eq!([mio(512 * MIO, 4096), mio(2000 * GIO, 4096)], [264, 1024]);
    // Toutes se formatent, de 200 Mio à 16 Gio.
    for (ts, premier) in [(512, 200), (4096, 340)] {
        for octets in (premier..16 * 1024).step_by(37).map(|m| m * MIO) {
            let p = plan::disque_entier(octets / ts, ts, hasard(4)).unwrap();
            assert!(fat32::calculer(p.efi.1.secteurs(), ts).is_ok(), "{octets} {ts}");
        }
    }
}

#[test]
fn place_libre() {
    let mut t = Table::vide([0; 16], 10_000, 512);
    let e = |p: u64, d: u64| Entree { genre: TYPE_DONNEES, unique: [1; 16], premier: p, dernier: d, attributs: 0, nom: String::new() };
    t.ajouter(e(100, 1999)).unwrap();
    t.ajouter(e(5000, 5999)).unwrap();
    // Alignement de 1000 secteurs : [2000, 4999] et [6000, 8999] (le bout est réservé à la copie de la table).
    assert_eq!(t.libre(1000), vec![(2000, 4999), (6000, 8999)]);
    assert_eq!(t.libre(1), vec![(6000, t.dernier_utilisable), (2000, 4999), (34, 99)]);
}

#[test]
fn entree_de_demarrage() {
    assert_eq!(String::from_utf16(&uefi::nom_option(0x2A)).unwrap(), "Boot002A");
    let c = uefi::chemin(1, 2048, 262_144, [0xAB; 16], uefi::CHEMIN_CHARGEUR);
    // Disque dur (42 octets), chemin (4 + 2 × 27), fin (4).
    assert_eq!(c.len(), 42 + 4 + 2 * (uefi::CHEMIN_CHARGEUR.len() + 1) + 4);
    assert_eq!(&c[..4], &[4, 1, 42, 0]);
    assert_eq!(&c[c.len() - 4..], &[0x7F, 0xFF, 4, 0]);
    let o = uefi::option("VoxelAsm", &c);
    assert_eq!(&o[..4], &[1, 0, 0, 0]);
    assert_eq!(uefi::chemin_de(&o), Some(&c[..]));
    assert_eq!(uefi::ordre_avec(&[1, 0, 3, 0, 5, 0], 3), vec![3, 0, 1, 0, 5, 0]);
    assert_eq!(uefi::numeros(&uefi::ordre_avec(&[], 7)), vec![7]);
}
