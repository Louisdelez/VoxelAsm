//! L'hyperviseur (phase O) : faire tourner un autre système dans une machine du monde, le **caisson**.
//!
//! Le processeur virtualise lui-même : AMD-V (SVM, tables de pages imbriquées NPT) ou Intel VT-x (VMX, tables
//! étendues EPT ; écrit sans banc d'essai, QEMU ne l'émulant pas). L'invité a sa mémoire (des cadres de l'hôte, vus par lui comme une mémoire continue qui commence à
//! 0), un processeur virtuel (une tâche du noyau dont les registres flottants sont sauvés) et des périphériques
//! émulés : chaque entrée-sortie de l'invité fait sortir le processeur virtuel, et le noyau y répond
//! ([`Bus`]). Ce que l'invité peut savoir du processeur (`cpuid`) et les registres spéciaux (MSR) sont filtrés :
//! il voit un processeur sans virtualisation, sans AVX ni `xsave` (l'hôte ne sauve que les registres SSE), avec
//! la marque « VoxelCaisson ».

pub mod carte;
pub mod clavier;
pub mod disque;
pub mod essai;
pub mod linux;
pub mod pc;
mod svm;
mod virtio;
mod vmx;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::cpu;
use crate::memoire::{self, PAGE};

/// La marque de l'hyperviseur (`cpuid` 0x4000_0000 : EBX, ECX, EDX).
pub const MARQUE: &[u8; 12] = b"VoxelCaisson";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Genre {
    /// AMD-V (SVM), avec les tables de pages imbriquées.
    Amd,
    /// Intel VT-x (VMX), avec les tables étendues.
    Intel,
}

/// La virtualisation que ce processeur offre (et que le firmware n'a pas fermée).
pub fn genre() -> Option<Genre> {
    if svm::disponible() {
        return Some(Genre::Amd);
    }
    vmx::disponible().then_some(Genre::Intel)
}

/// Option d'essai `caisson-coeur=N` : le processeur virtuel va sur ce cœur (u32::MAX : choisi par le noyau).
pub static COEUR_IMPOSE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

/// Le dernier cœur donné à un processeur virtuel.
static COEUR_SUIVANT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Fixe la tâche du processeur virtuel à un cœur, et l'y emmène. Pas le cœur 0, qui reçoit les interruptions
/// des périphériques (chacune fait sortir l'invité) : les caissons se répartissent sur les autres. Dans QEMU
/// multi-fil (TCG), un invité sur le cœur 0 perd parfois la vue de ses tables de pages à son retour, et la
/// machine entière redémarre ; pas en mono-fil (`tcg,thread=single`).
pub(crate) fn fixer_coeur() -> u32 {
    use core::sync::atomic::Ordering;
    let n = crate::coeurs::nombre() as u32;
    let voulu = match COEUR_IMPOSE.load(Ordering::Relaxed) {
        c if c < n => c,
        _ if n > 1 => 1 + COEUR_SUIVANT.fetch_add(1, Ordering::Relaxed) % (n - 1),
        _ => 0,
    };
    crate::taches::fixer_sur(voulu)
}

/// Dit au journal ce que le processeur offre.
pub fn init() {
    match genre() {
        Some(Genre::Amd) => journal!("Hyperviseur : AMD-V, {}\n", svm::description()),
        Some(Genre::Intel) => journal!("Hyperviseur : Intel VT-x, {}\n", vmx::description()),
        None => journal!("Hyperviseur : pas de virtualisation materielle (ou fermee par le firmware)\n"),
    }
}

// --- La mémoire de l'invité ----------------------------------------------------------------------------------------

/// La mémoire d'un invité : ses pages (cadres de l'hôte) et les tables de pages imbriquées qui la projettent,
/// adresse physique de l'invité → adresse physique de l'hôte.
pub struct Memoire {
    pages: Arc<Cadres>,
    tables: Vec<u64>,
    racine: u64,
    /// Ce que porte une entrée du dernier niveau (AMD ou Intel).
    feuille: u64,
}

/// Entrée des tables imbriquées (AMD) : présente, écriture, « utilisateur » (les accès imbriqués sont vus comme
/// tels) ; des tables étendues (Intel) : lecture, écriture, exécution (et, au dernier niveau, mémoire normale).
const IMBRIQUEE: u64 = 0b111;
const ETENDUE_FEUILLE: u64 = 0b111 | (6 << 3);

