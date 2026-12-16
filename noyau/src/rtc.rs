//! Horloge de la machine (CMOS) : date et heure au démarrage, puis l'heure suit le TSC.
//!
//! L'horloge CMOS donne en général l'heure locale sur les PC qui ont aussi Windows, et l'heure universelle
//! sinon ; on l'affiche telle quelle (le fuseau viendra avec les réglages).

use core::sync::atomic::{AtomicU64, Ordering};

use crate::{acpi, cpu, horloge};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub annee: u32,
    pub mois: u32,
    pub jour: u32,
    pub heure: u32,
    pub minute: u32,
    pub seconde: u32,
}

/// Secondes depuis le 1er janvier 1970 au moment du démarrage, et l'instant (ms) de la lecture.
static DEPART: AtomicU64 = AtomicU64::new(0);
static DEPART_MS: AtomicU64 = AtomicU64::new(0);

fn cmos(r: u8) -> u8 {
    unsafe {
        cpu::sortie8(0x70, r);
        cpu::entree8(0x71)
    }
}

fn brute(siecle: u8) -> [u8; 7] {
    while cmos(0x0A) & 0x80 != 0 {
        core::hint::spin_loop();
    }
    [cmos(0x00), cmos(0x02), cmos(0x04), cmos(0x07), cmos(0x08), cmos(0x09), if siecle != 0 { cmos(siecle) } else { 0 }]
}

/// Lit l'horloge (deux lectures identiques de suite, pour ne pas tomber pendant une mise à jour).
pub fn init(a: Option<&acpi::Acpi>) -> Option<Date> {
    let siecle = a.and_then(|a| a.fadt.as_ref()).map_or(0, |f| f.siecle);
    let mut v = brute(siecle);
    for _ in 0..10 {
        let w = brute(siecle);
        if w == v {
            break;
        }
        v = w;
    }
    let b = cmos(0x0B);
    let bcd = |x: u8| if b & 4 == 0 { u32::from(x & 0x0F) + u32::from(x >> 4) * 10 } else { u32::from(x) };
    let mut heure = bcd(v[2] & 0x7F);
    if b & 2 == 0 && v[2] & 0x80 != 0 {
        heure = (heure % 12) + 12; // format 12 heures, après midi
    } else if b & 2 == 0 && heure == 12 {
        heure = 0;
    }
    let siecle = if v[6] != 0 { bcd(v[6]) } else { 20 };
    let d = Date {
        annee: siecle * 100 + bcd(v[5]),
        mois: bcd(v[4]),
        jour: bcd(v[3]),
        heure,
        minute: bcd(v[1]),
        seconde: bcd(v[0]),
    };
    if !(1..=12).contains(&d.mois) || !(1..=31).contains(&d.jour) || d.heure > 23 || d.minute > 59 || d.seconde > 60 {
        return None;
    }
    DEPART.store(secondes(&d), Ordering::Relaxed);
    DEPART_MS.store(horloge::ms(), Ordering::Relaxed);
    Some(d)
}

/// Jours depuis le 1er janvier 1970 (calendrier grégorien).
fn jours(annee: i64, mois: i64, jour: i64) -> i64 {
    let a = if mois <= 2 { annee - 1 } else { annee };
    let ere = a.div_euclid(400);
    let ae = a - ere * 400;
    let m = (mois + 9) % 12;
    let ja = (153 * m + 2) / 5 + jour - 1;
    let je = ae * 365 + ae / 4 - ae / 100 + ja;
    ere * 146_097 + je - 719_468
}

fn secondes(d: &Date) -> u64 {
    let j = jours(i64::from(d.annee), i64::from(d.mois), i64::from(d.jour));
    (j * 86_400) as u64 + u64::from(d.heure) * 3600 + u64::from(d.minute) * 60 + u64::from(d.seconde)
}

fn date(s: u64) -> Date {
    let z = (s / 86_400) as i64 + 719_468;
    let ere = z.div_euclid(146_097);
    let je = z - ere * 146_097;
    let ae = (je - je / 1460 + je / 36_524 - je / 146_096) / 365;
    let ja = je - (365 * ae + ae / 4 - ae / 100);
    let m = (5 * ja + 2) / 153;
    let jour = (ja - (153 * m + 2) / 5 + 1) as u32;
    let mois = if m < 10 { m + 3 } else { m - 9 } as u32;
    let annee = (ae + ere * 400 + i64::from(mois <= 2)) as u32;
    let r = s % 86_400;
    Date { annee, mois, jour, heure: (r / 3600) as u32, minute: (r / 60 % 60) as u32, seconde: (r % 60) as u32 }
}

/// Secondes depuis le 1er janvier 1970 (0 si l'horloge n'a pas pu être lue).
pub fn maintenant_secondes() -> u64 {
    let d = DEPART.load(Ordering::Relaxed);
    if d == 0 { 0 } else { d + (horloge::ms() - DEPART_MS.load(Ordering::Relaxed)) / 1000 }
}

/// Date et heure actuelles (`None` si l'horloge n'a pas pu être lue).
pub fn maintenant() -> Option<Date> {
    let d = DEPART.load(Ordering::Relaxed);
    (d != 0).then(|| date(d + (horloge::ms() - DEPART_MS.load(Ordering::Relaxed)) / 1000))
}

impl Date {
    /// 0 : lundi.
    pub fn jour_semaine(&self) -> u32 {
        (jours(i64::from(self.annee), i64::from(self.mois), i64::from(self.jour)) + 3).rem_euclid(7) as u32
    }
}

impl core::fmt::Display for Date {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        const JOURS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
        const MOIS: [&str; 12] =
            ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
        write!(
            f,
            "{} {} {} {}, {:02}:{:02}:{:02}",
            JOURS[self.jour_semaine() as usize],
            self.jour,
            MOIS[(self.mois - 1) as usize],
            self.annee,
            self.heure,
            self.minute,
            self.seconde
        )
    }
}
