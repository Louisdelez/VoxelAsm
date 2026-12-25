//! `epoll` et `eventfd`, comme s'en servent les bibliothèques asynchrones : par niveau, par front, une seule fois,
//! réveil par un autre fil, et un serveur d'écho à un seul fil pour vingt clients.

use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Evenement {
    bits: u32,
    donnee: u64,
}

unsafe extern "C" {
    fn epoll_create1(drapeaux: i32) -> i32;
    fn epoll_ctl(e: i32, op: i32, fd: i32, ev: *mut Evenement) -> i32;
    fn epoll_wait(e: i32, ev: *mut Evenement, max: i32, delai: i32) -> i32;
    fn eventfd(n: u32, drapeaux: i32) -> i32;
}

const IN: u32 = 1;
const OUT: u32 = 4;
const RDHUP: u32 = 0x2000;
const UNE_FOIS: u32 = 1 << 30;
const FRONT: u32 = 1 << 31;

struct Ensemble(OwnedFd);

impl Ensemble {
    fn regler(&self, op: i32, o: &impl AsRawFd, bits: u32) -> std::io::Result<()> {
        let fd = o.as_raw_fd();
        let mut ev = Evenement { bits, donnee: fd as u64 };
        if unsafe { epoll_ctl(self.0.as_raw_fd(), op, fd, &mut ev) } < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }

    fn attendre(&self, delai: i32) -> Vec<(i32, u32)> {
        let mut ev = [Evenement { bits: 0, donnee: 0 }; 16];
        let n = unsafe { epoll_wait(self.0.as_raw_fd(), ev.as_mut_ptr(), 16, delai) };
        assert!(n >= 0, "epoll_wait : {}", std::io::Error::last_os_error());
        ev[..n as usize].iter().map(|e| (e.donnee as i32, e.bits)).collect()
    }
}

pub fn essai() -> std::io::Result<()> {
    let e = Ensemble(unsafe { OwnedFd::from_raw_fd(epoll_create1(0x80000)) });
    let (mut a, mut b) = UnixStream::pair()?;
    let fd = a.as_raw_fd();
    let mut t = [0u8; 4];

    // Par niveau : dit tant qu'il reste quelque chose.
    e.regler(1, &a, IN)?;
    assert_eq!(e.regler(1, &a, IN).unwrap_err().kind(), ErrorKind::AlreadyExists);
    let debut = Instant::now();
    assert!(e.attendre(60).is_empty() && debut.elapsed() >= Duration::from_millis(55));
    b.write_all(b"12345678")?;
    assert_eq!((e.attendre(1000), e.attendre(0)), (vec![(fd, IN)], vec![(fd, IN)]));
    a.read_exact(&mut t)?;
    assert_eq!(e.attendre(0), [(fd, IN)]);
    a.read_exact(&mut t)?;
    assert!(e.attendre(0).is_empty());

    // Par front : une fois, puis de nouveau après une lecture qui a tout pris.
    a.set_nonblocking(true)?;
    e.regler(3, &a, IN | FRONT)?;
    b.write_all(b"abcd")?;
    assert_eq!(e.attendre(1000), [(fd, IN)]);
    assert!(e.attendre(20).is_empty());
    a.read_exact(&mut t)?;
    assert_eq!(a.read(&mut t).unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(e.attendre(20).is_empty());
    b.write_all(b"ef")?;
    assert_eq!(e.attendre(1000), [(fd, IN)]);
    assert_eq!(a.read(&mut t)?, 2);
    b.write_all(b"gh")?;
    assert_eq!(e.attendre(1000), [(fd, IN)]);
    // Lu exactement, sans buter ; la suite arrive aussitôt.
    a.read_exact(&mut t[..2])?;
    b.write_all(b"ij")?;
    assert_eq!(e.attendre(1000), [(fd, IN)]);

    // Une seule fois, puis réarmé ; fermé, il sort de l'ensemble.
    e.regler(3, &a, IN | UNE_FOIS)?;
    assert_eq!((e.attendre(1000), e.attendre(20)), (vec![(fd, IN)], vec![]));
    e.regler(3, &a, IN | UNE_FOIS)?;
    assert_eq!(e.attendre(1000), [(fd, IN)]);
    drop(a);
    assert!(e.attendre(20).is_empty());

    // Réveillé par un autre fil.
    let mut compteur = unsafe { File::from_raw_fd(eventfd(0, 0x80800)) };
    e.regler(1, &compteur, IN)?;
    let mut copie = compteur.try_clone()?;
    let fil = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        copie.write_all(&3u64.to_le_bytes()).unwrap();
        copie.write_all(&4u64.to_le_bytes()).unwrap();
    });
    assert_eq!(e.attendre(2000), [(compteur.as_raw_fd(), IN)]);
    fil.join().unwrap();
    let mut n = [0u8; 8];
    compteur.read_exact(&mut n)?;
    assert_eq!(u64::from_le_bytes(n), 7);
    assert_eq!(compteur.read(&mut n).unwrap_err().kind(), ErrorKind::WouldBlock);
    println!("linuxessai : epoll : niveau, front, une fois, eventfd justes");

    serveur(&e)?;
    println!("linuxessai : epoll : fini");
    Ok(())
}