impl Memoire {
    /// `octets` de mémoire, remise à zéro, projetée pour la virtualisation `genre`.
    pub fn nouvelle(octets: u64, genre: Genre) -> Option<Memoire> {
        let racine = memoire::cadre()?;
        let feuille = if genre == Genre::Intel { ETENDUE_FEUILLE } else { IMBRIQUEE };
        let mut m = Memoire { pages: Arc::new(Cadres(Vec::new())), tables: Vec::new(), racine, feuille };
        let n = octets.div_ceil(PAGE);
        // Rendus par leur `Drop` si la mémoire manque en route.
        let mut cadres = Cadres(Vec::with_capacity(n as usize));
        for i in 0..n {
            let p = memoire::cadre()?;
            cadres.0.push(p);
            m.projeter(i * PAGE, p)?;
        }
        m.pages = Arc::new(cadres);
        Some(m)
    }

    fn projeter(&mut self, gpa: u64, hpa: u64) -> Option<()> {
        let mut table = self.racine;
        for niveau in (1..4).rev() {
            let i = ((gpa >> (12 + 9 * niveau)) & 511) as usize;
            let e = memoire::ptr::<u64>(table).wrapping_add(i);
            let v = unsafe { e.read() };
            table = if v & 1 != 0 {
                v & memoire::ADRESSE
            } else {
                let t = memoire::cadre()?;
                self.tables.push(t);
                unsafe { e.write(t | IMBRIQUEE) };
                t
            };
        }
        let i = ((gpa >> 12) & 511) as usize;
        unsafe { memoire::ptr::<u64>(table).add(i).write(hpa | self.feuille) };
        Some(())
    }

    /// Diagnostic : où les tables imbriquées mènent une adresse de l'invité (0 : nulle part).
    fn imbrique(&self, gpa: u64) -> u64 {
        let mut table = self.racine;
        for niveau in (1..4).rev() {
            let i = ((gpa >> (12 + 9 * niveau)) & 511) as usize;
            let v = unsafe { memoire::ptr::<u64>(table).add(i).read() };
            if v & 1 == 0 {
                return 0;
            }
            table = v & memoire::ADRESSE;
        }
        let v = unsafe { memoire::ptr::<u64>(table).add(((gpa >> 12) & 511) as usize).read() };
        v
    }

    /// La racine des tables imbriquées (nCR3).
    pub fn racine(&self) -> u64 {
        self.racine
    }

    pub fn taille(&self) -> u64 {
        self.pages.0.len() as u64 * PAGE
    }

    /// Le cadre de l'hôte derrière une adresse de l'invité.
    pub fn hpa(&self, gpa: u64) -> Option<u64> {
        self.pages.0.get((gpa / PAGE) as usize).map(|p| p + gpa % PAGE)
    }

    /// Copie dans la mémoire de l'invité ; faux si elle déborde.
    pub fn ecrire(&self, gpa: u64, d: &[u8]) -> bool {
        copier_vers(&self.pages.0, gpa, d)
    }

    /// Copie depuis la mémoire de l'invité ; faux si elle déborde.
    pub fn lire(&self, gpa: u64, d: &mut [u8]) -> bool {
        copier_depuis(&self.pages.0, gpa, d)
    }

    /// La mémoire vue par les périphériques de l'invité (ou par le programme qui montre son écran).
    pub fn vue(&self) -> Vue {
        Vue { pages: self.pages.clone() }
    }

    pub fn ecrire64(&self, gpa: u64, v: u64) -> bool {
        self.ecrire(gpa, &v.to_le_bytes())
    }

    pub fn lire64(&self, gpa: u64) -> Option<u64> {
        let mut b = [0u8; 8];
        self.lire(gpa, &mut b).then(|| u64::from_le_bytes(b))
    }

