//! Quatre fils comptent ensemble les nombres premiers sous 2 000 000 (148 933), en se partageant un total.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::sync::Arc;
use voxel::fil::{self, Verrou};
use voxel::{Vec, println, temps};

voxel::principal!(principal);

const LIMITE: u64 = 2_000_000;
const FILS: u64 = 4;

fn premier(n: u64) -> bool {
    n >= 2 && (n < 4 || (n % 2 != 0 && (3..).step_by(2).take_while(|d| d * d <= n).all(|d| n % d != 0)))
}

fn principal() -> i32 {
    let debut = temps::ns();
    let total = Arc::new(Verrou::new(0u64));
    let mut fils = Vec::new();
    for i in 0..FILS {
        let total = total.clone();
        fils.push(
            fil::lancer(move || {
                // Tranches entrelacées : chaque fil a sa part de grands nombres.
                let mut n = 0;
                let mut k = i;
                while k < LIMITE {
                    if premier(k) {
                        n += 1;
                    }
                    k += FILS;
                }
                *total.prendre() += n;
                (fil::numero(), n)
            })
            .expect("fil"),
        );
    }
    for f in fils {
        let (numero, n) = f.rejoindre();
        println!("fil {} : {} nombres premiers", numero, n);
    }
    let t = *total.prendre();
    println!("{} fils : {} nombres premiers sous {} en {} ms", FILS, t, LIMITE, (temps::ns() - debut) / 1_000_000);
    if t == 148_933 { 0 } else { 1 }
}