struct Client {
    prise: TcpStream,
    a_envoyer: Vec<u8>,
    fini: bool,
}

/// Un serveur d'écho à un seul fil, tout par front ; vingt clients de 100 000 octets.
fn serveur(e: &Ensemble) -> std::io::Result<()> {
    let ecouteur = TcpListener::bind("127.0.0.1:0")?;
    ecouteur.set_nonblocking(true)?;
    let adresse = ecouteur.local_addr()?;
    e.regler(1, &ecouteur, IN | FRONT)?;
    let clients: Vec<_> = (0..20u8)
        .map(|k| {
            std::thread::spawn(move || {
                let mut c = TcpStream::connect(adresse).unwrap();
                let d: Vec<u8> = (0..100_000u32).map(|i| (i / 7) as u8 ^ k).collect();
                let mut sortie = c.try_clone().unwrap();
                let copie = d.clone();
                let envoi = std::thread::spawn(move || {
                    sortie.write_all(&copie).unwrap();
                    sortie.shutdown(std::net::Shutdown::Write).unwrap();
                });
                let mut r = Vec::new();
                c.read_to_end(&mut r).unwrap();
                envoi.join().unwrap();
                usize::from(r == d)
            })
        })
        .collect();
    let mut ouverts: HashMap<i32, Client> = HashMap::new();
    let (mut servis, mut tours) = (0, 0);
    while servis < 20 {
        let prets = e.attendre(5000);
        assert!(!prets.is_empty(), "bloque : {servis} servis, {} ouverts", ouverts.len());
        tours += 1;
        for (fd, _) in prets {
            if fd == ecouteur.as_raw_fd() {
                while let Ok((c, _)) = ecouteur.accept() {
                    c.set_nonblocking(true)?;
                    e.regler(1, &c, IN | OUT | RDHUP | FRONT)?;
                    ouverts.insert(c.as_raw_fd(), Client { prise: c, a_envoyer: Vec::new(), fini: false });
                }
                continue;
            }
            let Some(c) = ouverts.get_mut(&fd) else { continue };
            let mut b = [0u8; 8192];
            while !c.fini {
                match c.prise.read(&mut b) {
                    Ok(0) => c.fini = true,
                    Ok(n) => c.a_envoyer.extend_from_slice(&b[..n]),
                    Err(x) if x.kind() == ErrorKind::WouldBlock => break,
                    Err(x) => return Err(x),
                }
            }
            while !c.a_envoyer.is_empty() {
                match c.prise.write(&c.a_envoyer) {
                    Ok(n) => drop(c.a_envoyer.drain(..n)),
                    Err(x) if x.kind() == ErrorKind::WouldBlock => break,
                    Err(x) => return Err(x),
                }
            }
            if c.fini && c.a_envoyer.is_empty() {
                ouverts.remove(&fd);
                servis += 1;
            }
        }
    }
    let justes: usize = clients.into_iter().map(|c| c.join().unwrap()).sum();
    // Par front, on n'est pas réveillé pour rien : bien moins de tours que s'il fallait tourner sans cesse.
    println!("linuxessai : epoll : {justes} clients servis par un seul fil, tours {}", if tours < 20_000 { "raisonnables" } else { "sans fin" });
    Ok(())
}