    /// Prépare le mode 64 bits de l'invité (comme le demande Linux à son entrée 64 bits) : une GDT (code 0x10,
    /// données 0x18) en 0x5000 et des tables de pages en 0x9000 qui projettent les 4 premiers Gio à l'identique
    /// (pages de 2 Mio). Rend (CR3, base de la GDT).
    pub fn preparer_long(&self) -> (u64, u64) {
        const GDT: u64 = 0x5000;
        const PML4: u64 = 0x9000;
        let gdt: [u64; 4] = [0, 0, 0x00AF_9A00_0000_FFFF, 0x00CF_9200_0000_FFFF];
        for (i, e) in gdt.iter().enumerate() {
            self.ecrire64(GDT + 8 * i as u64, *e);
        }
        self.ecrire64(PML4, (PML4 + 0x1000) | 3);
        for g in 0..4u64 {
            let pd = PML4 + 0x2000 + g * 0x1000;
            self.ecrire64(PML4 + 0x1000 + 8 * g, pd | 3);
            for i in 0..512u64 {
                self.ecrire64(pd + 8 * i, ((g << 30) + (i << 21)) | 0x83);
            }
        }
        (PML4, GDT)
    }
}

/// Les cadres de la mémoire d'un invité, rendus quand plus rien ne les voit (ni l'invité, ni une [`Vue`]).
pub struct Cadres(Vec<u64>);

impl Drop for Cadres {
    fn drop(&mut self) {
        for &p in &self.0 {
            memoire::liberer_cadre(p);
        }
    }
}

/// La mémoire de l'invité vue par ses périphériques (ses cadres, page par page) ; elle reste valable après la
/// fin de l'invité (ses cadres ne sont rendus qu'avec la dernière vue).
#[derive(Clone)]
pub struct Vue {
    pages: Arc<Cadres>,
}

impl Vue {
    pub fn ecrire(&self, gpa: u64, d: &[u8]) -> bool {
        copier_vers(&self.pages.0, gpa, d)
    }

    pub fn lire(&self, gpa: u64, d: &mut [u8]) -> bool {
        copier_depuis(&self.pages.0, gpa, d)
    }
}

fn copier_vers(pages: &[u64], gpa: u64, d: &[u8]) -> bool {
    let mut fait = 0;
    while fait < d.len() {
        let a = gpa + fait as u64;
        let Some(&h) = pages.get((a / PAGE) as usize) else { return false };
        let n = ((PAGE - a % PAGE) as usize).min(d.len() - fait);
        unsafe { core::ptr::copy_nonoverlapping(d[fait..].as_ptr(), memoire::ptr::<u8>(h + a % PAGE), n) };
        fait += n;
    }
    true
}

fn copier_depuis(pages: &[u64], gpa: u64, d: &mut [u8]) -> bool {
    let mut fait = 0;
    while fait < d.len() {
        let a = gpa + fait as u64;
        let Some(&h) = pages.get((a / PAGE) as usize) else { return false };
        let n = ((PAGE - a % PAGE) as usize).min(d.len() - fait);
        unsafe { core::ptr::copy_nonoverlapping(memoire::ptr::<u8>(h + a % PAGE), d[fait..].as_mut_ptr(), n) };
        fait += n;
    }
    true
}

impl Drop for Memoire {
    fn drop(&mut self) {
        for &p in &self.tables {
            memoire::liberer_cadre(p);
        }
        memoire::liberer_cadre(self.racine);
    }
}

// --- Ce que l'invité voit ------------------------------------------------------------------------------------------

/// Les périphériques de l'invité : ses entrées-sorties (ports), et les interruptions qu'ils lèvent.
pub trait Bus {
    fn entree(&mut self, port: u16, taille: u8) -> u32;
    fn sortie(&mut self, port: u16, taille: u8, valeur: u32);
    /// L'invité doit s'arrêter (demandé par un périphérique ou par l'hôte).
    fn arret(&self) -> bool {
        false
    }
    /// Le vecteur d'une interruption à donner à l'invité, s'il y en a une (elle est alors prise).
    fn interruption(&mut self) -> Option<u8> {
        None
    }
    /// Le temps passe : minuteries, lignes d'interruption (avant chaque entrée dans l'invité).
    fn mettre_a_jour(&mut self) {}
    /// Une interruption attend.
    fn en_attente(&self) -> bool {
        false
    }
    /// L'invité attend (`hlt`) : dormir jusqu'au prochain événement (au plus `ns`).
    fn attendre(&mut self, _ns: u64) {}
}

/// Comment l'invité s'est arrêté.
#[derive(Debug)]
pub enum Fin {
    /// `hlt` sans interruptions possibles, ou arrêt demandé.
    Arret,
    /// Triple faute, accès hors de sa mémoire, instruction refusée : la raison.
    Panne(String),
}

