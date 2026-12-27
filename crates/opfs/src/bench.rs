//! Medida, no prueba: `cargo test --release -p sillar-opfs -- --ignored --nocapture`.

use crate::sealed::{Key, Sealed, data_name};
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Instant;

const TOTAL: u64 = 256 << 20;
const CHUNK: usize = 1 << 20;
const PAGE: usize = 4096;
const RANDOM: u64 = 20_000;

fn offsets() -> impl Iterator<Item = u64> {
    let mut seed = 1u64;
    (0..RANDOM).map(move |_| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % (TOTAL / PAGE as u64) * PAGE as u64
    })
}

fn report(what: &str, record: usize, start: Instant, bytes: u64, ops: u64) {
    let s = start.elapsed().as_secs_f64();
    println!("{what:<34} {record:>6} {:>8.0} MiB/s {:>8.1} us/op", bytes as f64 / s / (1 << 20) as f64, s / ops as f64 * 1e6);
}

#[test]
#[ignore]
fn sealed_against_plain() {
    let dir = std::env::temp_dir().join(format!("sillar-opfs-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let chunk: Vec<u8> = (0..CHUNK).map(|i| i as u8).collect();
    let mut out = vec![0; CHUNK];
    let chunks = TOTAL / CHUNK as u64;

    let path = dir.join("claro");
    let start = Instant::now();
    let mut f = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
    for _ in 0..chunks {
        f.write_all(&chunk).unwrap();
    }
    f.sync_data().unwrap();
    report("sin cifrar: escribir seguido", 0, start, TOTAL, chunks);
    let start = Instant::now();
    f.seek(SeekFrom::Start(0)).unwrap();
    for _ in 0..chunks {
        f.read_exact(&mut out).unwrap();
    }
    report("sin cifrar: leer seguido", 0, start, TOTAL, chunks);
    let start = Instant::now();
    for at in offsets() {
        f.seek(SeekFrom::Start(at)).unwrap();
        f.read_exact(&mut out[..PAGE]).unwrap();
    }
    report("sin cifrar: leer 4 KiB al azar", 0, start, RANDOM * PAGE as u64, RANDOM);
    let start = Instant::now();
    for at in offsets() {
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(&chunk[..PAGE]).unwrap();
    }
    report("sin cifrar: escribir 4 KiB al azar", 0, start, RANDOM * PAGE as u64, RANDOM);
    drop(f);
    std::fs::remove_file(&path).unwrap();

    for (number, record) in [(1, 4 << 10), (2, 16 << 10), (3, 64 << 10)] {
        let key = Key::random().unwrap();
        let data = dir.join(data_name(number));
        let start = Instant::now();
        let mut file = Sealed::create(&data, number, key, record).unwrap();
        for i in 0..chunks {
            file.write(i * CHUNK as u64, &chunk).unwrap();
        }
        file.sync().unwrap();
        report("cifrado: escribir seguido", record, start, TOTAL, chunks);
        drop(file);
        let mut file = Sealed::open(&dir, number, key, record, true).unwrap();
        let start = Instant::now();
        for i in 0..chunks {
            file.read(i * CHUNK as u64, &mut out, true).unwrap();
        }
        report("cifrado: leer seguido", record, start, TOTAL, chunks);
        let start = Instant::now();
        for at in offsets() {
            file.read(at, &mut out[..PAGE], true).unwrap();
        }
        report("cifrado: leer 4 KiB al azar", record, start, RANDOM * PAGE as u64, RANDOM);
        let start = Instant::now();
        for at in offsets() {
            file.write(at, &chunk[..PAGE]).unwrap();
        }
        report("cifrado: escribir 4 KiB al azar", record, start, RANDOM * PAGE as u64, RANDOM);
        let start = Instant::now();
        for at in offsets() {
            file.write(at, &chunk[..PAGE]).unwrap();
        }
        report("cifrado: reescribir 4 KiB al azar", record, start, RANDOM * PAGE as u64, RANDOM);
        drop(file);
        std::fs::remove_file(&data).unwrap();
        let _ = std::fs::remove_file(dir.join(crate::sealed::shadow_name(number)));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
