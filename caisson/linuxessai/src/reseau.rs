//! Le réseau vu par la bibliothèque standard de Rust (`std::net`), par la boucle locale seulement : serveur et
//! clients dans des fils, délais, mode non bloquant, fermeture d'un seul côté, UDP, `socketpair`.
//! Chaque essai écrit une ligne ; un essai raté arrête tout (panique, code 101).

use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

fn motif(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 31 + i / 257) as u8).collect()
}

pub fn essai() -> std::io::Result<()> {
    // Un serveur d'écho, quatre clients en même temps ; chacun ferme son côté, puis lit tout.
    let serveur = TcpListener::bind("127.0.0.1:0")?;
    let a = serveur.local_addr()?;
    assert!(a.port() != 0);
    assert_eq!(TcpListener::bind(a).unwrap_err().kind(), ErrorKind::AddrInUse);
    let clients: Vec<_> = (0..4)
        .map(|k| {
            std::thread::spawn(move || -> std::io::Result<usize> {
                let mut c = TcpStream::connect(a)?;
                assert_eq!(c.peer_addr()?, a);
                let d = motif(200_000 + k);
                let mut lecture = c.try_clone()?;
                let lecteur = std::thread::spawn(move || {
                    let mut recu = Vec::new();
                    lecture.read_to_end(&mut recu).map(|_| recu)
                });
                c.write_all(&d)?;
                c.shutdown(Shutdown::Write)?;
                let recu = lecteur.join().unwrap()?;
                assert!(recu == d, "octets differents");
                Ok(recu.len())
            })
        })
        .collect();
    let servis: Vec<_> = (0..4)
        .map(|_| {
            let (mut s, de) = serveur.accept().unwrap();
            assert!(de.ip().is_loopback());
            std::thread::spawn(move || {
                let mut sortie = s.try_clone().unwrap();
                std::io::copy(&mut s, &mut sortie).unwrap();
            })
        })
        .collect();
    let total: usize = clients.into_iter().map(|c| c.join().unwrap().unwrap()).sum();
    servis.into_iter().for_each(|s| s.join().unwrap());
    println!("linuxessai : reseau : echo TCP, 4 clients, {total} octets justes");

    // Non bloquant, délais, octets regardés sans être pris, refus.
    serveur.set_nonblocking(true)?;
    assert_eq!(serveur.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    let mut c = TcpStream::connect_timeout(&a, Duration::from_secs(2))?;
    let (mut s, _) = serveur.accept()?;
    c.set_read_timeout(Some(Duration::from_millis(120)))?;
    let t = Instant::now();
    let mut b = [0u8; 8];
    assert_eq!(c.read(&mut b).unwrap_err().kind(), ErrorKind::WouldBlock);
    let attendu = t.elapsed();
    assert!((100..1000).contains(&attendu.as_millis()), "delai de {attendu:?}");
    s.write_all(b"abcd")?;
    assert_eq!((c.peek(&mut b)?, c.read(&mut b)?, &b[..4]), (4, 4, &b"abcd"[..]));
    c.set_nonblocking(true)?;
    let gros = motif(1 << 20);
    let mut fait = 0;
    let plein = loop {
        match c.write(&gros[fait..]) {
            Ok(n) => fait += n,
            Err(x) => break x.kind(),
        }
        assert!(fait < gros.len(), "jamais plein");
    };
    assert_eq!(plein, ErrorKind::WouldBlock);
    drop(c);
    let mut recu = Vec::new();
    s.read_to_end(&mut recu)?;
    assert!(recu == gros[..fait]);
    drop((s, serveur));
    let refus = TcpStream::connect(a).unwrap_err().kind();
    let refus2 = TcpStream::connect_timeout(&a, Duration::from_secs(2)).unwrap_err().kind();
    assert_eq!((refus, refus2), (ErrorKind::ConnectionRefused, ErrorKind::ConnectionRefused));
    println!("linuxessai : reseau : non bloquant, delais et refus justes");

    // UDP : expéditeur, correspondant choisi, datagramme coupé.
    let (u, v) = (UdpSocket::bind("127.0.0.1:0")?, UdpSocket::bind("0.0.0.0:0")?);
    let vers_v = SocketAddr::from(([127, 0, 0, 1], v.local_addr()?.port()));
    assert_eq!(u.send_to(b"un datagramme", vers_v)?, 13);
    let (n, de) = v.recv_from(&mut b)?;
    assert_eq!((n, de, &b), (8, u.local_addr()?, b"un datag"));
    v.connect(de)?;
    v.send(b"retour")?;
    assert_eq!((u.recv(&mut b)?, &b[..6]), (6, &b"retour"[..]));
    assert!(u.send_to(&[0; 3000], vers_v).is_err());
    println!("linuxessai : reseau : UDP juste");

    // Deux bouts reliés dans le programme même.
    let (mut x, mut y) = UnixStream::pair()?;
    x.write_all(b"paire")?;
    x.shutdown(Shutdown::Write)?;
    let mut t = String::new();
    y.read_to_string(&mut t)?;
    y.write_all(b"ok")?;
    drop(y);
    let mut r = String::new();
    x.read_to_string(&mut r)?;
    assert_eq!((t.as_str(), r.as_str()), ("paire", "ok"));
    println!("linuxessai : reseau : fini");
    Ok(())
}