/// `cpuid` vu par l'invité.
pub fn cpuid(feuille: u32, sous: u32) -> [u32; 4] {
    let max = cpu::cpuid(0)[0].min(0xD);
    let hote = |f: u32| {
        let r = core::arch::x86_64::__cpuid_count(f, sous);
        [r.eax, r.ebx, r.ecx, r.edx]
    };
    match feuille {
        0 => {
            let r = hote(0);
            [max, r[1], r[2], r[3]]
        }
        1 => {
            let mut r = hote(1);
            // Un seul processeur logique, numéro 0.
            r[1] &= 0x0000_FFFF;
            r[1] |= 1 << 16;
            // ECX : sans VMX, SMX, moniteur, x2APIC, échéance TSC, xsave, AVX, F16C ; avec « hyperviseur ».
            r[2] &= !((1 << 3) | (1 << 5) | (1 << 6) | (1 << 21) | (1 << 24) | (1 << 26) | (1 << 27) | (1 << 28) | (1 << 29));
            r[2] |= 1 << 31;
            // EDX : sans machine-check (MCE, MCA), APIC local, ACPI thermique, HTT.
            r[3] &= !((1 << 7) | (1 << 9) | (1 << 14) | (1 << 22) | (1 << 28));
            r
        }
        2 | 4 if feuille <= max => {
            let mut r = hote(feuille);
            if feuille == 4 {
                r[0] &= 0x03FF_FFFF; // un seul cœur, un seul fil
                r[0] &= !(0xFFF << 14);
            }
            r
        }
        7 if sous == 0 && feuille <= max => {
            let r = hote(7);
            // EBX : FSGSBASE, BMI1, SMEP, BMI2, ERMS, RDSEED, ADX, SMAP, CLFLUSHOPT seulement.
            let ebx = r[1] & ((1 << 0) | (1 << 3) | (1 << 7) | (1 << 8) | (1 << 9) | (1 << 18) | (1 << 19) | (1 << 20) | (1 << 23));
            [0, ebx, 0, 0]
        }
        0x4000_0000 => {
            let m = |i: usize| u32::from_le_bytes(MARQUE[i..i + 4].try_into().unwrap());
            [0x4000_0000, m(0), m(4), m(8)]
        }
        0x8000_0000 => {
            let r = hote(0x8000_0000);
            [r[0].min(0x8000_0008), r[1], r[2], r[3]]
        }
        0x8000_0001 => {
            let mut r = hote(0x8000_0001);
            // ECX : sans SVM, ni « cœurs multiples » (CmpLegacy), ni extensions de l'APIC.
            r[2] &= !((1 << 1) | (1 << 2) | (1 << 3) | (1 << 22) | (1 << 23));
            r
        }
        0x8000_0002..=0x8000_0006 | 0x8000_0008 => {
            let mut r = hote(feuille);
            if feuille == 0x8000_0008 {
                r[2] = 0; // un seul cœur
                r[1] = 0;
            }
            r
        }
        _ => [0; 4],
    }
}

/// Un registre spécial (MSR) lu par l'invité : `None` s'il n'existe pas pour lui (faute de protection).
fn msr_lire(msr: u32, divers: &mut Divers) -> Option<u64> {
    Some(match msr {
        0x10 => cpu::tsc(),
        0x17 | 0x8B | 0xFE | 0xC001_0015 | 0xC001_0055 => 0, // plateforme, microcode, MTRR, HWCR, interruption en attente (AMD)
        0x3A => 1, // contrôle des fonctions : verrouillé, sans VMX
        0x1B => 0xFEE0_0100, // base de l'APIC : processeur de démarrage, APIC coupé
        0x1A0 => 1,          // MISC_ENABLE : chaînes rapides
        0x2FF => divers.mtrr,
        0xC000_0103 => divers.tsc_aux,
        _ => return None,
    })
}

/// Un registre spécial (MSR) écrit par l'invité : faux s'il n'existe pas pour lui.
fn msr_ecrire(msr: u32, v: u64, divers: &mut Divers) -> bool {
    match msr {
        0x2FF => divers.mtrr = v,
        0xC000_0103 => divers.tsc_aux = v & 0xFFFF_FFFF,
        // Mise à jour du microcode, MISC_ENABLE, contrôle des fonctions : sans effet.
        0x79 | 0x1A0 | 0x8B => {}
        _ => return false,
    }
    true
}

/// Les registres spéciaux que l'invité écrit et relit, sans effet sur le processeur.
#[derive(Default)]
struct Divers {
    mtrr: u64,
    tsc_aux: u64,
}

// --- Un processeur virtuel -----------------------------------------------------------------------------------------

/// Un invité qui tourne : sa mémoire et son processeur virtuel.
pub struct Invite {
    pub memoire: Memoire,
    vcpu: Processeur,
}

/// Le processeur virtuel, selon la virtualisation du processeur.
enum Processeur {
    Amd(svm::Vcpu),
    Intel(vmx::Vcpu),
}

/// L'état de départ du processeur de l'invité (mode 64 bits).
pub struct Depart {
    pub rip: u64,
    pub rsp: u64,
    pub rsi: u64,
    pub cr3: u64,
    pub gdt: u64,
}

impl Invite {
    /// Un invité de `octets` de mémoire. Rend la raison s'il ne peut pas l'être.
    pub fn nouveau(octets: u64) -> Result<Invite, &'static str> {
        let genre = genre().ok_or("pas de virtualisation materielle")?;
        let memoire = Memoire::nouvelle(octets, genre).ok_or("plus de memoire")?;
        let vcpu = match genre {
            Genre::Amd => Processeur::Amd(svm::Vcpu::nouveau(memoire.racine()).ok_or("plus de memoire")?),
            Genre::Intel => Processeur::Intel(vmx::Vcpu::nouveau(memoire.racine()).ok_or("plus de memoire")?),
        };
        Ok(Invite { memoire, vcpu })
    }

    /// Le processeur virtuel part en mode 64 bits.
    pub fn demarrer_long(&mut self, d: &Depart) {
        match &mut self.vcpu {
            Processeur::Amd(v) => v.etat_long(d),
            Processeur::Intel(v) => v.etat_long(d),
        }
    }

    /// Fait tourner l'invité jusqu'à ce qu'il s'arrête. Appelé par la tâche de son processeur virtuel (une tâche
    /// qui sauve les registres flottants : [`crate::taches::lancer_flottant`]), qui reste dès lors sur son cœur.
    pub fn tourner(&mut self, bus: &mut dyn Bus) -> Fin {
        let fin = match &mut self.vcpu {
            Processeur::Amd(v) => v.tourner(bus),
            Processeur::Intel(v) => v.tourner(bus),
        };
        if let Fin::Panne(_) = fin {
            self.chemin(0xFFFF_FE00_0000_0000);
            let (rip, rsp) = self.rip_rsp();
            self.chemin(rip);
            self.chemin(rsp);
        }
        fin
    }

    /// Nombre de sorties de l'invité vers l'hôte (entrées-sorties, interruptions…).
    pub fn sorties(&self) -> u64 {
        match &self.vcpu {
            Processeur::Amd(v) => v.sorties,
            Processeur::Intel(v) => v.sorties,
        }
    }

    fn rip_rsp(&self) -> (u64, u64) {
        match &self.vcpu {
            Processeur::Amd(v) => v.rip_rsp(),
            Processeur::Intel(v) => v.rip_rsp(),
        }
    }

    fn cr3(&self) -> u64 {
        match &self.vcpu {
            Processeur::Amd(v) => v.cr3(),
            Processeur::Intel(v) => v.cr3(),
        }
    }

    /// Diagnostic : le chemin d'une adresse virtuelle dans les tables de pages de l'invité.
    fn chemin(&self, v: u64) {
        let mut t = self.cr3() & memoire::ADRESSE;
        for niveau in (0..4).rev() {
            let i = (v >> (12 + 9 * niveau)) & 511;
            let e = self.memoire.lire64(t + 8 * i).unwrap_or(u64::MAX);
            journal!(
                "Caisson : chemin de {:#x} : niveau {} : table {:#x} (hote {:#x}, imbrique {:#x}) [{}] = {:#x}\n",
                v,
                niveau + 1,
                t,
                self.memoire.hpa(t).unwrap_or(0),
                self.memoire.imbrique(t),
                i,
                e
            );
            if e & 1 == 0 || e & 0x80 != 0 {
                break;
            }
            t = e & memoire::ADRESSE;
        }
    }
}
